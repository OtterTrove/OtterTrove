use crate::{
    App, db,
    error::{Error, Result},
    library_filter::{LibraryFilter, suggestion_path},
    model::{self, Job, JobRequest, MovieSelection, Plan, Settings},
    organize, workflow,
};
use anyhow::ensure;
use axum::{
    Json,
    body::Body,
    extract::{Path as RoutePath, Query, State},
    http::header,
    response::Response,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{QueryBuilder, Sqlite, types::Json as SqlJson};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
use utoipa::ToSchema;

pub(crate) const MAX_NFO: u64 = 2 * 1024 * 1024;
pub(crate) const MAX_POSTER: u64 = 16 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LibraryVideo {
    pub(crate) name: String,
    pub(crate) path: String,
    size: u64,
    format: String,
    disc: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow, ToSchema)]
pub struct LibraryMovie {
    pub(crate) id: String,
    pub(crate) library_id: String,
    pub(crate) library_name: String,
    pub(crate) title: String,
    original_title: String,
    identifier: String,
    year: Option<String>,
    video_count: i64,
    has_poster: bool,
    poster_revision: i64,
    age_restricted: bool,
}

#[derive(Serialize, ToSchema)]
pub struct MoviePage {
    items: Vec<LibraryMovie>,
    total: i64,
    offset: i64,
    limit: i64,
}

#[derive(Serialize, ToSchema)]
pub struct MovieDetail {
    #[serde(flatten)]
    movie: LibraryMovie,
    directory: String,
    #[schema(value_type=Object)]
    metadata: Value,
    files: Vec<LibraryVideo>,
    nfo: Option<String>,
    nfo_error: Option<String>,
    index_error: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct VideoInfo {
    duration_ms: Option<u64>,
    width: Option<u64>,
    height: Option<u64>,
    video_codec: Option<String>,
    audio_codecs: Vec<String>,
}

pub(crate) struct Entry {
    pub(crate) key: String,
    title: String,
    original_title: String,
    pub(crate) identifier: String,
    metadata: Value,
    pub(crate) nfo_path: Option<PathBuf>,
    nfo_error: Option<String>,
    pub(crate) poster: Option<PathBuf>,
    pub(crate) files: Vec<LibraryVideo>,
}

#[derive(Default)]
struct Artifacts {
    nfo: Option<PathBuf>,
    poster: Option<PathBuf>,
    identifier: String,
    metadata: Value,
}

type ArtByDirectory = HashMap<PathBuf, Artifacts>;

pub(crate) fn bounded(path: &Path, limit: u64) -> anyhow::Result<Vec<u8>> {
    let f = fs::File::open(path)?;
    ensure!(f.metadata()?.is_file(), "资源不是普通文件");
    let mut data = Vec::new();
    f.take(limit + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= limit, "资源超过大小限制");
    Ok(data)
}

fn nfo_text(path: &Path) -> anyhow::Result<String> {
    decode_nfo(&bounded(path, MAX_NFO)?)
}

pub(crate) fn decode_nfo(bytes: &[u8]) -> anyhow::Result<String> {
    if let Some((little, bytes)) = bytes
        .strip_prefix(&[255, 254])
        .map(|b| (true, b))
        .or_else(|| bytes.strip_prefix(&[254, 255]).map(|b| (false, b)))
    {
        ensure!(bytes.len() % 2 == 0, "NFO 编码无效");
        let units: Vec<_> = bytes
            .chunks_exact(2)
            .map(|b| {
                if little {
                    u16::from_le_bytes([b[0], b[1]])
                } else {
                    u16::from_be_bytes([b[0], b[1]])
                }
            })
            .collect();
        return Ok(String::from_utf16(&units)?);
    }
    Ok(String::from_utf8(
        bytes
            .strip_prefix(&[239, 187, 191])
            .unwrap_or(bytes)
            .to_vec(),
    )?)
}

fn is_adult_certification(value: &str) -> bool {
    let label = value.rsplit([':', '：']).next().unwrap_or(value).trim();
    matches!(
        label.to_ascii_uppercase().as_str(),
        "NC-17" | "R18" | "R18+" | "X18+" | "18" | "18+" | "18禁" | "限制级" | "限制級"
    )
}

pub(crate) fn nfo_document(text: &str) -> anyhow::Result<roxmltree::Document<'_>> {
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 50_000,
            ..Default::default()
        },
    )?;
    ensure!(doc.root_element().has_tag_name("movie"), "NFO 不是影片记录");
    Ok(doc)
}

pub(crate) fn parse_nfo(text: &str) -> anyhow::Result<Value> {
    let doc = nfo_document(text)?;
    let movie = doc.root_element();
    let child = |name| movie.children().find(|node| node.has_tag_name(name));
    let content = |node: roxmltree::Node<'_, '_>| node.text().unwrap_or_default().trim().to_owned();
    let scalar = |name| child(name).map(content).filter(|s| !s.is_empty());
    let list = |name| {
        movie
            .children()
            .filter(|n| n.has_tag_name(name))
            .map(content)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
    };
    let id = movie
        .children()
        .filter(|n| n.has_tag_name("uniqueid"))
        .min_by_key(|n| {
            (
                n.attribute("default") != Some("true"),
                n.attribute("type") != Some("num"),
            )
        })
        .map(content)
        .filter(|s| !s.is_empty())
        .or_else(|| scalar("id"));
    let rating = scalar("rating").or_else(|| {
        child("ratings").and_then(|node| {
            node.children()
                .filter(|n| n.has_tag_name("rating"))
                .min_by_key(|n| n.attribute("default") != Some("true"))
                .and_then(|n| n.children().find(|n| n.has_tag_name("value")))
                .map(content)
        })
    });
    let age_restricted = movie
        .children()
        .filter(|node| node.has_tag_name("mpaa"))
        .filter_map(|node| node.text())
        .any(is_adult_certification);
    Ok(json!({
        "title": scalar("title"), "ori_title": scalar("originaltitle"), "identifier": id,
        "plot": scalar("plot"), "publish_date":scalar("premiered").or_else(|| scalar("releasedate")).or_else(|| scalar("year")),
        "score":rating, "age_restricted": age_restricted, "runtime":scalar("runtime"), "actress":movie.children()
            .filter(|n| n.has_tag_name("actor")).filter_map(|n| n.children().find(|n| n.has_tag_name("name")))
            .map(content).filter(|s| !s.is_empty()).collect::<Vec<_>>(),
        "director":list("director"), "serial":child("set").map(|n| n.children().find(|n| n.has_tag_name("name")).map(content).unwrap_or_else(|| content(n))),
        "producer":scalar("studio"), "publisher":scalar("publisher"), "genre":list("genre"), "output_tags": list("tag")
    }))
}

async fn artifacts(app: &App, directory: Option<&Path>) -> anyhow::Result<ArtByDirectory> {
    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT a.path,a.kind,m.identifier,m.metadata,m.reviewed FROM media_artifacts a JOIN media m ON m.id=a.media_id WHERE a.kind IN ('nfo','poster','media')",
    );
    if let Some(directory) = directory {
        let mut prefix = directory.as_os_str().to_string_lossy().into_owned();
        prefix.push(std::path::MAIN_SEPARATOR);
        query
            .push(" AND instr(a.path,")
            .push_bind(prefix)
            .push(")=1");
    }
    type ArtifactRow = (String, String, String, SqlJson<Value>, SqlJson<Value>);
    let rows = query
        .push(" ORDER BY a.rowid")
        .build_query_as::<ArtifactRow>()
        .fetch_all(&app.db)
        .await?;
    let mut result = HashMap::<PathBuf, Artifacts>::new();
    for (path, kind, identifier, metadata, reviewed) in rows {
        let path = PathBuf::from(path);
        let Some(parent) = path.parent() else {
            continue;
        };
        let info = result.entry(parent.to_owned()).or_default();
        info.identifier = identifier;
        info.metadata = metadata.0;
        if let (Some(base), Some(reviewed)) =
            (info.metadata.as_object_mut(), reviewed.0.as_object())
        {
            base.extend(reviewed.clone());
        }
        match kind.as_str() {
            "nfo" => info.nfo = Some(path),
            "poster" => info.poster = Some(path),
            _ => {}
        }
    }
    Ok(result)
}

fn read_directory(
    root: &Path,
    directory: &Path,
    settings: &Settings,
    hint: Option<&Artifacts>,
) -> anyhow::Result<Vec<Entry>> {
    if directory != root {
        organize::authorized(root, directory)?;
    }
    let matcher = crate::suffix::Matcher::new(&settings.suffix);
    let standard_extensions = model::ScanSettings::default().extensions;
    let mut videos = BTreeMap::<String, Vec<LibraryVideo>>::new();
    let mut assets = BTreeMap::<String, PathBuf>::new();
    for item in fs::read_dir(directory)? {
        let item = item?;
        let path = item.path();
        if !item.file_type()?.is_file() || organize::is_reparse_root(&path) {
            continue;
        }
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let format = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if standard_extensions.contains(&format) || settings.scanner.extensions.contains(&format) {
            let parts = matcher.parse_file("video", crate::suffix::stem(&path));
            let base = if matcher.parse_file("video", parts.base).disc.is_some() {
                crate::identifier::without_disc(parts.base)
            } else {
                parts.base
            };
            let key = base.to_lowercase();
            let file = LibraryVideo {
                name,
                size: item.metadata()?.len(),
                format,
                disc: parts.disc,
                path: path.to_string_lossy().into_owned(),
            };
            videos.entry(key).or_default().push(file);
        } else if matches!(format.as_str(), "nfo" | "jpg" | "jpeg" | "png" | "webp") {
            assets.insert(name.to_lowercase(), path);
        }
    }
    let one = videos.len() == 1;
    let assets_for = |stem: &str| {
        ["jpg", "jpeg", "png", "webp"]
            .iter()
            .find_map(|ext| assets.get(&format!("{stem}.{ext}")).cloned())
    };
    let mut result = Vec::new();
    for (key, mut files) in videos {
        files.sort_by(|a, b| (a.disc, &a.name).cmp(&(b.disc, &b.name)));
        let video_stems: Vec<_> = files
            .iter()
            .map(|v| crate::suffix::stem(Path::new(&v.name)).to_lowercase())
            .collect();
        let known = |path: &Option<PathBuf>| {
            path.as_ref()
                .filter(|p| assets.values().any(|a| a == *p))
                .cloned()
        };
        let nfo_path = one
            .then(|| {
                hint.and_then(|a| known(&a.nfo))
                    .or_else(|| assets.get("movie.nfo").cloned())
            })
            .flatten()
            .or_else(|| assets.get(&format!("{key}.nfo")).cloned())
            .or_else(|| {
                video_stems
                    .iter()
                    .find_map(|s| assets.get(&format!("{s}.nfo")).cloned())
            });
        let poster = one
            .then(|| {
                hint.and_then(|a| known(&a.poster))
                    .or_else(|| assets_for("poster"))
            })
            .flatten()
            .or_else(|| assets_for(&format!("{key}-poster")))
            .or_else(|| assets_for(&key))
            .or_else(|| {
                video_stems
                    .iter()
                    .find_map(|s| assets_for(&format!("{s}-poster")).or_else(|| assets_for(s)))
            })
            .or_else(|| one.then(|| assets_for("folder")).flatten());
        let (metadata, nfo_error) = match nfo_path
            .as_deref()
            .map(|p| nfo_text(p).and_then(|text| parse_nfo(&text)))
        {
            Some(Ok(parsed)) => (parsed, None),
            Some(Err(_)) => (
                json!({"age_restricted": false}),
                Some("无法解析 NFO".into()),
            ),
            None => (json!({"age_restricted": false}), None),
        };
        let mut metadata = metadata;
        if let (Some(hint), Some(fields)) = (hint.filter(|_| one), metadata.as_object_mut())
            && let Some(original) = hint.metadata.as_object()
        {
            for (k, v) in original {
                if matches!(
                    k.as_str(),
                    "title"
                        | "ori_title"
                        | "plot"
                        | "publish_date"
                        | "score"
                        | "actress"
                        | "director"
                        | "serial"
                        | "producer"
                        | "publisher"
                        | "genre"
                        | "output_tags"
                ) && fields.get(k).is_none_or(Value::is_null)
                {
                    fields.insert(k.clone(), v.clone());
                }
            }
        }
        let identity = crate::identifier::parse_text(&key);
        let identifier = metadata["identifier"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| hint.filter(|_| one).map(|h| h.identifier.clone()))
            .unwrap_or(identity.canonical);
        let title = metadata["title"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if directory != root && one {
                    directory
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                } else {
                    matcher
                        .parse_file("video", crate::suffix::stem(Path::new(&files[0].name)))
                        .base
                        .to_owned()
                }
            });
        let original_title = metadata["ori_title"].as_str().unwrap_or("").to_owned();
        result.push(Entry {
            key,
            title,
            original_title,
            identifier,
            metadata,
            nfo_path,
            nfo_error,
            poster,
            files,
        });
    }
    Ok(result)
}

async fn update_directory(
    tx: &mut sqlx::SqliteConnection,
    id: &str,
    directory: &Path,
    entries: Vec<Entry>,
) -> anyhow::Result<()> {
    let mut keys = Vec::new();
    for item in entries {
        keys.push(item.key.clone());
        upsert_movie(tx, id, directory, item).await?;
    }
    sqlx::query("DELETE FROM library_movies WHERE library_id=? AND directory=? AND movie_key NOT IN (SELECT value FROM json_each(?))")
        .bind(id).bind(directory.to_string_lossy().as_ref()).bind(SqlJson(keys)).execute(tx).await?;
    Ok(())
}

async fn upsert_movie(
    tx: &mut sqlx::SqliteConnection,
    id: &str,
    directory: &Path,
    item: Entry,
) -> anyhow::Result<()> {
    let path = |p: Option<PathBuf>| p.map(|p| p.to_string_lossy().into_owned());
    sqlx::query("INSERT INTO library_movies(id,library_id,directory,movie_key,title,original_title,identifier,metadata,nfo_path,nfo_error,poster_path,files)
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(library_id,directory,movie_key) DO UPDATE SET
            title=excluded.title,original_title=excluded.original_title,identifier=excluded.identifier,metadata=excluded.metadata,
            nfo_path=excluded.nfo_path,nfo_error=excluded.nfo_error,poster_path=excluded.poster_path,files=excluded.files")
            .bind(model::id()).bind(id).bind(directory.to_string_lossy().as_ref()).bind(&item.key).bind(item.title)
            .bind(item.original_title).bind(item.identifier).bind(SqlJson(item.metadata)).bind(path(item.nfo_path))
            .bind(item.nfo_error).bind(path(item.poster)).bind(SqlJson(item.files))
            .execute(&mut *tx).await?;
    Ok(())
}

pub async fn queue(app: &App, id: &str, key: &str) -> Result<String> {
    Ok(crate::scheduler::submit(
        app,
        JobRequest::IndexLibrary {
            media_library_id: id.to_owned(),
        },
        key,
    )
    .await?
    .0)
}

pub async fn execute(app: &App, job: &Job, id: &str, settings: &Settings) -> anyhow::Result<Value> {
    let _guard = app.executions.lock(&format!("media-library:{id}")).await;
    let library = workflow::media_library(&app.db, id)
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    let root = PathBuf::from(library.path);
    let walk_root = root.clone();
    let settings = settings.clone();
    let hints = artifacts(app, Some(&root)).await?;
    let stop = app.stop.child_token();
    let _cancel_on_drop = stop.clone().drop_guard();
    app.progress.count(job, "index_walk", 0, 0);
    let mut walk = tokio::task::spawn_blocking({
        let progress = app.progress.clone();
        let job_id = job.id.clone();
        let stop = stop.clone();
        move || -> anyhow::Result<_> {
            ensure!(
                !organize::is_reparse_root(&walk_root) && walk_root.is_dir(),
                "媒体库目录不可访问"
            );
            ensure!(
                fs::canonicalize(&walk_root)? == walk_root,
                "媒体库位置已变化"
            );
            let mut result = BTreeMap::new();
            let mut visited = 0;
            for entry in walkdir::WalkDir::new(&walk_root)
                .follow_links(false)
                .into_iter()
                .filter_entry(|e| {
                    e.depth() == 0
                        || (e.file_type().is_dir() && !organize::is_reparse_root(e.path()))
                })
            {
                ensure!(!stop.is_cancelled(), "已取消");
                let entry = entry?;
                if entry.file_type().is_dir() {
                    let path = entry.into_path();
                    let files = read_directory(&walk_root, &path, &settings, hints.get(&path))?;
                    visited += 1;
                    progress.update(&job_id, json!({"phase":"index_walk","completed":visited}));
                    if !files.is_empty() {
                        result.insert(path, files);
                    }
                }
            }
            Ok(result)
        }
    });
    let outcome = loop {
        tokio::select! {
            outcome = &mut walk => break outcome?,
            _ = tokio::time::sleep(Duration::from_millis(250)) => {
                if app.stop.is_cancelled() || db::cancelled(&app.db, &job.id).await? {
                    stop.cancel();
                    let _ = walk.await;
                    return Ok(json!({"cancelled":true}));
                }
            }
        }
    };
    if app.stop.is_cancelled() || db::cancelled(&app.db, &job.id).await? {
        return Ok(json!({"cancelled":true}));
    }
    let directories = match outcome {
        Ok(dirs) => dirs,
        Err(error) => {
            sqlx::query("UPDATE media_libraries SET index_error=? WHERE id=?")
                .bind(error.to_string())
                .bind(id)
                .execute(&app.db)
                .await?;
            return Err(error);
        }
    };
    let count: usize = directories.values().map(Vec::len).sum();
    let dir_list: Vec<_> = directories
        .keys()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let total = directories.len();
    for (index, (directory, entries)) in directories.into_iter().enumerate() {
        app.progress.count(job, "index_write", index, total);
        update_directory(&mut tx, id, &directory, entries).await?;
    }
    sqlx::query("DELETE FROM library_movies WHERE library_id=? AND directory NOT IN (SELECT value FROM json_each(?))")
        .bind(id).bind(SqlJson(dir_list)).execute(&mut *tx).await?;
    sqlx::query("UPDATE media_libraries SET last_indexed=unixepoch(),index_error=NULL WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    db::event(
        &mut tx,
        Some(&job.id),
        "library.indexed",
        json!({"library_id":id,"movies":count}),
    )
    .await?;
    tx.commit().await?;
    Ok(json!({"movies":count,"directory":root}))
}

pub async fn finish_plan_update(app: &App, plan: &Plan, settings: &Settings) -> anyhow::Result<()> {
    after_plan(app, plan, settings).await?;
    sqlx::query("DELETE FROM pending_library_updates WHERE plan_id=?")
        .bind(&plan.id)
        .execute(&app.db)
        .await?;
    Ok(())
}

pub async fn recover_plan_updates(app: &App) -> anyhow::Result<()> {
    let pending: Vec<String> = sqlx::query_scalar("SELECT plan_id FROM pending_library_updates")
        .fetch_all(&app.db)
        .await?;
    for id in pending {
        if app.stop.is_cancelled() {
            break;
        }
        let run = async {
            let plan = organize::load(&app.db, &id).await?;
            let settings = organize::snapshot(&app.db, &plan).await?;
            finish_plan_update(app, &plan, &settings).await
        };
        if let Err(error) = run.await {
            tracing::warn!(%error, plan_id=%id, "could not recover media library index update");
        }
    }
    Ok(())
}

async fn after_plan(app: &App, plan: &Plan, settings: &Settings) -> anyhow::Result<()> {
    let Some(directory) = plan
        .destination
        .as_ref()
        .map(|d| PathBuf::from(&d.directory))
        .or_else(|| {
            plan.operations
                .first()
                .and_then(|o| Path::new(&o.target).parent())
                .map(Path::to_owned)
        })
    else {
        return Ok(());
    };
    for library in workflow::library_rows(&app.db)
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?
    {
        if !directory.starts_with(&library.path) {
            continue;
        }
        let _guard = app
            .executions
            .lock(&format!("media-library:{}", library.id))
            .await;
        let Ok(current) = workflow::media_library(&app.db, &library.id).await else {
            continue;
        };
        if current.path != library.path {
            continue;
        }
        let root = PathBuf::from(&library.path);
        let entries = live_directory(app, &root, &directory, settings).await?;
        let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
        update_directory(&mut tx, &library.id, &directory, entries).await?;
        db::event(
            &mut tx,
            None,
            "library.indexed",
            json!({"library_id":library.id}),
        )
        .await?;
        tx.commit().await?;
    }
    Ok(())
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct MovieQuery {
    library_id: Option<String>,
    q: Option<String>,
    /// Boolean expression over indexed NFO fields (max 512 characters), combined with q and library_id.
    /// Supports AND/OR/NOT, grouping, and release dates at YYYY, YYYY-MM or YYYY-MM-DD precision.
    filter_expr: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
}

const SELECT: &str = "SELECT m.id,m.library_id,l.name AS library_name,m.title,m.original_title,m.identifier,
    substr(json_extract(m.metadata,'$.publish_date'),1,4) AS year,json_array_length(m.files) AS video_count,
    m.poster_path IS NOT NULL AS has_poster, m.poster_revision,
    coalesce(json_extract(m.metadata,'$.age_restricted'),0) AS age_restricted";
const FROM: &str = " FROM library_movies m JOIN media_libraries l ON l.id=m.library_id";

fn matching_movies(
    select: &str,
    library_id: Option<&str>,
    search: &str,
    filter: Option<&LibraryFilter>,
) -> QueryBuilder<'static, Sqlite> {
    let mut query = QueryBuilder::new(select.to_owned());
    query.push(FROM).push(" WHERE 1=1");
    if let Some(id) = library_id.filter(|id| !id.is_empty()) {
        query.push(" AND m.library_id=").push_bind(id.to_owned());
    }
    if !search.is_empty() {
        query.push(" AND instr(lower(m.title || ' ' || m.original_title || ' ' || m.identifier),lower(")
            .push_bind(search.to_owned()).push("))>0");
    }
    if let Some(filter) = filter {
        query.push(" AND ");
        filter.push_sql(&mut query);
    }
    query
}

pub(crate) async fn freeze_selection(
    tx: &mut sqlx::SqliteConnection,
    selection: &MovieSelection,
) -> anyhow::Result<Vec<String>> {
    let ids: Vec<String> = match selection {
        MovieSelection::Movies { movie_ids } => {
            let mut ids = movie_ids.clone();
            ids.sort_unstable();
            ids.dedup();
            let found: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM library_movies WHERE id IN (SELECT value FROM json_each(?))",
            )
            .bind(SqlJson(&ids))
            .fetch_one(tx)
            .await?;
            ensure!(
                found == ids.len() as i64,
                "所选影片已变化，请刷新媒体库后重新选择"
            );
            ids
        }
        MovieSelection::Filter {
            library_id,
            q,
            filter_expr,
            count,
            excluded_movie_ids,
        } => {
            let q = q.trim();
            ensure!(q.len() <= 512, "搜索参数无效");
            let filter =
                LibraryFilter::parse(filter_expr.as_deref()).map_err(anyhow::Error::msg)?;
            let ids: Vec<String> =
                matching_movies("SELECT m.id", library_id.as_deref(), q, filter.as_ref())
                    .push(" ORDER BY m.id")
                    .build_query_scalar()
                    .fetch_all(tx)
                    .await?;
            ensure!(
                *count == ids.len() as i64,
                "筛选结果数量已变化，请刷新媒体库后重新确认"
            );
            let excluded: std::collections::HashSet<_> = excluded_movie_ids.iter().collect();
            let selected: Vec<_> = ids
                .into_iter()
                .filter(|id| !excluded.contains(id))
                .collect();
            ensure!(
                selected.len() + excluded.len() == *count as usize,
                "筛选结果已变化，请刷新媒体库后重新确认"
            );
            selected
        }
    };
    ensure!(!ids.is_empty(), "请选择影片");
    Ok(ids)
}

#[utoipa::path(get,path="/api/v1/library-movies",params(
    ("library_id"=Option<String>,Query),("q"=Option<String>,Query),
    ("filter_expr"=Option<String>,Query,description="Boolean expression over indexed NFO fields (max 512 characters), combined with library_id and q. Supports AND/OR/NOT (且/或/非), grouping, and release dates at YYYY, YYYY-MM or YYYY-MM-DD precision."),
    ("offset"=Option<i64>,Query),("limit"=Option<i64>,Query)),
    responses((status=200,body=MoviePage),(status=400,description="Invalid filter expression or pagination parameters"))
)]
pub async fn movies(
    State(app): State<App>,
    Query(q): Query<MovieQuery>,
) -> Result<Json<MoviePage>> {
    let offset = q.offset.unwrap_or(0);
    let limit = q.limit.unwrap_or(36);
    let search = q.q.as_deref().unwrap_or("").trim();
    if offset < 0 || !(1..=100).contains(&limit) || search.len() > 512 {
        return Err(Error::bad("无效的搜索或分页参数"));
    }
    let filter = LibraryFilter::parse(q.filter_expr.as_deref()).map_err(Error::bad)?;
    let build =
        |select: &str| matching_movies(select, q.library_id.as_deref(), search, filter.as_ref());
    let mut tx = app.db.begin().await?;
    let total = build("SELECT count(*)")
        .build_query_scalar()
        .fetch_one(&mut *tx)
        .await?;
    let items = build(SELECT)
        .push(" ORDER BY m.title COLLATE NOCASE,m.id LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset)
        .build_query_as()
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(MoviePage {
        items,
        total,
        offset,
        limit,
    }))
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct FilterValueQuery {
    /// Field with indexed suggestions: actor, studio, director, publisher, set, genre or tag. Chinese names are also accepted.
    field: String,
    /// Optional substring to match. Omit it to list common values. Maximum 512 characters.
    q: Option<String>,
    /// Limit suggestions to this media library. Omit it to search all media libraries.
    library_id: Option<String>,
}

#[utoipa::path(get,path="/api/v1/library-filter-values",
    params(
        ("field"=String,Query,description="actor, studio, director, publisher, set, genre or tag. Chinese names are also accepted."),
        ("q"=Option<String>,Query,description="Optional substring to match, up to 512 characters. Omit it to list common values."),
        ("library_id"=Option<String>,Query,description="Optional ID to limit suggestions to one media library.")
    ),
    responses((status=200,description="Up to eight distinct indexed values",body=Vec<String>),(status=400,description="Unsupported field or invalid search term"))
)]
pub async fn filter_values(
    State(app): State<App>,
    Query(q): Query<FilterValueQuery>,
) -> Result<Json<Vec<String>>> {
    let path = suggestion_path(&q.field).ok_or_else(|| Error::bad("该筛选字段不提供联想"))?;
    let term = q.q.as_deref().unwrap_or("").trim();
    if term.chars().take(513).count() > 512 {
        return Err(Error::bad("联想关键词最多 512 个字符"));
    }

    let mut query = QueryBuilder::<Sqlite>::new(
        "WITH field_values AS (
           SELECT m.id, trim(entry.value) AS value
           FROM library_movies m, json_each(m.metadata, ",
    );
    query
        .push_bind(path)
        .push(") AS entry WHERE entry.type='text'");
    if let Some(id) = q.library_id.as_deref().filter(|id| !id.is_empty()) {
        query.push(" AND m.library_id=").push_bind(id);
    }
    query.push(") SELECT min(value) FROM field_values WHERE length(value) BETWEEN 1 AND 512");
    if !term.is_empty() {
        query
            .push(" AND instr(lower(value), lower(")
            .push_bind(term)
            .push("))>0");
    }
    query.push(" GROUP BY lower(value) ORDER BY ");
    if !term.is_empty() {
        query
            .push("(instr(lower(value), lower(")
            .push_bind(term)
            .push("))=1) DESC, ");
    }
    let values = query
        .push("count(DISTINCT id) DESC, lower(value) LIMIT 8")
        .build_query_scalar()
        .fetch_all(&app.db)
        .await?;
    Ok(Json(values))
}

#[derive(sqlx::FromRow)]
pub(crate) struct Record {
    #[sqlx(flatten)]
    pub(crate) movie: LibraryMovie,
    pub(crate) directory: String,
    pub(crate) root: String,
    pub(crate) movie_key: String,
    metadata: SqlJson<Value>,
    nfo_path: Option<String>,
    nfo_error: Option<String>,
    poster_path: Option<String>,
    index_error: Option<String>,
    pub(crate) files: SqlJson<Vec<LibraryVideo>>,
}

pub(crate) async fn record(app: &App, id: &str) -> Result<Record> {
    let query = format!(
        "{SELECT},m.directory,m.movie_key,l.path AS root,m.metadata,m.nfo_path,m.nfo_error,m.poster_path,l.index_error,m.files{FROM} WHERE m.id=?"
    );
    sqlx::query_as(&query)
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(Error::missing)
}

pub(crate) async fn live_directory(
    app: &App,
    root: &Path,
    dir: &Path,
    settings: &Settings,
) -> anyhow::Result<Vec<Entry>> {
    let mut hints = artifacts(app, Some(dir)).await?;
    let hint = hints.remove(dir);
    let root = root.to_owned();
    let dir = dir.to_owned();
    let settings = settings.clone();
    tokio::task::spawn_blocking(move || {
        ensure!(
            fs::canonicalize(&root)? == root && !organize::is_reparse_root(&root),
            "媒体库位置已变化"
        );
        read_directory(&root, &dir, &settings, hint.as_ref())
    })
    .await?
}

pub(crate) async fn publish_refresh(
    app: &App,
    job_id: Option<&str>,
    movie: &LibraryMovie,
    dir: &Path,
    entry: Entry,
    poster: bool,
    changed: &[(PathBuf, &str)],
) -> anyhow::Result<()> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    upsert_movie(&mut tx, &movie.library_id, dir, entry).await?;
    for (path, digest) in changed {
        sqlx::query("UPDATE media_artifacts SET digest=? WHERE path=? AND kind IN ('nfo','poster','poster_copy')")
            .bind(digest).bind(path.to_string_lossy().as_ref()).execute(&mut *tx).await?;
    }
    if poster {
        sqlx::query("UPDATE library_movies SET poster_revision=poster_revision+1 WHERE id=?")
            .bind(&movie.id)
            .execute(&mut *tx)
            .await?;
    }
    db::event(
        &mut tx,
        job_id,
        "library.indexed",
        json!({"library_id":movie.library_id,"movie_id":movie.id}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

fn permit(root: &str, path: &Path) -> anyhow::Result<()> {
    let root = Path::new(root);
    ensure!(fs::canonicalize(root)? == root, "媒体库位置已变化");
    organize::authorized(root, path)?;
    ensure!(fs::symlink_metadata(path)?.is_file(), "资源不可读取");
    Ok(())
}

#[utoipa::path(get,path="/api/v1/library-movies/{id}",params(("id"=String,Path)),responses((status=200,body=MovieDetail)))]
pub async fn detail(
    State(app): State<App>,
    RoutePath(id): RoutePath<String>,
) -> Result<Json<MovieDetail>> {
    let record = record(&app, &id).await?;
    let mut nfo_error = record.nfo_error;
    let nfo = if let Some(path) = record.nfo_path {
        let root = record.root;
        match tokio::task::spawn_blocking(move || {
            let path = Path::new(&path);
            permit(&root, path)?;
            nfo_text(path)
        })
        .await
        .map_err(|_| Error::bad("无法读取 NFO"))?
        {
            Ok(text) => Some(text),
            Err(_) => {
                nfo_error = Some("无法读取 NFO".into());
                None
            }
        }
    } else {
        None
    };
    Ok(Json(MovieDetail {
        movie: record.movie,
        directory: record.directory,
        metadata: record.metadata.0,
        files: record.files.0,
        nfo,
        nfo_error,
        index_error: record.index_error,
    }))
}

#[utoipa::path(get,path="/api/v1/library-movies/{id}/poster",params(("id"=String,Path)),responses((status=200,description="本地海报")))]
pub async fn poster(State(app): State<App>, RoutePath(id): RoutePath<String>) -> Result<Response> {
    let record = record(&app, &id).await?;
    let path = PathBuf::from(record.poster_path.ok_or_else(Error::missing)?);
    let bytes = tokio::task::spawn_blocking(move || {
        permit(&record.root, &path)?;
        bounded(&path, MAX_POSTER)
    })
    .await
    .map_err(|_| Error::missing())?
    .map_err(|_| Error::missing())?;
    let mime = if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        return Err(Error::missing());
    };
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "private, no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(Body::from(bytes))
        .expect("static response headers"))
}

#[utoipa::path(get,path="/api/v1/library-movies/{id}/videos/{file}",params(("id"=String,Path),("file"=usize,Path)),responses((status=200,body=VideoInfo)))]
pub async fn video(
    State(app): State<App>,
    RoutePath((id, file)): RoutePath<(String, usize)>,
) -> Result<Json<VideoInfo>> {
    let record = record(&app, &id).await?;
    let file = record.files.0.get(file).ok_or_else(Error::missing)?;
    // Stream pointer files contain external locations and have no local video tracks.
    if file.format == "strm" {
        return Err(Error::bad("串流链接没有本地视频参数"));
    }
    let _lock = app.executions.lock(&format!("probe:{}", file.path)).await;
    let path = Path::new(&file.path);
    permit(&record.root, path)?;
    let signature = || -> anyhow::Result<(i64, String)> {
        Ok((
            i64::try_from(fs::metadata(path)?.len())?,
            organize::modified(path)?,
        ))
    };
    let (size, modified) = signature()?;
    let cached: Option<SqlJson<VideoInfo>> =
        sqlx::query_scalar("SELECT value FROM video_probes WHERE path=? AND size=? AND modified=?")
            .bind(&file.path)
            .bind(size)
            .bind(&modified)
            .fetch_optional(&app.db)
            .await?;
    if let Some(cached) = cached {
        return Ok(Json(cached.0));
    }
    let value = app
        .worker
        .call(
            "video_info",
            json!({"path":file.path}),
            Duration::from_secs(12),
        )
        .await?;
    let value: VideoInfo =
        serde_json::from_value(value).map_err(|_| Error::bad("无法读取视频参数"))?;
    permit(&record.root, path)?;
    if signature()? != (size, modified.clone()) {
        return Err(Error::conflict("视频已更改，请重试"));
    }
    sqlx::query("INSERT INTO video_probes VALUES(?,?,?,?) ON CONFLICT(path) DO UPDATE SET size=excluded.size,modified=excluded.modified,value=excluded.value")
        .bind(&file.path).bind(size).bind(modified).bind(SqlJson(&value)).execute(&app.db).await?;
    Ok(Json(value))
}
