//! NFO-only transformations. Routing and naming continue to see reviewed metadata.
pub(crate) mod batch;
pub(crate) mod edit;
#[cfg(test)]
mod tests;
mod xml;
pub(crate) use batch::{apply, execute, preview, report};
pub(crate) use edit::{get, patch};

use crate::{error::Result, model::Settings};
use anyhow::ensure;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NfoScope {
    Both,
    Genre,
    Tag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NfoAction {
    Replace,
    Remove,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NfoRule {
    id: String,
    source: String,
    scope: NfoScope,
    action: NfoAction,
    target: String,
    enabled: bool,
}

pub(crate) struct Rules<'a> {
    by_scope: HashMap<NfoScope, HashMap<String, &'a NfoRule>>,
}
fn key(s: &str) -> String {
    s.trim().to_lowercase()
}

#[derive(Serialize, ToSchema)]
pub struct Trace {
    path: Vec<String>,
    result: Option<String>,
    rule_ids: Vec<String>,
}

impl<'a> Rules<'a> {
    pub(crate) fn new(rules: &'a [NfoRule]) -> anyhow::Result<Self> {
        let mut table = Self {
            by_scope: HashMap::new(),
        };
        let mut ids = HashSet::new();
        for r in rules {
            ensure!(
                !r.id.trim().is_empty() && ids.insert(&r.id),
                "映射 ID 缺失或重复"
            );
            ensure!(!r.source.trim().is_empty(), "请填写映射的原始名称");
            ensure!(
                r.action == NfoAction::Remove || !r.target.trim().is_empty(),
                "请填写「{}」的目标名称",
                r.source
            );
            ensure!(
                !r.source
                    .chars()
                    .chain(r.target.chars())
                    .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}')),
                "映射名称包含无效字符"
            );
            ensure!(
                table
                    .by_scope
                    .entry(r.scope)
                    .or_default()
                    .insert(key(&r.source), r)
                    .is_none(),
                "「{}」在相同范围内有重复映射",
                r.source
            );
        }
        for scope in [NfoScope::Genre, NfoScope::Tag] {
            let mut checked = HashSet::new();
            for r in rules {
                if !checked.contains(&key(&r.source)) {
                    let t = table.trace(scope, &r.source)?;
                    checked.extend(t.path.iter().map(|s| key(s)));
                }
            }
        }
        Ok(table)
    }
    fn trace(&self, scope: NfoScope, source: &str) -> anyhow::Result<Trace> {
        let mut path = vec![source.trim().to_owned()];
        let mut visited = HashSet::new();
        let mut rule_ids = vec![];
        loop {
            let current = key(path.last().unwrap());
            let find = |s| self.by_scope.get(&s)?.get(&current).filter(|r| r.enabled);
            let Some(r) = find(scope).or_else(|| find(NfoScope::Both)) else {
                break;
            };
            ensure!(
                visited.insert(current.clone()),
                "循环映射：{}",
                path.join(" → ")
            );
            rule_ids.push(r.id.clone());
            if r.action == NfoAction::Remove {
                return Ok(Trace {
                    path,
                    result: None,
                    rule_ids,
                });
            }
            let name = r.target.trim();
            if path.last().unwrap() != name {
                path.push(name.into());
            }
            if current == key(name) {
                break;
            }
        }
        Ok(Trace {
            result: path.last().cloned(),
            path,
            rule_ids,
        })
    }
    // Only merge collisions involving a mapped value.
    fn mapped(&self, scope: NfoScope, values: &[String]) -> anyhow::Result<Vec<Trace>> {
        let mut traces = values
            .iter()
            .map(|s| self.trace(scope, s))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let affected: HashSet<_> = traces
            .iter()
            .filter(|t| !t.rule_ids.is_empty())
            .filter_map(|t| t.result.as_deref().map(key))
            .collect();
        let mut seen = HashSet::new();
        for t in &mut traces {
            if let Some(name) = &t.result {
                let k = key(name);
                if affected.contains(&k) && !seen.insert(k) {
                    t.result = None;
                }
            }
        }
        Ok(traces)
    }
}
pub(crate) fn map_output(settings: &Settings, data: &mut Value) -> anyhow::Result<()> {
    if settings.nfo_mappings.is_empty() {
        return Ok(());
    }
    let rules = Rules::new(&settings.nfo_mappings)?;
    for (field, scope) in [("genre", NfoScope::Genre), ("output_tags", NfoScope::Tag)] {
        if let Some(list) = data[field].as_array_mut() {
            let names: Vec<_> = list
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            *list = rules
                .mapped(scope, &names)?
                .into_iter()
                .filter_map(|t| t.result.map(Value::String))
                .collect()
        }
    }
    Ok(())
}

#[derive(Deserialize, ToSchema)]
pub struct NfoTest {
    rules: Vec<NfoRule>,
    source: String,
}

#[utoipa::path(post,operation_id="test_nfo_mappings",path="/api/v1/nfo-mappings/test",request_body=NfoTest,responses((status=200,body=Object)))]
pub async fn test(Json(input): Json<NfoTest>) -> Result<Json<Value>> {
    let rules = Rules::new(&input.rules)?;
    Ok(Json(
        json!({"genre":rules.trace(NfoScope::Genre,&input.source)?,"tag":rules.trace(NfoScope::Tag,&input.source)?}),
    ))
}
