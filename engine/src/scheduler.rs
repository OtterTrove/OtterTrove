use crate::{App, db, model::*, organize};
use anyhow::{Context, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::{path::Path, time::Duration};
use tokio::task::JoinSet;

pub(crate) async fn check_scrape_queue(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    payload: &Value,
    retry_job: Option<&str>,
) -> crate::error::Result<()> {
    let removed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM json_each(?) ids JOIN media m ON m.id=ids.value
         WHERE m.queue_removal IS NOT NULL AND NOT EXISTS (
           SELECT 1 FROM metadata_revisions r WHERE r.job_id=? AND r.media_id=m.id AND r.reason='scrape'))",
    )
    .bind(sqlx::types::Json(&payload["media_ids"]))
    .bind(retry_job)
    .fetch_one(&mut **tx)
    .await?;
    if removed {
        return Err(crate::error::Error::conflict(
            "部分条目已移出整理队列，请重新扫描或选择其他条目",
        ));
    }
    Ok(())
}

pub async fn submit(app: &App, request: JobRequest, key: &str) -> anyhow::Result<(String, bool)> {
    ensure!(!app.stop.is_cancelled(), "服务正在停止领取新任务");
    ensure!(
        !app.external.restricted() || !matches!(request, JobRequest::ResetOrganize { .. }),
        "请在工作台提交整理重置"
    );
    ensure!(
        !key.is_empty() && key.len() <= 128,
        "需要有效的 Idempotency-Key"
    );
    let mut payload = serde_json::to_value(&request)?;
    let hash = hex::encode(Sha256::digest(payload.to_string().as_bytes()));
    ensure!(!app.stop.is_cancelled(), "服务正在停止领取新任务");
    if let Some(row) = sqlx::query("SELECT id,request_hash FROM jobs WHERE idempotency_key=?")
        .bind(key)
        .fetch_optional(&app.db)
        .await?
    {
        ensure!(
            row.get::<String, _>("request_hash") == hash,
            "幂等键已经用于其他请求"
        );
        return Ok((row.get("id"), false));
    }
    let (mut revision, mut settings) = db::settings(&app.db).await?;
    match &request {
        JobRequest::Scan { library_id } => {
            crate::workflow::active_work(&app.db, library_id)
                .await
                .map_err(|e| anyhow::anyhow!(e.1))?;
        }
        JobRequest::IndexLibrary { media_library_id } => {
            crate::workflow::media_library(&app.db, media_library_id)
                .await
                .map_err(|e| anyhow::anyhow!(e.1))?;
        }
        JobRequest::RescrapeLibrary { .. } | JobRequest::ResetOrganize { .. } => {}
        JobRequest::Scrape { media_ids } => {
            ensure!(
                !media_ids.is_empty() && media_ids.len() <= 500,
                "每批请选择 1–500 个条目"
            );
            for id in media_ids {
                db::media(&app.db, id).await?;
            }
        }
        JobRequest::Probe { source, identifier } => {
            ensure!(
                SOURCES.contains(&source.as_str())
                    && !identifier.is_empty()
                    && identifier.len() <= 100,
                "来源或番号无效"
            );
        }
        JobRequest::Organize { plan_id } => {
            let plan = organize::load(&app.db, plan_id).await?;
            ensure!(
                matches!(plan.status.as_str(), "confirmed" | "needs_attention"),
                "计划尚未确认或已提交"
            );
            organize::validate(app, &plan, false).await?;
            revision = plan.config_revision;
            settings = organize::snapshot(&app.db, &plan).await?;
        }
    }
    let id = id();
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    // Repeat under the SQLite write transaction: concurrent requests can share
    // an idempotency key or reference the same organization plan.
    if let Some(row) = sqlx::query("SELECT id,request_hash FROM jobs WHERE idempotency_key=?")
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?
    {
        ensure!(
            row.get::<String, _>("request_hash") == hash,
            "幂等键已经用于其他请求"
        );
        return Ok((row.get("id"), false));
    }
    if matches!(request, JobRequest::Scrape { .. }) {
        check_scrape_queue(&mut tx, &payload, None)
            .await
            .map_err(|e| anyhow::anyhow!(e.1))?;
    }
    if let JobRequest::Organize { plan_id } | JobRequest::ResetOrganize { plan_id, .. } = &request {
        let status: String = sqlx::query_scalar("SELECT status FROM plans WHERE id=?")
            .bind(plan_id)
            .fetch_one(&mut *tx)
            .await?;
        ensure!(
            matches!(status.as_str(), "confirmed" | "needs_attention"),
            "计划状态已变化"
        );
        if let Some((job_id, kind, request_hash)) = sqlx::query_as::<_, (String, String, String)>(
            "SELECT id,kind,request_hash FROM jobs WHERE kind IN ('organize','reset_organize')
             AND json_extract(payload,'$.plan_id')=? AND status IN ('queued','running') LIMIT 1",
        )
        .bind(plan_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            if kind == "reset_organize" && request_hash == hash {
                return Ok((job_id, false));
            }
            anyhow::bail!("这次整理已有任务在排队或运行");
        }
        if matches!(request, JobRequest::ResetOrganize { .. }) {
            organize::check_reset_boundary(&mut tx, plan_id).await?;
        }
    }
    if let JobRequest::Scan { library_id } = &request {
        let archived: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM archived_work_directories WHERE id=?)")
                .bind(library_id)
                .fetch_one(&mut *tx)
                .await?;
        ensure!(!archived, "工作目录已移除");
    }
    if let JobRequest::RescrapeLibrary { selection, mode } = &request {
        let movie_ids = crate::library_index::freeze_selection(&mut tx, selection).await?;
        payload = serde_json::to_value(JobRequest::RescrapeLibrary {
            selection: MovieSelection::Movies { movie_ids },
            mode: *mode,
        })?;
    }
    sqlx::query("INSERT INTO jobs(id,kind,status,payload,config,config_revision,idempotency_key,request_hash) VALUES(?,?,'queued',?,?,?,?,?)").bind(&id).bind(request.kind()).bind(payload.to_string()).bind(encode_snapshot(&settings)?).bind(revision).bind(key).bind(hash).execute(&mut *tx).await?;
    if app.external.restricted() && matches!(request, JobRequest::Organize { .. }) {
        crate::api::external::policy::mark(&mut tx, &id).await?;
    }
    db::event(
        &mut tx,
        Some(&id),
        "job.created",
        json!({"kind":request.kind(),"status":"queued"}),
    )
    .await?;
    tx.commit().await?;
    app.wake.notify_one();
    Ok((id, true))
}

pub async fn recover(app: &App) -> anyhow::Result<()> {
    let jobs: Vec<Job> = sqlx::query_as("SELECT * FROM jobs WHERE status='running'")
        .fetch_all(&app.db)
        .await?;
    for job in jobs {
        if job.kind == "organize" {
            let plan_id = job.payload["plan_id"]
                .as_str()
                .context("整理任务缺少计划")?;
            let plan = organize::load(&app.db, plan_id).await?;
            if plan.status == "completed" {
                db::finish(
                    &app.db,
                    &job.id,
                    "succeeded",
                    json!({"recovered":true,"plan_id":plan_id}),
                    None,
                )
                .await?;
                continue;
            }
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
            db::finish(
                &app.db,
                &job.id,
                "needs_attention",
                Value::Null,
                Some("整理中断，文件保持日志状态；检查后可重试接续".into()),
            )
            .await?;
        } else if job.cancel_requested {
            db::finish(&app.db, &job.id, "cancelled", Value::Null, None).await?;
        } else {
            let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
            if job.kind == "scrape" {
                sqlx::query("DELETE FROM steps WHERE job_id=? AND status='running'")
                    .bind(&job.id)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query("UPDATE jobs SET status='queued',updated_at=unixepoch() WHERE id=?")
                .bind(&job.id)
                .execute(&mut *tx)
                .await?;
            db::event(
                &mut tx,
                Some(&job.id),
                "job.recovered",
                json!({"status":"queued"}),
            )
            .await?;
            tx.commit().await?;
        }
    }
    Ok(())
}
pub async fn run(app: App) -> anyhow::Result<()> {
    recover(&app).await?;
    let mut running = JoinSet::new();
    loop {
        let (_, settings) = db::settings(&app.db).await?;
        if !app.stop.is_cancelled() {
            while !app.stop.is_cancelled() && running.len() < settings.concurrency {
                let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
                let job: Option<Job> = sqlx::query_as(
                    "SELECT * FROM jobs WHERE status='queued' ORDER BY created_at,id LIMIT 1",
                )
                .fetch_optional(&mut *tx)
                .await?;
                let Some(job) = job else {
                    break;
                };
                sqlx::query("UPDATE jobs SET status='running',attempt=attempt+1,updated_at=unixepoch() WHERE id=?").bind(&job.id).execute(&mut *tx).await?;
                db::event(
                    &mut tx,
                    Some(&job.id),
                    "job.updated",
                    json!({"status":"running"}),
                )
                .await?;
                tx.commit().await?;
                let app = app.clone();
                running.spawn(async move {
                    let _tracking = app.progress.track(&job);
                    let outcome = execute(&app, &job).await;
                    let (cancelled, status) = match (
                        &outcome,
                        db::cancelled(&app.db, &job.id).await.unwrap_or(false),
                    ) {
                        (Ok(result), _) if result["cancelled"] == true => (true, "cancelled"),
                        (Ok(result), _)
                            if result["succeeded"] == 0
                                && result["failures"].as_array().is_some_and(|v| !v.is_empty()) =>
                        {
                            (false, "failed")
                        }
                        (Ok(result), _)
                            if result["failures"].as_array().is_some_and(|v| !v.is_empty()) =>
                        {
                            (false, "partially_completed")
                        }
                        (Ok(result), _)
                            if result["warnings"]
                                .as_array()
                                .is_some_and(|warnings| !warnings.is_empty()) =>
                        {
                            (false, "completed_with_warnings")
                        }
                        (Ok(_), _) => (false, "succeeded"),
                        (Err(_), true) if job.kind != "organize" => (true, "cancelled"),
                        (Err(_), _) if job.kind == "organize" => (false, "needs_attention"),
                        _ => (false, "failed"),
                    };
                    let (result, error) = match outcome {
                        Ok(v) => (v, None),
                        Err(e) => (
                            Value::Null,
                            if cancelled { None } else { Some(e.to_string()) },
                        ),
                    };
                    if let Err(error) = db::finish(&app.db, &job.id, status, result, error).await {
                        tracing::error!(%error,"failed to finish job");
                    }
                });
            }
        }
        if app.stop.is_cancelled() && running.is_empty() {
            break;
        }
        tokio::select! {
            result=running.join_next(),if !running.is_empty()=>{if let Some(Err(error))=result{tracing::error!(%error,"task panicked; restart will reconcile its journal");}},
            _=app.wake.notified()=>{},
            _=tokio::time::sleep(Duration::from_millis(250))=>{},
        }
    }
    app.worker.close().await;
    Ok(())
}
pub(crate) async fn step(
    app: &App,
    job: &Job,
    name: &str,
    status: &str,
    detail: Value,
) -> anyhow::Result<()> {
    match name {
        "scan:discover" => app.progress.update(&job.id,json!({"phase":"scan_walk","completed":detail["entries"],"candidates":detail["candidates"]})),
        "organize:files" => app.progress.update(&job.id,detail.clone()),
        _ => {}
    }
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    save_step(&mut tx, job, name, status, &detail).await?;
    db::event(
        &mut tx,
        Some(&job.id),
        "job.progress",
        json!({"step":name,"status":status,"detail":detail}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn save_step(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    job: &Job,
    name: &str,
    status: &str,
    detail: &Value,
) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO steps(job_id,name,status,detail) VALUES(?,?,?,?) ON CONFLICT(job_id,name) DO UPDATE SET status=excluded.status,detail=excluded.detail")
        .bind(&job.id).bind(name).bind(status).bind(detail.to_string()).execute(&mut **tx).await?;
    Ok(())
}

async fn scrape_step(
    app: &App,
    job: &Job,
    id: &str,
    status: &str,
    detail: Value,
) -> anyhow::Result<()> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    save_step(&mut tx, job, id, status, &detail).await?;
    db::event(
        &mut tx,
        Some(&job.id),
        "media.activity",
        json!({"media_id":id,"status":status}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}
async fn execute(app: &App, job: &Job) -> anyhow::Result<Value> {
    if db::cancelled(&app.db, &job.id).await? {
        anyhow::bail!(
            "{}",
            if job.kind == "organize" {
                organize::CANCELLED
            } else {
                "任务已取消。"
            }
        );
    }
    let config: String = sqlx::query_scalar("SELECT config FROM jobs WHERE id=?")
        .bind(&job.id)
        .fetch_one(&app.db)
        .await?;
    let settings = decode_snapshot(&config)?;
    if matches!(
        job.kind.as_str(),
        "preview_nfo_mappings" | "apply_nfo_mappings"
    ) {
        return crate::nfo_mappings::execute(app, job, &settings).await;
    }
    let request: JobRequest = serde_json::from_value(job.payload.0.clone())?;
    match request {
        JobRequest::Scan { library_id } => {
            crate::scan::execute(app, job, &library_id, &settings).await
        }
        JobRequest::IndexLibrary { media_library_id } => {
            crate::library_index::execute(app, job, &media_library_id, &settings).await
        }
        JobRequest::RescrapeLibrary { selection, mode } => {
            let MovieSelection::Movies { movie_ids } = selection else {
                anyhow::bail!("重新刮削任务缺少已确认的影片清单");
            };
            crate::library_rescrape::execute(app, job, &settings, movie_ids, mode).await
        }
        JobRequest::Scrape { mut media_ids } => {
            let mut seen = std::collections::HashSet::new();
            media_ids.retain(|id| seen.insert(id.clone()));
            let mut failures = Vec::new();
            let mut count = 0;
            let mut cancelled = false;
            for (index, id) in media_ids.iter().enumerate() {
                app.progress.count(job, "scrape", index, media_ids.len());
                if db::cancelled(&app.db, &job.id).await? {
                    cancelled = true;
                    break;
                }
                let previous: Option<(String, sqlx::types::Json<Value>)> = sqlx::query_as(
                    "SELECT status,detail FROM steps WHERE job_id=? AND name=? AND status IN ('succeeded','failed')
                     UNION ALL SELECT 'succeeded','{}' WHERE EXISTS (
                       SELECT 1 FROM metadata_revisions WHERE job_id=? AND media_id=? AND reason='scrape')
                     ORDER BY status DESC LIMIT 1",
                ).bind(&job.id).bind(id).bind(&job.id).bind(id).fetch_optional(&app.db).await?;
                if let Some((status, detail)) = previous {
                    if status == "succeeded" {
                        count += 1;
                    } else {
                        failures.push(json!({"media_id":id,"error":detail["error"]}));
                    }
                    continue;
                }
                match scrape(app, job, id, &settings).await {
                    Ok(()) => count += 1,
                    Err(error) => {
                        if db::cancelled(&app.db, &job.id).await? {
                            cancelled = true;
                            scrape_step(app, job, id, "cancelled", json!({"media_id":id})).await?;
                            break;
                        }
                        failures.push(json!({"media_id":id,"error":error.to_string()}));
                        scrape_step(
                            app,
                            job,
                            id,
                            "failed",
                            json!({"media_id":id,"error":error.to_string()}),
                        )
                        .await?;
                    }
                }
            }
            Ok(json!({"succeeded":count,"failures":failures,"cancelled":cancelled}))
        }
        JobRequest::Organize { plan_id } => organize::execute(app, job, &plan_id, &settings).await,
        JobRequest::ResetOrganize { plan_id, preview } => {
            organize::reset(app, job, &plan_id, preview).await
        }
        JobRequest::Probe { source, identifier } => {
            app.progress.source(job, 0, 1, &source);
            let result = fetch_source(
                app,
                &source,
                &identifier,
                &settings,
                FetchMode::RecordHealth,
            )
            .await?;
            // An unsupported manual sample is still a result. Preserve the breaker.
            if result["status"] == "not_applicable" {
                sqlx::query("INSERT INTO source_health(source,status,error,observed_at) VALUES(?,'not_applicable',?,unixepoch()) ON CONFLICT(source) DO UPDATE SET status=excluded.status,error=excluded.error,observed_at=excluded.observed_at")
                    .bind(&source).bind(result["error"].as_str()).execute(&app.db).await?;
            }
            step(
                app,
                job,
                &source,
                result["status"].as_str().unwrap_or("failed"),
                result.clone(),
            )
            .await?;
            Ok(result)
        }
    }
}
pub use crate::identifier::identify as identifier;
#[derive(PartialEq, Eq)]
pub(crate) enum FetchMode {
    RecordHealth,
    Preview,
}

pub(crate) async fn fetch_source(
    app: &App,
    source: &str,
    identifier: &str,
    settings: &Settings,
    mode: FetchMode,
) -> anyhow::Result<Value> {
    let Some(identity) = crate::registry::route(source, &crate::identifier::parse_text(identifier))
    else {
        return Ok(
            json!({"source":source,"status":"not_applicable","data":{},"raw":{},"error":"来源不支持此标识类型"}),
        );
    };
    // The keyed mutex serializes each source across all jobs, not just within a batch.
    let source_lock = app.worker.source_lock(source).await;
    let _guard = source_lock.lock().await;
    let cooldown: Option<i64> =
        sqlx::query_scalar("SELECT cooldown_until FROM source_health WHERE source=?")
            .bind(source)
            .fetch_optional(&app.db)
            .await?;
    if cooldown.is_some_and(|until| until > now()) {
        return Ok(
            json!({"source":source,"status":"circuit_open","data":{},"raw":{},"error":"来源处于冷却期"}),
        );
    }
    let mut result = Value::Null;
    for attempt in 0..=settings.retries {
        if let Some(options) = settings.source_options.get(source) {
            tokio::time::sleep(Duration::from_millis(options.minimum_interval_ms)).await;
        }
        let params = json!({"source":source,"identifier":identity.canonical,"identification":identity,"settings":provider_settings(app,source,settings)?});
        result = match app
            .worker
            .call(
                "scrape",
                params,
                Duration::from_secs(settings.timeout_seconds + 5),
            )
            .await
        {
            Ok(v) => v,
            Err(error) => {
                let status = if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                {
                    "dependency_unavailable"
                } else if error
                    .downcast_ref::<tokio::time::error::Elapsed>()
                    .is_some()
                {
                    "deadline_exceeded"
                } else {
                    "worker_error"
                };
                json!({"source":source,"status":status,"data":{},"raw":{},"error":"适配进程无法完成操作；请检查诊断记录"})
            }
        };
        if !matches!(
            result["status"].as_str(),
            Some("network_error" | "rate_limited")
        ) || attempt == settings.retries
        {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1 << attempt.min(4))).await;
    }
    if mode == FetchMode::Preview {
        return Ok(result);
    }
    let status = result["status"].as_str().unwrap_or("parse_error");
    let failed = matches!(
        status,
        "network_error" | "rate_limited" | "blocked" | "challenge_required" | "geoblocked"
    );
    sqlx::query("INSERT INTO source_health(source,failures,cooldown_until,status,error,observed_at) VALUES(?,?,?, ?,?,unixepoch()) ON CONFLICT(source) DO UPDATE SET failures=CASE WHEN ? THEN failures+1 ELSE 0 END,cooldown_until=CASE WHEN ? AND failures>=1 THEN unixepoch()+min(300,10*(1<<min(failures,5))) ELSE 0 END,status=excluded.status,error=excluded.error,observed_at=excluded.observed_at").bind(source).bind(i64::from(failed)).bind(0i64).bind(status).bind(result["error"].as_str()).bind(failed).bind(failed).execute(&app.db).await?;
    Ok(result)
}
pub fn provider_settings(app: &App, source: &str, settings: &Settings) -> anyhow::Result<Value> {
    ensure!(SOURCES.contains(&source), "来源无效");
    let mut value = crate::worker::context(settings);
    if let Some(options) = settings.source_options.get(source) {
        value["extra_requests"] = json!(options.extra_requests);
    }
    if let Some(rows) = crate::credentials::load(app, source)? {
        value["credential_source"] = json!(source);
        value["scoped_cookies"] = json!(rows);
    }
    if let Some(path) = value["ca_bundle"].as_str() {
        ensure!(Path::new(path).is_file(), "自定义 CA 文件不存在");
    }
    Ok(value)
}
pub(crate) fn ordered_sources<'a>(
    settings: &'a Settings,
    identification: &crate::identifier::Identification,
) -> Vec<&'a String> {
    use crate::identifier::IdentifierKind;
    let mut sources: Vec<_> = match identification.kind {
        IdentifierKind::Cid => settings.source_orders.cid.iter().collect(),
        IdentifierKind::Fc2 => settings.source_orders.fc2.iter().collect(),
        IdentifierKind::Getchu => settings.source_orders.getchu.iter().collect(),
        IdentifierKind::Gyutto => settings.source_orders.gyutto.iter().collect(),
        _ => settings.sources.iter().collect(),
    };
    if identification.kind == IdentifierKind::Cid && !identification.dvd_ids.is_empty() {
        for source in &settings.sources {
            if !sources.contains(&source) {
                sources.push(source);
            }
        }
    }
    sources
}
async fn scrape(app: &App, job: &Job, id: &str, settings: &Settings) -> anyhow::Result<()> {
    let _execution = app.executions.lock(id).await;
    ensure!(!db::cancelled(&app.db, &job.id).await?, "cancelled");
    scrape_step(app, job, id, "running", json!({"media_id":id})).await?;
    let media = db::media(&app.db, id).await?;
    let ident = &media.identifier;
    use crate::identifier::IdentifierKind;
    let identification = crate::identifier::parse_text(ident);
    ensure!(
        identification.kind != IdentifierKind::Unknown,
        "标识尚未确认，不能将文件名提交给来源"
    );
    let sources = ordered_sources(settings, &identification);
    let mut merged = serde_json::Map::new();
    let mut origins = serde_json::Map::new();
    let total = sources.len();
    for (index, source) in sources.into_iter().enumerate() {
        app.progress.source(job, index, total, source);
        ensure!(!db::cancelled(&app.db, &job.id).await?, "cancelled");
        step(
            app,
            job,
            &format!("{id}:{source}"),
            "running",
            json!({"media_id":id,"source":source}),
        )
        .await?;
        let result = fetch_source(app, source, ident, settings, FetchMode::RecordHealth).await?;
        let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("INSERT INTO source_runs(id,media_id,source,job_id,status,raw,normalized,error) VALUES(?,?,?,?,?,?,?,?)")
            .bind(crate::model::id()).bind(id).bind(source).bind(&job.id).bind(result["status"].as_str().unwrap_or("parse_error"))
            .bind(result.get("raw").unwrap_or(&json!({})).to_string()).bind(result.get("data").unwrap_or(&json!({})).to_string()).bind(result["error"].as_str()).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO source_results(media_id,source,status,data,error) VALUES(?,?,?,?,?) ON CONFLICT(media_id,source) DO UPDATE SET status=excluded.status,data=excluded.data,error=excluded.error,updated_at=unixepoch()")
            .bind(id).bind(source).bind(result["status"].as_str().unwrap_or("parse_error")).bind(result.to_string()).bind(result["error"].as_str()).execute(&mut *tx).await?;
        db::event(
            &mut tx,
            Some(&job.id),
            "source.result",
            json!({"media_id":id,"source":source,"status":result["status"]}),
        )
        .await?;
        tx.commit().await?;
        if let Some(data) = result["data"].as_object() {
            crate::metadata::merge(&mut merged, &mut origins, source, data);
        }
        step(
            app,
            job,
            &format!("{id}:{source}"),
            result["status"].as_str().unwrap_or("failed"),
            result.clone(),
        )
        .await?;
    }
    app.progress.source(job, total, total, "");
    let mut translated = None;
    if merged.contains_key("title")
        && let Some(t) = &settings.translation
    {
        let mut network = crate::worker::context(settings);
        network["timeout_seconds"] = json!(t.timeout_seconds);
        network["proxy"] = json!(t.proxy);
        match async {
            let key = crate::credentials::translation_key(app, &t.engine)?;
            app.worker
                .call(
                    "translate",
                    json!({"metadata":merged,"translation":t,"settings":network,"credential":key}),
                    Duration::from_secs(t.timeout_seconds + 5),
                )
                .await
        }
        .await
        {
            Ok(mut result) => {
                let preview_id = crate::model::id();
                result["digest"] = result["id"].clone();
                result["id"] = json!(preview_id);
                let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
                sqlx::query("INSERT INTO translation_runs(id,media_id,job_id,status,value) VALUES(?,?,?,'succeeded',?)")
                    .bind(&preview_id).bind(id).bind(&job.id).bind(result.to_string()).execute(&mut *tx).await?;
                db::event(
                    &mut tx,
                    Some(&job.id),
                    "translation.preview",
                    json!({"media_id":id,"translation_id":preview_id}),
                )
                .await?;
                tx.commit().await?;
                translated = Some(result);
            }
            Err(error) => {
                sqlx::query("INSERT INTO translation_runs(id,media_id,job_id,status,value,error) VALUES(?,?,?,'failed','{}',?)")
                    .bind(crate::model::id()).bind(id).bind(&job.id).bind(error.to_string()).execute(&app.db).await?;
                step(
                    app,
                    job,
                    &format!("{id}:translation"),
                    "failed",
                    json!({"error":"翻译失败，保留原文"}),
                )
                .await?
            }
        }
    }
    if let Some(t) = translated {
        merged.insert("translation".into(), t);
    }
    let _guard = app.writes.lock().await;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let cancelled: bool = sqlx::query_scalar("SELECT cancel_requested FROM jobs WHERE id=?")
        .bind(&job.id)
        .fetch_one(&mut *tx)
        .await?;
    ensure!(!cancelled, "cancelled");
    if merged.contains_key("title") {
        let changed = sqlx::query("UPDATE media SET metadata=?,origins=?,revision=revision+1 WHERE id=? AND revision=? AND NOT EXISTS (SELECT 1 FROM plans WHERE media_id=media.id AND status IN ('executing','needs_attention'))")
            .bind(Value::Object(merged).to_string())
            .bind(Value::Object(origins).to_string())
            .bind(id)
            .bind(media.revision)
            .execute(&mut *tx)
            .await?.rows_affected();
        ensure!(changed == 1, "刮削期间条目已修改或正在整理，请刷新后重试");
        crate::metadata::revision(&mut tx, id, "scrape", Some(&job.id)).await?;
        save_step(&mut tx, job, id, "succeeded", &json!({"media_id":id})).await?;
        db::event(
            &mut tx,
            Some(&job.id),
            "media.updated",
            json!({"media_id":id}),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    } else {
        tx.commit().await?;
        anyhow::bail!("没有来源返回有效标题，请查看来源结果")
    }
}
