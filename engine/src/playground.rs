//! Filename-only preview. All run state belongs to the HTTP response stream.
use crate::{
    App, db,
    error::{Error, Result},
    identifier, metadata,
    model::Settings,
    organize, scan, scheduler, suffix,
};
use axum::{
    Json,
    body::{Body, Bytes},
    extract::State,
    response::{IntoResponse, Response},
};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{convert::Infallible, path::Path, time::Duration};
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewRequest {
    filenames: Vec<String>,
}

fn validate_names(names: &[String]) -> Result<()> {
    if names.is_empty() || names.len() > 50 {
        return Err(Error::bad("请输入 1 至 50 个文件名"));
    }
    for name in names.iter().map(|s| s.trim()) {
        if name.is_empty()
            || name.chars().count() > 255
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
            || matches!(name, "." | "..")
        {
            return Err(Error::bad("每行只填写文件名，不含路径，最多 255 个字符"));
        }
    }
    Ok(())
}

struct PreviewFile<'a> {
    name: &'a str,
    kind: &'static str,
    identifier: Option<String>,
    disc: Option<i64>,
    raw_suffix: Option<&'a str>,
    rule: Option<&'a suffix::SuffixRule>,
}
impl PreviewFile<'_> {
    fn evidence(&self) -> Value {
        json!({"name": self.name, "kind": self.kind, "identifier": self.identifier,
        "disc": self.disc, "suffix": self.rule.map(|r| json!({
            "raw": self.raw_suffix, "standard": r.standard, "genres": r.genres, "tags": r.tags
        }))})
    }
}

fn recognize<'a>(
    settings: &'a Settings,
    names: &'a [String],
    rules: &[regex::Regex],
) -> (Vec<PreviewFile<'a>>, Vec<String>) {
    let matcher = suffix::Matcher::new(&settings.suffix);
    let mut ids = Vec::new();
    let mut files = Vec::new();
    for name in names.iter().map(|s| s.trim()) {
        let path = Path::new(name);
        let kind = scan::file_kind(path, settings).unwrap_or("other");
        let mut file = PreviewFile {
            name,
            kind,
            identifier: None,
            disc: None,
            raw_suffix: None,
            rule: None,
        };
        if kind != "other" {
            let parts = matcher.parse_file(kind, suffix::stem(path));
            let id = identifier::parse_stem(path, rules, None, parts.base);
            if id.kind != identifier::IdentifierKind::Unknown {
                if kind == "video" && !ids.contains(&id.canonical) {
                    ids.push(id.canonical.clone());
                }
                file.identifier = Some(id.canonical);
            }
            file.disc = parts.disc;
            file.raw_suffix = parts.raw;
            file.rule = parts.rule;
        }
        files.push(file);
    }
    (files, ids)
}

fn preview_outputs(
    settings: &Settings,
    default: Option<&crate::workflow::MediaLibrary>,
    files: &[PreviewFile<'_>],
    id: &str,
    data: &Value,
    origins: &Value,
) -> anyhow::Result<Value> {
    let group: Vec<_> = files
        .iter()
        .filter(|f| f.identifier.as_deref() == Some(id))
        .map(|f| organize::LayoutFile {
            path: f.name,
            kind: f.kind,
            disc: f.disc,
            rule: f.rule,
        })
        .collect();
    anyhow::ensure!(
        !scan::missing_sub_pair(group.iter().map(|f| Path::new(f.path))),
        "IDX 字幕缺少配对的 SUB 文件"
    );
    let routing_metadata = organize::nfo_metadata(settings, id, data.clone(), &group)?;
    let mut destination = crate::workflow::destination(settings, &routing_metadata, default);
    if let Some(target) = &mut destination {
        let values = crate::naming::values(id, data, settings);
        target.directory = Path::new(&target.root)
            .join(crate::naming::path(&settings.naming, &values, true)?)
            .to_string_lossy()
            .into_owned();
    }
    let layout = organize::output_layout(
        settings,
        id,
        data.clone(),
        origins["score"].as_str(),
        &organize::selected_covers(data, origins),
        Path::new(""),
        &group,
    )?;
    let mut targets = Vec::new();
    if settings.mode != "metadata_only" {
        for (i, target) in layout.media_targets {
            targets.push(json!({"kind": group[i].kind, "target": target}));
        }
    }
    let mut nfo = None;
    for op in layout.sidecars {
        if nfo.is_none() && op.kind == "nfo" {
            nfo = op.content;
        }
        targets.push(json!({"kind":op.kind,"target":op.target}));
    }
    Ok(
        json!({"mode":settings.mode, "targets":targets, "nfo":nfo, "warnings":layout.warnings, "conflicts":layout.conflicts, "destination":destination}),
    )
}

fn line(value: Value) -> std::result::Result<Bytes, Infallible> {
    Ok(Bytes::from(format!("{value}\n")))
}

// Only source-provided cover URLs reach the worker. The HTTP endpoint accepts filenames only.
async fn poster(app: &App, settings: &Settings, id: &str, data: &Value, origins: &Value) -> Value {
    let mut tried = Vec::new();
    for key in ["big_cover", "cover"] {
        let (Some(url), Some(source)) = (
            data.get(key).and_then(Value::as_str),
            origins.get(key).and_then(Value::as_str),
        ) else {
            continue;
        };
        if tried.contains(&url) {
            continue;
        }
        tried.push(url);
        let Ok(network) = scheduler::provider_settings(app, source, settings) else {
            continue;
        };
        let params = json!({"url":url, "ai_crop":settings.ai_crop, "settings":network});
        if let Ok(image) = app
            .worker
            .call(
                "preview_cover",
                params,
                Duration::from_secs(settings.timeout_seconds + 5),
            )
            .await
            && let Some(jpeg) = image["jpeg"].as_str()
        {
            return json!({"type":"artwork", "id":id, "attempted":true, "url":url, "thumbnail":format!("data:image/jpeg;base64,{jpeg}")});
        }
    }
    json!({"type":"artwork","id":id,"attempted":!tried.is_empty(),"thumbnail":null})
}

pub(crate) async fn identify(app: &App, body: PreviewRequest) -> Result<Json<Value>> {
    validate_names(&body.filenames)?;
    let (_, settings) = db::settings(&app.db).await?;
    let rules = identifier::compile_ignored(&settings.scanner.ignored_identifier_patterns)
        .map_err(|_| Error::bad("配置中的番号忽略规则无效"))?;
    let (files, ids) = recognize(&settings, &body.filenames, &rules);
    let rows: Vec<_> = files.iter().map(PreviewFile::evidence).collect();
    Ok(Json(json!({"files":rows,"identifiers":ids})))
}

#[utoipa::path(post,path="/api/v1/playground",request_body=PreviewRequest,responses((status=200,description="每行一个 JSON 事件，包含文件与后缀识别、来源进度、元数据、整理输出和封面预览",content_type="application/x-ndjson",body=String),(status=400,description="文件名输入无效")))]
pub async fn preview(State(app): State<App>, Json(body): Json<PreviewRequest>) -> Result<Response> {
    let stream = preview_values(app, body).await?.map(line);
    Ok((
        [
            ("content-type", "application/x-ndjson"),
            ("cache-control", "no-store"),
            ("x-accel-buffering", "no"),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

pub(crate) async fn preview_values(
    app: App,
    body: PreviewRequest,
) -> Result<impl Stream<Item = Value>> {
    let (_, settings) = db::settings(&app.db).await?;
    let default = crate::workflow::default_library(&app.db).await?;
    validate_names(&body.filenames)?;
    let rules = identifier::compile_ignored(&settings.scanner.ignored_identifier_patterns)
        .map_err(|_| Error::bad("配置中的番号忽略规则无效"))?;
    let stream = async_stream::stream! {
        let (files, ids) = recognize(&settings, &body.filenames, &rules);
        let rows: Vec<_> = files.iter().map(PreviewFile::evidence).collect();
        yield json!({"type":"files","files":rows,"identifiers":ids});
        for id in ids {
            let mut merged=Map::new();
            let mut origins=Map::new();
            for source in scheduler::ordered_sources(&settings,&identifier::parse_text(&id)) {
                yield json!({"type":"fetch","id":id,"source":source});
                let r=scheduler::fetch_source(&app,source,&id,&settings,scheduler::FetchMode::Preview).await
                    .unwrap_or_else(|_|json!({"status":"failed","error":"无法读取来源设置或凭据"}));
                if let Some(data)=r["data"].as_object(){metadata::merge(&mut merged,&mut origins,source,data);}
                yield json!({"type":"source","id":id,"source":source,"status":r["status"],"error":r["error"]});
            }
            yield json!({"type":"metadata","id":id,"data":merged,"origins":origins});
            let data = Value::Object(merged);
            let origins = Value::Object(origins);
            let output = preview_outputs(&settings, default.as_ref(), &files, &id, &data, &origins)
                .unwrap_or_else(|e| json!({"mode":settings.mode, "targets":[], "nfo":null, "warnings":[], "conflicts":[e.to_string()]}));
            yield json!({"type":"output","id":id,"output":output});
            if !app.external.restricted(){yield poster(&app, &settings, &id, &data, &origins).await;}
        }
        yield json!({"type":"done"});
    };
    Ok(stream)
}
