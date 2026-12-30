//! Community markers describe a video file, independently of its catalogue identifier.
use crate::identifier;
use anyhow::ensure;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path, sync::LazyLock};
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SuffixRule {
    pub standard: String,
    pub enabled: bool,
    pub aliases: Vec<String>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SuffixSettings {
    pub keep: bool,
    pub write_nfo: bool,
    pub rules: Vec<SuffixRule>,
}
impl Default for SuffixSettings {
    fn default() -> Self {
        let rules = [
            ("-C", "CH 中字 中文字幕", "中文字幕"),
            ("-U", "UMR CRACKED 破解 无码破解 無碼破解", "无码破解"),
            ("-UC", "U-C 破解-C", "无码破解 中文字幕"),
            (
                "-L",
                "LEAK LEAKED 流出 无码流出 無碼流出 UNCENSORED_LEAKED",
                "无码流出",
            ),
            ("-LC", "LEAKED-C UNCENSORED_LEAKED-C", "无码流出 中文字幕"),
            ("-UNCENSORED", "UNCEN 无码 無碼 無修正 无修正", "无码"),
            ("-RESTORED", "", "修复版"),
            ("-LTX", "ULTX U-LTX", "无码破解 LTX"),
            ("-UC-LTX", "UCLTX", "无码破解 LTX 中文字幕"),
            ("-U-L", "UL", "无码破解 L阶段"),
            ("-UC-L", "UCL", "无码破解 L阶段 中文字幕"),
            ("-AI", "", "AI处理"),
        ]
        .into_iter()
        .map(|(standard, aliases, tags)| SuffixRule {
            standard: standard.into(),
            enabled: standard != "-AI",
            aliases: words(aliases),
            genres: vec![],
            tags: words(tags),
        })
        .collect();
        Self {
            keep: false,
            write_nfo: true,
            rules,
        }
    }
}
fn words(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_owned).collect()
}
fn sep(c: char) -> bool {
    matches!(c, '-' | '_' | '.' | ' ')
}
fn key(s: &str) -> String {
    s.split(sep)
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_uppercase()
}
static DISC_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[-_. ]+(?:cd|part|disc|disk)[-_. ]*(\d{1,3})$").unwrap());
static COMPACT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^([A-Z]{2,10}-\d{2,5})([A-Z]+)$").unwrap());
static RESERVED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:CD|PART|DISC|DISK)-?\d+|\d+P|\d+K|\d+|CHS|CHT|ZH(?:-CN|-TW)?|EN|ENG|JA|JPN|KO|KOR|FORCED|SDH)$").unwrap()
});
impl SuffixSettings {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure!(self.rules.len() <= 256, "后缀规则最多 256 条");
        let mut seen = HashMap::new();
        for (i, r) in self.rules.iter().enumerate() {
            let row = i + 1;
            ensure!(
                r.standard.starts_with('-') && !r.standard.ends_with(sep),
                "第 {row} 行：标准后缀须以 - 开头且结尾不能是分隔符"
            );
            ensure!(r.aliases.len() <= 100, "第 {row} 行：别名过多");
            for s in std::iter::once(&r.standard).chain(&r.aliases) {
                let k = key(s);
                ensure!(
                    !k.is_empty()
                        && s.len() <= 160
                        && s.chars().all(|c| c.is_alphanumeric() || sep(c))
                        && !RESERVED.is_match(&k),
                    "第 {row} 行：无效或保留的后缀「{s}」"
                );
                if r.enabled
                    && let Some(prev) = seen.insert(k, row)
                {
                    ensure!(prev == row, "第 {row} 行与第 {prev} 行的匹配词「{s}」重复");
                }
            }
            for list in [&r.genres, &r.tags] {
                ensure!(
                    list.len() <= 100
                        && list
                            .iter()
                            .all(|s| s.len() <= 500 && !s.chars().any(char::is_control)),
                    "第 {row} 行：类别或标签无效"
                );
            }
        }
        Ok(())
    }
}
pub struct Matcher<'a> {
    tokens: HashMap<String, &'a SuffixRule>,
    max_parts: usize,
}
pub struct Parsed<'a, 's> {
    pub base: &'s str,
    pub raw: Option<&'s str>,
    pub rule: Option<&'a SuffixRule>,
    pub disc: Option<i64>,
}
impl<'a> Matcher<'a> {
    pub fn new(settings: &'a SuffixSettings) -> Self {
        let mut tokens = HashMap::new();
        let mut max_parts = 0;
        for r in settings.rules.iter().filter(|r| r.enabled) {
            for s in std::iter::once(&r.standard).chain(&r.aliases) {
                let k = key(s);
                max_parts = max_parts.max(k.split('-').count());
                tokens.insert(k, r);
            }
        }
        Self { tokens, max_parts }
    }
    fn tail<'s>(&self, s: &'s str) -> Option<(&'s str, &'s str, &'a SuffixRule)> {
        // Match complete trailing tokens, preferring the longest compound.
        if identifier::is_cid(s) {
            return None;
        }
        let mut best = None;
        let mut parts = 0;
        for (i, c) in s.char_indices().rev() {
            if !sep(c) || i == 0 {
                continue;
            }
            if s[i + c.len_utf8()..].starts_with(sep) {
                continue;
            }
            parts += 1;
            if parts > self.max_parts {
                break;
            }
            if let Some(&rule) = self.tokens.get(&key(&s[i..])) {
                let base = s[..i].trim_end_matches(sep);
                if !base.is_empty() {
                    best = Some((base, &s[base.len()..], rule));
                }
            }
        }
        best.or_else(|| {
            let c = COMPACT.captures(s)?;
            let raw = c.get(2)?.as_str();
            Some((c.get(1)?.as_str(), raw, *self.tokens.get(&key(raw))?))
        })
    }
    pub fn parse_file<'s>(&self, kind: &str, stem: &'s str) -> Parsed<'a, 's> {
        self.parse(if kind == "subtitle" {
            subtitle_base(stem)
        } else {
            stem
        })
    }
    pub fn parse<'s>(&self, stem: &'s str) -> Parsed<'a, 's> {
        // A two-digit catalogue number is not a disc (e.g. ABC-12-C).
        static SIMPLE_ID: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)^[a-z]{2,10}[-_]\d{2,5}$").unwrap());
        let disc_of = |name: &str| {
            if SIMPLE_ID.is_match(name) {
                None
            } else {
                identifier::disc(name)
            }
        };
        let end = DISC_END.find(stem);
        let before = end.map_or(stem, |m| &stem[..m.start()]);
        if let Some((base, raw, rule)) = self.tail(before) {
            let disc = end
                .and_then(|_| identifier::disc(stem))
                .or_else(|| disc_of(base));
            return Parsed {
                base,
                raw: Some(raw),
                rule: Some(rule),
                disc,
            };
        }
        Parsed {
            base: stem,
            raw: None,
            rule: None,
            disc: disc_of(stem),
        }
    }
}
pub fn subtitle_base(stem: &str) -> &str {
    static TRAILING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:[._ -](?:zh[-_]cn|zh[-_]tw|chs|cht|zh|jpn|ja|eng|en|kor|ko|forced|sdh|default|cc))+$").unwrap()
    });
    TRAILING.find(stem).map_or(stem, |m| &stem[..m.start()])
}
pub fn stem(path: &Path) -> &str {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or("")
}
pub fn distinct<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut values = Vec::new();
    for item in items {
        let s = item.trim();
        if !s.is_empty() && !values.iter().any(|v| v == s) {
            values.push(s.to_owned());
        }
    }
    values
}
