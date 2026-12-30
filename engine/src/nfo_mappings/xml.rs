use super::{NfoScope, Rules};
use crate::{
    library_index::{decode_nfo, nfo_document},
    library_rescrape::nfo::{encode, insert},
    organize::escape,
};
use anyhow::{Context, ensure};
use roxmltree::Node;
use serde_json::{Value, json};
use std::{collections::HashSet, ops::Range};

type Changes = Vec<(Range<usize>, String)>;

fn content(node: Node) -> String {
    node.text().unwrap_or_default().trim().to_owned()
}

fn update(text: &str, node: Node, value: &str, edits: &mut Changes) -> anyhow::Result<()> {
    ensure!(
        node.children().all(|n| n.is_text()) && node.children().count() <= 1,
        "{} 包含复杂内容，无法安全修改",
        node.tag_name().name()
    );
    let escaped = escape(value);
    if let Some(child) = node.first_child() {
        edits.push((child.range(), escaped))
    } else {
        edits.push(insert(text, node, &escaped))
    }
    Ok(())
}

fn finish(
    original: &[u8],
    mut text: String,
    mut edits: Changes,
) -> anyhow::Result<Option<Vec<u8>>> {
    if edits.is_empty() {
        return Ok(None);
    }
    edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, value) in edits {
        text.replace_range(range, &value)
    }
    let bytes = encode(original, text)?;
    Ok((bytes != original).then_some(bytes))
}

pub(super) fn remap(
    original: &[u8],
    rules: &Rules,
) -> anyhow::Result<(Option<Vec<u8>>, Vec<Value>)> {
    let text = decode_nfo(original)?;
    let doc = nfo_document(&text)?;
    let mut edits = Changes::new();
    let mut changes = vec![];
    for (tag, scope) in [("genre", NfoScope::Genre), ("tag", NfoScope::Tag)] {
        let nodes: Vec<_> = doc
            .root_element()
            .children()
            .filter(|n| n.has_tag_name(tag))
            .collect();
        let names: Vec<_> = nodes.iter().copied().map(content).collect();
        let mapped = rules.mapped(scope, &names)?;
        for ((node, before), t) in nodes.into_iter().zip(names).zip(mapped) {
            if t.result.as_ref() == Some(&before) {
                continue;
            }
            ensure!(
                node.children().all(|n| n.is_text()) && node.children().count() <= 1,
                "{} 包含复杂内容",
                tag
            );
            let action = if let Some(after) = &t.result {
                update(&text, node, after, &mut edits)?;
                "replace"
            } else {
                edits.push((node.range(), String::new()));
                if t.rule_ids.is_empty() || rules.trace(scope, &before)?.result.is_some() {
                    "merge"
                } else {
                    "remove"
                }
            };
            changes.push(json!({"field":tag,"before":before,"after":t.result,"action":action,"rules":t.rule_ids}));
        }
    }
    Ok((finish(original, text, edits)?, changes))
}

fn scalar<'a, 'b>(
    root: Node<'a, 'b>,
    key: &str,
) -> anyhow::Result<(&'static str, Option<Node<'a, 'b>>)> {
    let child = |tag: &str| root.children().find(|n| n.has_tag_name(tag));
    let tag = match key {
        "title" => "title",
        "ori_title" => "originaltitle",
        "plot" => "plot",
        "producer" => "studio",
        "publisher" => "publisher",
        "runtime" => "runtime",
        "publish_date" => ["premiered", "releasedate", "year"]
            .into_iter()
            .find(|t| child(t).is_some_and(|n| !content(n).is_empty()))
            .unwrap_or("premiered"),
        "serial" => {
            if let Some(set) = child("set") {
                return Ok((
                    "set",
                    Some(
                        set.children()
                            .find(|n| n.has_tag_name("name"))
                            .unwrap_or(set),
                    ),
                ));
            }
            "set"
        }
        "score" => {
            if child("rating").is_none()
                && let Some(ratings) = child("ratings")
            {
                let rating = ratings
                    .children()
                    .filter(|n| n.has_tag_name("rating"))
                    .min_by_key(|n| n.attribute("default") != Some("true"))
                    .context("评分格式不支持编辑")?;
                return Ok((
                    "rating",
                    Some(
                        rating
                            .children()
                            .find(|n| n.has_tag_name("value"))
                            .context("评分缺少 value")?,
                    ),
                ));
            }
            "rating"
        }
        _ => anyhow::bail!("未知 NFO 字段：{key}"),
    };
    Ok((tag, child(tag)))
}

pub(super) fn edit(
    original: &[u8],
    fields: &serde_json::Map<String, Value>,
    origins: &Value,
) -> anyhow::Result<Option<Vec<u8>>> {
    let text = decode_nfo(original)?;
    let doc = nfo_document(&text)?;
    let root = doc.root_element();
    let mut edits = Changes::new();
    let mut append = String::new();
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    for (key, v) in fields {
        let tag = match key.as_str() {
            "genre" => "genre",
            "output_tags" => "tag",
            "director" => "director",
            "actress" => "actor",
            _ => {
                let (tag, old) = scalar(root, key)?;
                let value = v.as_str().context("字段必须是文本")?.trim();
                if !value.is_empty() {
                    match key.as_str() {
                        "score" => ensure!(
                            value
                                .parse::<f64>()
                                .is_ok_and(|n| (0.0..=10.0).contains(&n)),
                            "评分必须在 0 到 10 之间"
                        ),
                        "runtime" => ensure!(value.parse::<u32>().is_ok(), "时长应为分钟数"),
                        _ => {}
                    }
                }
                if let Some(node) = old {
                    if content(node) != value {
                        update(&text, node, value, &mut edits)?
                    }
                } else if !value.is_empty() {
                    let escaped = escape(value);
                    let inner = if tag == "set" {
                        format!("<name>{escaped}</name>")
                    } else {
                        escaped
                    };
                    append += &format!("{nl}  <{tag}>{inner}</{tag}>")
                }
                continue;
            }
        };
        let values = v.as_array().context("请提供列表")?;
        let mut items = vec![];
        for node in root.children().filter(|n| n.has_tag_name(tag)) {
            let name = if tag == "actor" {
                node.children()
                    .find(|n| n.has_tag_name("name"))
                    .context("演员记录缺少姓名")?
            } else {
                node
            };
            ensure!(
                name.children().all(|n| n.is_text()) && name.children().count() <= 1,
                "{} 包含复杂内容",
                tag
            );
            if !content(name).is_empty() {
                items.push((node, name))
            }
        }
        // Track original list items so deleting one actor never transfers their portrait to another.
        let mut used = HashSet::new();
        let mut rendered = Vec::new();
        for (i, val) in values.iter().enumerate() {
            let value = val.as_str().context("列表值必须为文本")?.trim();
            ensure!(!value.is_empty(), "列表值不能为空");
            let index = if let Some(indices) = origins.get(key) {
                let origin = indices.get(i).context("缺少列表项对应关系")?;
                if origin.is_null() {
                    None
                } else {
                    Some(origin.as_u64().context("列表项对应关系无效")? as usize)
                }
            } else {
                items
                    .iter()
                    .position(|(_, n)| content(*n) == value && !used.contains(&n.id()))
            };
            let escaped = escape(value);
            let xml = if let Some(j) = index {
                let (node, name) = *items.get(j).context("列表项已变化")?;
                ensure!(used.insert(name.id()), "列表项对应关系重复");
                let range = node.range();
                let mut raw = text[range.clone()].to_owned();
                if content(name) != value {
                    let old = name.first_child().context("缺少原始文本")?.range();
                    raw.replace_range(old.start - range.start..old.end - range.start, &escaped);
                }
                raw
            } else if tag == "actor" {
                format!("<actor><name>{escaped}</name></actor>")
            } else {
                format!("<{tag}>{escaped}</{tag}>")
            };
            rendered.push(xml);
        }
        for (i, (node, _)) in items.iter().enumerate() {
            let xml = rendered.get(i).map_or("", String::as_str);
            if &text[node.range()] != xml {
                edits.push((node.range(), xml.to_owned()))
            }
        }
        for xml in rendered.into_iter().skip(items.len()) {
            append += &format!("{nl}  {xml}")
        }
    }
    if !append.is_empty() {
        append += nl;
        edits.push(insert(&text, root, &append))
    }
    finish(original, text, edits)
}
