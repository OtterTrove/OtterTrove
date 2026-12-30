//! Filename identifiers for the workbench and source routing.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::LazyLock};
use utoipa::ToSchema;

mod recognition;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum IdentifierKind {
    Normal,
    Fc2,
    Cid,
    Getchu,
    Gyutto,
    #[default]
    Unknown,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Identification {
    pub kind: IdentifierKind,
    pub raw: String,
    pub canonical: String,
    pub dvd_ids: Vec<String>,
    pub cids: Vec<String>,
    pub aliases: Vec<String>,
    pub manual_locked: bool,
}
static DISC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:[-_. ]+(?:cd|disc|disk|part)[-_ .]*(\d{1,3})|[-_](\d{1,2}|[a-z]))$")
        .unwrap()
});

pub fn disc(stem: &str) -> Option<i64> {
    let tail = DISC.captures(stem);
    if let Some(explicit) = tail.as_ref().and_then(|captures| captures.get(1)) {
        return explicit.as_str().parse().ok();
    }
    static EXPLICIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)[-_. ](?:cd|disc|disk|part)[-_ .]*(\d{1,3})(?:$|[-_. ])").unwrap()
    });
    if let Some(captures) = EXPLICIT.captures(stem) {
        return captures[1].parse().ok();
    }
    let captures = tail?;
    let value = captures.get(2)?.as_str();
    value.parse().ok().or_else(|| {
        value
            .chars()
            .next()
            .filter(char::is_ascii_alphabetic)
            .map(|c| i64::from(c.to_ascii_lowercase() as u8 - b'a') + 1)
    })
}
pub(crate) fn without_disc(stem: &str) -> &str {
    DISC.find(stem)
        .map(|part| &stem[..part.start()])
        .unwrap_or(stem)
}
pub(crate) fn is_cid(raw: &str) -> bool {
    recognition::is_catalog_id(raw)
}

pub fn parse_text(raw: &str) -> Identification {
    let possible = without_disc(raw);
    let cid = is_cid(possible).then(|| possible.to_owned());
    let dvd = recognition::dvd_id(raw);
    let canonical = cid.as_ref().or(dvd.as_ref()).cloned().unwrap_or_default();
    let kind = if cid.is_some() {
        IdentifierKind::Cid
    } else if canonical.starts_with("FC2-") {
        IdentifierKind::Fc2
    } else if canonical.starts_with("GETCHU-") {
        IdentifierKind::Getchu
    } else if canonical.starts_with("GYUTTO-") {
        IdentifierKind::Gyutto
    } else if dvd.is_some() {
        IdentifierKind::Normal
    } else {
        IdentifierKind::Unknown
    };
    Identification {
        kind,
        raw: raw.into(),
        canonical,
        dvd_ids: dvd.into_iter().collect(),
        cids: cid.into_iter().collect(),
        aliases: vec![raw.into()],
        manual_locked: false,
    }
}
pub fn parse(path: &Path, ignored: &[String]) -> anyhow::Result<Identification> {
    parse_bounded(path, ignored, None)
}
pub fn parse_scoped(
    path: &Path,
    root: &Path,
    ignored: &[String],
) -> anyhow::Result<Identification> {
    parse_bounded(path, ignored, Some(root))
}
fn parse_bounded(
    path: &Path,
    ignored: &[String],
    root: Option<&Path>,
) -> anyhow::Result<Identification> {
    let rules = compile_ignored(ignored)?;
    Ok(parse_compiled(path, &rules, root))
}

pub(crate) fn compile_ignored(patterns: &[String]) -> Result<Vec<Regex>, regex::Error> {
    patterns.iter().map(|p| Regex::new(p)).collect()
}
pub(crate) fn parse_compiled(
    path: &Path,
    ignored: &[Regex],
    root: Option<&Path>,
) -> Identification {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    parse_stem(path, ignored, root, &stem)
}
pub(crate) fn parse_stem(
    path: &Path,
    ignored: &[Regex],
    root: Option<&Path>,
    base: &str,
) -> Identification {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut cleaned = base.to_string();
    for pattern in ignored {
        cleaned = pattern.replace_all(&cleaned, "").into_owned();
    }
    let mut result = parse_text(&cleaned);
    if result.kind == IdentifierKind::Unknown {
        for parent in path.ancestors().skip(1) {
            if let Some(name) = parent.file_name() {
                let candidate = parse_text(&name.to_string_lossy());
                if candidate.kind != IdentifierKind::Unknown {
                    result = candidate;
                    break;
                }
            }
            if root == Some(parent) {
                break;
            }
        }
    }
    result.raw = stem.into();
    if !result.aliases.contains(&result.raw) {
        result.aliases.push(result.raw.clone());
    }
    result
}
pub fn identify(path: &Path) -> String {
    parse(path, &[])
        .map(|id| id.dvd_ids.first().cloned().unwrap_or(id.canonical))
        .unwrap_or_default()
}
