//! One template interpreter for previews, NFO, CLI, and filesystem plans.
use crate::{model::*, organize::clean_name};
use anyhow::{Context, ensure};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf};
pub const VARIABLES: &[&str] = &[
    "num",
    "title",
    "rawtitle",
    "actress",
    "score",
    "censor",
    "serial",
    "director",
    "producer",
    "publisher",
    "date",
    "year",
    "label",
    "genre",
];

pub fn validate(template: &str, directories: bool) -> anyhow::Result<()> {
    ensure!(
        !template.trim().is_empty() && template.len() <= 2000,
        "命名模板为空或过长"
    );
    if !directories {
        ensure!(
            !template.contains(['/', '\\']),
            "文件名模板不能包含目录分隔符"
        );
    }
    for part in template.split(['/', '\\']) {
        ensure!(
            !part.is_empty() && part != "." && part != "..",
            "模板包含空目录或相对路径分量"
        );
    }
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        ensure!(!rest[..start].contains('}'), "模板括号不匹配");
        let end = rest[start..].find('}').context("模板括号不匹配")? + start;
        ensure!(VARIABLES.contains(&&rest[start + 1..end]), "未知模板变量");
        rest = &rest[end + 1..];
    }
    ensure!(!rest.contains('}'), "模板括号不匹配");
    Ok(())
}
fn string(value: &Value) -> String {
    value.as_str().map(String::from).unwrap_or_else(|| {
        if value.is_number() {
            value.to_string()
        } else {
            String::new()
        }
    })
}
pub fn values(identifier: &str, metadata: &Value, settings: &Settings) -> BTreeMap<String, String> {
    let defaults = &settings.output.defaults;
    let get = |field: &str| {
        let value = string(&metadata[field]);
        if value.trim().is_empty() {
            defaults.get(field).cloned().unwrap_or_default()
        } else {
            value
        }
    };
    let mut values: BTreeMap<_, _> = [
        "title",
        "score",
        "serial",
        "director",
        "producer",
        "publisher",
    ]
    .into_iter()
    .map(|key| (key.into(), get(key)))
    .collect();
    values.insert("num".into(), identifier.into());
    values.insert(
        "rawtitle".into(),
        metadata["ori_title"]
            .as_str()
            .unwrap_or_else(|| values["title"].as_str())
            .to_string(),
    );
    let actors = metadata["actress"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .take(settings.output.max_actors)
                .collect::<Vec<_>>()
                .join(",")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| defaults.get("actress").cloned().unwrap_or_default());
    values.insert("actress".into(), actors);
    let date = get("publish_date");
    values.insert("year".into(), date.chars().take(4).collect());
    values.insert("date".into(), date);
    values.insert(
        "censor".into(),
        if metadata["uncensored"] == true {
            "无码"
        } else {
            "有码"
        }
        .into(),
    );
    values.insert(
        "label".into(),
        metadata["file_label"].as_str().unwrap_or("").into(),
    );
    values.insert(
        "genre".into(),
        metadata["genre_norm"]
            .as_array()
            .or_else(|| metadata["genre"].as_array())
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default(),
    );
    values
}
pub fn text(template: &str, values: &BTreeMap<String, String>) -> anyhow::Result<String> {
    validate(template, true)?;
    // Replace from the template, never reinterpret braces embedded in user data.
    let mut result = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        result.push_str(&rest[..start]);
        let end = rest[start..].find('}').unwrap() + start;
        result.push_str(values.get(&rest[start + 1..end]).context("缺少模板变量")?);
        rest = &rest[end + 1..];
    }
    result.push_str(rest);
    Ok(result)
}
pub fn path(
    template: &str,
    values: &BTreeMap<String, String>,
    directories: bool,
) -> anyhow::Result<PathBuf> {
    validate(template, directories)?;
    let mut result = PathBuf::new();
    for part in template.split(['/', '\\']) {
        result.push(clean_name(&text(part, values)?));
    }
    Ok(result)
}
pub fn filename(
    template: &str,
    values: &BTreeMap<String, String>,
    extension: &str,
) -> anyhow::Result<PathBuf> {
    let name = path(template, values, false)?.to_string_lossy().to_string();
    Ok(if name.to_lowercase().ends_with(&format!(".{extension}")) {
        PathBuf::from(name)
    } else {
        PathBuf::from(format!("{name}.{extension}"))
    })
}
