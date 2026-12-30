use super::{Rules, edit::Movie, xml};
use crate::{
    App,
    api::Accepted,
    db,
    error::{Error, Result},
    library_index,
    library_rescrape::sha,
    model::{self, Job, MovieSelection, Settings},
};
use anyhow::{Context, ensure};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Row, types::Json as SqlJson};
use utoipa::ToSchema;

const PREVIEW: &str = "preview_nfo_mappings";
const APPLY: &str = "apply_nfo_mappings";
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NfoSelection {
    selection: Option<MovieSelection>,
    #[serde(default)]
    library_ids: Vec<String>,
}
#[utoipa::path(post,operation_id="preview_nfo_mappings",path="/api/v1/nfo-mappings/previews",request_body=NfoSelection,params(("Idempotency-Key"=String,Header)),responses((status=202,body=Accepted)))]
pub async fn preview(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<NfoSelection>,
) -> Result<(StatusCode, Json<Accepted>)> {
    enqueue(&app, headers, Some(input), None).await
}
#[utoipa::path(post,operation_id="apply_nfo_mappings",path="/api/v1/nfo-mappings/previews/{id}/apply",params(("id"=String,Path),("Idempotency-Key"=String,Header)),responses((status=202,body=Accepted)))]
pub async fn apply(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Accepted>)> {
    enqueue(&app, headers, None, Some(id)).await
}

// Workbench-only jobs have dedicated submission paths. Never accept a client-supplied write manifest.
async fn enqueue(
    app: &App,
    headers: HeaderMap,
    input: Option<NfoSelection>,
    preview: Option<String>,
) -> Result<(StatusCode, Json<Accepted>)> {
    let key = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty() && v.len() <= 128)
        .ok_or_else(|| Error::bad("需要有效的 Idempotency-Key"))?;
    let kind = if input.is_some() { PREVIEW } else { APPLY };
    let hash = sha(json!([kind, input, preview]).to_string().as_bytes());
    if app.stop.is_cancelled() {
        return Err(Error::conflict("服务正在停止领取新任务"));
    }
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let accepted = |job_id| (StatusCode::ACCEPTED, Json(Accepted { job_id }));
    if let Some((id, h)) = sqlx::query_as::<_, (String, String)>(
        "SELECT id,request_hash FROM jobs WHERE idempotency_key=?",
    )
    .bind(key)
    .fetch_optional(&mut *tx)
    .await?
    {
        if h != hash {
            return Err(Error::conflict("幂等键已用于其他请求"));
        }
        return Ok(accepted(id));
    }
    let (revision, SqlJson(settings)) = sqlx::query_as::<_, (i64, SqlJson<Settings>)>(
        "SELECT revision,value FROM settings WHERE id=1",
    )
    .fetch_one(&mut *tx)
    .await?;
    if !settings.nfo_mappings.iter().any(|r| r.enabled) {
        return Err(Error::bad("请先在设置中保存并启用 NFO 字段映射"));
    }
    let selection = if let Some(input) = input {
        let ids = match (input.selection, input.library_ids.is_empty()) {
            (Some(sel), true) => library_index::freeze_selection(&mut tx, &sel).await?,
            (None, false) => {
                let libs = SqlJson(&input.library_ids);
                let found:i64=sqlx::query_scalar("SELECT count(*) FROM media_libraries WHERE id IN (SELECT value FROM json_each(?))").bind(libs).fetch_one(&mut *tx).await?;
                if found != input.library_ids.len() as i64 {
                    return Err(Error::conflict("媒体库列表已变化"));
                }
                sqlx::query_scalar("SELECT id FROM library_movies WHERE library_id IN (SELECT value FROM json_each(?)) ORDER BY library_id,id").bind(libs).fetch_all(&mut *tx).await?
            }
            _ => return Err(Error::bad("请选择媒体库或影片")),
        };
        if ids.is_empty() {
            return Err(Error::bad("选中的媒体库中没有已索引的影片"));
        }
        json!({"type":"movies","movie_ids":ids})
    } else {
        let row=sqlx::query("SELECT config_revision,payload FROM jobs WHERE id=? AND kind=? AND status='succeeded' AND json_extract(result,'$.changed')>0").bind(&preview).bind(PREVIEW).fetch_optional(&mut *tx).await?.ok_or_else(||Error::conflict("预览未完成或没有待更新的文件"))?;
        if row.get::<i64, _>("config_revision") != revision {
            return Err(Error::conflict("设置已变化，请重新预览"));
        }
        if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE kind=? AND json_extract(payload,'$.preview_id')=?)").bind(APPLY).bind(&preview).fetch_one(&mut *tx).await?{
            return Err(Error::conflict("该预览已经提交，请在任务中心查看"))
        }
        row.get::<SqlJson<Value>, _>("payload").0["selection"].clone()
    };
    let id = model::id();
    sqlx::query("INSERT INTO jobs(id,kind,status,payload,config,config_revision,idempotency_key,request_hash) VALUES(?,?,'queued',?,?,?,?,?)")
        .bind(&id).bind(kind).bind(SqlJson(json!({"kind":kind,"selection":selection,"preview_id":preview}))).bind(model::encode_snapshot(&settings)?).bind(revision).bind(key).bind(hash).execute(&mut *tx).await?;
    db::event(
        &mut tx,
        Some(&id),
        "job.created",
        json!({"kind":kind,"status":"queued"}),
    )
    .await?;
    tx.commit().await?;
    app.wake.notify_one();
    Ok(accepted(id))
}

#[derive(Default, Serialize, Deserialize, Clone)]
struct File {
    name: String,
    before: String,
    after: String,
    changes: Vec<Value>,
    error: Option<String>,
    done: bool,
    started: bool,
}
#[derive(Default, Serialize, Deserialize, Clone)]
struct Item {
    title: String,
    directory: String,
    library_id: String,
    library: String,
    files: Vec<File>,
    error: Option<String>,
}
async fn inspect(
    app: &App,
    settings: &Settings,
    rules: &Rules<'_>,
    id: &str,
) -> anyhow::Result<Item> {
    let m = Movie::load(app, id, settings).await?;
    let mut item = Item {
        title: m.record.movie.title.clone(),
        directory: m.record.directory.clone(),
        library_id: m.record.movie.library_id.clone(),
        library: m.record.movie.library_name.clone(),
        ..Default::default()
    };
    if m.files.is_empty() {
        item.error = Some("没有 NFO 文件".into())
    }
    for (name, _) in &m.files {
        let mut file = File {
            name: name.clone(),
            ..Default::default()
        };
        let result = (|| -> anyhow::Result<()> {
            let bytes = m.read(name)?;
            let (output, changes) = xml::remap(&bytes, rules)?;
            if let Some(new) = output {
                file.before = sha(&bytes);
                file.after = sha(&new);
                file.changes = changes;
            }
            Ok(())
        })();
        file.error = result.err().map(|e| e.to_string());
        item.files.push(file)
    }
    Ok(item)
}
async fn save(app: &App, job: &Job, id: &str, item: &Item, status: &str) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO steps(job_id,name,status,detail) VALUES(?,?,?,?) ON CONFLICT(job_id,name) DO UPDATE SET status=excluded.status,detail=excluded.detail")
    .bind(&job.id).bind(id).bind(status).bind(SqlJson(item)).execute(&app.db).await?;
    Ok(())
}
async fn saved(app: &App, job: &str, id: &str) -> anyhow::Result<Option<(String, SqlJson<Item>)>> {
    Ok(
        sqlx::query_as("SELECT status,detail FROM steps WHERE job_id=? AND name=?")
            .bind(job)
            .bind(id)
            .fetch_optional(&app.db)
            .await?,
    )
}
async fn stopped(app: &App, job: &Job) -> anyhow::Result<bool> {
    Ok(app.stop.is_cancelled() || db::cancelled(&app.db, &job.id).await?)
}
async fn write_movie(
    app: &App,
    job: &Job,
    settings: &Settings,
    rules: &Rules<'_>,
    id: &str,
    item: &mut Item,
) -> anyhow::Result<()> {
    if item.files.iter().all(|f| f.after.is_empty()) {
        return Ok(());
    }
    item.error = None;
    let m = Movie::load(app, id, settings).await?;
    ensure!(
        item.directory == m.record.directory && item.library_id == m.record.movie.library_id,
        "影片位置已变化，请重新预览"
    );
    let mut changed = vec![];
    for i in 0..item.files.len() {
        let f = &item.files[i];
        if f.after.is_empty() {
            continue;
        }
        if f.done {
            // A crash between files may have persisted completion before publishing the index.
            if m.read(&f.name).is_ok_and(|bytes| sha(&bytes) == f.after) {
                changed.push((f.name.clone(), f.after.clone()));
            }
            continue;
        }
        if stopped(app, job).await? {
            break;
        }
        let name = f.name.clone();
        let result = async {
            let bytes = m.read(&name)?;
            let digest = sha(&bytes);
            if item.files[i].started && digest == item.files[i].after {
                return Ok(());
            }
            ensure!(
                !item.files[i].done && digest == item.files[i].before,
                "文件已变化，请重新预览"
            );
            let output = xml::remap(&bytes, rules)?.0.context("映射结果已变化")?;
            ensure!(
                sha(&output) == item.files[i].after,
                "映射结果不一致，请重新预览"
            );
            item.files[i].started = true;
            save(app, job, id, item, "running").await?;
            m.write(app, settings, &name, &bytes, &output).await
        }
        .await;
        let f = &mut item.files[i];
        f.error = result.err().map(|e| e.to_string());
        f.done = f.error.is_none();
        if f.done {
            changed.push((name, f.after.clone()))
        }
    }
    m.refresh(app, settings, Some(&job.id), &changed).await
}

pub(crate) async fn execute(app: &App, job: &Job, settings: &Settings) -> anyhow::Result<Value> {
    let rules = Rules::new(&settings.nfo_mappings)?;
    let ids = job.payload["selection"]["movie_ids"]
        .as_array()
        .context("缺少影片清单")?;
    let source = job.payload["preview_id"].as_str();
    let mut failures = vec![];
    let (mut files, mut changed, mut affected, mut errors, mut missing, mut updated) =
        (0, 0, 0, 0, 0, 0);
    let (mut replace, mut remove, mut merge) = (0, 0, 0);
    let mut unchanged = 0;
    let mut libraries = std::collections::BTreeMap::new();
    let mut affected_libraries = std::collections::BTreeSet::new();
    let mut cancelled = false;
    for (position, id) in ids.iter().enumerate() {
        app.progress.count(job, &job.kind, position, ids.len());
        if stopped(app, job).await? {
            cancelled = true;
            break;
        }
        let id = id.as_str().context("无效影片")?;
        let prior = saved(app, &job.id, id).await?;
        let complete = prior.as_ref().is_some_and(|(s, _)| s == "succeeded");
        let mut item = if let Some((_, SqlJson(item))) = prior {
            item
        } else if let Some(preview) = source {
            saved(app, preview, id)
                .await?
                .context("预览记录不存在")?
                .1
                .0
        } else {
            inspect(app, settings, &rules, id)
                .await
                .unwrap_or_else(|e| Item {
                    error: Some(e.to_string()),
                    ..Default::default()
                })
        };
        if source.is_some()
            && !complete
            && let Err(e) = write_movie(app, job, settings, &rules, id, &mut item).await
        {
            item.error = Some(e.to_string())
        }
        let mut affected_movie = false;
        let n = failures.len();
        if !item.library_id.is_empty() {
            libraries.insert(item.library_id.clone(), item.library.clone());
        }
        if let Some(err) = &item.error {
            if err == "没有 NFO 文件" {
                missing += 1
            } else {
                errors += 1
            }
            if source.is_some() && item.files.iter().any(|f| !f.after.is_empty()) {
                failures.push(json!({"movie_id":id,"title":item.title,"error":err}))
            }
        }
        for f in &item.files {
            files += 1;
            if f.error.is_some() {
                errors += 1
            }
            if f.after.is_empty() {
                if f.error.is_none() {
                    unchanged += 1
                }
                continue;
            }
            affected_movie = true;
            changed += 1;
            if f.done {
                updated += 1
            }
            if let Some(error) = &f.error {
                failures.push(json!({"movie_id":id,"title":item.title,"file":f.name,"error":error}))
            }
            for change in &f.changes {
                match change["action"].as_str() {
                    Some("remove") => remove += 1,
                    Some("merge") => merge += 1,
                    _ => replace += 1,
                }
            }
        }
        if affected_movie {
            affected_libraries.insert(item.library_id.clone());
            affected += 1
        }
        if !complete {
            cancelled = stopped(app, job).await?;
            save(
                app,
                job,
                id,
                &item,
                if cancelled {
                    "cancelled"
                } else if failures.len() > n {
                    "failed"
                } else {
                    "succeeded"
                },
            )
            .await?;
            if cancelled {
                break;
            }
        }
        if position % 25 == 0 || position + 1 == ids.len() {
            let mut tx = app.db.begin().await?;
            db::event(
                &mut tx,
                Some(&job.id),
                "job.progress",
                json!({"completed":position+1,"total":ids.len()}),
            )
            .await?;
            tx.commit().await?;
        }
    }
    Ok(
        json!({"movies":ids.len(),"files":files,"unchanged":unchanged,"missing":missing,"changed":changed,"affected":affected,"affected_libraries":affected_libraries.len(),"errors":errors,"replace":replace,"remove":remove,"merge":merge,"updated":updated,"libraries":libraries,"succeeded":updated,"failures":failures,"cancelled":cancelled}),
    )
}

#[derive(Deserialize)]
pub struct Filters {
    offset: Option<i64>,
    q: Option<String>,
    library_id: Option<String>,
    rule: Option<String>,
    action: Option<String>,
}
#[utoipa::path(get,operation_id="nfo_mapping_report",path="/api/v1/nfo-mappings/previews/{id}",params(("id"=String,Path),("offset"=Option<i64>,Query),("q"=Option<String>,Query),("library_id"=Option<String>,Query),("rule"=Option<String>,Query),("action"=Option<String>,Query)),responses((status=200,body=Object)))]
pub async fn report(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(filters): Query<Filters>,
) -> Result<Json<Value>> {
    let row=sqlx::query("SELECT status,config,result,error,json_array_length(payload,'$.selection.movie_ids') AS total,(SELECT count(*) FROM steps WHERE job_id=jobs.id) AS processed,(SELECT a.id FROM jobs a WHERE a.kind='apply_nfo_mappings' AND json_extract(a.payload,'$.preview_id')=jobs.id LIMIT 1) AS apply_id FROM jobs WHERE id=? AND kind IN (?,?)")
    .bind(&id).bind(PREVIEW).bind(APPLY).fetch_optional(&app.db).await?.ok_or_else(Error::missing)?;
    let summary = row.get::<Option<SqlJson<Value>>, _>("result").map(|v| v.0);
    let settings = model::decode_snapshot(row.get("config"))?;
    let mut items = vec![];
    let mut total = 0i64;
    if summary.is_some() {
        let rows=sqlx::query("WITH changes AS (
        SELECT s.rowid AS seq, f.key AS num, c.key AS change_num,s.name AS movie_id,
        coalesce(nullif(nullif(s.detail->>'title',s.name),''),lm.title,'影片不可用') AS title,s.detail->>'library' AS library,
        f.value->>'name' AS file,f.value->>'done' AS done, coalesce(f.value->>'error',s.detail->>'error') AS error,c.value AS diff
        FROM steps s LEFT JOIN library_movies lm ON lm.id=s.name
        LEFT JOIN json_each(s.detail,'$.files') f LEFT JOIN json_each(f.value,'$.changes') c
        WHERE s.job_id=? AND (?='' OR s.detail->>'library_id'=?)
        AND (?='' OR EXISTS(SELECT 1 FROM json_each(c.value,'$.rules') WHERE value=?))
        ) SELECT *,count(*) OVER() AS count FROM changes
        WHERE instr(lower(title||' '||coalesce(file,'')),lower(?))>0
        AND ((?='' AND (diff IS NOT NULL OR error IS NOT NULL)) OR ?=diff->>'action' OR (?='error' AND error IS NOT NULL))
        ORDER BY seq,num,change_num LIMIT 50 OFFSET ?")
        .bind(&id).bind(filters.library_id.as_deref().unwrap_or_default()).bind(&filters.library_id)
        .bind(filters.rule.as_deref().unwrap_or_default()).bind(&filters.rule).bind(filters.q.unwrap_or_default())
        .bind(filters.action.as_deref().unwrap_or_default()).bind(&filters.action).bind(&filters.action)
        .bind(filters.offset.unwrap_or_default().max(0)).fetch_all(&app.db).await?;
        for r in rows {
            total = r.get("count");
            items.push(json!({"movie_id":r.get::<String,_>("movie_id"),"title":r.get::<String,_>("title"),"library":r.get::<String,_>("library"),"file":r.get::<Option<String>,_>("file"),"done":r.get::<Option<bool>,_>("done"),"error":r.get::<Option<String>,_>("error"),"diff":r.get::<Option<SqlJson<Value>>,_>("diff").map(|x|x.0)}));
        }
    }
    Ok(Json(
        json!({"status":row.get::<String,_>("status"),"error":row.get::<Option<String>,_>("error"),"apply_id":row.get::<Option<String>,_>("apply_id"),"processed":row.get::<i64,_>("processed"),"movies":row.get::<i64,_>("total"),"summary":summary,"rules":settings.nfo_mappings,"items":items,"total":total}),
    ))
}
