use crate::{
    App, db,
    error::{Error, Result},
    model::{self, JobRequest, Library, Settings},
};
use axum::{
    Json,
    extract::{Path as RoutePath, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};
use utoipa::ToSchema;

#[derive(Serialize, sqlx::FromRow, ToSchema)]
pub struct WorkDirectory {
    pub id: String,
    pub name: String,
    pub path: String,
}

#[derive(Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct MediaLibrary {
    pub id: String,
    pub name: String,
    pub path: String,
    pub is_default: bool,
    pub last_indexed: Option<i64>,
    pub index_error: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct DirectoryInput {
    #[serde(default)]
    pub name: String,
    pub path: String,
}

#[derive(Deserialize, ToSchema)]
pub struct RemoveLibrary {
    pub replacement_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleField {
    Tag,
    Genre,
    Actor,
    Year,
    Publisher,
    Producer,
    Series,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    All,
    Any,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub field: RuleField,
    pub value: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OutputRule {
    pub name: String,
    pub enabled: bool,
    pub mode: MatchMode,
    pub conditions: Vec<Condition>,
    pub path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Destination {
    pub root: String,
    pub directory: String,
    pub library_name: Option<String>,
    pub rule_name: Option<String>,
    pub priority: Option<usize>,
    pub matched: Vec<Condition>,
}

fn is_absolute(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|p| p == Component::ParentDir)
}

pub fn validate_rules(rules: &[OutputRule]) -> anyhow::Result<()> {
    use anyhow::ensure;
    ensure!(rules.len() <= 200, "最多保存 200 条输出规则");
    for rule in rules {
        ensure!(
            !rule.name.trim().is_empty() && rule.name.len() <= 200,
            "请输入规则名称"
        );
        ensure!(
            is_absolute(Path::new(&rule.path)),
            "规则目标必须是服务端绝对路径"
        );
        ensure!(
            (1..=32).contains(&rule.conditions.len()),
            "每条规则须有 1–32 个条件"
        );
        for c in &rule.conditions {
            let value = c.value.trim();
            ensure!(
                !value.is_empty() && value.len() <= 512,
                "请输入有效的匹配值"
            );
            if matches!(c.field, RuleField::Year) {
                ensure!(year(value) == Some(value), "年份必须为四位数字");
            }
        }
    }
    Ok(())
}

fn year(value: &str) -> Option<&str> {
    let value = value.trim();
    let prefix = value.get(..4)?;
    (prefix.as_bytes().iter().all(u8::is_ascii_digit)
        && !value.as_bytes().get(4).is_some_and(u8::is_ascii_digit))
    .then_some(prefix)
}

impl Condition {
    fn matches(&self, metadata: &Value) -> bool {
        let equal = |value: &str| value.trim().eq_ignore_ascii_case(self.value.trim());
        let field = match self.field {
            RuleField::Tag => "output_tags",
            RuleField::Genre => "genre",
            RuleField::Actor => "actress",
            RuleField::Year => {
                return metadata["publish_date"]
                    .as_str()
                    .and_then(year)
                    .is_some_and(equal);
            }
            RuleField::Publisher => "publisher",
            RuleField::Producer => "producer",
            RuleField::Series => "serial",
        };
        if let Some(values) = metadata[field].as_array() {
            values.iter().filter_map(Value::as_str).any(equal)
        } else {
            metadata[field].as_str().is_some_and(equal)
        }
    }
}

pub async fn default_library(db: &sqlx::SqlitePool) -> Result<Option<MediaLibrary>> {
    Ok(
        sqlx::query_as("SELECT * FROM media_libraries WHERE is_default=1")
            .fetch_optional(db)
            .await?,
    )
}

pub fn destination(
    settings: &Settings,
    metadata: &Value,
    default: Option<&MediaLibrary>,
) -> Option<Destination> {
    if settings.mode == "metadata_only" {
        return None;
    }
    for (position, rule) in settings
        .output_rules
        .iter()
        .enumerate()
        .filter(|(_, r)| r.enabled)
    {
        let matched: Vec<_> = rule
            .conditions
            .iter()
            .filter(|c| c.matches(metadata))
            .cloned()
            .collect();
        if !matched.is_empty()
            && (matches!(rule.mode, MatchMode::Any) || matched.len() == rule.conditions.len())
        {
            return Some(Destination {
                root: rule.path.clone(),
                directory: String::new(),
                library_name: None,
                rule_name: Some(rule.name.clone()),
                priority: Some(position + 1),
                matched,
            });
        }
    }
    default.map(|lib| Destination {
        root: lib.path.clone(),
        directory: String::new(),
        library_name: Some(lib.name.clone()),
        rule_name: None,
        priority: None,
        matched: Vec::new(),
    })
}

pub fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn check_data(app: &App, path: &Path) -> Result<()> {
    if overlaps(path, &app.data) {
        return Err(Error::bad("目录不能与应用数据目录重叠"));
    }
    Ok(())
}

pub async fn active_work(db: &sqlx::SqlitePool, id: &str) -> Result<Library> {
    sqlx::query_as("SELECT * FROM libraries WHERE id=? AND id NOT IN (SELECT id FROM archived_work_directories)")
        .bind(id).fetch_optional(db).await?.ok_or_else(Error::missing)
}

async fn work_rows(db: &sqlx::SqlitePool) -> Result<Vec<WorkDirectory>> {
    Ok(sqlx::query_as("SELECT id,name,root AS path FROM libraries WHERE id NOT IN (SELECT id FROM archived_work_directories) ORDER BY rowid")
        .fetch_all(db).await?)
}

pub async fn library_rows(db: &sqlx::SqlitePool) -> Result<Vec<MediaLibrary>> {
    Ok(
        sqlx::query_as("SELECT * FROM media_libraries ORDER BY rowid")
            .fetch_all(db)
            .await?,
    )
}

pub async fn media_library(db: &sqlx::SqlitePool, id: &str) -> Result<MediaLibrary> {
    sqlx::query_as("SELECT * FROM media_libraries WHERE id=?")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(Error::missing)
}

fn resolve_output(path: &str) -> Result<(PathBuf, bool)> {
    if !is_absolute(Path::new(path)) {
        return Err(Error::bad("请使用服务端绝对路径"));
    }
    crate::api::output_candidate(Path::new(path))
}

pub async fn check_output(app: &App, path: &str) -> Result<(PathBuf, bool)> {
    let (path, exists) = resolve_output(path)?;
    check_data(app, &path)?;
    for work in work_rows(&app.db).await? {
        if Path::new(&work.path).starts_with(&path) {
            return Err(Error::bad(format!(
                "输出目录不能等于或包含工作目录「{}」",
                work.name
            )));
        }
    }
    Ok((path, exists))
}

pub async fn canonicalize_rules(app: &App, rules: &mut [OutputRule]) -> Result<()> {
    for rule in rules {
        let input = Path::new(&rule.path);
        check_data(app, input)?;
        let (resolved, _) = check_output(app, &rule.path).await?;
        rule.path = resolved.to_string_lossy().into_owned();
    }
    Ok(())
}

pub async fn exclusions(app: &App, work: &Library) -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = library_rows(&app.db)
        .await?
        .into_iter()
        .map(|lib| PathBuf::from(lib.path))
        .collect();
    let (_, settings) = db::settings(&app.db).await?;
    paths.extend(
        settings
            .output_rules
            .into_iter()
            .map(|rule| PathBuf::from(rule.path)),
    );
    // Frozen plans stay excluded even after a rule is removed or its target changes.
    let frozen: Vec<String> = sqlx::query_scalar("SELECT DISTINCT json_extract(value,'$.destination.root') FROM plans WHERE status IN ('confirmed','executing','needs_attention','completed') AND json_type(value,'$.destination.root')='text'")
        .fetch_all(&app.db).await?;
    paths.extend(frozen.into_iter().map(PathBuf::from));
    paths.retain(|p| p != Path::new(&work.root) && p.starts_with(&work.root));
    paths.sort();
    paths.dedup();
    Ok(paths)
}

async fn check_work(app: &App, input: DirectoryInput, skip: &str) -> Result<(String, String)> {
    if !is_absolute(Path::new(&input.path)) {
        return Err(Error::bad("请使用服务端绝对路径"));
    }
    let path = std::fs::canonicalize(&input.path).map_err(|_| Error::bad("工作目录不可访问"))?;
    std::fs::read_dir(&path).map_err(|_| Error::bad("工作目录无法读取"))?;
    check_data(app, &path)?;
    for work in work_rows(&app.db).await? {
        if work.id != skip && overlaps(&path, Path::new(&work.path)) {
            return Err(Error::bad(format!("与工作目录「{}」重叠", work.name)));
        }
    }
    let (_, settings) = db::settings(&app.db).await?;
    let libs = library_rows(&app.db).await?;
    if libs
        .iter()
        .map(|lib| lib.path.as_str())
        .chain(settings.output_rules.iter().map(|rule| rule.path.as_str()))
        .any(|p| path.starts_with(p))
    {
        return Err(Error::bad("工作目录不能位于输出目录内，也不能与其相同"));
    }
    let name = if input.name.trim().is_empty() {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    } else {
        input.name.trim().into()
    };
    Ok((path.to_string_lossy().into_owned(), validate_name(&name)?))
}

fn validate_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 200 {
        return Err(Error::bad("请输入有效的目录名称"));
    }
    Ok(name.to_owned())
}

async fn ensure_work_idle(db: &mut sqlx::SqliteConnection, id: &str) -> Result<()> {
    let active: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM plans p JOIN media m ON p.media_id=m.id WHERE m.library_id=? AND p.status IN ('confirmed','executing','needs_attention')) OR EXISTS(SELECT 1 FROM jobs WHERE kind='scan' AND status IN ('queued','running') AND json_extract(payload,'$.library_id')=?)")
        .bind(id).bind(id).fetch_one(db).await?;
    if active {
        return Err(Error::conflict("目录仍有扫描或未完成的整理计划"));
    }
    Ok(())
}

async fn ensure_library_idle(db: &mut sqlx::SqliteConnection, path: &str) -> Result<()> {
    let targets: Vec<String> = sqlx::query_scalar("SELECT json_extract(op.value,'$.target') FROM plans p,json_each(p.value,'$.operations') op WHERE p.status IN ('confirmed','executing','needs_attention')")
        .fetch_all(db).await?;
    if targets
        .iter()
        .any(|target| Path::new(target).starts_with(path))
    {
        return Err(Error::conflict("此媒体库仍有未完成的整理计划"));
    }
    Ok(())
}

async fn save_work(
    app: &App,
    previous: Option<Library>,
    input: DirectoryInput,
) -> Result<WorkDirectory> {
    let (path, name) = check_work(app, input, previous.as_ref().map_or("", |w| &w.id)).await?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(old) = &previous
        && old.root != path
    {
        ensure_work_idle(&mut tx, &old.id).await?;
        sqlx::query("INSERT INTO archived_work_directories VALUES(?)")
            .bind(&old.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE settings SET revision=revision+1 WHERE id=1")
            .execute(&mut *tx)
            .await?;
    }
    let id: String = sqlx::query_scalar("INSERT INTO libraries(id,name,root) VALUES(?,?,?) ON CONFLICT(root) DO UPDATE SET name=excluded.name RETURNING id")
        .bind(model::id()).bind(&name).bind(&path).fetch_one(&mut *tx).await?;
    sqlx::query("DELETE FROM archived_work_directories WHERE id=?")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(WorkDirectory { id, name, path })
}

#[utoipa::path(get,path="/api/v1/work-directories",responses((status=200,body=Vec<WorkDirectory>)))]
pub async fn works(State(app): State<App>) -> Result<Json<Vec<WorkDirectory>>> {
    Ok(Json(work_rows(&app.db).await?))
}

#[utoipa::path(post,path="/api/v1/work-directories",request_body=DirectoryInput,responses((status=200,body=WorkDirectory)))]
pub async fn add_work(
    State(app): State<App>,
    Json(input): Json<DirectoryInput>,
) -> Result<Json<WorkDirectory>> {
    let _guard = app.writes.lock().await;
    Ok(Json(save_work(&app, None, input).await?))
}

#[utoipa::path(put,path="/api/v1/work-directories/{id}",params(("id"=String,Path)),request_body=DirectoryInput,responses((status=200,body=WorkDirectory)))]
pub async fn edit_work(
    State(app): State<App>,
    RoutePath(id): RoutePath<String>,
    Json(input): Json<DirectoryInput>,
) -> Result<Json<WorkDirectory>> {
    let _guard = app.writes.lock().await;
    let previous = active_work(&app.db, &id).await?;
    Ok(Json(save_work(&app, Some(previous), input).await?))
}

#[utoipa::path(delete,path="/api/v1/work-directories/{id}",params(("id"=String,Path)),responses((status=204)))]
pub async fn remove_work(
    State(app): State<App>,
    RoutePath(id): RoutePath<String>,
) -> Result<StatusCode> {
    let _guard = app.writes.lock().await;
    active_work(&app.db, &id).await?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    ensure_work_idle(&mut tx, &id).await?;
    sqlx::query("INSERT INTO archived_work_directories VALUES(?)")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE settings SET revision=revision+1 WHERE id=1")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn save_library(
    app: &App,
    previous: Option<MediaLibrary>,
    input: DirectoryInput,
) -> Result<MediaLibrary> {
    let name = validate_name(&input.name)?;
    let id = previous
        .as_ref()
        .map(|lib| lib.id.clone())
        .unwrap_or_else(model::id);
    let path = if let Some(lib) = previous.as_ref().filter(|lib| lib.path == input.path) {
        PathBuf::from(&lib.path)
    } else {
        let (path, exists) = check_output(app, &input.path).await?;
        for other in library_rows(&app.db).await? {
            if other.id != id && overlaps(&path, Path::new(&other.path)) {
                return Err(Error::bad(format!("与媒体库「{}」重叠", other.name)));
            }
        }
        if !exists {
            std::fs::create_dir_all(&path).map_err(|_| Error::bad("无法创建媒体库目录"))?;
        }
        let (actual, exists) = check_output(app, path.to_string_lossy().as_ref()).await?;
        if !exists || path != actual {
            return Err(Error::conflict("目录发生变化，请重新核对"));
        }
        path
    };
    let path = path.to_string_lossy();
    let changed_path = previous.as_ref().is_some_and(|old| old.path != path);
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(old) = previous.as_ref().filter(|_| changed_path) {
        ensure_library_idle(&mut tx, &old.path).await?;
        remove_index(&mut tx, &id).await?;
    }
    sqlx::query("INSERT INTO media_libraries(id,name,path,is_default) VALUES(?,?,?,NOT EXISTS(SELECT 1 FROM media_libraries WHERE is_default=1)) ON CONFLICT(id) DO UPDATE SET name=excluded.name,path=excluded.path")
        .bind(&id).bind(name).bind(path.as_ref()).execute(&mut *tx).await?;
    if changed_path || previous.is_none() {
        sqlx::query("UPDATE settings SET revision=revision+1 WHERE id=1")
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if changed_path || previous.is_none() {
        crate::library_index::queue(app, &id, &model::id()).await?;
    }
    media_library(&app.db, &id).await
}

async fn remove_index(tx: &mut sqlx::SqliteConnection, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM library_movies WHERE library_id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE media_libraries SET last_indexed=NULL,index_error=NULL WHERE id=?")
        .bind(id)
        .execute(tx)
        .await?;
    Ok(())
}

#[utoipa::path(get,path="/api/v1/media-libraries",responses((status=200,body=Vec<MediaLibrary>)))]
pub async fn libraries(State(app): State<App>) -> Result<Json<Vec<MediaLibrary>>> {
    Ok(Json(library_rows(&app.db).await?))
}

#[utoipa::path(post,path="/api/v1/media-libraries",request_body=DirectoryInput,responses((status=200,body=MediaLibrary)))]
pub async fn add_library(
    State(app): State<App>,
    Json(input): Json<DirectoryInput>,
) -> Result<Json<MediaLibrary>> {
    let _guard = app.writes.lock().await;
    Ok(Json(save_library(&app, None, input).await?))
}

#[utoipa::path(put,path="/api/v1/media-libraries/{id}",params(("id"=String,Path)),request_body=DirectoryInput,responses((status=200,body=MediaLibrary)))]
pub async fn edit_library(
    State(app): State<App>,
    RoutePath(id): RoutePath<String>,
    Json(input): Json<DirectoryInput>,
) -> Result<Json<MediaLibrary>> {
    let _guard = app.writes.lock().await;
    let _index = app.executions.lock(&format!("media-library:{id}")).await;
    let previous = media_library(&app.db, &id).await?;
    Ok(Json(save_library(&app, Some(previous), input).await?))
}

async fn make_default(tx: &mut sqlx::SqliteConnection, id: &str) -> Result<()> {
    sqlx::query("UPDATE media_libraries SET is_default=0 WHERE is_default=1 AND id!=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if sqlx::query("UPDATE media_libraries SET is_default=1 WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        == 0
    {
        return Err(Error::missing());
    }
    sqlx::query("UPDATE settings SET revision=revision+1 WHERE id=1")
        .execute(tx)
        .await?;
    Ok(())
}

#[utoipa::path(put,path="/api/v1/media-libraries/{id}/default",params(("id"=String,Path)),responses((status=204)))]
pub async fn set_default(
    State(app): State<App>,
    RoutePath(id): RoutePath<String>,
) -> Result<StatusCode> {
    let _guard = app.writes.lock().await;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    make_default(&mut tx, &id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete,path="/api/v1/media-libraries/{id}",params(("id"=String,Path)),request_body=RemoveLibrary,responses((status=204)))]
pub async fn remove_library(
    State(app): State<App>,
    RoutePath(id): RoutePath<String>,
    Json(body): Json<RemoveLibrary>,
) -> Result<StatusCode> {
    let _guard = app.writes.lock().await;
    let _index = app.executions.lock(&format!("media-library:{id}")).await;
    let library = media_library(&app.db, &id).await?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    ensure_library_idle(&mut tx, &library.path).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM media_libraries WHERE id!=?")
        .bind(&id)
        .fetch_one(&mut *tx)
        .await?;
    if library.is_default && count > 0 {
        let replacement = body
            .replacement_id
            .as_deref()
            .filter(|new| *new != id)
            .ok_or_else(|| Error::bad("请先选择接替的默认媒体库"))?;
        make_default(&mut tx, replacement).await?;
    }
    sqlx::query("DELETE FROM media_libraries WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE settings SET revision=revision+1 WHERE id=1")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn index_at_start(app: &App) -> anyhow::Result<()> {
    let pending: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM media_libraries l WHERE last_indexed IS NULL AND index_error IS NULL
        AND NOT EXISTS (SELECT 1 FROM jobs WHERE kind='index_library' AND status IN ('queued','running')
        AND json_extract(payload,'$.media_library_id')=l.id)",
    )
    .fetch_all(&app.db)
    .await?;
    for id in pending {
        let key = format!("initial-library-index:{id}");
        crate::scheduler::submit(
            app,
            JobRequest::IndexLibrary {
                media_library_id: id,
            },
            &key,
        )
        .await?;
    }
    Ok(())
}
