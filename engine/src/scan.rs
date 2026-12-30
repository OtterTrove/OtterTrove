//! Discovery is read-only. Errors and ambiguous groupings remain reviewable data.
use crate::{
    App, db,
    identifier::{self, Identification, IdentifierKind},
    model::*,
    organize,
};
use anyhow::{Context, ensure};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

struct Found {
    path: PathBuf,
    kind: &'static str,
    size: i64,
    modified: String,
    ident: Identification,
    disc: Option<i64>,
    language: Option<String>,
    source_stem: String,
    raw_suffix: Option<String>,
    standard: Option<String>,
}
struct Discovery {
    files: Vec<Found>,
    errors: Vec<(PathBuf, String)>,
    blocked: Vec<PathBuf>,
}

fn language(path: &Path) -> Option<String> {
    let stem = path
        .file_stem()?
        .to_string_lossy()
        .to_lowercase()
        .replace('_', "-");
    static PATTERN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?:^|[. -])(zh-cn|zh-tw|chs|cht|zh|jpn|ja|eng|en|kor|ko)(?:[. -]|$)").unwrap()
    });
    let found = PATTERN.captures(&stem)?;
    Some(
        match &found[1] {
            "chs" | "zh-cn" => "zh-CN",
            "cht" | "zh-tw" => "zh-TW",
            "jpn" | "ja" => "ja",
            "eng" | "en" => "en",
            "kor" | "ko" => "ko",
            _ => "zh",
        }
        .into(),
    )
}

#[derive(Default)]
struct WalkProgress {
    entries: std::sync::atomic::AtomicU64,
    candidates: std::sync::atomic::AtomicU64,
}
impl WalkProgress {
    fn snapshot(&self) -> Value {
        use std::sync::atomic::Ordering::Relaxed;
        json!({"entries":self.entries.load(Relaxed),"candidates":self.candidates.load(Relaxed)})
    }
}
pub(crate) fn file_kind(path: &Path, settings: &Settings) -> Option<&'static str> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if settings.scanner.extensions.contains(&ext) {
        Some("video")
    } else if ["srt", "ass", "ssa", "vtt", "sub", "idx"].contains(&ext.as_str()) {
        Some("subtitle")
    } else {
        None
    }
}
fn discover(
    library: &Library,
    excluded: Vec<std::path::PathBuf>,
    settings: &Settings,
    stop: &tokio_util::sync::CancellationToken,
    progress: &WalkProgress,
) -> anyhow::Result<Discovery> {
    let root = Path::new(&library.root);
    ensure!(root.is_dir(), "媒体目录不可访问");
    organize::check_root(root)?;
    // An explicit read establishes that an unavailable share is not an empty library.
    std::fs::read_dir(root).context("媒体根目录无法读取")?;
    let ignored: Vec<_> = settings
        .scanner
        .ignored_directories
        .iter()
        .map(|s| Regex::new(s))
        .collect::<Result<_, _>>()?;
    let matcher = crate::suffix::Matcher::new(&settings.suffix);
    let filename_rules =
        identifier::compile_ignored(&settings.scanner.ignored_identifier_patterns)?;
    let mut result = Discovery {
        files: Vec::new(),
        errors: Vec::new(),
        blocked: Vec::new(),
    };
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            !excluded.iter().any(|p| e.path() == p)
                && (e.depth() == 0
                    || !e.file_type().is_dir()
                    || !ignored
                        .iter()
                        .any(|p| p.is_match(&e.file_name().to_string_lossy())))
        })
    {
        anyhow::ensure!(!stop.is_cancelled(), "扫描已取消");
        progress
            .entries
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let entry = match entry {
            Ok(value) => value,
            Err(error) => {
                let path = error.path().unwrap_or(root).to_path_buf();
                result.errors.push((path.clone(), error.to_string()));
                result.blocked.push(path);
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.into_path();
        let Some(kind) = file_kind(&path, settings) else {
            continue;
        };
        if settings.scanner.skip_existing_nfo
            && (path.with_extension("nfo").is_file()
                || path.parent().is_some_and(|p| p.join("movie.nfo").is_file()))
        {
            continue;
        }
        progress
            .candidates
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let file = (|| -> anyhow::Result<Found> {
            organize::authorized(root, &path)?;
            let meta = std::fs::metadata(&path)?;
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let parsed = matcher.parse_file(kind, &stem);
            Ok(Found {
                ident: identifier::parse_stem(&path, &filename_rules, Some(root), parsed.base),
                disc: parsed.disc,
                source_stem: stem.to_string(),
                raw_suffix: parsed.raw.map(str::to_owned),
                standard: parsed.rule.map(|r| r.standard.clone()),
                language: language(&path),
                size: i64::try_from(meta.len())?,
                modified: meta
                    .modified()?
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos()
                    .to_string(),
                path: path.clone(),
                kind,
            })
        })();
        match file {
            Ok(file) => result.files.push(file),
            Err(error) => {
                result.blocked.push(path.clone());
                result.errors.push((path, error.to_string()));
            }
        }
    }
    Ok(result)
}

pub(crate) fn version_issue<'a>(
    versions: impl IntoIterator<Item = Option<&'a str>>,
) -> Option<String> {
    let mut versions = versions.into_iter();
    let first = versions.next()?;
    versions
        .any(|other| other != first)
        .then(|| "同号文件属于不同后缀版本，请分别分组".into())
}
pub(crate) fn missing_sub_pair<'a>(paths: impl Iterator<Item = &'a Path> + Clone) -> bool {
    let stems: HashSet<_> = paths
        .clone()
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sub")))
        .filter_map(Path::file_stem)
        .collect();
    paths.into_iter().any(|p| {
        p.extension().is_some_and(|e| e.eq_ignore_ascii_case("idx"))
            && p.file_stem().is_some_and(|stem| !stems.contains(stem))
    })
}
pub fn sequence_issue(discs: impl IntoIterator<Item = Option<i64>>) -> Option<String> {
    let videos: Vec<_> = discs.into_iter().collect();
    if videos.len() <= 1 {
        return None;
    }
    let mut discs = Vec::new();
    for value in videos {
        let Some(number) = value else {
            return Some("同号多文件缺少可证明的片号，可能是不同版本".into());
        };
        discs.push(number);
    }
    discs.sort_unstable();
    if discs.windows(2).any(|p| p[1] != p[0] + 1) || ![0, 1].contains(&discs[0]) {
        return Some("分片序号重复或缺号，需要人工修复分组".into());
    }
    None
}
pub(crate) fn file_rule<'a>(
    file: &MediaFile,
    matcher: &crate::suffix::Matcher<'a>,
) -> Option<&'a crate::suffix::SuffixRule> {
    let stem = source_stem(file);
    matcher.parse_file(&file.kind, stem).rule
}
pub(crate) fn group_version_issue(
    files: &[MediaFile],
    matcher: &crate::suffix::Matcher,
) -> Option<String> {
    version_issue(files.iter().filter_map(|f| {
        let rule = file_rule(f, matcher);
        (f.kind == "video" || rule.is_some()).then_some(rule.map(|r| r.standard.as_str()))
    }))
}
pub(crate) fn source_stem(file: &MediaFile) -> &str {
    file.source_stem
        .as_deref()
        .unwrap_or_else(|| crate::suffix::stem(Path::new(&file.path)))
}
pub(crate) fn file_disc(file: &MediaFile, matcher: &crate::suffix::Matcher) -> Option<i64> {
    if file.grouping_locked {
        file.disc
    } else {
        matcher.parse(source_stem(file)).disc
    }
}

async fn record_error(
    app: &App,
    job: &Job,
    library: &str,
    path: &Path,
    kind: &str,
    error: &str,
) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO scan_errors(job_id,library_id,path,kind,error) VALUES(?,?,?,?,?)")
        .bind(&job.id)
        .bind(library)
        .bind(path.to_string_lossy().as_ref())
        .bind(kind)
        .bind(error)
        .execute(&app.db)
        .await?;
    Ok(())
}

pub async fn execute(
    app: &App,
    job: &Job,
    library_id: &str,
    settings: &Settings,
) -> anyhow::Result<Value> {
    let _guard = app.executions.lock(&format!("library:{library_id}")).await;
    let library = crate::workflow::active_work(&app.db, library_id)
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    let excluded = crate::workflow::exclusions(app, &library)
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    let input_library = library.clone();
    let config = settings.clone();
    let progress = std::sync::Arc::new(WalkProgress::default());
    let report = progress.clone();
    let stop = tokio_util::sync::CancellationToken::new();
    let guard = stop.clone().drop_guard();
    crate::scheduler::step(app, job, "scan:discover", "running", progress.snapshot()).await?;
    let thread_stop = stop.clone();
    let skipped = excluded.clone();
    let mut walk = tokio::task::spawn_blocking(move || {
        discover(&input_library, excluded, &config, &thread_stop, &report)
    });
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(750));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last = progress.snapshot();
    let found = loop {
        tokio::select! {
            result=&mut walk=>{
                let result=result?;
                if stop.is_cancelled() || db::cancelled(&app.db,&job.id).await?{
                    crate::scheduler::step(app,job,"scan:discover","cancelled",progress.snapshot()).await?;
                    return Ok(json!({"files":0,"media":0,"cancelled":true}));
                }
                match result{
                    Ok(found)=>break found,
                    Err(error)=>{
                        let mut detail=progress.snapshot();detail["error"]=json!(error.to_string());
                        crate::scheduler::step(app,job,"scan:discover","failed",detail).await?;
                        record_error(app,job,library_id,Path::new(&library.root),"root_unavailable",&error.to_string()).await?;
                        return Err(error);
                    }
                }
            },
            _=interval.tick()=>{
                if db::cancelled(&app.db,&job.id).await?{stop.cancel();}
                let current=progress.snapshot();
                if current!=last && !stop.is_cancelled() {
                    crate::scheduler::step(app,job,"scan:discover","running",current.clone()).await?;
                    last=current;
                }
            }
        }
    };
    drop(guard);
    crate::scheduler::step(app, job, "scan:discover", "succeeded", progress.snapshot()).await?;
    for (path, error) in &found.errors {
        record_error(app, job, library_id, path, "read_error", error).await?;
    }
    let mut groups: BTreeMap<(PathBuf, String), Vec<&Found>> = BTreeMap::new();
    for file in found.files.iter().filter(|f| f.kind == "video") {
        let key = if file.ident.kind == IdentifierKind::Unknown {
            file.path.to_string_lossy().to_string()
        } else {
            file.ident.canonical.clone()
        };
        groups
            .entry((file.path.parent().context("文件缺少目录")?.into(), key))
            .or_default()
            .push(file);
    }
    for file in found.files.iter().filter(|f| f.kind == "subtitle") {
        let parent = file.path.parent().context("字幕缺少目录")?;
        if let Some(group) = groups.get_mut(&(parent.to_path_buf(), file.ident.canonical.clone())) {
            group.push(file);
        }
    }
    let matcher = crate::suffix::Matcher::new(&settings.suffix);
    let mut count = 0;
    let mut media_count = 0;
    let mut warnings = Vec::new();
    let mut seen = HashSet::new();
    let total = groups.len();
    for (index, ((parent, key), mut files)) in groups.into_iter().enumerate() {
        app.progress.count(job, "scan_groups", index, total);
        if db::cancelled(&app.db, &job.id).await? {
            return Ok(
                json!({"files":count,"media":media_count,"warnings":warnings,"cancelled":true}),
            );
        }
        if !files
            .iter()
            .any(|f| f.kind == "video" && f.size as u64 >= settings.minimum_size)
        {
            continue;
        }
        files.sort_by(|a, b| a.disc.cmp(&b.disc).then_with(|| a.path.cmp(&b.path)));
        let mut issue = sequence_issue(files.iter().filter(|f| f.kind == "video").map(|f| f.disc));
        let identification = &files.iter().find(|f| f.kind == "video").unwrap().ident;
        if identification.kind == IdentifierKind::Unknown {
            issue = Some("无法识别标识，请人工填写".into());
        }
        if missing_sub_pair(files.iter().map(|f| f.path.as_path())) {
            issue = Some("IDX 字幕缺少配对的 SUB 文件".into());
        }
        let group_key = format!("{}\0{}\0{}", library.id, parent.display(), key);
        let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
        let mut owners = HashSet::new();
        for file in &files {
            let owner:Option<String>=sqlx::query_scalar("SELECT media_id FROM files WHERE path=? UNION SELECT media_id FROM media_artifacts WHERE path=? LIMIT 1")
                .bind(file.path.to_string_lossy().as_ref()).bind(file.path.to_string_lossy().as_ref()).fetch_optional(&mut *tx).await?;
            if let Some(owner) = owner {
                owners.insert(owner);
            }
        }
        if owners.len() > 1 {
            tx.rollback().await?;
            let warning = "现有文件属于不同媒体，保留各自身份并等待分组修复";
            record_error(app, job, library_id, &parent, "group_conflict", warning).await?;
            warnings.push(json!({"path":parent,"error":warning}));
            continue;
        }
        let proposed = owners.into_iter().next().unwrap_or_else(id);
        sqlx::query("INSERT INTO media(id,library_id,identifier,group_key,identification,grouping_state) VALUES(?,?,?,?,?,?) ON CONFLICT DO NOTHING")
            .bind(&proposed).bind(library_id).bind(&identification.canonical).bind(&group_key)
            .bind(serde_json::to_string(identification)?).bind(if issue.is_some(){"needs_review"}else{"ready"}).execute(&mut *tx).await?;
        let (media_id, removed): (String, bool) = sqlx::query_as("SELECT id,queue_removal IS NOT NULL FROM media WHERE id=? OR group_key=? ORDER BY CASE WHEN id=? THEN 0 ELSE 1 END LIMIT 1")
            .bind(&proposed).bind(&group_key).bind(&proposed).fetch_one(&mut *tx).await?;
        let busy:i64=sqlx::query_scalar("SELECT count(*) FROM plans WHERE media_id=? AND status IN ('executing','needs_attention')")
            .bind(&media_id).fetch_one(&mut *tx).await?;
        if busy > 0 {
            warnings
                .push(json!({"media_id":media_id,"error":"条目有未完成整理，扫描未修改文件分组"}));
            continue;
        }
        let existing: Vec<MediaFile> = sqlx::query_as("SELECT * FROM files WHERE media_id=?")
            .bind(&media_id)
            .fetch_all(&mut *tx)
            .await?;
        let locked = existing.iter().any(|f| f.grouping_locked);
        if locked {
            issue = sequence_issue(files.iter().filter(|f| f.kind == "video").map(|f| {
                existing
                    .iter()
                    .find(|old| old.path == f.path.to_string_lossy())
                    .map(|f| file_disc(f, &matcher))
                    .unwrap_or(f.disc)
            }));
        }
        // An organizer move can remove the marker. Compare the original evidence on rescan.
        let versions = files.iter().filter_map(|f| {
            let old = existing.iter().find(|old| Path::new(&old.path) == f.path);
            if old.is_some_and(|old| old.presence == "excluded") {
                return None;
            }
            let standard = match old.and_then(|old| old.source_stem.as_deref()) {
                Some(stem) => matcher
                    .parse_file(f.kind, stem)
                    .rule
                    .map(|r| r.standard.as_str()),
                None => f.standard.as_deref(),
            };
            (f.kind == "video" || standard.is_some()).then_some(standard)
        });
        if let Some(problem) = version_issue(versions) {
            issue = Some(problem);
        }
        let mut changed = 0;
        let mut restore = false;
        for file in files {
            let path = file.path.to_string_lossy();
            seen.insert(file.path.clone());
            // A copy/hardlink product is an artifact, never a second source file.
            let artifact: i64 =
                sqlx::query_scalar("SELECT count(*) FROM media_artifacts WHERE path=?")
                    .bind(path.as_ref())
                    .fetch_one(&mut *tx)
                    .await?;
            let source: i64 = sqlx::query_scalar("SELECT count(*) FROM files WHERE path=?")
                .bind(path.as_ref())
                .fetch_one(&mut *tx)
                .await?;
            if artifact > 0 && source == 0 {
                continue;
            }
            restore |= removed
                && file.kind == "video"
                && !existing
                    .iter()
                    .any(|old| old.path == path && old.presence == "excluded");
            changed+=sqlx::query("INSERT INTO files(id,media_id,path,size,modified,kind,disc,language,source_stem,raw_suffix,presence) VALUES(?,?,?,?,?,?,?,?,?,?,'present') ON CONFLICT(path) DO UPDATE SET source_stem=coalesce(files.source_stem,excluded.source_stem),raw_suffix=CASE WHEN files.source_stem IS NULL OR files.source_stem=excluded.source_stem THEN excluded.raw_suffix ELSE files.raw_suffix END,size=excluded.size,modified=excluded.modified,disc=CASE WHEN files.grouping_locked THEN files.disc ELSE excluded.disc END,language=CASE WHEN files.grouping_locked THEN files.language ELSE excluded.language END,presence=CASE WHEN files.presence='excluded' THEN 'excluded' ELSE 'present' END WHERE files.source_stem IS NULL OR (files.source_stem=excluded.source_stem AND files.raw_suffix IS NOT excluded.raw_suffix) OR files.size!=excluded.size OR files.modified!=excluded.modified OR files.presence='missing' OR (NOT files.grouping_locked AND (files.disc IS NOT excluded.disc OR files.language IS NOT excluded.language))")
                .bind(id()).bind(&media_id).bind(path.as_ref()).bind(file.size).bind(&file.modified).bind(file.kind).bind(file.disc).bind(&file.language).bind(&file.source_stem).bind(&file.raw_suffix).execute(&mut *tx).await?.rows_affected();
            count += 1;
        }
        let state = if issue.is_some() {
            "needs_review"
        } else {
            "ready"
        };
        let state_changed =
            sqlx::query("UPDATE media SET grouping_state=? WHERE id=? AND grouping_state!=?")
                .bind(state)
                .bind(&media_id)
                .bind(state)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        let files_changed = changed + state_changed > 0;
        if files_changed || restore {
            sqlx::query("UPDATE media SET revision=revision+?,queue_removal=CASE WHEN ? THEN NULL ELSE queue_removal END WHERE id=?")
                .bind(files_changed)
                .bind(restore)
                .bind(&media_id)
                .execute(&mut *tx)
                .await?;
            db::event(
                &mut tx,
                Some(&job.id),
                "media.updated",
                json!({"media_id":media_id}),
            )
            .await?;
        }
        tx.commit().await?;
        media_count += 1;
        if let Some(error) = issue {
            warnings.push(json!({"media_id":media_id,"error":error}));
        }
    }
    // Only a successfully enumerated subtree may establish a missing source.
    let existing: Vec<MediaFile> = sqlx::query_as(
        "SELECT files.* FROM files JOIN media ON media.id=files.media_id WHERE library_id=?",
    )
    .bind(library_id)
    .fetch_all(&app.db)
    .await?;
    let total = existing.len();
    for (index, file) in existing.into_iter().enumerate() {
        app.progress.count(job, "scan_check", index, total);
        if index % 128 == 0 && db::cancelled(&app.db, &job.id).await? {
            return Ok(
                json!({"files":count,"media":media_count,"warnings":warnings,"cancelled":true}),
            );
        }
        let path = Path::new(&file.path);
        if seen.contains(path)
            || !path.starts_with(&library.root)
            || skipped.iter().any(|p| path.starts_with(p))
            || found.blocked.iter().any(|p| path.starts_with(p))
        {
            continue;
        }
        if matches!(tokio::fs::symlink_metadata(path).await,Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
            let changed=sqlx::query("UPDATE files SET presence='missing' WHERE id=? AND presence!='missing' AND NOT EXISTS(SELECT 1 FROM plans WHERE media_id=files.media_id AND status IN ('executing','needs_attention'))")
                .bind(&file.id).execute(&mut *tx).await?.rows_affected();
            if changed > 0 {
                sqlx::query(
                    "UPDATE media SET revision=revision+1,grouping_state='needs_review' WHERE id=?",
                )
                .bind(&file.media_id)
                .execute(&mut *tx)
                .await?;
                db::event(
                    &mut tx,
                    Some(&job.id),
                    "media.updated",
                    json!({"media_id":file.media_id,"missing_file":file.id}),
                )
                .await?;
            }
            tx.commit().await?;
        }
    }
    Ok(
        json!({"files":count,"media":media_count,"warnings":warnings,"scan_errors":found.errors.len()}),
    )
}
