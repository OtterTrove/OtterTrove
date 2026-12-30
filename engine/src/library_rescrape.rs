pub(crate) mod nfo;

use crate::{
    App, db, identifier, library_index as index,
    model::{Job, RescrapeMode, Settings},
    organize, scheduler,
};
use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use sqlx::types::Json as SqlJson;
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    io::{ErrorKind, Write},
    path::Path,
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Asset {
    Nfo,
    Poster,
}

#[derive(Default, Serialize, Deserialize)]
struct MovieProgress {
    title: String,
    identifier: String,
    directory: String,
    targets: Vec<Target>,
    error: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Target {
    asset: Asset,
    name: String,
    #[serde(default)]
    blocked: bool,
    done: bool,
    changed: bool,
    digest: Option<String>,
    error: Option<String>,
}

impl Asset {
    fn matches(self, name: &str, stems: &BTreeSet<String>, one: bool) -> bool {
        let Some((stem, extension)) = name.rsplit_once('.') else {
            return false;
        };
        match self {
            Self::Nfo => extension == "nfo" && (stems.contains(stem) || (one && stem == "movie")),
            Self::Poster => {
                matches!(extension, "jpg" | "jpeg" | "png" | "webp")
                    && (stems.contains(stem)
                        || stem
                            .strip_suffix("-poster")
                            .is_some_and(|s| stems.contains(s))
                        || (one && matches!(stem, "poster" | "folder")))
            }
        }
    }

    fn primary(self, entry: &index::Entry) -> Option<&Path> {
        match self {
            Self::Nfo => entry.nfo_path.as_deref(),
            Self::Poster => entry.poster.as_deref(),
        }
    }

    fn max_bytes(self) -> u64 {
        match self {
            Self::Nfo => index::MAX_NFO,
            Self::Poster => index::MAX_POSTER,
        }
    }
}

fn stems(entry: &index::Entry) -> BTreeSet<String> {
    std::iter::once(entry.key.clone())
        .chain(
            entry
                .files
                .iter()
                .map(|video| crate::suffix::stem(Path::new(&video.name)).to_lowercase()),
        )
        .collect()
}

fn targets(
    directory: &Path,
    key: &str,
    entries: &[index::Entry],
    mode: RescrapeMode,
) -> anyhow::Result<Vec<Target>> {
    let entry = entries
        .iter()
        .find(|entry| entry.key == key)
        .context("影片已不在原目录")?;
    let owners: Vec<_> = entries.iter().map(|other| (other, stems(other))).collect();
    let files = fs::read_dir(directory)?
        .map(|item| Ok(item?.file_name().into_string().ok()))
        .collect::<std::io::Result<Vec<_>>>()?;
    let assets: &[Asset] = match mode {
        RescrapeMode::Nfo => &[Asset::Nfo],
        RescrapeMode::Poster => &[Asset::Poster],
        RescrapeMode::Both => &[Asset::Nfo, Asset::Poster],
    };
    let one = entries.len() == 1;
    let mut result = Vec::new();
    for &asset in assets {
        let matches = |other: &index::Entry, names: &BTreeSet<String>, name: &str| {
            asset.matches(&name.to_lowercase(), names, one)
                || asset
                    .primary(other)
                    .is_some_and(|p| p == directory.join(name))
        };
        let names = stems(entry);
        let mut selected: BTreeSet<_> = files
            .iter()
            .flatten()
            .filter(|name| matches(entry, &names, name))
            .cloned()
            .collect();
        if selected.is_empty() {
            let stem = crate::suffix::stem(Path::new(&entry.files[0].name));
            let suffix = match asset {
                Asset::Nfo => ".nfo",
                Asset::Poster => "-poster.jpg",
            };
            selected.insert(format!("{stem}{suffix}"));
        }
        for name in selected {
            let blocked = owners.iter().any(|(other, stems)| {
                other.files.iter().any(|video| video.name == name)
                    || (other.key != key && matches(other, stems, &name))
            }) || files
                .iter()
                .flatten()
                .filter(|n| n.to_lowercase() == name.to_lowercase())
                .count()
                > 1;
            result.push(Target {
                asset,
                name,
                blocked,
                done: false,
                changed: false,
                digest: None,
                error: None,
            });
        }
    }
    Ok(result)
}

pub(crate) fn nfo_targets(
    directory: &Path,
    key: &str,
    entries: &[index::Entry],
) -> anyhow::Result<Vec<(String, bool)>> {
    Ok(targets(directory, key, entries, RescrapeMode::Nfo)?
        .into_iter()
        .map(|t| (t.name, t.blocked))
        .collect())
}
pub(crate) fn read_nfo(root: &Path, path: &Path) -> anyhow::Result<Vec<u8>> {
    original(root, path, Asset::Nfo)?.context("NFO 不存在")
}
fn usable_identity(value: &str) -> Option<identifier::Identification> {
    // Untyped catalog IDs sometimes contain a numeric database key or an IMDb ID.
    let value = value.trim();
    let digits = value.strip_prefix("tt").unwrap_or(value);
    if digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let identity = identifier::parse_text(value);
    (identity.kind != identifier::IdentifierKind::Unknown
        && (identity.kind != identifier::IdentifierKind::Cid
            || identity.canonical.bytes().any(|byte| byte.is_ascii_digit())))
    .then_some(identity)
}

fn same_identity(a: &identifier::Identification, b: &identifier::Identification) -> bool {
    a.canonical.eq_ignore_ascii_case(&b.canonical)
        || a.dvd_ids.iter().any(|id| b.dvd_ids.contains(id))
        || a.cids.iter().any(|id| b.cids.contains(id))
}

fn nfo_identities(text: &str) -> anyhow::Result<Vec<identifier::Identification>> {
    let doc = index::nfo_document(text)?;
    Ok(doc
        .root_element()
        .children()
        .filter(|node| {
            node.has_tag_name("id")
                || (node.has_tag_name("uniqueid")
                    && matches!(node.attribute("type"), None | Some("num" | "cid")))
        })
        .filter_map(|node| usable_identity(node.text()?.trim()))
        .collect())
}

fn identity(root: &Path, entry: &index::Entry) -> anyhow::Result<identifier::Identification> {
    let file_id = usable_identity(&entry.key);
    let known = entry
        .nfo_path
        .as_deref()
        .and_then(|path| {
            organize::authorized(root, path).ok()?;
            let text = index::decode_nfo(&index::bounded(path, index::MAX_NFO).ok()?).ok()?;
            nfo_identities(&text).ok()
        })
        .unwrap_or_default();
    if let Some(identity) = file_id {
        ensure!(
            known.is_empty() || known.iter().any(|id| same_identity(id, &identity)),
            "文件名与 NFO 中的番号冲突，请检查后重试"
        );
        return Ok(known
            .into_iter()
            .find(|id| id.kind == identifier::IdentifierKind::Cid && same_identity(id, &identity))
            .unwrap_or(identity));
    }
    known
        .into_iter()
        .next()
        .or_else(|| {
            usable_identity(&entry.identifier).filter(|id| {
                // Unknown NFO ID namespaces can contain external catalog identifiers.
                id.kind != identifier::IdentifierKind::Cid
                    && id.canonical.eq_ignore_ascii_case(&entry.identifier)
            })
        })
        .context("无法确认影片番号，请检查影片文件名或 NFO")
}

pub(crate) fn check_existing_nfo(
    key: &str,
    primary: Option<&[u8]>,
    original: &[u8],
) -> anyhow::Result<()> {
    if let Some(id) = usable_identity(key) {
        check_nfo_id(original, &id)?;
    } else if let Some(primary) = primary {
        let ids = nfo_identities(&index::decode_nfo(primary)?)?;
        let other = nfo_identities(&index::decode_nfo(original)?)?;
        ensure!(
            ids.is_empty()
                || other.is_empty()
                || ids
                    .iter()
                    .any(|a| other.iter().any(|b| same_identity(a, b))),
            "分盘 NFO 的番号与主文件冲突"
        );
    }
    Ok(())
}

fn check_nfo_id(original: &[u8], identity: &identifier::Identification) -> anyhow::Result<()> {
    let text = index::decode_nfo(original).context("无法读取 NFO 编码，请检查原文件")?;
    let known = nfo_identities(&text).context("无法解析 NFO，请检查原文件")?;
    ensure!(
        known.is_empty() || known.iter().any(|id| same_identity(id, identity)),
        "该 NFO 的番号与所选影片冲突"
    );
    Ok(())
}

async fn source_metadata(
    app: &App,
    job: &Job,
    settings: &Settings,
    identity: &identifier::Identification,
) -> anyhow::Result<(Value, Value)> {
    let mut metadata = Map::new();
    let mut origins = Map::new();
    let mut outcomes = Vec::new();
    let sources = scheduler::ordered_sources(settings, identity);
    let total = sources.len();
    for (index, source) in sources.into_iter().enumerate() {
        app.progress.source(job, index, total, source);
        if stopped(app, job).await? {
            break;
        }
        let result = scheduler::fetch_source(
            app,
            source,
            &identity.canonical,
            settings,
            scheduler::FetchMode::RecordHealth,
        )
        .await;
        if let Ok(result) = result {
            let status = result["status"].as_str().unwrap_or("parse_error");
            outcomes.push(format!("{source}（{}）", source_status(status)));
            if status == "ok"
                && let Some(data) = result["data"].as_object()
            {
                crate::metadata::merge(&mut metadata, &mut origins, source, data);
            }
        } else {
            outcomes.push(format!("{source}（请求失败）"));
        }
    }
    app.progress.source(job, outcomes.len(), total, "");
    ensure!(
        !metadata.is_empty(),
        "来源未返回可用资料{}",
        if outcomes.is_empty() {
            String::new()
        } else {
            format!("：{}", outcomes.join("、"))
        }
    );
    Ok((Value::Object(metadata), Value::Object(origins)))
}

fn source_status(status: &str) -> &str {
    match status {
        "not_applicable" => "不支持此番号",
        "not_found" => "未找到",
        "network_error" | "deadline_exceeded" => "连接失败",
        "circuit_open" | "rate_limited" => "暂时限流",
        "blocked" | "challenge_required" | "geoblocked" => "访问受限",
        "ok" => "没有可用字段",
        _ => "来源错误",
    }
}

fn image_format(name: &str) -> &'static str {
    match name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "PNG",
        Some("webp") => "WEBP",
        _ => "JPEG",
    }
}

pub(crate) fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

async fn download(
    app: &App,
    settings: &Settings,
    metadata: &Value,
    origins: &Value,
    format: &str,
) -> anyhow::Result<Vec<u8>> {
    let candidates = organize::selected_covers(metadata, origins);
    ensure!(!candidates.is_empty(), "刮削来源没有返回海报地址");
    let staging = app.data.join("staging");
    organize::authorized(&app.data, &staging)?;
    fs::create_dir_all(&staging)?;
    let cache = tempfile::Builder::new()
        .prefix("rescrape-")
        .tempdir_in(staging)?;
    let path = cache.path().join("poster");
    for candidate in candidates {
        let config = match candidate.source_id {
            Some(source) => scheduler::provider_settings(app, &source, settings)?,
            None => crate::worker::context(settings),
        };
        let request = json!({
            "url":candidate.url, "staging_dir":cache.path(), "name":"poster", "poster":true,
            "ai_crop":settings.ai_crop, "image_format":format, "settings":config
        });
        let result = app
            .worker
            .call(
                "asset",
                request,
                Duration::from_secs(settings.timeout_seconds + 10),
            )
            .await;
        if let Ok(value) = result {
            organize::authorized(cache.path(), &path)?;
            let data = index::bounded(&path, index::MAX_POSTER)?;
            let correct_format = match format {
                "PNG" => data.starts_with(b"\x89PNG\r\n\x1a\n"),
                "WEBP" => data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP"),
                _ => data.starts_with(b"\xff\xd8\xff"),
            };
            ensure!(
                correct_format && value["sha256"] == sha(&data),
                "海报格式或校验值无效"
            );
            return Ok(data);
        }
        if path.exists() {
            fs::remove_file(&path)?;
        }
    }
    anyhow::bail!("海报下载失败，请检查刮削来源或网络后重试")
}

async fn stopped(app: &App, job: &Job) -> anyhow::Result<bool> {
    Ok(app.stop.is_cancelled() || db::cancelled(&app.db, &job.id).await?)
}

async fn save(
    app: &App,
    job: &Job,
    id: &str,
    progress: &MovieProgress,
    status: &str,
) -> anyhow::Result<()> {
    scheduler::step(app, job, id, status, serde_json::to_value(progress)?).await
}

fn original(root: &Path, path: &Path, asset: Asset) -> anyhow::Result<Option<Vec<u8>>> {
    organize::authorized(root, path)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(metadata.is_file(), "附件不是普通文件");
            index::bounded(path, asset.max_bytes()).map(Some)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) async fn live(
    app: &App,
    settings: &Settings,
    record: &index::Record,
) -> anyhow::Result<Vec<index::Entry>> {
    let entries = index::live_directory(
        app,
        Path::new(&record.root),
        Path::new(&record.directory),
        settings,
    )
    .await?;
    let entry = entries
        .iter()
        .find(|e| e.key == record.movie_key)
        .context("影片已不在原目录")?;
    ensure!(
        entry.files == record.files.0,
        "视频分组已变化，请刷新媒体库后重试"
    );
    Ok(entries)
}

async fn run_movie(
    app: &App,
    job: &Job,
    settings: &Settings,
    id: &str,
    mode: RescrapeMode,
    progress: &mut MovieProgress,
) -> anyhow::Result<()> {
    let first = index::record(app, id)
        .await
        .map_err(|err| anyhow::anyhow!(err.1))?;
    progress.title.clone_from(&first.movie.title);
    progress.error = None;
    let lib_lock = format!("media-library:{}", first.movie.library_id);
    let guard = app.executions.lock(&lib_lock).await;
    let record = index::record(app, id)
        .await
        .map_err(|err| anyhow::anyhow!(err.1))?;
    let root = Path::new(&record.root);
    let directory = Path::new(&record.directory);
    let entries = live(app, settings, &record).await?;
    let entry = entries.iter().find(|e| e.key == record.movie_key).unwrap();
    ensure!(
        progress.directory.is_empty() || progress.directory == record.directory,
        "影片目录已变化"
    );
    let allowed = targets(directory, &record.movie_key, &entries, mode)?;
    if progress.targets.is_empty() {
        progress.directory.clone_from(&record.directory);
        progress.targets.clone_from(&allowed);
    }
    // The digest is written before each rename. On restart, recognize a file
    // that was published before the task could record its completion.
    for target in progress.targets.iter_mut().filter(|target| !target.done) {
        target.error = None;
        target.blocked = !allowed
            .iter()
            .any(|item| item.name == target.name && item.asset == target.asset && !item.blocked);
        if let Some(expected) = &target.digest
            && !target.blocked
            && original(root, &directory.join(&target.name), target.asset)
                .ok()
                .flatten()
                .is_some_and(|bytes| sha(&bytes) == *expected)
        {
            target.done = true;
            target.changed = true;
            target.error = None;
        }
    }
    refresh(app, job, settings, &record, progress).await?;
    if progress.targets.iter().all(|t| t.done) {
        return Ok(());
    }
    let ident = identity(root, entry)?;
    ensure!(
        progress.identifier.is_empty()
            || same_identity(&identifier::parse_text(&progress.identifier), &ident),
        "影片番号与上一次执行时不同，请重新选择影片"
    );
    progress.identifier.clone_from(&ident.canonical);
    save(app, job, id, progress, "running").await?;
    drop(guard);
    let (metadata, origins) = source_metadata(app, job, settings, &ident).await?;
    if stopped(app, job).await? {
        return Ok(());
    }
    let need_formats: BTreeSet<_> = progress
        .targets
        .iter()
        .filter(|t| t.asset == Asset::Poster && !t.done && !t.blocked)
        .map(|t| image_format(&t.name))
        .collect();
    let mut posters = HashMap::new();
    for format in need_formats {
        if stopped(app, job).await? {
            return Ok(());
        }
        posters.insert(
            format,
            download(app, settings, &metadata, &origins, format).await,
        );
    }
    let nfo = if progress
        .targets
        .iter()
        .any(|t| t.asset == Asset::Nfo && !t.done)
    {
        let matcher = crate::suffix::Matcher::new(&settings.suffix);
        let files: Vec<_> = entry
            .files
            .iter()
            .map(|file| {
                let parsed =
                    matcher.parse_file("video", crate::suffix::stem(Path::new(&file.name)));
                organize::LayoutFile {
                    kind: "video",
                    path: &file.path,
                    disc: parsed.disc,
                    rule: parsed.rule,
                }
            })
            .collect();
        organize::nfo_metadata(settings, &ident.canonical, metadata, &files)
            .and_then(|mut metadata| {
                crate::nfo_mappings::map_output(settings, &mut metadata)?;
                ensure!(
                    metadata["title"]
                        .as_str()
                        .is_some_and(|title| !title.trim().is_empty()),
                    "未获取有效片名，无法生成 NFO"
                );
                Ok(organize::render_nfo(
                    &ident.canonical,
                    &metadata,
                    &settings.output,
                    origins["score"].as_str(),
                ))
            })
            .map(Some)
    } else {
        Ok(None)
    };
    let _guard = app.executions.lock(&lib_lock).await;
    let current = index::record(app, id)
        .await
        .map_err(|err| anyhow::anyhow!(err.1))?;
    ensure!(
        current.root == record.root
            && current.directory == record.directory
            && current.movie_key == record.movie_key
            && current.files.0 == record.files.0,
        "影片位置已变化"
    );
    let entries = live(app, settings, &current).await?;
    let entry = entries.iter().find(|e| e.key == current.movie_key).unwrap();
    ensure!(
        same_identity(&identity(root, entry)?, &ident),
        "影片番号在刮削期间已变化"
    );
    let output = MovieOutput {
        allowed: targets(directory, &current.movie_key, &entries, mode)?,
        identity: ident,
        nfo,
        posters,
    };
    for i in 0..progress.targets.len() {
        if stopped(app, job).await? {
            break;
        }
        if progress.targets[i].done {
            continue;
        }
        if let Err(error) = update_target(app, job, &current, progress, i, &output).await {
            progress.targets[i].error = Some(error.to_string());
        }
        save(app, job, id, progress, "running").await?;
    }
    refresh(app, job, settings, &current, progress).await
}

async fn refresh(
    app: &App,
    job: &Job,
    settings: &Settings,
    record: &index::Record,
    progress: &mut MovieProgress,
) -> anyhow::Result<()> {
    if progress
        .targets
        .iter()
        .any(|t| t.done && t.digest.is_some())
    {
        let entry = live(app, settings, record)
            .await?
            .into_iter()
            .find(|entry| entry.key == record.movie_key)
            .context("影片已不在原目录")?;
        let dir = Path::new(&record.directory);
        let mut changed = Vec::new();
        let mut poster = false;
        for target in progress.targets.iter().filter(|t| t.done && t.changed) {
            if let Some(digest) = target.digest.as_deref() {
                changed.push((dir.join(&target.name), digest));
                poster |= target.asset == Asset::Poster;
            }
        }
        index::publish_refresh(
            app,
            Some(&job.id),
            &record.movie,
            dir,
            entry,
            poster,
            &changed,
        )
        .await?;
        for target in progress.targets.iter_mut().filter(|t| t.done) {
            target.digest = None;
        }
    }
    Ok(())
}

struct MovieOutput {
    allowed: Vec<Target>,
    identity: identifier::Identification,
    nfo: anyhow::Result<Option<String>>,
    posters: HashMap<&'static str, anyhow::Result<Vec<u8>>>,
}

async fn update_target(
    app: &App,
    job: &Job,
    record: &index::Record,
    progress: &mut MovieProgress,
    i: usize,
    output: &MovieOutput,
) -> anyhow::Result<()> {
    let root = Path::new(&record.root);
    let directory = Path::new(&record.directory);
    let target = &progress.targets[i];
    ensure!(
        output
            .allowed
            .iter()
            .any(|item| item.name == target.name && item.asset == target.asset && !item.blocked),
        "无法确认附件归属，或附件在刮削期间已变化"
    );
    let asset = target.asset;
    let path = directory.join(&target.name);
    let tracked: Option<String> =
        sqlx::query_scalar("SELECT kind FROM media_artifacts WHERE path=?")
            .bind(path.to_string_lossy().as_ref())
            .fetch_optional(&app.db)
            .await?;
    ensure!(
        matches!(
            (asset, tracked.as_deref()),
            (_, None) | (Asset::Nfo, Some("nfo")) | (Asset::Poster, Some("poster" | "poster_copy"))
        ),
        "整理记录显示该路径属于其他类型的文件"
    );
    let previous = original(root, &path, asset)?;
    let data = match asset {
        Asset::Nfo => {
            let rendered = output
                .nfo
                .as_ref()
                .map_err(|error| anyhow::anyhow!("{error}"))?
                .as_deref()
                .context("NFO 尚未生成")?;
            if let Some(original) = &previous {
                check_nfo_id(original, &output.identity)?;
                nfo::fill(original, rendered)?
            } else {
                index::nfo_document(rendered)?;
                Some(rendered.as_bytes().to_vec())
            }
        }
        Asset::Poster => Some(
            output
                .posters
                .get(image_format(&target.name))
                .context("海报尚未下载")?
                .as_ref()
                .map_err(|err| anyhow::anyhow!("{err}"))?
                .clone(),
        ),
    };
    if let Some(bytes) = data.filter(|bytes| previous.as_ref() != Some(bytes)) {
        ensure!(
            bytes.len() as u64 <= asset.max_bytes(),
            "新附件超过大小限制"
        );
        let mut builder = tempfile::Builder::new();
        builder.prefix(".ottertrove-rescrape-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o666));
        }
        let mut staged = builder.tempfile_in(directory)?;
        staged.write_all(&bytes)?;
        #[cfg(unix)]
        if previous.is_some() {
            staged
                .as_file()
                .set_permissions(fs::metadata(&path)?.permissions())?;
        }
        staged.as_file().sync_all()?;
        progress.targets[i].digest = Some(sha(&bytes));
        save(app, job, &record.movie.id, progress, "running").await?;
        let reserved: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM path_reservations WHERE path_key=?)")
                .bind(path.to_string_lossy().to_lowercase())
                .fetch_one(&app.db)
                .await?;
        ensure!(!reserved, "附件路径已被整理计划预留，请在整理结束后重试");
        ensure!(
            original(root, &path, asset)? == previous,
            "文件在写入前已变化，请重试"
        );
        if previous.is_some() {
            staged.persist(&path)?;
        } else {
            staged.persist_noclobber(&path)?;
        }
        progress.targets[i].changed = true;
    }
    progress.targets[i].done = true;
    progress.targets[i].error = None;
    Ok(())
}

pub(crate) async fn execute(
    app: &App,
    job: &Job,
    settings: &Settings,
    ids: Vec<String>,
    mode: RescrapeMode,
) -> anyhow::Result<Value> {
    let mut succeeded = 0;
    let mut failures = Vec::new();
    for (index, id) in ids.iter().enumerate() {
        app.progress
            .count(job, "rescrape_library", index, ids.len());
        if stopped(app, job).await? {
            break;
        }
        let saved = sqlx::query_as::<_, (String, SqlJson<MovieProgress>)>(
            "SELECT status,detail FROM steps WHERE job_id=? AND name=?",
        )
        .bind(&job.id)
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
        let complete = saved
            .as_ref()
            .is_some_and(|(status, _)| status == "succeeded");
        let mut progress = saved.map_or_else(MovieProgress::default, |(_, detail)| detail.0);
        if !complete {
            if let Err(error) = run_movie(app, job, settings, id, mode, &mut progress).await {
                progress.error = Some(error.to_string());
            }
            let failed =
                progress.error.is_some() || progress.targets.iter().any(|t| t.error.is_some());
            let status = if failed {
                if progress.targets.iter().any(|t| t.done) {
                    "partially_completed"
                } else {
                    "failed"
                }
            } else if progress.targets.iter().all(|t| t.done) {
                "succeeded"
            } else {
                "cancelled"
            };
            save(app, job, id, &progress, status).await?;
        }
        succeeded += progress.targets.iter().filter(|t| t.done).count();
        if let Some(error) = progress.error {
            failures.push(json!({"movie_id":id,"title":progress.title,"error":error}));
        }
        for target in progress.targets.into_iter().filter(|t| !t.done) {
            if let Some(error) = target.error {
                failures.push(json!({"movie_id":id,"title":progress.title,"asset":target.asset,"file":target.name,"error":error}));
            }
        }
    }
    Ok(
        json!({"movies":ids.len(),"succeeded":succeeded,"failures":failures,"cancelled":stopped(app, job).await?}),
    )
}
