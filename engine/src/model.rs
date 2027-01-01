use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

pub use crate::registry::SOURCE_IDS as SOURCES;

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub sources: Vec<String>,
    pub concurrency: usize,
    pub timeout_seconds: u64,
    pub retries: u32,
    pub minimum_size: u64,
    pub proxy: Option<String>,
    #[serde(default)]
    pub ca_bundle: Option<String>,
    #[serde(default)]
    pub disable_tls_verification: bool,
    pub naming: String,
    pub mode: String,
    pub nfo: bool,
    pub fanart: bool,
    pub poster: bool,
    pub extra_fanart: bool,
    pub ai_crop: bool,
    pub translation: Option<Translation>,
    #[serde(default)]
    pub skip_source_verification: bool,
    #[serde(default)]
    pub scanner: ScanSettings,
    #[serde(default)]
    pub suffix: crate::suffix::SuffixSettings,
    #[serde(default)]
    pub source_orders: SourceOrders,
    #[serde(default)]
    pub source_options: std::collections::BTreeMap<String, SourceOptions>,
    #[serde(default)]
    pub output: OutputSettings,
    #[serde(default)]
    pub nfo_mappings: Vec<crate::nfo_mappings::NfoRule>,
    #[serde(default)]
    pub output_rules: Vec<crate::workflow::OutputRule>,
}
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct OutputSettings {
    pub multipart_nfo: bool,
    pub multipart_poster: bool,
    pub video_named_nfo: bool,
    pub structured_ratings: bool,
    pub identifier_in_title: bool,
    pub omit_default_country: bool,
    pub omit_default_certification: bool,
    pub emby_extra_fanart: bool,
    pub optimize_plex_multipart: bool,
    pub art_required: bool,
    pub video: Option<String>,
    pub nfo: String,
    pub poster: String,
    pub fanart: String,
    pub nfo_title: Option<String>,
    pub defaults: std::collections::BTreeMap<String, String>,
    pub max_actors: usize,
    pub max_path_characters: usize,
    pub max_path_bytes: usize,
    pub custom_genres: Vec<String>,
    pub custom_tags: Vec<String>,
}
impl Default for OutputSettings {
    fn default() -> Self {
        Self {
            multipart_nfo: false,
            multipart_poster: false,
            video_named_nfo: false,
            structured_ratings: false,
            identifier_in_title: false,
            omit_default_country: false,
            omit_default_certification: false,
            emby_extra_fanart: false,
            optimize_plex_multipart: false,
            art_required: false,
            video: None,
            nfo: "movie".into(),
            poster: "poster".into(),
            fanart: "fanart".into(),
            nfo_title: None,
            defaults: [
                ("title", "未知标题"),
                ("actress", "未知演员"),
                ("serial", "未知系列"),
                ("director", "未知导演"),
                ("producer", "未知片商"),
                ("publisher", "未知发行商"),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect(),
            max_actors: 10,
            max_path_characters: 240,
            max_path_bytes: 1024,
            custom_genres: Vec::new(),
            custom_tags: Vec::new(),
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SourceOptions {
    pub extra_requests: bool,
    /// The per-source mutex enforces one concurrent operation; this also spaces calls.
    pub minimum_interval_ms: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SourceOrders {
    pub cid: Vec<String>,
    pub fc2: Vec<String>,
    pub getchu: Vec<String>,
    pub gyutto: Vec<String>,
}
impl Default for SourceOrders {
    fn default() -> Self {
        Self {
            cid: vec!["fanza".into()],
            fc2: ["fc2", "javdb", "javmenu"]
                .into_iter()
                .map(String::from)
                .collect(),
            getchu: vec!["dl_getchu".into()],
            gyutto: vec!["gyutto".into()],
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ScanSettings {
    pub extensions: Vec<String>,
    pub ignored_directories: Vec<String>,
    pub ignored_identifier_patterns: Vec<String>,
    pub skip_existing_nfo: bool,
}
impl Default for ScanSettings {
    fn default() -> Self {
        Self {
            extensions: [
                "3gp", "avi", "f4v", "flv", "iso", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg",
                "rm", "rmvb", "ts", "vob", "webm", "wmv", "strm", "mpg",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            ignored_directories: [r"^\.", "^#recycle$", "^#整理完成$", "^#不要扫描$"]
                .into_iter()
                .map(String::from)
                .collect(),
            ignored_identifier_patterns: Vec::new(),
            skip_existing_nfo: false,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Translation {
    #[serde(default = "default_translation_engine")]
    pub engine: String,
    pub endpoint: String,
    pub model: String,
    pub language: String,
    #[serde(default = "default_translation_fields")]
    pub fields: Vec<String>,
    #[serde(default)]
    pub proxy: Option<String>,
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub protected_terms: Vec<String>,
    #[serde(default = "default_translation_timeout")]
    pub timeout_seconds: u64,
}
fn default_translation_engine() -> String {
    "openai".into()
}
fn default_translation_fields() -> Vec<String> {
    vec!["title".into(), "plot".into()]
}
fn default_translation_timeout() -> u64 {
    120
}

impl Settings {
    pub fn validate(&self) -> anyhow::Result<()> {
        self.suffix.validate()?;
        crate::nfo_mappings::Rules::new(&self.nfo_mappings)?;
        anyhow::ensure!(
            self.source_options
                .iter()
                .all(|(source, value)| SOURCES.contains(&source.as_str())
                    && value.minimum_interval_ms <= 60000),
            "来源请求策略无效"
        );
        for sources in [
            &self.source_orders.cid,
            &self.source_orders.fc2,
            &self.source_orders.getchu,
            &self.source_orders.gyutto,
        ] {
            let mut seen = std::collections::HashSet::new();
            anyhow::ensure!(
                sources
                    .iter()
                    .all(|s| SOURCES.contains(&s.as_str()) && seen.insert(s)),
                "来源分组包含未知或重复来源"
            );
        }
        anyhow::ensure!(
            self.scanner.extensions.len() <= 64
                && !self.scanner.extensions.is_empty()
                && self.scanner.extensions.iter().all(|s| !s.is_empty()
                    && s.len() <= 10
                    && s.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())),
            "扫描扩展名无效"
        );
        anyhow::ensure!(
            self.scanner.ignored_directories.len() <= 100
                && self.scanner.ignored_identifier_patterns.len() <= 100,
            "扫描规则过多"
        );
        for pattern in self
            .scanner
            .ignored_directories
            .iter()
            .chain(&self.scanner.ignored_identifier_patterns)
        {
            anyhow::ensure!(pattern.len() <= 1000, "扫描正则过长");
            regex::Regex::new(pattern)?;
        }
        anyhow::ensure!((1..=8).contains(&self.concurrency), "并发数必须在 1–8 之间");
        anyhow::ensure!(
            (1..=180).contains(&self.timeout_seconds) && self.retries <= 5,
            "超时或重试次数无效"
        );
        anyhow::ensure!(
            ["copy", "move", "hardlink", "metadata_only"].contains(&self.mode.as_str()),
            "整理方式无效"
        );
        anyhow::ensure!(
            self.sources.len() <= SOURCES.len()
                && self.sources.iter().all(|s| SOURCES.contains(&s.as_str())),
            "未知来源"
        );
        let mut seen = std::collections::HashSet::new();
        anyhow::ensure!(self.sources.iter().all(|s| seen.insert(s)), "来源不能重复");
        crate::workflow::validate_rules(&self.output_rules)?;
        anyhow::ensure!(
            !self.naming.is_empty() && self.naming.len() <= 2000 && self.naming.contains("{num}"),
            "命名规则必须包含 {num}",
            num = "{num}"
        );
        crate::naming::validate(&self.naming, true)?;
        for template in [&self.output.nfo, &self.output.poster, &self.output.fanart]
            .into_iter()
            .chain(self.output.video.iter())
        {
            crate::naming::validate(template, false)?;
        }
        for template in self
            .output
            .nfo_title
            .iter()
            .chain(&self.output.custom_genres)
            .chain(&self.output.custom_tags)
        {
            crate::naming::validate(template, true)?;
        }
        anyhow::ensure!(
            self.output.max_actors <= 100
                && (80..=30000).contains(&self.output.max_path_characters)
                && (100..=65536).contains(&self.output.max_path_bytes),
            "演员数量或路径预算无效"
        );
        if let Some(proxy) = &self.proxy {
            let url = reqwest::Url::parse(proxy)?;
            anyhow::ensure!(
                ["http", "https", "socks5", "socks5h"].contains(&url.scheme()),
                "代理协议无效"
            );
        }
        if let Some(t) = &self.translation {
            anyhow::ensure!(
                ["google", "baidu", "azure", "claude", "openai"].contains(&t.engine.as_str())
                    && (1..=180).contains(&t.timeout_seconds),
                "翻译引擎或超时无效"
            );
            anyhow::ensure!(
                !t.fields.is_empty()
                    && t.fields.len() <= 2
                    && t.fields
                        .iter()
                        .all(|field| ["title", "plot"].contains(&field.as_str())),
                "翻译字段无效"
            );
            let url = reqwest::Url::parse(&t.endpoint)?;
            anyhow::ensure!(
                ["http", "https"].contains(&url.scheme())
                    && (!["claude", "openai"].contains(&t.engine.as_str()) || !t.model.is_empty())
                    && !t.language.is_empty(),
                "翻译配置无效"
            );
            if let Some(proxy) = &t.proxy {
                let url = reqwest::Url::parse(proxy)?;
                anyhow::ensure!(
                    ["http", "https", "socks5", "socks5h"].contains(&url.scheme()),
                    "翻译代理无效"
                );
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow, ToSchema)]
pub struct Library {
    pub id: String,
    pub name: String,
    pub root: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow, ToSchema)]
pub struct Media {
    pub id: String,
    pub library_id: String,
    pub identifier: String,
    #[schema(value_type=Object)]
    pub metadata: sqlx::types::Json<Value>,
    #[schema(value_type=Object)]
    pub reviewed: sqlx::types::Json<Value>,
    #[schema(value_type=Object)]
    pub review_provenance: sqlx::types::Json<Value>,
    #[schema(value_type=Object)]
    pub origins: sqlx::types::Json<Value>,
    pub revision: i64,
    pub organized: bool,
    #[schema(value_type=crate::identifier::Identification)]
    pub identification: sqlx::types::Json<crate::identifier::Identification>,
    pub grouping_state: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow, ToSchema)]
pub struct MediaFile {
    pub id: String,
    pub media_id: String,
    pub path: String,
    pub size: i64,
    pub modified: String,
    pub kind: String,
    pub disc: Option<i64>,
    pub language: Option<String>,
    pub presence: String,
    pub grouping_locked: bool,
    pub source_stem: Option<String>,
    pub raw_suffix: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow, ToSchema)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub status: String,
    /// Read-only names keyed by payload ID. Lists sample the first two batch items.
    #[sqlx(skip)]
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub target_names: std::collections::BTreeMap<String, String>,
    #[schema(value_type=Object)]
    pub payload: sqlx::types::Json<Value>,
    pub config_revision: i64,
    pub attempt: i64,
    pub cancel_requested: bool,
    #[schema(value_type=Object)]
    pub result: Option<sqlx::types::Json<Value>>,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum JobRequest {
    Scan {
        library_id: String,
    },
    Scrape {
        media_ids: Vec<String>,
    },
    Organize {
        plan_id: String,
    },
    ResetOrganize {
        plan_id: String,
        #[serde(default)]
        preview: bool,
    },
    Probe {
        source: String,
        identifier: String,
    },
    IndexLibrary {
        media_library_id: String,
    },
    RescrapeLibrary {
        selection: MovieSelection,
        mode: RescrapeMode,
    },
}
impl JobRequest {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Scan { .. } => "scan",
            Self::Scrape { .. } => "scrape",
            Self::Organize { .. } => "organize",
            Self::ResetOrganize { .. } => "reset_organize",
            Self::Probe { .. } => "probe",
            Self::IndexLibrary { .. } => "index_library",
            Self::RescrapeLibrary { .. } => "rescrape_library",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum MovieSelection {
    Movies {
        movie_ids: Vec<String>,
    },
    Filter {
        library_id: Option<String>,
        q: String,
        /// Optional expression with the same NFO fields and date precision as the library-movies query.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter_expr: Option<String>,
        count: i64,
        #[serde(default)]
        excluded_movie_ids: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RescrapeMode {
    Poster,
    Nfo,
    Both,
}
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Operation {
    pub source: Option<String>,
    pub target: String,
    pub kind: String,
    pub size: u64,
    pub modified: Option<String>,
    pub digest: Option<String>,
    pub content: Option<String>,
    pub url: Option<String>,
    pub source_id: Option<String>,
    #[serde(default)]
    pub candidates: Vec<AssetCandidate>,
    #[serde(default)]
    pub optional: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AssetCandidate {
    pub url: String,
    pub source_id: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Plan {
    pub format_version: u32,
    pub id: String,
    pub media_id: String,
    pub media_revision: i64,
    pub config_revision: i64,
    pub status: String,
    pub mode: String,
    pub operations: Vec<Operation>,
    pub conflicts: Vec<String>,
    pub required_bytes: u64,
    /// Output paths eligible for a Windows same-volume move without copying data.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_move_targets: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<InputFile>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<crate::workflow::Destination>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_anchor: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct InputFile {
    pub path: String,
    pub size: u64,
    pub modified: String,
    pub digest: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, sqlx::FromRow, ToSchema)]
pub struct Event {
    pub id: i64,
    pub job_id: Option<String>,
    pub kind: String,
    #[schema(value_type=Object)]
    pub data: sqlx::types::Json<Value>,
    pub created_at: i64,
}

pub fn encode_snapshot(settings: &Settings) -> anyhow::Result<String> {
    Ok(serde_json::json!({"format_version":2,"settings":settings}).to_string())
}
pub fn decode_snapshot(value: &str) -> anyhow::Result<Settings> {
    let mut snapshot: Value = serde_json::from_str(value)?;
    anyhow::ensure!(snapshot["format_version"] == 2, "不支持的配置快照版本");
    Ok(serde_json::from_value(snapshot["settings"].take())?)
}

pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
