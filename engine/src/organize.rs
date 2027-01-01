//! Filesystem effects are a journalled saga, never a purported SQL transaction.
use crate::api::external::policy;
use crate::{App, db, model::*};
use anyhow::{Context, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

pub(crate) mod native_move;
use native_move::Identity;

pub fn modified(path: &Path) -> anyhow::Result<String> {
    modified_time(&fs::metadata(path)?)
}
fn modified_time(metadata: &fs::Metadata) -> anyhow::Result<String> {
    Ok(metadata
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos()
        .to_string())
}
pub fn digest(path: &Path) -> anyhow::Result<String> {
    digest_with_progress(path, |_| {})
}
fn digest_with_progress(path: &Path, mut progress: impl FnMut(u64)) -> anyhow::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 128 * 1024];
    loop {
        let count = file.read(&mut buf)?;
        if count == 0 {
            break;
        }
        hasher.update(&buf[..count]);
        progress(count as u64);
    }
    Ok(hex::encode(hasher.finalize()))
}
pub(crate) fn check_fingerprint(path: &Path, size: u64, modified: &str) -> anyhow::Result<()> {
    let metadata =
        fs::metadata(path).with_context(|| format!("无法读取源文件属性：{}", path.display()))?;
    ensure!(
        metadata.is_file() && metadata.len() == size && modified_time(&metadata)? == modified,
        "源文件已变化，请重新扫描：{}",
        path.display()
    );
    Ok(())
}
pub(crate) fn is_reparse_root(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink() || is_reparse(&m))
}
pub(crate) fn check_root(root: &Path) -> anyhow::Result<()> {
    ensure!(
        root.canonicalize()? == root && !is_reparse_root(root),
        "登记目录已变化，请在工作台核对"
    );
    Ok(())
}
pub fn authorized(root: &Path, path: &Path) -> anyhow::Result<()> {
    let root_metadata = fs::symlink_metadata(root).context("授权目录不可访问")?;
    ensure!(
        root_metadata.is_dir()
            && !root_metadata.file_type().is_symlink()
            && !is_reparse(&root_metadata),
        "授权目录已被替换或成为联接点"
    );
    ensure!(
        path.starts_with(root) && path != root,
        "路径不在已授权目录内"
    );
    let mut part = root.to_path_buf();
    for component in path.strip_prefix(root)?.components() {
        ensure!(
            matches!(component, std::path::Component::Normal(_)),
            "路径包含无效分量"
        );
        part.push(component);
        match fs::symlink_metadata(&part) {
            Ok(meta) => ensure!(
                !meta.file_type().is_symlink() && !is_reparse(&meta),
                "不允许通过符号链接或联接点访问媒体"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
fn source_authorized(library: &Library, path: &Path) -> anyhow::Result<()> {
    authorized(Path::new(&library.root), path)
}
fn target_authorized(library: &Library, plan: &Plan, path: &Path) -> anyhow::Result<()> {
    if plan.mode == "metadata_only" {
        return source_authorized(library, path);
    }
    let destination = plan.destination.as_ref().context("整理计划缺少输出目录")?;
    let root = Path::new(&destination.root);
    let current_anchor = output_anchor(root)?;
    let anchor = Path::new(
        plan.output_anchor
            .as_deref()
            .context("整理计划缺少输出路径快照")?,
    );
    ensure!(
        path != root && path.starts_with(root) && current_anchor.starts_with(anchor),
        "目标超出冻结的输出目录"
    );
    authorized(anchor, path)
}
fn output_anchor(path: &Path) -> anyhow::Result<&Path> {
    let (resolved, _) = crate::api::output_candidate(path).map_err(|e| anyhow::anyhow!(e.1))?;
    ensure!(resolved == path, "输出目录解析结果已变化");
    path.ancestors()
        .find(|p| p.is_dir())
        .context("输出目录不可访问")
}

#[cfg(windows)]
fn is_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn is_reparse(_meta: &fs::Metadata) -> bool {
    false
}

pub fn clean_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '＿'
            } else {
                c
            }
        })
        .take(140)
        .collect();
    let value = cleaned.trim().trim_matches('.');
    let first = value.split('.').next().unwrap_or("").to_uppercase();
    if value.is_empty()
        || [
            "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
            "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
        ]
        .contains(&first.as_str())
    {
        format!("_{value}")
    } else {
        value.to_string()
    }
}
pub(crate) fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        .collect()
}
pub fn nfo(identifier: &str, metadata: &Value) -> String {
    render_nfo(identifier, metadata, &OutputSettings::default(), None)
}

fn title_contains_identifier(title: &str, identifier: &str) -> bool {
    let title = title.to_ascii_lowercase();
    title
        .match_indices(&identifier.to_ascii_lowercase())
        .any(|(index, matched)| {
            let adjacent = [
                title[..index].bytes().next_back(),
                title[index + matched.len()..].bytes().next(),
            ];
            adjacent
                .into_iter()
                .flatten()
                .all(|b| !b.is_ascii_alphanumeric())
        })
}

pub(crate) fn render_nfo(
    identifier: &str,
    metadata: &Value,
    output: &OutputSettings,
    rating_source: Option<&str>,
) -> String {
    let mut text = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<movie>\n");
    for (tag, key) in [
        ("title", "title"),
        ("plot", "plot"),
        ("originaltitle", "ori_title"),
        ("premiered", "publish_date"),
        ("studio", "producer"),
        ("publisher", "publisher"),
        ("director", "director"),
        ("trailer", "preview_video"),
    ] {
        if let Some(value) = metadata.get(key).and_then(Value::as_str) {
            let prefix = if tag == "title"
                && output.identifier_in_title
                && !title_contains_identifier(value, identifier)
            {
                format!("{} ", escape(identifier))
            } else {
                String::new()
            };
            text += &format!("  <{tag}>{prefix}{}</{tag}>\n", escape(value));
        }
    }
    let identity = crate::identifier::parse_text(identifier);
    let dvd = metadata["dvdid"]
        .as_str()
        .or_else(|| identity.dvd_ids.first().map(String::as_str));
    let cid = metadata["cid"]
        .as_str()
        .or_else(|| identity.cids.first().map(String::as_str));
    if let Some(value) = dvd {
        text += &format!(
            "  <uniqueid type=\"num\" default=\"true\">{}</uniqueid>\n",
            escape(value)
        );
    }
    if let Some(value) = cid {
        text += &format!(
            "  <uniqueid type=\"cid\"{}>{}</uniqueid>\n",
            if dvd.is_none() {
                " default=\"true\""
            } else {
                ""
            },
            escape(value)
        );
    }
    if !output.omit_default_certification {
        text += "  <mpaa>NC-17</mpaa>\n";
    }
    if !output.omit_default_country {
        text += "  <country>日本</country>\n";
    }
    if let Some(series) = metadata["serial"].as_str() {
        text += &format!("  <set><name>{}</name></set>\n", escape(series));
    }
    if let Some(rating) = metadata["score"]
        .as_f64()
        .or_else(|| metadata["score"].as_str()?.parse().ok())
        .filter(|rating| rating.is_finite())
    {
        let rating = rating.clamp(0., 10.);
        if output.structured_ratings {
            let source = escape(rating_source.unwrap_or("ottertrove"));
            text += &format!(
                "  <ratings><rating name=\"{source}\" max=\"10\" default=\"true\"><value>{rating}</value></rating></ratings>\n"
            );
        } else {
            text += &format!("  <rating>{rating}</rating>\n");
        }
    }
    if let Some(duration) = metadata["duration"]
        .as_i64()
        .or_else(|| metadata["duration"].as_str()?.parse().ok())
    {
        text += &format!("  <runtime>{duration}</runtime>\n");
    }
    for field in ["genre", "actress"] {
        if let Some(values) = metadata[field].as_array() {
            for value in values {
                if let Some(s) = value.as_str() {
                    text += &if field == "genre" {
                        format!("  <genre>{}</genre>\n", escape(s))
                    } else {
                        let thumb = metadata["actress_pics"][s]
                            .as_str()
                            .map(|url| format!("<thumb>{}</thumb>", escape(url)))
                            .unwrap_or_default();
                        format!("  <actor><name>{}</name>{thumb}</actor>\n", escape(s))
                    };
                }
            }
        }
    }
    if let Some(tags) = metadata["output_tags"].as_array() {
        for tag in tags.iter().filter_map(Value::as_str) {
            text += &format!("  <tag>{}</tag>\n", escape(tag));
        }
    }
    text + "</movie>\n"
}
pub fn effective(media: &Media) -> Value {
    let mut result = media.metadata.0.clone();
    if let (Some(base), Some(overrides)) = (result.as_object_mut(), media.reviewed.0.as_object()) {
        for (k, v) in overrides {
            if k == "title"
                && base.get(k) != Some(v)
                && !base.contains_key("ori_title")
                && let Some(original) = base.get(k).cloned()
            {
                base.insert("ori_title".into(), original);
            }
            base.insert(k.clone(), v.clone());
        }
    }
    result
}
fn add_cover(candidates: &mut Vec<AssetCandidate>, value: &Value, source: Option<&str>) {
    if let Some(url) = value.as_str().filter(|s| !s.is_empty())
        && !candidates.iter().any(|item| item.url == url)
    {
        candidates.push(AssetCandidate {
            url: url.into(),
            source_id: source.map(String::from),
        });
    }
}

pub(crate) fn selected_covers(metadata: &Value, origins: &Value) -> Vec<AssetCandidate> {
    let mut candidates = Vec::new();
    for field in ["big_cover", "cover"] {
        add_cover(&mut candidates, &metadata[field], origins[field].as_str());
    }
    candidates
}
async fn art_candidates(
    app: &App,
    media: &Media,
    metadata: &Value,
) -> anyhow::Result<Vec<AssetCandidate>> {
    let mut candidates = selected_covers(metadata, &media.origins);
    let rows=sqlx::query("SELECT source,data FROM source_results WHERE media_id=? AND status='ok' ORDER BY updated_at DESC,source")
        .bind(&media.id).fetch_all(&app.db).await?;
    for row in rows {
        let value: Value = serde_json::from_str(row.get("data"))?;
        for field in ["big_cover", "cover"] {
            add_cover(
                &mut candidates,
                &value["data"][field],
                Some(row.get("source")),
            );
        }
    }
    candidates.truncate(20);
    Ok(candidates)
}
/// File evidence shared by real plans and filename-only previews.
pub(crate) struct LayoutFile<'a> {
    pub path: &'a str,
    pub kind: &'a str,
    pub disc: Option<i64>,
    pub rule: Option<&'a crate::suffix::SuffixRule>,
}

pub(crate) struct OutputLayout {
    pub media_targets: Vec<(usize, PathBuf)>,
    pub sidecars: Vec<Operation>,
    pub warnings: Vec<String>,
    pub conflicts: Vec<String>,
}

pub(crate) fn nfo_metadata(
    settings: &Settings,
    identifier: &str,
    mut metadata: Value,
    files: &[LayoutFile<'_>],
) -> anyhow::Result<Value> {
    let values = crate::naming::values(identifier, &metadata, settings);
    let rule = files
        .iter()
        .find(|f| f.kind == "video")
        .and_then(|f| f.rule);
    let genres = metadata["genre_norm"]
        .as_array()
        .or_else(|| metadata["genre"].as_array())
        .cloned()
        .unwrap_or_default();
    let mut genres = genres;
    for template in &settings.output.custom_genres {
        let value = json!(crate::naming::text(template, &values)?);
        if !genres.contains(&value) {
            genres.push(value);
        }
    }
    let mapped = rule.filter(|_| settings.suffix.write_nfo);
    metadata["genre"] = json!(crate::suffix::distinct(
        genres.iter().filter_map(Value::as_str).chain(
            mapped
                .into_iter()
                .flat_map(|r| r.genres.iter().map(String::as_str))
        )
    ));
    let tags = settings
        .output
        .custom_tags
        .iter()
        .map(|t| crate::naming::text(t, &values))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let reviewed_tags = metadata["output_tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    metadata["output_tags"] = json!(crate::suffix::distinct(
        reviewed_tags.chain(tags.iter().map(String::as_str)).chain(
            mapped
                .into_iter()
                .flat_map(|r| r.tags.iter().map(String::as_str))
        )
    ));
    if let Some(template) = &settings.output.nfo_title {
        metadata["title"] = json!(crate::naming::text(template, &values)?);
    }
    Ok(metadata)
}

/// Resolve names and sidecar contents without probing paths or persisting a plan.
pub(crate) fn output_layout(
    settings: &Settings,
    identifier: &str,
    metadata: Value,
    rating_source: Option<&str>,
    candidates: &[AssetCandidate],
    root: &Path,
    files: &[LayoutFile<'_>],
) -> anyhow::Result<OutputLayout> {
    if let Some(issue) = crate::scan::version_issue(files.iter().filter_map(|f| {
        (f.kind == "video" || f.rule.is_some()).then_some(f.rule.map(|r| r.standard.as_str()))
    })) {
        bail!(issue);
    }
    if let Some(issue) =
        crate::scan::sequence_issue(files.iter().filter(|f| f.kind == "video").map(|f| f.disc))
    {
        bail!(issue);
    }
    let rule = files
        .iter()
        .find(|f| f.kind == "video")
        .and_then(|f| f.rule);
    metadata["title"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("缺少影片标题，无法预览或生成整理输出")?;
    let values = crate::naming::values(identifier, &metadata, settings);
    let basename = crate::naming::path(
        settings
            .output
            .video
            .as_deref()
            .unwrap_or_else(|| settings.naming.rsplit(['/', '\\']).next().unwrap()),
        &values,
        false,
    )?
    .to_string_lossy()
    .to_string();
    let basename = if settings.suffix.keep
        && let Some(rule) = rule
    {
        format!("{basename}{}", rule.standard)
    } else {
        basename
    };
    let inplace_video = files
        .iter()
        .filter(|f| f.kind == "video")
        .map(|f| f.path)
        .min()
        .context("没有关联视频")?;
    let inplace_stem = crate::suffix::stem(Path::new(inplace_video));
    let destination = if settings.mode == "metadata_only" {
        let parent = Path::new(inplace_video).parent().context("源目录无效")?;
        ensure!(
            files
                .iter()
                .all(|f| Path::new(f.path).parent() == Some(parent)),
            "原地整理要求文件位于同一目录"
        );
        parent.to_owned()
    } else {
        root.join(crate::naming::path(&settings.naming, &values, true)?)
    };
    let mut operations = Vec::new();
    let mut conflicts = Vec::new();
    let mut warnings = Vec::new();
    let mut media_targets = Vec::with_capacity(files.len());
    let videos = files.iter().filter(|f| f.kind == "video").count();
    let plex_multipart = videos > 1 && settings.output.optimize_plex_multipart;
    if plex_multipart {
        let formats: std::collections::HashSet<_> = files
            .iter()
            .filter(|f| f.kind == "video")
            .filter_map(|f| Path::new(f.path).extension()?.to_str())
            .map(str::to_ascii_lowercase)
            .collect();
        if formats.len() > 1 {
            warnings.push("Plex 要求各分盘使用同一文件格式。此计划保留原格式。".into());
        }
        if videos > 8 {
            warnings.push("Plex 最多支持 8 个分盘合为一个播放条目。此计划保留全部分盘。".into());
        }
        if settings.nfo {
            warnings
                .push("Plex NFO Movie 不支持将多个分盘作为一部电影导入。此计划保留各分盘。".into());
        }
        if settings.mode == "metadata_only" {
            warnings.push("原地整理保留视频和字幕的文件名，未应用 Plex 分盘命名。".into());
        }
    }
    let mut index = 0;
    let mut video_paths = Vec::with_capacity(videos);
    let mut order: Vec<_> = (0..files.len()).collect();
    order.sort_by_key(|&i| (files[i].disc, files[i].path));
    // Pair by the video's actual stem first, so language/disposition tails keep their spelling.
    let paired: Vec<_> = order
        .iter()
        .map(|&i| &files[i])
        .filter(|f| f.kind == "video")
        .enumerate()
        .map(|(i, f)| {
            let disc = if videos > 1 {
                Some(i as i64 + 1)
            } else {
                rule.and(f.disc)
            };
            VideoPart {
                stem: crate::suffix::stem(Path::new(f.path)),
                source_disc: f.disc,
                output_disc: disc,
            }
        })
        .collect();
    let matcher = crate::suffix::Matcher::new(&settings.suffix);
    for i in order {
        let file = &files[i];
        let src = Path::new(file.path);
        let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("bin");
        if settings.mode == "metadata_only" {
            if file.kind == "video" {
                video_paths.push(src.to_owned());
            }
            media_targets.push((i, src.to_owned()));
            continue;
        }
        let target_name = if file.kind == "video" {
            index += 1;
            format!(
                "{basename}{}.{ext}",
                disc_suffix(paired[index - 1].output_disc, plex_multipart)
            )
        } else {
            subtitle_name(
                src,
                &basename,
                identifier,
                &paired,
                &matcher,
                plex_multipart,
            )?
        };
        let target = destination.join(target_name);
        if file.kind == "video" {
            video_paths.push(target.clone());
        }
        media_targets.push((i, target));
    }
    if settings.nfo {
        let mut metadata = nfo_metadata(settings, identifier, metadata.clone(), files)?;
        crate::nfo_mappings::map_output(settings, &mut metadata)?;
        let content = render_nfo(identifier, &metadata, &settings.output, rating_source);
        let nfo_path = if settings.output.video_named_nfo
            && let [video] = video_paths.as_slice()
        {
            video.with_extension("nfo")
        } else {
            destination.join(crate::naming::filename(
                if settings.mode == "metadata_only" && settings.output.nfo == "movie" {
                    inplace_stem
                } else {
                    &settings.output.nfo
                },
                &values,
                "nfo",
            )?)
        };
        let hash = hex::encode(Sha256::digest(content.as_bytes()));
        operations.push(Operation {
            source: None,
            target: nfo_path.to_string_lossy().into(),
            kind: "nfo".into(),
            size: content.len() as u64,
            modified: None,
            digest: Some(hash),
            content: Some(content),
            url: None,
            source_id: None,
            candidates: Vec::new(),
            optional: false,
        });
    }
    for (enabled, name, kind) in [
        (settings.fanart, settings.output.fanart.as_str(), "fanart"),
        (settings.poster, settings.output.poster.as_str(), "poster"),
    ] {
        if enabled {
            if let Some(candidate) = candidates.first() {
                let output_name =
                    if settings.mode == "metadata_only" && ["fanart", "poster"].contains(&name) {
                        format!("{inplace_stem}-{name}")
                    } else {
                        name.to_string()
                    };
                operations.push(Operation {
                    source: None,
                    target: destination
                        .join(crate::naming::filename(&output_name, &values, "jpg")?)
                        .to_string_lossy()
                        .into(),
                    kind: kind.into(),
                    size: 0,
                    modified: None,
                    digest: None,
                    content: None,
                    url: Some(candidate.url.clone()),
                    source_id: candidate.source_id.clone(),
                    candidates: candidates.to_vec(),
                    optional: !settings.output.art_required,
                });
            } else {
                let message =
                    format!("缺少封面地址，无法生成 {name}；可关闭对应输出后重新生成计划");
                if settings.output.art_required {
                    conflicts.push(message);
                } else {
                    warnings.push(message);
                }
            }
        }
    }
    if settings.extra_fanart
        && let Some(pictures) = metadata["preview_pics"].as_array()
    {
        for (i, url) in pictures
            .iter()
            .filter_map(Value::as_str)
            .take(100)
            .enumerate()
        {
            operations.push(Operation {
                source: None,
                target: destination
                    .join("extrafanart")
                    .join(
                        if settings.output.emby_extra_fanart && settings.mode != "metadata_only" {
                            format!("fanart{}.jpg", i + 1)
                        } else {
                            format!("extrafanart{}.jpg", i + 1)
                        },
                    )
                    .to_string_lossy()
                    .into(),
                kind: "extra_fanart".into(),
                size: 0,
                modified: None,
                digest: None,
                content: None,
                url: Some(url.into()),
                source_id: None,
                candidates: Vec::new(),
                optional: !settings.output.art_required,
            });
        }
    }
    // Plan all aliases before checking collisions or reserving paths. A primary
    // sidecar can already have the first video's name (especially in-place).
    // These options apply to every video file, including a movie without discs.
    if videos > 0 {
        for (enabled, kind, extension) in [
            (settings.output.multipart_nfo, "nfo", "nfo"),
            (settings.output.multipart_poster, "poster", "jpg"),
        ] {
            if !enabled {
                continue;
            }
            let Some(primary) = operations.iter().find(|op| op.kind == kind).cloned() else {
                continue;
            };
            for video in &video_paths {
                let target = video
                    .with_extension(extension)
                    .to_string_lossy()
                    .into_owned();
                if target == primary.target
                    || (cfg!(windows) && target.eq_ignore_ascii_case(&primary.target))
                {
                    continue;
                }
                let mut alias = primary.clone();
                alias.target = target;
                if kind == "poster" {
                    alias.kind = "poster_copy".into();
                    alias.url = None;
                    alias.source_id = None;
                    alias.candidates.clear();
                }
                operations.push(alias);
            }
        }
    }
    let mut targets = std::collections::HashSet::new();
    for path in media_targets
        .iter()
        .filter(|_| settings.mode != "metadata_only")
        .map(|(_, p)| p.as_path())
        .chain(operations.iter().map(|op| Path::new(&op.target)))
    {
        let target = path.to_string_lossy();
        if target.encode_utf16().count() > settings.output.max_path_characters
            || target.len() > settings.output.max_path_bytes
        {
            conflicts.push(format!("目标路径超出长度预算: {}", path.display()));
        }
        if !targets.insert(target.to_lowercase()) {
            conflicts.push(format!("计划中存在重名目标: {}", path.display()));
        }
    }
    Ok(OutputLayout {
        media_targets,
        sidecars: operations,
        warnings,
        conflicts,
    })
}

pub async fn create(app: &App, media_id: &str) -> anyhow::Result<Plan> {
    create_plan(app, media_id, false, None).await
}

pub async fn preview(app: &App, media_id: &str) -> anyhow::Result<Plan> {
    create_plan(app, media_id, true, None).await
}

const PLAN_FORMAT_VERSION: u32 = 4;

async fn create_plan(
    app: &App,
    media_id: &str,
    defer_digest: bool,
    plan_id: Option<&str>,
) -> anyhow::Result<Plan> {
    ensure!(
        !crate::catalog::scrape_pending(&app.db, media_id).await?,
        "此条目尚未完成刮削"
    );
    let _guard = app.executions.lock(media_id).await;
    if let Some(plan_id) = plan_id
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM plans WHERE id=? AND media_id=?)",
        )
        .bind(plan_id)
        .bind(media_id)
        .fetch_one(&app.db)
        .await?
    {
        return load(&app.db, plan_id).await;
    }
    let media = db::media(&app.db, media_id).await?;
    ensure!(
        !crate::catalog::scrape_pending(&app.db, media_id).await?,
        "此条目尚未完成刮削"
    );
    let library = crate::workflow::active_work(&app.db, &media.library_id)
        .await
        .map_err(|e| anyhow::anyhow!(e.1))?;
    if app.external.restricted() {
        check_root(Path::new(&library.root))?;
    }
    let (revision, settings) = db::settings(&app.db).await?;
    let files: Vec<_> = db::files(&app.db, media_id)
        .await?
        .into_iter()
        .filter(|f| f.presence != "excluded")
        .collect();
    ensure!(
        media.grouping_state == "ready",
        "文件分组尚待审阅，请先修复标识或分片"
    );
    ensure!(
        files.iter().all(|f| f.presence == "present"),
        "关联文件缺失，请先重新扫描或修复分组"
    );
    let matcher = crate::suffix::Matcher::new(&settings.suffix);
    let layout_files: Vec<_> = files
        .iter()
        .map(|f| LayoutFile {
            path: &f.path,
            kind: &f.kind,
            disc: crate::scan::file_disc(f, &matcher),
            rule: crate::scan::file_rule(f, &matcher),
        })
        .collect();
    let metadata = effective(&media);
    let candidates = art_candidates(app, &media, &metadata).await?;
    let rating_source = if media.reviewed.get("score").is_some() {
        None
    } else {
        media.origins["score"].as_str()
    };
    let destination = if settings.mode == "metadata_only" {
        None
    } else {
        let default = crate::workflow::default_library(&app.db)
            .await
            .map_err(|e| anyhow::anyhow!(e.1))?;
        let routing_metadata = nfo_metadata(
            &settings,
            &media.identifier,
            metadata.clone(),
            &layout_files,
        )?;
        let mut target =
            crate::workflow::destination(&settings, &routing_metadata, default.as_ref())
                .context("请设置默认媒体库或配置能匹配此影片的输出规则")?;
        if app.external.restricted() {
            policy::output(app, &target.root).await?;
        }
        let (root, exists) = crate::workflow::check_output(app, &target.root)
            .await
            .map_err(|e| anyhow::anyhow!("输出目录不可用：{}", e.1))?;
        ensure!(
            root == Path::new(&target.root),
            "输出目录解析结果已变化，请重新核对设置"
        );
        ensure!(target.rule_name.is_some() || exists, "默认媒体库不可访问");
        target.root = root.to_string_lossy().into_owned();
        let values = crate::naming::values(&media.identifier, &metadata, &settings);
        target.directory = root
            .join(crate::naming::path(&settings.naming, &values, true)?)
            .to_string_lossy()
            .into_owned();
        Some(target)
    };
    let OutputLayout {
        media_targets,
        sidecars,
        warnings,
        mut conflicts,
    } = output_layout(
        &settings,
        &media.identifier,
        metadata,
        rating_source,
        &candidates,
        Path::new(
            destination
                .as_ref()
                .map_or(library.root.as_str(), |target| target.root.as_str()),
        ),
        &layout_files,
    )?;
    let mut operations = Vec::new();
    let mut inputs = Vec::new();
    for (index, target) in media_targets {
        let file = &files[index];
        let src = PathBuf::from(&file.path);
        let library = library.clone();
        let modified = file.modified.clone();
        let size = file.size as u64;
        let skip_source_verification = settings.skip_source_verification;
        let hash = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<String>> {
            source_authorized(&library, &src)?;
            if !skip_source_verification {
                check_fingerprint(&src, size, &modified)?;
            }
            if defer_digest || skip_source_verification {
                Ok(None)
            } else {
                Ok(Some(digest(&src)?))
            }
        })
        .await??;
        if settings.mode == "metadata_only" {
            inputs.push(InputFile {
                path: file.path.clone(),
                size: file.size as u64,
                modified: file.modified.clone(),
                digest: hash,
            });
        } else {
            operations.push(Operation {
                source: Some(file.path.clone()),
                target: target.to_string_lossy().into_owned(),
                kind: "media".into(),
                size: file.size as u64,
                modified: Some(file.modified.clone()),
                digest: hash,
                content: None,
                url: None,
                source_id: None,
                candidates: Vec::new(),
                optional: false,
            });
        }
    }
    operations.extend(sidecars);
    let targets = operations
        .iter()
        .map(|op| op.target.clone())
        .collect::<Vec<_>>();
    conflicts.extend(
        tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<String>> {
            let mut conflicts = Vec::new();
            for target in targets {
                if Path::new(&target)
                    .try_exists()
                    .with_context(|| format!("无法检查目标文件：{target}"))?
                {
                    conflicts.push(format!("目标已存在: {target}"));
                }
            }
            Ok(conflicts)
        })
        .await??,
    );
    let required_bytes = operations.iter().map(|op| op.size).sum();
    let native_move_evidence: BTreeMap<usize, Identity> = if defer_digest
        && settings.mode == "move"
        && !settings.skip_source_verification
    {
        operations
            .iter()
            .enumerate()
            .filter_map(|(index, op)| native_move::candidate(op).map(|identity| (index, identity)))
            .collect()
    } else {
        BTreeMap::new()
    };
    let native_move_targets = native_move_evidence
        .keys()
        .map(|index| operations[*index].target.clone())
        .collect();
    let output_anchor = destination
        .as_ref()
        .map(|target| {
            output_anchor(Path::new(&target.root)).map(|p| p.to_string_lossy().into_owned())
        })
        .transpose()?;
    let plan = Plan {
        format_version: PLAN_FORMAT_VERSION,
        id: plan_id.map_or_else(id, str::to_owned),
        media_id: media.id,
        media_revision: media.revision,
        config_revision: revision,
        status: "draft".into(),
        mode: settings.mode.clone(),
        operations,
        conflicts,
        required_bytes,
        native_move_targets,
        inputs,
        warnings,
        destination,
        output_anchor,
    };
    if app.external.restricted() {
        policy::plan(app, &plan).await?;
    }
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let (current, removed): (i64, bool) =
        sqlx::query_as("SELECT revision,queue_removal IS NOT NULL FROM media WHERE id=?")
            .bind(media_id)
            .fetch_one(&mut *tx)
            .await?;
    ensure!(!removed, "条目已移出整理队列，请重新扫描工作目录");
    ensure!(
        current == plan.media_revision,
        "生成计划期间条目已变化，请重新生成"
    );
    let config: i64 = sqlx::query_scalar("SELECT revision FROM settings WHERE id=1")
        .fetch_one(&mut *tx)
        .await?;
    ensure!(
        config == plan.config_revision,
        "生成计划期间输出设置已变化，请重新生成"
    );
    let mut value = serde_json::to_value(&plan)?;
    if !native_move_evidence.is_empty() {
        value["native_move_evidence"] = serde_json::to_value(native_move_evidence)?;
    }
    sqlx::query("INSERT INTO plans(id,media_id,media_revision,config_revision,status,value,config) VALUES(?,?,?,?,?,?,?)").bind(&plan.id).bind(&plan.media_id).bind(plan.media_revision).bind(revision).bind("draft").bind(value.to_string()).bind(encode_snapshot(&settings)?).execute(&mut *tx).await?;
    db::event(
        &mut tx,
        None,
        "plan.created",
        json!({"plan_id":plan.id,"media_id":media_id}),
    )
    .await?;
    tx.commit().await?;
    Ok(plan)
}
pub async fn load(db: &sqlx::SqlitePool, id: &str) -> anyhow::Result<Plan> {
    let row = sqlx::query("SELECT value,status FROM plans WHERE id=?")
        .bind(id)
        .fetch_one(db)
        .await?;
    let mut plan: Plan = serde_json::from_str(row.get("value"))?;
    ensure!(
        plan.format_version == PLAN_FORMAT_VERSION,
        "不支持的计划格式版本"
    );
    plan.status = row.get("status");
    Ok(plan)
}
pub async fn validate(app: &App, plan: &Plan, require_source: bool) -> anyhow::Result<Library> {
    if app.external.restricted() {
        policy::plan(app, plan).await?;
    }
    let media = db::media(&app.db, &plan.media_id).await?;
    let (revision, _) = db::settings(&app.db).await?;
    ensure!(
        media.revision == plan.media_revision
            && (matches!(plan.status.as_str(), "executing" | "needs_attention")
                || revision == plan.config_revision),
        "计划已失效，请重新生成"
    );
    ensure!(plan.conflicts.is_empty(), "计划存在冲突");
    let library = db::library(&app.db, &media.library_id).await?;
    let skip_source_verification =
        require_source && snapshot(&app.db, plan).await?.skip_source_verification;
    if require_source {
        for input in &plan.inputs {
            let source = PathBuf::from(&input.path);
            source_authorized(&library, &source)?;
            if !skip_source_verification {
                check_fingerprint(&source, input.size, &input.modified)?;
                if let Some(expected) = &input.digest {
                    ensure!(
                        tokio::task::spawn_blocking(move || digest(&source)).await?? == *expected,
                        "原地整理输入内容已变化"
                    );
                }
            }
        }
    }
    for op in &plan.operations {
        target_authorized(&library, plan, Path::new(&op.target))?;
        if let Some(source) = &op.source {
            source_authorized(&library, Path::new(source))?;
            if require_source && !skip_source_verification {
                let source = PathBuf::from(source);
                check_fingerprint(
                    &source,
                    op.size,
                    op.modified.as_deref().context("缺少文件快照")?,
                )?;
                if let Some(expected) = &op.digest {
                    ensure!(
                        tokio::task::spawn_blocking(move || digest(&source)).await?? == *expected,
                        "源文件内容已变化"
                    );
                }
            }
        }
    }
    Ok(library)
}

pub async fn snapshot(db: &sqlx::SqlitePool, plan: &Plan) -> anyhow::Result<Settings> {
    let config: String = sqlx::query_scalar("SELECT config FROM plans WHERE id=?")
        .bind(&plan.id)
        .fetch_one(db)
        .await?;
    decode_snapshot(&config)
}

async fn reserve(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>, plan: &Plan) -> anyhow::Result<()> {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM plans WHERE media_id=? AND id!=? AND status IN ('confirmed','executing','needs_attention')")
        .bind(&plan.media_id).bind(&plan.id).fetch_one(&mut **tx).await?;
    ensure!(count == 0, "该条目已有未完成计划，请先作废或接续");
    for op in &plan.operations {
        let key = op.target.to_lowercase();
        sqlx::query("INSERT INTO path_reservations(path_key,plan_id,target) VALUES(?,?,?) ON CONFLICT(path_key) DO NOTHING")
            .bind(&key).bind(&plan.id).bind(&op.target).execute(&mut **tx).await?;
        let owner: String =
            sqlx::query_scalar("SELECT plan_id FROM path_reservations WHERE path_key=?")
                .bind(key)
                .fetch_one(&mut **tx)
                .await?;
        ensure!(
            owner == plan.id,
            "目标路径已经被其他计划预留: {}",
            op.target
        );
    }
    Ok(())
}

pub async fn confirm(app: &App, id: &str) -> anyhow::Result<Plan> {
    let initial = load(&app.db, id).await?;
    ensure!(
        !crate::catalog::scrape_pending(&app.db, &initial.media_id).await?,
        "此条目尚未完成刮削"
    );
    let _guard = app.executions.lock(&initial.media_id).await;
    let mut plan = load(&app.db, id).await?;
    ensure!(plan.status == "draft", "仅草稿计划可以确认");
    ensure!(
        !crate::catalog::scrape_pending(&app.db, &plan.media_id).await?,
        "此条目尚未完成刮削"
    );
    snapshot(&app.db, &plan).await?;
    validate(app, &plan, true).await?;
    for op in &plan.operations {
        ensure!(!Path::new(&op.target).try_exists()?, "目标文件已经存在");
    }
    let native_bytes: u64 = plan
        .operations
        .iter()
        .filter(|op| {
            plan.native_move_targets.contains(&op.target) && native_move::candidate(op).is_some()
        })
        .map(|op| op.size)
        .sum();
    let budget = plan
        .required_bytes
        .saturating_sub(native_bytes)
        .checked_add(
            plan.operations.iter().filter(|op| op.url.is_some()).count() as u64 * 64 * 1024 * 1024,
        )
        .context("计划空间预算溢出")?;
    let budget_root = if plan.mode == "metadata_only" {
        Path::new(&plan.operations.first().context("计划没有输出")?.target)
            .parent()
            .context("目标缺少目录")?
    } else {
        let destination = plan.destination.as_ref().context("整理计划缺少输出目录")?;
        output_anchor(Path::new(&destination.root))?
    };
    ensure!(
        fs2::available_space(budget_root)? >= budget,
        "输出目录可用空间不足"
    );
    // Expensive file verification is complete. CAS is repeated in a short transaction.
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let revision: i64 = sqlx::query_scalar("SELECT revision FROM media WHERE id=?")
        .bind(&plan.media_id)
        .fetch_one(&mut *tx)
        .await?;
    let config_revision: i64 = sqlx::query_scalar("SELECT revision FROM settings WHERE id=1")
        .fetch_one(&mut *tx)
        .await?;
    ensure!(
        revision == plan.media_revision && config_revision == plan.config_revision,
        "计划已过期，请重新生成"
    );
    reserve(&mut tx, &plan).await?;
    let changed = sqlx::query("UPDATE plans SET status='confirmed' WHERE id=? AND status='draft'")
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    ensure!(changed == 1, "计划状态已变化");
    db::event(&mut tx, None, "plan.confirmed", json!({"plan_id":id})).await?;
    tx.commit().await?;
    plan.status = "confirmed".into();
    Ok(plan)
}

pub async fn abandon(app: &App, id: &str) -> anyhow::Result<Plan> {
    abandon_plan(app, id, None).await
}

pub(crate) async fn check_reset_boundary(
    conn: &mut sqlx::SqliteConnection,
    id: &str,
) -> anyhow::Result<()> {
    let published: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM operations WHERE plan_id=? AND status NOT IN ('preparing','prepared','skipped'))",
    ).bind(id).fetch_one(conn).await?;
    ensure!(!published, "文件已开始写入目标位置，请继续原任务核对。");
    Ok(())
}

pub(crate) async fn reset(app: &App, job: &Job, id: &str, preview: bool) -> anyhow::Result<Value> {
    let plan = abandon_plan(app, id, Some(job)).await?;
    if !preview {
        return Ok(json!({"media_id":plan.media_id}));
    }
    if let Err(error) = crate::scheduler::step(
        app,
        job,
        FILE_PROGRESS,
        "running",
        json!({"phase":"reset_preview"}),
    )
    .await
    {
        tracing::warn!(%error, "could not report reset progress");
    }
    match create_plan(app, &plan.media_id, true, Some(&job.id)).await {
        Ok(preview) => Ok(json!({"media_id":plan.media_id,"preview_plan_id":preview.id})),
        Err(error) => Ok(
            json!({"media_id":plan.media_id,"warnings":[format!("整理已重置，生成预览失败：{error}")]}),
        ),
    }
}

async fn abandon_plan(app: &App, id: &str, job: Option<&Job>) -> anyhow::Result<Plan> {
    let initial = load(&app.db, id).await?;
    let _guard = app.executions.lock(&initial.media_id).await;
    let mut plan = load(&app.db, id).await?;
    if app.external.restricted() {
        policy::plan(app, &plan).await?;
    }
    if plan.status == "abandoned" {
        return Ok(plan);
    }
    ensure!(
        matches!(
            plan.status.as_str(),
            "draft" | "confirmed" | "needs_attention"
        ),
        "此计划不能作废"
    );
    let rows = sqlx::query_as::<_, StagingEntry>(
        "SELECT position,status,digest,detail->'$.native_move' AS native_move FROM operations WHERE plan_id=?",
    )
    .bind(id)
    .fetch_all(&app.db)
    .await?;
    ensure!(
        rows.iter()
            .all(|row| matches!(row.status.as_str(), "preparing" | "prepared" | "skipped")),
        "文件已开始写入目标位置，请继续原任务核对。"
    );
    if !rows.is_empty() {
        let media = db::media(&app.db, &plan.media_id).await?;
        let library = db::library(&app.db, &media.library_id).await?;
        let local = !app.external.restricted();
        let skip_source_verification = snapshot(&app.db, &plan).await?.skip_source_verification;
        discard_prepared(
            app,
            job,
            &plan,
            &library,
            local,
            skip_source_verification,
            rows,
        )
        .await?;
    }
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("UPDATE jobs SET status='cancelled',cancel_requested=1,updated_at=unixepoch() WHERE kind='organize' AND json_extract(payload,'$.plan_id')=? AND status IN ('queued','running','needs_attention')")
        .bind(id).execute(&mut *tx).await?;
    sqlx::query("UPDATE plans SET status='abandoned' WHERE id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM path_reservations WHERE plan_id=?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    db::event(&mut tx, None, "plan.abandoned", json!({"plan_id":id})).await?;
    tx.commit().await?;
    plan.status = "abandoned".into();
    Ok(plan)
}

#[derive(sqlx::FromRow)]
struct StagingEntry {
    position: i64,
    status: String,
    digest: Option<String>,
    native_move: Option<sqlx::types::Json<Identity>>,
}

async fn discard_prepared(
    app: &App,
    job: Option<&Job>,
    plan: &Plan,
    library: &Library,
    local: bool,
    skip_source_verification: bool,
    rows: Vec<StagingEntry>,
) -> anyhow::Result<()> {
    let mut verified = Vec::new();
    // Verify every temporary file and its source before removing any of them.
    let total = rows.len();
    for (completed, row) in rows.into_iter().enumerate() {
        let index = usize::try_from(row.position)?;
        let op = plan.operations.get(index).context("整理记录与计划不符")?;
        let progress = FileProgress {
            phase: "reset_verify",
            completed,
            total,
            path: Path::new(&op.target),
            size: if op.source.is_some() {
                op.size.saturating_mul(2)
            } else {
                op.size
            },
        };
        let plan = plan.clone();
        let library = library.clone();
        let identity = row.native_move.as_ref().map(|e| e.0);
        let work = move |counter: Option<Arc<AtomicU64>>| -> anyhow::Result<_> {
            verify_staging(
                &plan,
                &library,
                local,
                skip_source_verification,
                index,
                &row,
                counter.as_deref(),
            )
        };
        let verified_file = match job {
            Some(job) => {
                progress
                    .read(app, job, move |counter| work(Some(counter)))
                    .await?
            }
            None => tokio::task::spawn_blocking(move || work(None)).await??,
        };
        if let Some(file) = verified_file {
            verified.push((index, file, identity));
        }
    }
    let total = verified.len();
    for (completed, (index, (stage, size, modified), identity)) in verified.into_iter().enumerate()
    {
        if let Some(job) = job {
            FileProgress {
                phase: "reset_cleanup",
                completed,
                total,
                path: Path::new(&plan.operations[index].target),
                size,
            }
            .report(app, job, None)
            .await;
        }
        let plan = plan.clone();
        let library = library.clone();
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            target_authorized(&library, &plan, &stage)?;
            if let Some(identity) = identity {
                let op = &plan.operations[index];
                let source = Path::new(op.source.as_deref().context("移动日志缺少源文件")?);
                source_authorized(&library, source)?;
                identity.verify(op, source)?;
                identity.verify(op, &stage)?;
                fs::remove_file(&stage)?;
            } else {
                check_fingerprint(&stage, size, &modified)?;
                fs::remove_file(&stage)?;
            }
            sync_parent(&stage)?;
            Ok(())
        })
        .await??;
    }
    Ok(())
}

fn verify_staging(
    plan: &Plan,
    library: &Library,
    local: bool,
    skip_source_verification: bool,
    index: usize,
    row: &StagingEntry,
    counter: Option<&AtomicU64>,
) -> anyhow::Result<Option<(PathBuf, u64, String)>> {
    let op = &plan.operations[index];
    let stage = staging(plan, index)?;
    let meta = match fs::symlink_metadata(&stage) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        local
            && (row.status == "prepared" || row.native_move.is_some() && row.status == "preparing")
            && meta.is_file()
            && !is_reparse(&meta),
        "暂存文件无法确认归属，请继续原任务"
    );
    target_authorized(library, plan, &stage)?;
    ensure!(
        !Path::new(&op.target).try_exists()?,
        "目标位置已有文件，请继续原任务"
    );
    if let Some(identity) = &row.native_move {
        let source = Path::new(op.source.as_deref().context("移动日志缺少源文件")?);
        source_authorized(library, source)?;
        identity.verify(op, source)?;
        identity.verify(op, &stage)?;
        return Ok(Some((stage, meta.len(), modified_time(&meta)?)));
    }
    let expected = row.digest.as_deref().context("缺少暂存文件校验值")?;
    let update = |n| {
        if let Some(bytes) = counter {
            bytes.fetch_add(n, Ordering::Relaxed);
        }
    };
    ensure!(
        digest_with_progress(&stage, update)? == expected,
        "暂存文件已变化，请继续原任务"
    );
    if let Some(source) = &op.source {
        let source = Path::new(source);
        source_authorized(library, source)?;
        if !skip_source_verification {
            check_fingerprint(
                source,
                op.size,
                op.modified.as_deref().context("缺少源文件快照")?,
            )?;
            ensure!(
                digest_with_progress(source, update)? == expected,
                "源文件已变化，请继续原任务"
            );
        }
    }
    Ok(Some((stage, meta.len(), modified_time(&meta)?)))
}
fn sync_parent(path: &Path) -> anyhow::Result<()> {
    #[cfg(unix)]
    File::open(path.parent().context("缺少父目录")?)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
fn disc_suffix(disc: Option<i64>, plex: bool) -> String {
    match disc {
        Some(n) if plex => format!(" - cd{n}"),
        Some(n) => format!("-CD{n}"),
        None => String::new(),
    }
}

struct VideoPart<'a> {
    stem: &'a str,
    source_disc: Option<i64>,
    output_disc: Option<i64>,
}

fn subtitle_name(
    path: &Path,
    basename: &str,
    identifier: &str,
    paired: &[VideoPart<'_>],
    matcher: &crate::suffix::Matcher,
    plex_multipart: bool,
) -> anyhow::Result<String> {
    let stem = path
        .file_stem()
        .context("字幕文件名无效")?
        .to_string_lossy();
    let sub_base = crate::suffix::subtitle_base(&stem);
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("srt");
    let parsed = matcher.parse(sub_base);
    let matching = paired
        .iter()
        .find(|v| v.stem.eq_ignore_ascii_case(sub_base));
    let output_disc = |disc: Option<i64>| {
        if plex_multipart && disc.is_some() {
            paired
                .iter()
                .find(|v| v.source_disc == disc)
                .and_then(|v| v.output_disc)
                .or(disc)
        } else {
            disc
        }
    };
    let plex_disc_match = plex_multipart
        && parsed
            .disc
            .is_some_and(|disc| paired.iter().any(|v| v.source_disc == Some(disc)));
    if matching.is_some()
        || plex_disc_match
        || parsed.rule.is_some()
        || sub_base.eq_ignore_ascii_case(identifier)
    {
        let disc = matching.map(|v| v.output_disc).unwrap_or_else(|| {
            if paired.len() > 1 {
                output_disc(parsed.disc)
            } else {
                paired.first().and_then(|p| p.output_disc)
            }
        });
        let tail = &stem[sub_base.len()..];
        return Ok(format!(
            "{basename}{}{tail}.{ext}",
            disc_suffix(disc, plex_multipart)
        ));
    }
    let re = regex::Regex::new(r"(?i)(?:[-_. ](?:cd|part))([0-9]+)")?;
    let disc = re
        .captures(&stem)
        .map(|c| c[1].parse::<i64>())
        .transpose()?;
    let suffix = stem.to_lowercase().replace(&identifier.to_lowercase(), "");
    let suffix = re.replace_all(&suffix, "");
    let suffix = suffix.trim_matches(['.', '_', '-', ' ']);
    let suffix = if suffix.is_empty() {
        String::new()
    } else {
        format!(".{}", clean_name(suffix))
    };
    let disc = disc_suffix(
        output_disc(disc.filter(|_| paired.len() > 1)),
        plex_multipart,
    );
    Ok(format!("{basename}{disc}{suffix}.{ext}"))
}
fn publish(source: &Path, target: &Path) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let src: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
        let dst: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
        // No MOVEFILE_REPLACE_EXISTING: publishing cannot overwrite a raced target.
        if unsafe {
            windows_sys::Win32::Storage::FileSystem::MoveFileExW(src.as_ptr(), dst.as_ptr(), 8)
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let src = std::ffi::CString::new(source.as_os_str().as_bytes())?;
        let dst = std::ffi::CString::new(target.as_os_str().as_bytes())?;
        if unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                src.as_ptr(),
                libc::AT_FDCWD,
                dst.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } != 0
        {
            let error = std::io::Error::last_os_error();
            if !matches!(
                error.raw_os_error(),
                Some(libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP)
            ) {
                return Err(error.into());
            }
            ensure!(!target.try_exists()?, "目标位置已有文件，请继续原任务");
            fs::rename(source, target)?;
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        ensure!(!target.try_exists()?, "目标位置已有文件，请继续原任务");
        fs::rename(source, target)?;
    }
    sync_parent(target)?;
    Ok(())
}

fn reconcile_publish(
    plan: &Plan,
    index: usize,
    library: &Library,
    target: &Path,
) -> anyhow::Result<()> {
    let stage = staging(plan, index)?;
    target_authorized(library, plan, &stage)?;
    match fs::symlink_metadata(&stage) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
        Ok(stage_meta) => {
            // A plan created by the previous release could have published a
            // hard-link and left both names behind. Reconcile that legacy
            // journal without creating any new hard links.
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let dest = fs::symlink_metadata(target)?;
                ensure!(
                    stage_meta.is_file()
                        && dest.is_file()
                        && stage_meta.ino() != 0
                        && stage_meta.ino() == dest.ino()
                        && stage_meta.dev() == dest.dev(),
                    "目标与暂存文件不属于同一文件，需人工核对"
                );
                sync_parent(target)?;
                fs::remove_file(&stage)?;
            }
            #[cfg(not(unix))]
            {
                let _ = stage_meta;
                bail!("目标和暂存文件同时存在，需人工核对");
            }
        }
    }
    sync_parent(target)
}
async fn operation(
    app: &App,
    plan: &Plan,
    index: usize,
    status: &str,
    hash: Option<&str>,
) -> anyhow::Result<()> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("INSERT INTO operations(plan_id,position,status,digest) VALUES(?,?,?,?) ON CONFLICT(plan_id,position) DO UPDATE SET status=excluded.status,digest=coalesce(excluded.digest,operations.digest)").bind(&plan.id).bind(index as i64).bind(status).bind(hash).execute(&mut *tx).await?;
    db::event(
        &mut tx,
        None,
        "plan.progress",
        json!({"plan_id":plan.id,"operation":index,"status":status}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}
fn checkpoint(_point: &str) {
    #[cfg(feature = "fault-injection")]
    if std::env::var("OTTERTROVE_TEST_CRASH_AFTER").as_deref() == Ok(_point) {
        std::process::exit(86);
    }
}
fn staging(plan: &Plan, index: usize) -> anyhow::Result<PathBuf> {
    let target = Path::new(&plan.operations[index].target);
    let parent = target.parent().context("目标目录无效")?;
    Ok(parent.join(format!(".ottertrove-{}-{index}.part", plan.id)))
}
pub(crate) const CANCELLED: &str = "整理已取消，文件操作已停止。";

async fn check_cancel(app: &App, job: &str) -> anyhow::Result<()> {
    ensure!(!db::cancelled(&app.db, job).await?, "{CANCELLED}");
    Ok(())
}
const FILE_PROGRESS: &str = "organize:files";

struct FileProgress<'a> {
    phase: &'static str,
    completed: usize,
    total: usize,
    path: &'a Path,
    size: u64,
}

impl FileProgress<'_> {
    fn detail(&self, bytes: Option<u64>) -> Value {
        json!({
            "phase": self.phase, "completed": self.completed, "total": self.total,
            "file": self.path.file_name().map(|name| name.to_string_lossy()),
            "bytes": bytes, "size": self.size
        })
    }

    async fn report(&self, app: &App, job: &Job, bytes: Option<u64>) {
        let detail = self.detail(bytes);
        if let Err(error) = crate::scheduler::step(app, job, FILE_PROGRESS, "running", detail).await
        {
            tracing::warn!(%error, "could not report organize progress");
        }
    }

    async fn verify(&self, app: &App, job: &Job, path: PathBuf) -> anyhow::Result<String> {
        let size = tokio::fs::metadata(&path).await?.len();
        Self {
            phase: "verify_target",
            size,
            ..*self
        }
        .read(app, job, move |bytes| {
            digest_with_progress(&path, |n| {
                bytes.fetch_add(n, Ordering::Relaxed);
            })
        })
        .await
    }

    async fn read<T: Send + 'static>(
        &self,
        app: &App,
        job: &Job,
        work: impl FnOnce(Arc<AtomicU64>) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        self.report(app, job, Some(0)).await;
        let bytes = Arc::new(AtomicU64::new(0));
        let counter = bytes.clone();
        let mut worker = tokio::task::spawn_blocking(move || work(counter));
        let start = tokio::time::Instant::now() + Duration::from_secs(1);
        let mut tick = tokio::time::interval_at(start, Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut reported = 0;
        loop {
            tokio::select! {
                result = &mut worker => return result?,
                _ = tick.tick() => {
                    let current = bytes.load(Ordering::Relaxed);
                    if current==reported{
                        app.progress.update(&job.id,self.detail(Some(current)));
                    } else {
                        self.report(app, job, Some(current)).await;
                        reported=current;
                    }
                }
            }
        }
    }
}

async fn freeze_input_digests(
    app: &App,
    job: &Job,
    plan: &mut Plan,
    library: &Library,
    native_moves: &BTreeMap<usize, Identity>,
) -> anyhow::Result<()> {
    let total = plan.inputs.len()
        + plan
            .operations
            .iter()
            .enumerate()
            .filter(|(index, op)| op.source.is_some() && !native_moves.contains_key(index))
            .count();
    let sources = plan
        .inputs
        .iter_mut()
        .map(|input| {
            (
                input.path.as_str(),
                input.size,
                Some(input.modified.as_str()),
                &mut input.digest,
            )
        })
        .chain(
            plan.operations
                .iter_mut()
                .enumerate()
                .filter_map(|(index, op)| {
                    if native_moves.contains_key(&index) {
                        return None;
                    }
                    Some((
                        op.source.as_deref()?,
                        op.size,
                        op.modified.as_deref(),
                        &mut op.digest,
                    ))
                }),
        );
    for (completed, (path, size, modified, expected)) in sources.enumerate() {
        check_cancel(app, &job.id).await?;
        let path = Path::new(path);
        let progress = FileProgress {
            phase: "verify",
            completed,
            total,
            path,
            size,
        };
        let source = path.to_owned();
        let library = library.clone();
        let modified = modified.context("缺少源文件快照")?.to_owned();
        let hash = progress
            .read(app, job, move |bytes| {
                source_authorized(&library, &source)?;
                check_fingerprint(&source, size, &modified)?;
                let hash = digest_with_progress(&source, |n| {
                    bytes.fetch_add(n, Ordering::Relaxed);
                })?;
                check_fingerprint(&source, size, &modified)?;
                Ok(hash)
            })
            .await?;
        ensure!(
            expected.as_ref().is_none_or(|value| value == &hash),
            "源文件内容已变化：{}",
            path.display()
        );
        *expected = Some(hash);
    }
    check_cancel(app, &job.id).await?;
    Ok(())
}

pub async fn execute(
    app: &App,
    job: &Job,
    plan_id: &str,
    settings: &Settings,
) -> anyhow::Result<Value> {
    let initial = load(&app.db, plan_id).await?;
    let _guard = app.executions.lock(&initial.media_id).await;
    let mut plan = load(&app.db, plan_id).await?;
    ensure!(
        matches!(
            plan.status.as_str(),
            "confirmed" | "executing" | "needs_attention"
        ),
        "计划尚未确认或已完成"
    );
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM external_jobs WHERE job_id=?)")
        .bind(&job.id)
        .fetch_one(&app.db)
        .await?
    {
        policy::plan(app, &plan).await?;
    }
    let has_operations: i64 = sqlx::query_scalar("SELECT count(*) FROM operations WHERE plan_id=?")
        .bind(plan_id)
        .fetch_one(&app.db)
        .await?;
    let library = validate(app, &plan, has_operations == 0).await?;
    let frozen = snapshot(&app.db, &plan).await?;
    let freeze_digests = has_operations == 0
        && !frozen.skip_source_verification
        && (plan.inputs.iter().any(|input| input.digest.is_none())
            || plan
                .operations
                .iter()
                .any(|op| op.source.is_some() && op.digest.is_none()));
    let native_moves: BTreeMap<usize, Identity> = if freeze_digests {
        let evidence: Option<sqlx::types::Json<BTreeMap<usize, Identity>>> =
            sqlx::query_scalar("SELECT value->'$.native_move_evidence' FROM plans WHERE id=?")
                .bind(plan_id)
                .fetch_one(&app.db)
                .await?;
        let mut moves = BTreeMap::new();
        for (index, expected) in evidence.into_iter().flat_map(|e| e.0) {
            let op = plan
                .operations
                .get(index)
                .context("同卷移动记录与计划不符")?;
            let source = Path::new(op.source.as_deref().context("移动计划缺少源文件")?);
            if source.try_exists()? {
                expected.verify(op, source)?;
                ensure!(
                    native_move::candidate(op) == Some(expected),
                    "同卷移动文件位置已变化，请重新生成计划"
                );
                moves.insert(index, expected);
            } else {
                let target = Path::new(&op.target);
                expected.verify(op, target)?;
                moves.insert(index, expected);
            }
        }
        // Persist the route actually chosen before starting file operations.
        plan.native_move_targets = moves
            .keys()
            .map(|index| plan.operations[*index].target.clone())
            .collect();
        freeze_input_digests(app, job, &mut plan, &library, &moves).await?;
        moves
    } else {
        sqlx::query_as::<_, (i64, sqlx::types::Json<Identity>)>(
            "SELECT position, detail->'$.native_move' FROM operations WHERE plan_id=? AND json_type(detail,'$.native_move')='object'")
            .bind(plan_id).fetch_all(&app.db).await?.into_iter()
            .map(|(index, id)| Ok((usize::try_from(index)?, id.0)))
            .collect::<anyhow::Result<_>>()?
    };
    let _ = settings; // Caller settings never replace a frozen plan's configuration.
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let current: i64 = sqlx::query_scalar("SELECT revision FROM media WHERE id=?")
        .bind(&plan.media_id)
        .fetch_one(&mut *tx)
        .await?;
    ensure!(current == plan.media_revision, "条目版本已变化");
    if plan.status == "confirmed" {
        let revision: i64 = sqlx::query_scalar("SELECT revision FROM settings WHERE id=1")
            .fetch_one(&mut *tx)
            .await?;
        ensure!(
            revision == plan.config_revision,
            "尚未执行的计划已过期，请重新生成"
        );
    }
    reserve(&mut tx, &plan).await?;
    // Recovery must use the same digests after the first operation is journalled.
    if freeze_digests {
        sqlx::query("UPDATE plans SET value=? WHERE id=?")
            .bind(serde_json::to_string(&plan)?)
            .bind(plan_id)
            .execute(&mut *tx)
            .await?;
        for (index, identity) in &native_moves {
            sqlx::query(
                "INSERT INTO operations(plan_id,position,status,detail) VALUES(?,?,'preparing',?)
                 ON CONFLICT(plan_id,position) DO NOTHING",
            )
            .bind(plan_id)
            .bind(*index as i64)
            .bind(json!({"native_move":identity}).to_string())
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query("UPDATE plans SET status='executing' WHERE id=?")
        .bind(plan_id)
        .execute(&mut *tx)
        .await?;
    db::event(
        &mut tx,
        Some(&job.id),
        "plan.executing",
        json!({"plan_id":plan_id}),
    )
    .await?;
    tx.commit().await?;
    let run = execute_inner(app, job, &plan, &library, &frozen, &native_moves).await;
    if run.is_err() {
        let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("UPDATE plans SET status='needs_attention' WHERE id=?")
            .bind(plan_id)
            .execute(&mut *tx)
            .await?;
        db::event(
            &mut tx,
            Some(&job.id),
            "plan.needs_attention",
            json!({"plan_id":plan_id}),
        )
        .await?;
        tx.commit().await?;
    }
    if run.is_ok()
        && let Err(error) = crate::scheduler::step(
            app,
            job,
            FILE_PROGRESS,
            "succeeded",
            json!({"phase":"complete"}),
        )
        .await
    {
        tracing::warn!(%error, "could not report completion");
    }
    run
}
async fn execute_inner(
    app: &App,
    job: &Job,
    plan: &Plan,
    library: &Library,
    settings: &Settings,
    native_moves: &BTreeMap<usize, Identity>,
) -> anyhow::Result<Value> {
    // Prepare every output before exposing any target. Media sources remain intact.
    for (index, op) in plan.operations.iter().enumerate() {
        check_cancel(app, &job.id).await?;
        target_authorized(library, plan, Path::new(&op.target))?;
        let row =
            sqlx::query("SELECT status,digest FROM operations WHERE plan_id=? AND position=?")
                .bind(&plan.id)
                .bind(index as i64)
                .fetch_optional(&app.db)
                .await?;
        let previous = row.as_ref().map(|r| r.get::<String, _>("status"));
        if previous.as_deref() == Some("skipped") {
            ensure!(op.optional, "必需操作不能跳过");
            continue;
        }
        let known_hash = row
            .as_ref()
            .and_then(|r| r.get::<Option<String>, _>("digest"))
            .or_else(|| op.digest.clone());
        let target = PathBuf::from(&op.target);
        let progress = FileProgress {
            phase: "prepare",
            completed: index,
            total: plan.operations.len(),
            path: &target,
            size: op.size,
        };
        if let Some(identity) = native_moves.get(&index) {
            let previous = previous.as_deref().context("缺少同卷移动日志")?;
            let legacy_stage = staging(plan, index)?;
            if legacy_stage.try_exists()? {
                // Clean up a stage left by the previous hard-link based
                // implementation. New native moves never create this path.
                target_authorized(library, plan, &legacy_stage)?;
                identity.verify(op, &legacy_stage)?;
                fs::remove_file(&legacy_stage)?;
                sync_parent(&legacy_stage)?;
            }
            if target.try_exists()? {
                ensure!(
                    matches!(previous, "publishing" | "published" | "deleting" | "done"),
                    "目标已存在，拒绝覆盖"
                );
                identity.verify(op, &target)?;
                if previous == "publishing" {
                    operation(app, plan, index, "published", None).await?;
                }
            } else {
                ensure!(
                    !matches!(previous, "published" | "deleting" | "done"),
                    "已提交目标被外部删除，需人工处理"
                );
                let source = Path::new(op.source.as_deref().context("移动日志缺少源文件")?);
                source_authorized(library, source)?;
                identity.verify(op, source)?;
                ensure!(previous == "preparing", "移动源文件意外消失，需人工核对");
            }
            continue;
        }
        if target.exists() {
            ensure!(
                matches!(
                    previous.as_deref(),
                    Some("publishing" | "published" | "deleting" | "done")
                ),
                "目标已存在，拒绝覆盖"
            );
            let file = target.clone();
            let hash = progress.verify(app, job, file).await?;
            ensure!(
                Some(hash.clone()) == known_hash,
                "目标内容与日志不一致，需人工处理"
            );
            if previous.as_deref() == Some("publishing") {
                reconcile_publish(plan, index, library, &target)?;
            }
            if !matches!(previous.as_deref(), Some("deleting" | "done")) {
                operation(app, plan, index, "published", Some(&hash)).await?;
            }
            continue;
        }
        ensure!(
            !matches!(previous.as_deref(), Some("published" | "deleting" | "done")),
            "已提交目标被外部删除，需人工处理"
        );
        let stage = staging(plan, index)?;
        fs::create_dir_all(target.parent().context("缺少目标目录")?)?;
        target_authorized(library, plan, &stage)?;
        if stage.exists() {
            ensure!(previous.is_some(), "暂存文件没有日志归属");
            let file = stage.clone();
            let hash = progress.verify(app, job, file).await?;
            if known_hash.as_ref() == Some(&hash) {
                operation(app, plan, index, "prepared", Some(&hash)).await?;
                continue;
            }
            fs::remove_file(&stage)?;
        }
        operation(app, plan, index, "preparing", op.digest.as_deref()).await?;
        let hash = if let Some(source) = &op.source {
            let source = PathBuf::from(source);
            source_authorized(library, &source)?;
            if !settings.skip_source_verification {
                ensure!(
                    modified(&source)? == *op.modified.as_ref().context("缺少快照")?,
                    "源文件已变化"
                );
            }
            let stage = stage.clone();
            let expected = op.digest.clone();
            let mode = plan.mode.clone();
            let output_path = stage.clone();
            FileProgress {
                phase: if mode == "hardlink" { "link" } else { "copy" },
                ..progress
            }
            .read(app, job, move |bytes| {
                if mode == "hardlink" {
                    fs::hard_link(&source, &output_path)?;
                } else {
                    let mut input = File::open(&source)?;
                    let mut output = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&output_path)?;
                    let mut buffer = vec![0; 1024 * 1024];
                    loop {
                        let n = input.read(&mut buffer)?;
                        if n == 0 {
                            break;
                        }
                        output.write_all(&buffer[..n])?;
                        bytes.fetch_add(n as u64, Ordering::Relaxed);
                    }
                    output.sync_all()?;
                }
                Ok(())
            })
            .await?;
            let hash = progress.verify(app, job, stage).await?;
            if let Some(expected) = expected {
                ensure!(
                    Some(hash.clone()) == Some(expected),
                    "复制校验失败，保留源文件"
                );
            }
            hash
        } else if let Some(content) = &op.content {
            progress.report(app, job, None).await;
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&stage)?;
            file.write_all(content.as_bytes())?;
            file.sync_all()?;
            digest(&stage)?
        } else if op.url.is_some() || op.kind == "poster_copy" {
            progress.report(app, job, None).await;
            let result = if op.kind == "poster_copy" {
                copy_prepared_poster(app, plan, index, library, &stage).await
            } else {
                prepare_asset(app, plan, index, op, settings, &stage).await
            };
            match result {
                Ok(hash) => hash,
                Err(error) if op.optional => {
                    if stage.exists() {
                        fs::remove_file(&stage)?;
                    }
                    sqlx::query("UPDATE operations SET detail=? WHERE plan_id=? AND position=?")
                        .bind(
                            json!({"error":error.to_string(),"degradation":"skip_optional_output"})
                                .to_string(),
                        )
                        .bind(&plan.id)
                        .bind(index as i64)
                        .execute(&app.db)
                        .await?;
                    operation(app, plan, index, "skipped", None).await?;
                    continue;
                }
                Err(error) => return Err(error),
            }
        } else {
            bail!("未知整理操作")
        };
        sync_parent(&stage)?;
        operation(app, plan, index, "prepared", Some(&hash)).await?;
        checkpoint("prepared");
    }
    for (index, op) in plan.operations.iter().enumerate() {
        check_cancel(app, &job.id).await?;
        let status: String =
            sqlx::query_scalar("SELECT status FROM operations WHERE plan_id=? AND position=?")
                .bind(&plan.id)
                .bind(index as i64)
                .fetch_one(&app.db)
                .await?;
        if matches!(
            status.as_str(),
            "published" | "deleting" | "done" | "skipped"
        ) {
            continue;
        }
        let stage = staging(plan, index)?;
        let target = Path::new(&op.target);
        target_authorized(library, plan, target)?;
        if let Some(identity) = native_moves.get(&index) {
            FileProgress {
                phase: "native_move",
                completed: index,
                total: plan.operations.len(),
                path: target,
                size: op.size,
            }
            .report(app, job, None)
            .await;
            if target.try_exists()? {
                ensure!(
                    matches!(
                        status.as_str(),
                        "publishing" | "published" | "deleting" | "done"
                    ),
                    "目标已存在，拒绝覆盖"
                );
                identity.verify(op, target)?;
                if status == "publishing" {
                    operation(app, plan, index, "published", None).await?;
                }
            } else {
                ensure!(
                    !matches!(status.as_str(), "published" | "deleting" | "done"),
                    "已提交目标被外部删除，需人工处理"
                );
                let source = Path::new(op.source.as_deref().context("移动计划缺少源文件")?);
                source_authorized(library, source)?;
                identity.verify(op, source)?;
                fs::create_dir_all(target.parent().context("缺少目标目录")?)?;
                operation(app, plan, index, "publishing", None).await?;
                checkpoint("before_publish");
                identity.move_path(op, source, target)?;
                checkpoint("after_publish");
                operation(app, plan, index, "published", None).await?;
            }
            continue;
        }
        let expected: String =
            sqlx::query_scalar("SELECT digest FROM operations WHERE plan_id=? AND position=?")
                .bind(&plan.id)
                .bind(index as i64)
                .fetch_one(&app.db)
                .await?;
        let verify = stage.clone();
        let progress = FileProgress {
            phase: "publish",
            completed: index,
            total: plan.operations.len(),
            path: target,
            size: tokio::fs::metadata(&stage).await?.len(),
        };
        ensure!(
            progress
                .read(app, job, move |bytes| {
                    digest_with_progress(&verify, |n| {
                        bytes.fetch_add(n, Ordering::Relaxed);
                    })
                })
                .await?
                == expected,
            "提交前暂存文件校验失败"
        );
        operation(app, plan, index, "publishing", None).await?;
        checkpoint("before_publish");
        publish(&stage, target)?;
        checkpoint("after_publish");
        operation(app, plan, index, "published", None).await?;
    }
    // Only after ALL targets are committed may move-mode remove any source.
    let move_total = plan
        .operations
        .iter()
        .filter(|op| op.source.is_some())
        .count();
    let mut moved = 0;
    for (index, op) in plan.operations.iter().enumerate() {
        check_cancel(app, &job.id).await?;
        let status: String =
            sqlx::query_scalar("SELECT status FROM operations WHERE plan_id=? AND position=?")
                .bind(&plan.id)
                .bind(index as i64)
                .fetch_one(&app.db)
                .await?;
        if matches!(status.as_str(), "done" | "skipped") {
            if op.source.is_some() {
                moved += 1;
            }
            continue;
        }
        if let Some(identity) = native_moves.get(&index) {
            let source = Path::new(op.source.as_deref().context("移动日志缺少源文件")?);
            let target = Path::new(&op.target);
            source_authorized(library, source)?;
            target_authorized(library, plan, target)?;
            identity.verify(op, target)?;
            if source.try_exists()? {
                operation(app, plan, index, "deleting", None).await?;
                identity.remove_source(op, source, target)?;
                ensure!(!source.try_exists()?, "源文件仍存在，需继续核对");
                checkpoint("after_delete");
            } else {
                ensure!(
                    matches!(status.as_str(), "published" | "deleting" | "done"),
                    "源文件意外消失，需人工处理"
                );
            }
            moved += 1;
            operation(app, plan, index, "done", None).await?;
            continue;
        }
        if plan.mode == "move"
            && let Some(source) = &op.source
        {
            let source = PathBuf::from(source);
            let progress = FileProgress {
                phase: "move",
                completed: moved,
                total: move_total,
                path: &source,
                size: op.size.saturating_mul(2),
            };
            source_authorized(library, &source)?;
            if source.exists() {
                let target = PathBuf::from(&op.target);
                let expected = op.digest.clone();
                let src = source.clone();
                let skip_source_verification = settings.skip_source_verification;
                progress
                    .read(app, job, move |bytes| {
                        let hash = digest_with_progress(&src, |n| {
                            bytes.fetch_add(n, Ordering::Relaxed);
                        })?;
                        let target_hash = digest_with_progress(&target, |n| {
                            bytes.fetch_add(n, Ordering::Relaxed);
                        })?;
                        ensure!(
                            hash == target_hash
                                && (skip_source_verification || Some(&hash) == expected.as_ref()),
                            "删除源文件前核对失败"
                        );
                        Ok(())
                    })
                    .await?;
                operation(app, plan, index, "deleting", None).await?;
                fs::remove_file(&source)?;
                sync_parent(&source)?;
                checkpoint("after_delete");
            } else {
                ensure!(status == "deleting", "源文件意外消失，需人工处理");
            }
            moved += 1;
        }
        operation(app, plan, index, "done", None).await?;
    }
    app.progress.update(&job.id, json!({"phase":"finalize"}));
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    for (index, op) in plan.operations.iter().enumerate() {
        let status: String =
            sqlx::query_scalar("SELECT status FROM operations WHERE plan_id=? AND position=?")
                .bind(&plan.id)
                .bind(index as i64)
                .fetch_one(&mut *tx)
                .await?;
        if status == "skipped" {
            continue;
        }
        let hash: Option<String> =
            sqlx::query_scalar("SELECT digest FROM operations WHERE plan_id=? AND position=?")
                .bind(&plan.id)
                .bind(index as i64)
                .fetch_one(&mut *tx)
                .await?;
        sqlx::query("INSERT INTO media_artifacts(path,media_id,plan_id,digest,kind) VALUES(?,?,?,?,?) ON CONFLICT(path) DO UPDATE SET digest=excluded.digest WHERE media_artifacts.plan_id=excluded.plan_id")
            .bind(&op.target).bind(&plan.media_id).bind(&plan.id).bind(hash).bind(&op.kind).execute(&mut *tx).await?;
    }
    if plan.mode == "move" {
        let matcher = crate::suffix::Matcher::new(&settings.suffix);
        for op in &plan.operations {
            if let Some(source) = &op.source {
                let original = crate::suffix::stem(Path::new(source));
                sqlx::query("UPDATE files SET source_stem=coalesce(source_stem,?),raw_suffix=CASE WHEN source_stem IS NULL THEN ? ELSE raw_suffix END,path=?,modified=? WHERE media_id=? AND path=?")
                    .bind(original).bind(matcher.parse(original).raw)
                    .bind(&op.target)
                    .bind(modified(Path::new(&op.target))?)
                    .bind(&plan.media_id)
                    .bind(source)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    sqlx::query("UPDATE media SET organized=1,revision=revision+1 WHERE id=?")
        .bind(&plan.media_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE plans SET status='completed' WHERE id=?")
        .bind(&plan.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM path_reservations WHERE plan_id=?")
        .bind(&plan.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO pending_library_updates(plan_id) VALUES(?) ON CONFLICT DO NOTHING")
        .bind(&plan.id)
        .execute(&mut *tx)
        .await?;
    db::event(
        &mut tx,
        Some(&job.id),
        "plan.completed",
        json!({"plan_id":plan.id,"media_id":plan.media_id}),
    )
    .await?;
    tx.commit().await?;
    checkpoint("after_commit");
    let index_error = crate::library_index::finish_plan_update(app, plan, settings)
        .await
        .err();
    if let Some(error) = &index_error {
        tracing::warn!(%error, plan_id=%plan.id, "library index update failed");
    }

    let mut warnings = plan.warnings.clone();
    if index_error.is_some() {
        warnings.push("文件已整理，媒体库索引更新失败。可以手动刷新媒体库。".into());
    }
    let skipped: Vec<String> = sqlx::query_scalar(
        "SELECT detail FROM operations WHERE plan_id=? AND status='skipped' ORDER BY position",
    )
    .bind(&plan.id)
    .fetch_all(&app.db)
    .await?;
    warnings.extend(skipped);
    Ok(json!({"plan_id":plan.id,"files":plan.operations.len(),"warnings":warnings}))
}

async fn copy_verified_image(
    input: PathBuf,
    output: PathBuf,
    expected: String,
) -> anyhow::Result<String> {
    tokio::task::spawn_blocking(move || -> anyhow::Result<String> {
        let mut source = File::open(&input)?;
        let mut destination = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&output)?;
        std::io::copy(&mut source, &mut destination)?;
        destination.sync_all()?;
        let hash = digest(&output)?;
        ensure!(hash == expected, "图片校验失败");
        Ok(hash)
    })
    .await?
}

async fn copy_prepared_poster(
    app: &App,
    plan: &Plan,
    index: usize,
    library: &Library,
    stage: &Path,
) -> anyhow::Result<String> {
    let primary = plan.operations[..index]
        .iter()
        .position(|op| op.kind == "poster")
        .context("分盘海报缺少主海报操作")?;
    let (status, hash): (String, Option<String>) =
        sqlx::query_as("SELECT status,digest FROM operations WHERE plan_id=? AND position=?")
            .bind(&plan.id)
            .bind(primary as i64)
            .fetch_one(&app.db)
            .await?;
    let input = match status.as_str() {
        "prepared" => staging(plan, primary)?,
        "published" | "deleting" | "done" => PathBuf::from(&plan.operations[primary].target),
        "skipped" => bail!("主海报未生成，无法复制分盘海报"),
        _ => bail!("主海报尚未就绪"),
    };
    target_authorized(library, plan, &input)?;
    copy_verified_image(input, stage.to_owned(), hash.context("缺少主海报校验值")?).await
}

async fn prepare_asset(
    app: &App,
    plan: &Plan,
    index: usize,
    op: &Operation,
    settings: &Settings,
    stage: &Path,
) -> anyhow::Result<String> {
    // Python only receives this dedicated data-directory staging area, never a
    // media directory. Rust validates and copies the returned product itself.
    let directory = app.data.join("staging").join(&plan.id);
    fs::create_dir_all(&directory)?;
    authorized(&app.data, &directory)?;
    let produced = directory.join(format!("output-{index}.jpg"));
    authorized(&directory, &produced)?;
    let mut candidates = if op.candidates.is_empty() {
        vec![AssetCandidate {
            url: op.url.clone().context("缺少图片地址")?,
            source_id: op.source_id.clone(),
        }]
    } else {
        op.candidates.clone()
    };
    if ["fanart", "poster"].contains(&op.kind.as_str()) {
        let selected:Option<String>=sqlx::query_scalar("SELECT json_extract(o.detail,'$.url') FROM operations o JOIN plans p ON p.id=o.plan_id WHERE o.plan_id=? AND json_extract(p.value,'$.operations['||o.position||'].kind') IN ('fanart','poster') AND json_extract(o.detail,'$.source_sha256') IS NOT NULL ORDER BY o.position LIMIT 1")
            .bind(&plan.id).fetch_optional(&app.db).await?.flatten();
        if let Some(url) = selected {
            candidates.retain(|candidate| candidate.url == url);
            ensure!(!candidates.is_empty(), "冻结的封面候选已不在计划中");
        }
    }
    let mut errors = Vec::new();
    for candidate in candidates {
        if produced.exists() {
            fs::remove_file(&produced)?;
        }
        let key = hex::encode(Sha256::digest(candidate.url.as_bytes()));
        let known:Option<String>=sqlx::query_scalar("SELECT json_extract(detail,'$.source_sha256') FROM operations WHERE plan_id=? AND json_extract(detail,'$.url')=? AND json_extract(detail,'$.source_sha256') IS NOT NULL LIMIT 1")
            .bind(&plan.id).bind(&candidate.url).fetch_optional(&app.db).await?.flatten();
        let config = if let Some(source) = &candidate.source_id {
            crate::scheduler::provider_settings(app, source, settings)?
        } else {
            crate::worker::context(settings)
        };
        let result=app.worker.call("asset",json!({"url":candidate.url,"staging_dir":directory,"name":format!("output-{index}.jpg"),"original_cache_name":format!("original-{key}.bin"),"expected_original_sha256":known,"poster":op.kind=="poster","ai_crop":settings.ai_crop,"settings":config}),std::time::Duration::from_secs(settings.timeout_seconds+10)).await;
        let mut result = match result {
            Ok(value) => value,
            Err(error) => {
                errors.push(error.to_string());
                continue;
            }
        };
        authorized(&directory, &produced)?;
        ensure!(
            produced.is_file() && fs::metadata(&produced)?.len() <= 64 * 1024 * 1024,
            "适配进程没有生成有效图片"
        );
        let input = produced.clone();
        let output = stage.to_path_buf();
        let expected = result["sha256"]
            .as_str()
            .context("缺少图片校验值")?
            .to_string();
        let hash = copy_verified_image(input, output, expected).await?;
        result["url"] = json!(candidate.url);
        result["source_id"] = json!(candidate.source_id);
        result["candidate_errors"] = json!(errors);
        sqlx::query("UPDATE operations SET detail=? WHERE plan_id=? AND position=?")
            .bind(result.to_string())
            .bind(&plan.id)
            .bind(index as i64)
            .execute(&app.db)
            .await?;
        fs::remove_file(&produced)?;
        return Ok(hash);
    }
    bail!("全部图片候选失败: {}", json!(errors))
}
