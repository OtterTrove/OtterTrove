use crate::library_index::{MAX_NFO, decode_nfo, nfo_document};
use anyhow::ensure;
use roxmltree::Node;
use std::ops::Range;

fn filled(node: Node<'_, '_>) -> bool {
    node.descendants()
        .any(|n| n.is_text() && n.text().is_some_and(|text| !text.trim().is_empty()))
}

fn same_field(old: Node<'_, '_>, new: Node<'_, '_>) -> bool {
    if old.tag_name().namespace().is_some() {
        return false;
    }
    let old_name = old.tag_name().name();
    match new.tag_name().name() {
        "premiered" => matches!(old_name, "premiered" | "releasedate" | "year"),
        "rating" | "ratings" => matches!(old_name, "rating" | "ratings"),
        "uniqueid" => old_name == "uniqueid" && old.attribute("type") == new.attribute("type"),
        name => name == old_name,
    }
}

pub(crate) fn insert(text: &str, node: Node<'_, '_>, content: &str) -> (Range<usize>, String) {
    let range = node.range();
    let xml = &text[range.clone()];
    if xml.ends_with("/>") {
        let name = xml[1..]
            .split(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
            .next()
            .unwrap_or_default();
        (range.end - 2..range.end, format!(">{content}</{name}>"))
    } else {
        let end = range.start + xml.rfind("</").expect("parsed element closing tag");
        (end..end, content.to_owned())
    }
}

pub(super) fn fill(original: &[u8], addition: &str) -> anyhow::Result<Option<Vec<u8>>> {
    let text = decode_nfo(original)?;
    let old = nfo_document(&text)?;
    let new = nfo_document(addition)?;
    let root = old.root_element();
    let has_default_id = root.children().any(|node| {
        node.has_tag_name("uniqueid") && node.attribute("default") == Some("true") && filled(node)
    });
    let mut append = String::new();
    let mut edits = Vec::new();
    let mut used = Vec::new();
    for field in new.root_element().children().filter(Node::is_element) {
        // Certification and country in the renderer can be defaults; leave those
        // to the user's existing NFO. Preserve the defaults on newly created NFOs.
        if matches!(field.tag_name().name(), "mpaa" | "country") || !filled(field) {
            continue;
        }
        let existing: Vec<_> = root
            .children()
            .filter(|old| old.is_element() && same_field(*old, field))
            .collect();
        if existing.iter().copied().any(filled) {
            continue;
        }
        let xml = &addition[field.range()];
        let empty = existing.iter().copied().find(|n| {
            n.tag_name() == field.tag_name()
                && n.tag_name().namespace().is_none()
                && !n.children().any(|c| c.is_element())
                && !used.contains(&n.id())
        });
        if let Some(node) = empty {
            let inner = &xml[xml.find('>').unwrap() + 1..xml.rfind("</").unwrap()];
            used.push(node.id());
            edits.push(insert(&text, node, inner));
        } else if existing.iter().all(|n| {
            // Keep provider-specific structured fields intact when their shape
            // doesn't match the new value.
            n.tag_name() == field.tag_name() && !n.children().any(|c| c.is_element())
        }) {
            append.push_str("\n  ");
            if field.has_tag_name("uniqueid") && has_default_id {
                append.push_str(&xml.replacen(" default=\"true\"", "", 1));
            } else {
                append.push_str(xml);
            }
        }
    }
    if !append.is_empty() {
        append.push('\n');
        edits.push(insert(&text, root, &append));
    }
    if edits.is_empty() {
        return Ok(None);
    }
    let mut text = text;
    edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, value) in edits {
        text.replace_range(range, &value);
    }
    Ok(Some(encode(original, text)?))
}

pub(crate) fn encode(original: &[u8], text: String) -> anyhow::Result<Vec<u8>> {
    nfo_document(&text)?;
    let bytes = match original {
        [255, 254, ..] => [255, 254]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
        [254, 255, ..] => [254, 255]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect(),
        [239, 187, 191, ..] => [239, 187, 191].into_iter().chain(text.bytes()).collect(),
        _ => text.into_bytes(),
    };
    ensure!(bytes.len() as u64 <= MAX_NFO, "更新后的 NFO 超过大小限制");
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_only_empty_fields_and_keeps_external_ids_and_encoding() {
        let text = r#"<movie><uniqueid type="tmdb" default="true">123</uniqueid><title lang="zh"/><plot><![CDATA[manual <&>]]></plot><genre>a</genre><rating>0</rating><custom flag="1"/></movie>"#;
        let original: Vec<_> = [254, 255]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        let addition = r#"<movie><uniqueid type="num" default="true">ABC-123</uniqueid><title>新 &amp; 旧</title><plot>new</plot><genre>b</genre><ratings><rating>4</rating></ratings><actor><name>A</name></actor><actor><name>B</name></actor></movie>"#;
        let result = fill(&original, addition).unwrap().unwrap();
        assert!(result.starts_with(&[254, 255]));
        let updated = decode_nfo(&result).unwrap();
        assert!(updated.contains(r#"<title lang="zh">新 &amp; 旧</title>"#));
        assert!(updated.contains("<![CDATA[manual <&>]]>"));
        assert!(updated.contains(r#"<custom flag="1"/>"#));
        assert_eq!(updated.matches("default=\"true\"").count(), 1);
        assert_eq!(updated.matches("<actor>").count(), 2);
        assert!(!updated.contains("<ratings>") && !updated.contains("<genre>b"));
        assert!(fill(&result, addition).unwrap().is_none());
    }
}
