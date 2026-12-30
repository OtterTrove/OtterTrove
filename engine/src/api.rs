pub mod external;
mod media_queue;
mod updates;

use crate::{
    App, auth, db,
    error::{Error, Result},
    model::*,
    organize, scheduler,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{
        IntoResponse, Sse,
        sse::{Event as SseEvent, KeepAlive},
    },
    routing::{get, post, put},
};
use futures_util::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::Row;
use std::{
    convert::Infallible,
    path::{Path as FsPath, PathBuf},
    time::Duration,
};
use utoipa::{OpenApi, ToSchema};

#[derive(OpenApi)]
#[openapi(
    paths(
        external::access::status,
        external::access::save,
        external::access::create_key,
        external::access::revoke_key,
        health,
        updates::check_update,
        crate::playground::preview,
        workbench,
        crate::workflow::works,
        crate::workflow::add_work,
        crate::workflow::edit_work,
        crate::workflow::remove_work,
        crate::workflow::libraries,
        crate::workflow::add_library,
        crate::workflow::edit_library,
        crate::workflow::remove_library,
        crate::workflow::set_default,
        crate::library_index::movies,
        crate::library_index::filter_values,
        crate::library_index::detail,
        crate::nfo_mappings::edit::get,
        crate::nfo_mappings::edit::patch,
        crate::nfo_mappings::test,
        crate::nfo_mappings::batch::preview,
        crate::nfo_mappings::batch::apply,
        crate::nfo_mappings::batch::report,
        crate::library_index::poster,
        crate::library_index::video,
        media,
        media_queue::remove,
        media_detail,
        review,
        repair_group,
        media_history,
        review_translation,
        jobs,
        create_job,
        job_detail,
        cancel,
        retry,
        settings,
        save_settings,
        test_proxy,
        translation_credential_status,
        save_translation_credential,
        clear_translation_credential,
        preview_suffix,
        create_plan,
        get_plan,
        plan_journal,
        confirm_plan,
        abandon_plan,
        sources,
        save_credentials,
        crate::source_login::start,
        crate::source_login::cancel,
        crate::source_login::clear
    ),
    components(schemas(
        Media,
        MediaFile,
        Job,
        JobRequest,
        Settings,
        Translation,
        Plan,
        Operation,
        Event,
        Review,
        VersionedSettings,
        ProxyTest,
        ProxyTestResult,
        TranslationCredentialStatus,
        TranslationCredentialInput,
        crate::catalog::PageMedia,
        crate::catalog::MediaItem,
        PageJobs,
        Accepted
    ))
)]
pub struct Contract;

pub fn router(app: App, dist: PathBuf) -> Router {
    let cors = if let Some(origin) = &app.allowed_origin {
        tower_http::cors::CorsLayer::new()
            .allow_origin(
                origin
                    .parse::<axum::http::HeaderValue>()
                    .expect("valid origin"),
            )
            .allow_methods([
                axum::http::Method::GET,
                axum::http::Method::POST,
                axum::http::Method::PUT,
                axum::http::Method::PATCH,
                axum::http::Method::DELETE,
            ])
            .allow_headers([
                axum::http::header::CONTENT_TYPE,
                axum::http::header::AUTHORIZATION,
                axum::http::header::HeaderName::from_static("x-ottertrove-setup-token"),
                axum::http::header::HeaderName::from_static("x-ottertrove-local"),
                axum::http::header::HeaderName::from_static("x-ottertrove-native"),
                axum::http::header::HeaderName::from_static("idempotency-key"),
            ])
    } else {
        tower_http::cors::CorsLayer::new()
    };
    Router::new()
        .merge(external::access::routes())
        .route(
            "/api/v1/library-movies/{id}/nfo",
            get(crate::nfo_mappings::get).patch(crate::nfo_mappings::patch),
        )
        .route("/api/v1/nfo-mappings/test", post(crate::nfo_mappings::test))
        .route(
            "/api/v1/nfo-mappings/previews",
            post(crate::nfo_mappings::preview),
        )
        .route(
            "/api/v1/nfo-mappings/previews/{id}",
            get(crate::nfo_mappings::report),
        )
        .route(
            "/api/v1/nfo-mappings/previews/{id}/apply",
            post(crate::nfo_mappings::apply),
        )
        .route("/api/v1/health", get(health))
        .route("/api/v1/updates/check", post(updates::check_update))
        .route("/api/v1/auth/status", get(auth::status))
        .route("/api/v1/auth/setup", post(auth::setup))
        .route("/api/v1/auth/login", post(auth::login))
        .route("/api/v1/auth/access", put(auth::save_access))
        .route("/api/v1/auth/password", put(auth::update_password))
        .route("/api/v1/auth/logout", post(auth::logout))
        .route("/api/v1/directories", get(crate::directories::browse))
        .route("/api/v1/directories/pick", post(crate::directories::pick))
        .route(
            "/api/v1/settings/pick-ca",
            post(crate::directories::pick_ca),
        )
        .route(
            "/api/v1/work-directories",
            get(crate::workflow::works).post(crate::workflow::add_work),
        )
        .route(
            "/api/v1/work-directories/{id}",
            put(crate::workflow::edit_work).delete(crate::workflow::remove_work),
        )
        .route(
            "/api/v1/media-libraries",
            get(crate::workflow::libraries).post(crate::workflow::add_library),
        )
        .route(
            "/api/v1/media-libraries/{id}",
            put(crate::workflow::edit_library).delete(crate::workflow::remove_library),
        )
        .route(
            "/api/v1/media-libraries/{id}/default",
            put(crate::workflow::set_default),
        )
        .route("/api/v1/library-movies", get(crate::library_index::movies))
        .route(
            "/api/v1/library-filter-values",
            get(crate::library_index::filter_values),
        )
        .route(
            "/api/v1/library-movies/{id}",
            get(crate::library_index::detail),
        )
        .route(
            "/api/v1/library-movies/{id}/poster",
            get(crate::library_index::poster),
        )
        .route(
            "/api/v1/library-movies/{id}/videos/{file}",
            get(crate::library_index::video),
        )
        .route("/api/v1/media", get(media))
        .route("/api/v1/media/queue/remove", post(media_queue::remove))
        .route("/api/v1/workbench", get(workbench))
        .route("/api/v1/media/{id}", get(media_detail))
        .route("/api/v1/media/{id}/review", put(review))
        .route("/api/v1/media/{id}/files", put(repair_group))
        .route("/api/v1/media/{id}/history", get(media_history))
        .route("/api/v1/media/{id}/translation", put(review_translation))
        .route("/api/v1/media/{id}/plans", post(create_plan))
        .route("/api/v1/jobs", get(jobs).post(create_job))
        .route("/api/v1/jobs/{id}", get(job_detail))
        .route("/api/v1/jobs/{id}/cancel", post(cancel))
        .route("/api/v1/jobs/{id}/retry", post(retry))
        .route("/api/v1/plans/{id}", get(get_plan))
        .route("/api/v1/plans/{id}/journal", get(plan_journal))
        .route("/api/v1/plans/{id}/confirm", post(confirm_plan))
        .route("/api/v1/plans/{id}/abandon", post(abandon_plan))
        .route("/api/v1/settings/suffix-preview", post(preview_suffix))
        .route("/api/v1/settings", get(settings).put(save_settings))
        .route("/api/v1/settings/test-proxy", post(test_proxy))
        .route(
            "/api/v1/settings/translation-credential/{engine}",
            get(translation_credential_status)
                .put(save_translation_credential)
                .delete(clear_translation_credential),
        )
        .route(
            "/api/v1/playground",
            post(crate::playground::preview).layer(DefaultBodyLimit::max(65536)),
        )
        .route("/api/v1/sources", get(sources))
        .route(
            "/api/v1/sources/{id}/credentials",
            put(save_credentials).delete(crate::source_login::clear),
        )
        .route(
            "/api/v1/sources/{id}/login",
            post(crate::source_login::start).delete(crate::source_login::cancel),
        )
        .route("/api/v1/events", get(events))
        .route("/api/v1/backup", post(backup))
        .route("/api/v1/backup/download", post(download_backup))
        .route("/api/v1/diagnostics", get(diagnostics))
        .route("/api/v1/shutdown", post(shutdown))
        .route(
            "/api/v1/openapi.json",
            get(|| async { Json(Contract::openapi()) }),
        )
        .route(
            "/api/v1/{*path}",
            axum::routing::any(|| async { StatusCode::NOT_FOUND }),
        )
        .fallback_service(tower_http::services::ServeDir::new(&dist).fallback(
            tower_http::services::ServeFile::new(dist.join("index.html")),
        ))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            auth::middleware,
        ))
        .layer(cors)
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .layer(
            tower_http::set_header::SetResponseHeaderLayer::if_not_present(
                axum::http::header::X_CONTENT_TYPE_OPTIONS,
                axum::http::HeaderValue::from_static("nosniff"),
            ),
        )
        .with_state(app)
}
#[utoipa::path(get,path="/api/v1/health",responses((status=200,body=Object)))]
async fn health() -> Json<Value> {
    Json(
        json!({"version":env!("CARGO_PKG_VERSION"),"api_version":1,"platform":std::env::consts::OS,"native_picker":crate::directories::native_available(),"fault_injection":cfg!(feature="fault-injection")}),
    )
}
/// Resolve the closest existing directory without creating anything during preview.
pub(crate) fn output_candidate(path: &FsPath) -> Result<(PathBuf, bool)> {
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(Error::bad("输出目录请填写不含上级跳转的绝对路径"));
    }
    let mut base = path;
    let mut suffix = Vec::new();
    loop {
        match std::fs::symlink_metadata(base) {
            Ok(_) => {
                let mut resolved = std::fs::canonicalize(base)
                    .map_err(|_| Error::bad("输出目录或其上级不可访问"))?;
                if !resolved.is_dir() {
                    return Err(Error::bad("输出路径或其上级不是目录"));
                }
                let exists = suffix.is_empty();
                for component in suffix.into_iter().rev() {
                    resolved.push(component);
                }
                return Ok((resolved, exists));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                suffix.push(
                    base.file_name()
                        .ok_or_else(|| Error::bad("输出目录所在磁盘或挂载不可用"))?,
                );
                base = base
                    .parent()
                    .ok_or_else(|| Error::bad("输出目录缺少可访问的上级目录"))?;
            }
            Err(_) => return Err(Error::bad("无法读取输出目录，请检查访问权限")),
        }
    }
}
#[derive(Deserialize)]
struct Pagination {
    #[serde(default)]
    offset: i64,
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    q: String,
}
fn default_limit() -> i64 {
    50
}
impl Pagination {
    fn check(&self) -> Result<()> {
        if self.offset < 0 || !(1..=200).contains(&self.limit) || self.q.len() > 200 {
            Err(Error::bad("分页参数无效"))
        } else {
            Ok(())
        }
    }
}
#[utoipa::path(get,path="/api/v1/media",params(("offset"=Option<i64>,Query),("limit"=Option<i64>,Query),("q"=Option<String>,Query),("library_id"=Option<String>,Query),("phase"=Option<String>,Query),("stage"=Option<String>,Query,description="not_scraped, scraped, or in_library")),responses((status=200,body=crate::catalog::PageMedia)))]
async fn media(
    State(app): State<App>,
    Query(page): Query<crate::catalog::CatalogQuery>,
) -> Result<Json<crate::catalog::PageMedia>> {
    Ok(Json(crate::catalog::media(&app, &page).await?))
}
#[utoipa::path(get,path="/api/v1/workbench",params(("library_id"=Option<String>,Query),("view"=Option<String>,Query,description="queue returns queued/running counts and live measurements for active jobs in the unfiltered workbench")),responses((status=200,body=Object)))]
async fn workbench(
    State(app): State<App>,
    Query(page): Query<crate::catalog::CatalogQuery>,
) -> Result<Json<Value>> {
    Ok(Json(crate::catalog::summary(&app, &page).await?))
}
#[derive(Serialize, ToSchema)]
struct MediaDetail {
    media: Media,
    files: Vec<MediaFile>,
    sources: Vec<Value>,
    plans: Vec<Value>,
}
#[utoipa::path(get,path="/api/v1/media/{id}",params(("id"=String,Path)),responses((status=200,body=MediaDetail)))]
async fn media_detail(State(app): State<App>, Path(id): Path<String>) -> Result<Json<MediaDetail>> {
    let media = db::media(&app.db, &id).await?;
    let files = db::files(&app.db, &id).await?;
    let rows = sqlx::query(
        "SELECT source,status,data,error FROM source_results WHERE media_id=? ORDER BY source",
    )
    .bind(&id)
    .fetch_all(&app.db)
    .await?;
    let sources:Vec<Value>=rows.iter().map(|r|json!({"source":r.get::<String,_>("source"),"status":r.get::<String,_>("status"),"data":serde_json::from_str::<Value>(r.get("data")).unwrap_or_default(),"error":r.get::<Option<String>,_>("error")})).collect();
    let rows = sqlx::query(
        "SELECT id,status,created_at,value->>'mode' AS mode FROM plans WHERE media_id=? ORDER BY created_at DESC,rowid DESC LIMIT 20",
    )
    .bind(&id)
    .fetch_all(&app.db)
    .await?;
    let plans: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({"id":r.get::<String,_>("id"),"status":r.get::<String,_>("status"),
            "created_at":r.get::<i64,_>("created_at"),"mode":r.get::<Option<String>,_>("mode")})
        })
        .collect();
    Ok(Json(MediaDetail {
        media,
        files,
        sources,
        plans,
    }))
}
#[derive(Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub revision: i64,
    pub identifier: Option<String>,
    pub fields: Value,
    #[serde(default)]
    pub unlock: Vec<String>,
}
#[utoipa::path(put,path="/api/v1/media/{id}/review",params(("id"=String,Path)),request_body=Review,responses((status=200,body=Media)))]
async fn review(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<Review>,
) -> Result<Json<Media>> {
    let _guard = app.writes.lock().await;
    if app.external.restricted() {
        external::policy::review(&body)?;
    }
    if !body.fields.is_object() {
        return Err(Error::bad("审阅字段必须是对象"));
    }
    crate::metadata::validate(body.fields.as_object().unwrap())?;
    if body.unlock.iter().any(|field| {
        !crate::metadata::FIELDS.contains(&field.as_str()) || body.fields.get(field).is_some()
    }) {
        return Err(Error::bad("解除锁定字段无效或与本次设置重复"));
    }
    let original = db::media(&app.db, &id).await?;
    let mut reviewed = original.reviewed.0.clone();
    let mut provenance = original.review_provenance.0.clone();
    let overrides = reviewed
        .as_object_mut()
        .ok_or_else(|| Error::bad("审阅数据无效"))?;
    for field in &body.unlock {
        overrides.remove(field);
        provenance.as_object_mut().unwrap().remove(field);
    }
    for (field, value) in body.fields.as_object().unwrap() {
        overrides.insert(field.clone(), value.clone());
        if original.reviewed.get(field) != Some(value) || provenance[field]["kind"] != "translation"
        {
            provenance[field] = json!({"kind":"manual"});
        }
    }
    let mut identification = original.identification.0.clone();
    let identifier = if let Some(value) = body.identifier {
        identification = crate::identifier::parse_text(&value);
        if identification.canonical.is_empty() {
            return Err(Error::bad("无法识别输入标识"));
        }
        identification.manual_locked = true;
        identification.canonical.clone()
    } else {
        original.identifier
    };
    if identifier.is_empty() || identifier.len() > 100 {
        return Err(Error::bad("番号无效"));
    }
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let executing: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM plans WHERE media_id=? AND status IN ('executing','needs_attention')",
    )
    .bind(&id)
    .fetch_one(&mut *tx)
    .await?;
    if executing > 0 {
        return Err(Error::conflict(
            "条目存在执行或待核对计划，请先接续或作废计划",
        ));
    }
    let updated = sqlx::query(
        "UPDATE media SET reviewed=?,review_provenance=?,identifier=?,identification=?,grouping_state=CASE WHEN identifier='' THEN 'ready' ELSE grouping_state END,revision=revision+1 WHERE id=? AND revision=?",
    )
    .bind(reviewed.to_string())
    .bind(provenance.to_string())
    .bind(identifier)
    .bind(serde_json::to_string(&identification).map_err(|e|Error::bad(e.to_string()))?)
    .bind(&id)
    .bind(body.revision)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(Error::conflict("条目已变化，请刷新后重新审阅"));
    }
    crate::metadata::revision(&mut tx, &id, "review", None).await?;
    db::event(&mut tx, None, "media.updated", json!({"media_id":id})).await?;
    tx.commit().await?;
    Ok(Json(db::media(&app.db, &id).await?))
}
#[utoipa::path(put,path="/api/v1/media/{id}/translation",params(("id"=String,Path)),request_body=crate::translation::TranslationReview,responses((status=200,body=Object)))]
async fn review_translation(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<crate::translation::TranslationReview>,
) -> Result<Json<Value>> {
    Ok(Json(crate::translation::review(&app, &id, body).await?))
}
#[utoipa::path(get,path="/api/v1/media/{id}/history",params(("id"=String,Path),("offset"=Option<i64>,Query),("limit"=Option<i64>,Query)),responses((status=200,body=Object)))]
async fn media_history(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(page): Query<Pagination>,
) -> Result<Json<Value>> {
    page.check()?;
    db::media(&app.db, &id).await?;
    let revisions=sqlx::query("SELECT revision,reason,job_id,metadata,reviewed,origins,created_at FROM metadata_revisions WHERE media_id=? ORDER BY revision DESC LIMIT ? OFFSET ?")
        .bind(&id).bind(page.limit).bind(page.offset).fetch_all(&app.db).await?;
    let sources=sqlx::query("SELECT id,source,job_id,status,raw,normalized,error,created_at FROM source_runs WHERE media_id=? ORDER BY created_at DESC,rowid DESC LIMIT ? OFFSET ?")
        .bind(&id).bind(page.limit).bind(page.offset).fetch_all(&app.db).await?;
    let revisions:Vec<_>=revisions.iter().map(|r|json!({"revision":r.get::<i64,_>("revision"),"reason":r.get::<String,_>("reason"),"job_id":r.get::<Option<String>,_>("job_id"),"metadata":r.get::<sqlx::types::Json<Value>,_>("metadata").0,"reviewed":r.get::<sqlx::types::Json<Value>,_>("reviewed").0,"origins":r.get::<sqlx::types::Json<Value>,_>("origins").0,"created_at":r.get::<i64,_>("created_at")})).collect();
    let sources:Vec<_>=sources.iter().map(|r|json!({"id":r.get::<String,_>("id"),"source":r.get::<String,_>("source"),"job_id":r.get::<Option<String>,_>("job_id"),"status":r.get::<String,_>("status"),"raw":r.get::<sqlx::types::Json<Value>,_>("raw").0,"normalized":r.get::<sqlx::types::Json<Value>,_>("normalized").0,"error":r.get::<Option<String>,_>("error"),"created_at":r.get::<i64,_>("created_at")})).collect();
    Ok(Json(
        json!({"revisions":revisions,"sources":sources,"offset":page.offset,"limit":page.limit}),
    ))
}
#[utoipa::path(put,path="/api/v1/media/{id}/files",params(("id"=String,Path)),request_body=crate::grouping::GroupRepair,responses((status=200,body=Vec<Media>)))]
async fn repair_group(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<crate::grouping::GroupRepair>,
) -> Result<Json<Vec<Media>>> {
    Ok(Json(crate::grouping::repair(&app, &id, body).await?))
}
#[derive(Serialize, ToSchema)]
pub struct PageJobs {
    pub items: Vec<Job>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}
#[utoipa::path(get,path="/api/v1/jobs",params(("offset"=Option<i64>,Query),("limit"=Option<i64>,Query),("status"=Option<String>,Query),("kind"=Option<String>,Query),("library_id"=Option<String>,Query),("plan_id"=Option<String>,Query)),responses((status=200,body=PageJobs)))]
async fn jobs(
    State(app): State<App>,
    Query(page): Query<crate::catalog::CatalogQuery>,
) -> Result<Json<PageJobs>> {
    let (items, total) = crate::catalog::jobs(&app, &page).await?;
    Ok(Json(PageJobs {
        items,
        total,
        offset: page.offset,
        limit: page.limit,
    }))
}
#[derive(Serialize, ToSchema)]
pub struct Accepted {
    pub job_id: String,
}
#[utoipa::path(post,path="/api/v1/jobs",request_body=JobRequest,params(("Idempotency-Key"=String,Header)),responses((status=202,body=Accepted)))]
async fn create_job(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<JobRequest>,
) -> Result<(StatusCode, Json<Accepted>)> {
    let key = headers
        .get("idempotency-key")
        .and_then(|x| x.to_str().ok())
        .ok_or_else(|| Error::bad("缺少 Idempotency-Key"))?;
    let (id, _) = scheduler::submit(&app, body, key).await?;
    Ok((StatusCode::ACCEPTED, Json(Accepted { job_id: id })))
}
#[derive(Serialize, ToSchema)]
struct JobDetail {
    job: Job,
    steps: Vec<Value>,
}
#[utoipa::path(get,path="/api/v1/jobs/{id}",params(("id"=String,Path)),responses((status=200,body=JobDetail)))]
async fn job_detail(State(app): State<App>, Path(id): Path<String>) -> Result<Json<JobDetail>> {
    let mut tx = app.db.begin().await?;
    let mut job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(Error::missing)?;
    crate::catalog::job_names(&mut tx, std::slice::from_mut(&mut job), true).await?;
    if matches!(
        job.kind.as_str(),
        "preview_nfo_mappings" | "apply_nfo_mappings"
    ) {
        // The potentially large per-file manifest is available only via the paginated report.
        tx.commit().await?;
        return Ok(Json(JobDetail { job, steps: vec![] }));
    }
    let rows = sqlx::query("SELECT name,status,detail FROM steps WHERE job_id=? ORDER BY rowid")
        .bind(&id)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    let steps:Vec<Value>=rows.iter().map(|r|json!({"name":r.get::<String,_>("name"),"status":r.get::<String,_>("status"),"detail":serde_json::from_str::<Value>(r.get("detail")).unwrap_or_default()})).collect();
    Ok(Json(JobDetail { job, steps }))
}
#[utoipa::path(post,path="/api/v1/jobs/{id}/cancel",params(("id"=String,Path)),responses((status=200,body=Object)))]
async fn cancel(State(app): State<App>, Path(id): Path<String>) -> Result<Json<Value>> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    if app.external.restricted() && sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE id=? AND kind IN ('preview_nfo_mappings','apply_nfo_mappings','reset_organize'))").bind(&id).fetch_one(&mut *tx).await?{return Err(Error::missing())}
    if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE id=? AND kind='reset_organize' AND status='running')").bind(&id).fetch_one(&mut *tx).await? {
        return Err(Error::conflict("重置已开始，请等待核对和清理完成"));
    }
    let changed=sqlx::query("UPDATE jobs SET cancel_requested=1,status=CASE WHEN status='queued' THEN 'cancelled' ELSE status END WHERE id=? AND status IN ('queued','running')").bind(&id).execute(&mut *tx).await?.rows_affected();
    if changed == 0 {
        return Err(Error::conflict("任务已经结束或不存在"));
    }
    db::event(&mut tx, Some(&id), "job.cancel_requested", json!({})).await?;
    tx.commit().await?;
    Ok(Json(json!({"cancel_requested":true})))
}
#[utoipa::path(post,path="/api/v1/jobs/{id}/retry",params(("id"=String,Path)),responses((status=202,body=Accepted)))]
async fn retry(
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Accepted>)> {
    let _guard = app.writes.lock().await;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let job: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
        .bind(&id)
        .fetch_one(&mut *tx)
        .await?;
    if app.external.restricted()
        && matches!(
            job.kind.as_str(),
            "preview_nfo_mappings" | "apply_nfo_mappings" | "reset_organize"
        )
    {
        return Err(Error::missing());
    }
    let retryable = ["failed", "needs_attention", "cancelled"].contains(&job.status.as_str())
        || matches!(
            job.kind.as_str(),
            "scrape" | "rescrape_library" | "apply_nfo_mappings"
        ) && job.status == "partially_completed";
    if !retryable {
        return Err(Error::conflict("仅失败、中断或取消的任务可以重试"));
    }
    if job.kind == "scrape" {
        scheduler::check_scrape_queue(&mut tx, &job.payload, Some(&id)).await?;
        sqlx::query(
            "DELETE FROM steps WHERE job_id=? AND status!='succeeded'
                     AND name IN (SELECT value FROM json_each(?, '$.media_ids'))",
        )
        .bind(&id)
        .bind(&job.payload)
        .execute(&mut *tx)
        .await?;
    }
    if matches!(job.kind.as_str(), "organize" | "reset_organize") {
        let plan_id = job.payload["plan_id"].as_str().unwrap_or("");
        let plan = organize::load(&app.db, plan_id).await?;
        if job.kind == "organize" {
            if !matches!(plan.status.as_str(), "confirmed" | "needs_attention") {
                return Err(Error::conflict("计划已经作废或完成"));
            }
            organize::validate(&app, &plan, false).await?;
        } else if plan.status != "abandoned" {
            if !matches!(plan.status.as_str(), "confirmed" | "needs_attention") {
                return Err(Error::conflict("这次整理已不能重置"));
            }
            organize::check_reset_boundary(&mut tx, plan_id).await?;
        }
        let active:i64=sqlx::query_scalar("SELECT count(*) FROM jobs WHERE id!=? AND kind IN ('organize','reset_organize') AND json_extract(payload,'$.plan_id')=? AND status IN ('queued','running')").bind(&id).bind(&plan.id).fetch_one(&mut *tx).await?;
        if active > 0 {
            return Err(Error::conflict("该计划已有活动任务"));
        }
    }
    if app.external.restricted() && job.kind == "organize" {
        external::policy::mark(&mut tx, &id).await?;
    }
    sqlx::query("UPDATE jobs SET status='queued',cancel_requested=0,error=NULL,result=NULL,updated_at=unixepoch() WHERE id=?").bind(&id).execute(&mut *tx).await?;
    db::event(
        &mut tx,
        Some(&id),
        "job.retried",
        json!({"status":"queued"}),
    )
    .await?;
    tx.commit().await?;
    app.wake.notify_one();
    Ok((StatusCode::ACCEPTED, Json(Accepted { job_id: id })))
}
#[derive(Deserialize, Serialize, ToSchema)]
pub struct VersionedSettings {
    pub revision: i64,
    pub settings: Settings,
}
#[derive(Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct SuffixPreviewInput {
    filename: String,
    suffix: crate::suffix::SuffixSettings,
    #[serde(default)]
    ignored_identifier_patterns: Vec<String>,
}
#[derive(Serialize, ToSchema)]
struct SuffixPreview {
    identifier: String,
    disc: Option<i64>,
    standard: Option<String>,
    genres: Vec<String>,
    tags: Vec<String>,
}
#[utoipa::path(post,path="/api/v1/settings/suffix-preview",request_body=SuffixPreviewInput,responses((status=200,body=SuffixPreview)))]
async fn preview_suffix(Json(input): Json<SuffixPreviewInput>) -> Result<Json<SuffixPreview>> {
    input.suffix.validate()?;
    if input.filename.is_empty()
        || input.filename.len() > 4096
        || input.filename.contains(['/', '\\'])
    {
        return Err(Error::bad("请输入单个文件名"));
    }
    if input.ignored_identifier_patterns.len() > 100
        || input
            .ignored_identifier_patterns
            .iter()
            .any(|s| s.len() > 1000)
    {
        return Err(Error::bad("扫描正则无效"));
    }
    let path = FsPath::new(&input.filename);
    let matcher = crate::suffix::Matcher::new(&input.suffix);
    let parsed = matcher.parse(crate::suffix::stem(path));
    let ident = crate::identifier::parse_stem(
        path,
        &crate::identifier::compile_ignored(&input.ignored_identifier_patterns)
            .map_err(|e| Error::bad(e.to_string()))?,
        None,
        parsed.base,
    );
    let mapped = parsed.rule.filter(|_| input.suffix.write_nfo);
    Ok(Json(SuffixPreview {
        identifier: ident.canonical,
        disc: parsed.disc,
        standard: parsed.rule.map(|r| r.standard.clone()),
        genres: crate::suffix::distinct(
            mapped
                .into_iter()
                .flat_map(|r| r.genres.iter().map(String::as_str)),
        ),
        tags: crate::suffix::distinct(
            mapped
                .into_iter()
                .flat_map(|r| r.tags.iter().map(String::as_str)),
        ),
    }))
}
#[utoipa::path(get,path="/api/v1/settings",responses((status=200,body=VersionedSettings)))]
async fn settings(State(app): State<App>) -> Result<Json<VersionedSettings>> {
    let (revision, settings) = db::settings(&app.db).await?;
    Ok(Json(VersionedSettings { revision, settings }))
}
#[derive(Serialize, ToSchema)]
struct TranslationCredentialStatus {
    configured: bool,
}

#[derive(Deserialize, ToSchema)]
struct TranslationCredentialInput {
    key: String,
}

#[utoipa::path(get,path="/api/v1/settings/translation-credential/{engine}",params(("engine"=String,Path)),responses((status=200,body=TranslationCredentialStatus)))]
async fn translation_credential_status(
    State(app): State<App>,
    Path(engine): Path<String>,
) -> Result<Json<TranslationCredentialStatus>> {
    let path = crate::credentials::translation_key_path(&app, &engine)?;
    Ok(Json(TranslationCredentialStatus {
        configured: path.try_exists().map_err(anyhow::Error::from)?,
    }))
}

#[utoipa::path(put,path="/api/v1/settings/translation-credential/{engine}",params(("engine"=String,Path)),request_body=TranslationCredentialInput,responses((status=200,body=TranslationCredentialStatus)))]
async fn save_translation_credential(
    State(app): State<App>,
    Path(engine): Path<String>,
    Json(input): Json<TranslationCredentialInput>,
) -> Result<Json<TranslationCredentialStatus>> {
    let _guard = app.writes.lock().await;
    crate::credentials::save_translation_key(&app, &engine, &input.key)?;
    Ok(Json(TranslationCredentialStatus { configured: true }))
}

#[utoipa::path(delete,path="/api/v1/settings/translation-credential/{engine}",params(("engine"=String,Path)),responses((status=200,body=TranslationCredentialStatus)))]
async fn clear_translation_credential(
    State(app): State<App>,
    Path(engine): Path<String>,
) -> Result<Json<TranslationCredentialStatus>> {
    let _guard = app.writes.lock().await;
    crate::credentials::clear_translation_key(&app, &engine)?;
    Ok(Json(TranslationCredentialStatus { configured: false }))
}

#[derive(Deserialize, ToSchema)]
struct ProxyTest {
    proxy: String,
    #[serde(default)]
    disable_tls_verification: bool,
    #[serde(default)]
    ca_bundle: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
struct ProxyTestResult {
    ok: bool,
    message: String,
}

#[utoipa::path(post,path="/api/v1/settings/test-proxy",request_body=ProxyTest,responses((status=200,body=ProxyTestResult),(status=400,description="代理地址无效")))]
async fn test_proxy(
    State(app): State<App>,
    Json(input): Json<ProxyTest>,
) -> Result<Json<ProxyTestResult>> {
    let proxy = input.proxy.trim();
    if !reqwest::Url::parse(proxy).is_ok_and(|url| {
        url.host().is_some() && ["http", "https", "socks5", "socks5h"].contains(&url.scheme())
    }) {
        return Err(Error::bad(
            "请填写包含主机名的 HTTP、HTTPS 或 SOCKS5 代理地址。",
        ));
    }
    if !input.disable_tls_verification {
        crate::worker::validate_ca_bundle(input.ca_bundle.as_deref())?;
    }
    let network = crate::worker::network_context(
        Some(proxy),
        8,
        input.disable_tls_verification,
        input.ca_bundle.as_deref(),
    );
    let value = app
        .worker
        .call(
            "test_proxy",
            json!({"settings": network}),
            Duration::from_secs(12),
        )
        .await
        .map_err(|err| {
            if err.is::<tokio::time::error::Elapsed>() {
                Error(
                    StatusCode::GATEWAY_TIMEOUT,
                    "代理测试超时，请稍后重试。".into(),
                )
            } else {
                Error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "来源适配进程未能完成代理测试。".into(),
                )
            }
        })?;
    Ok(Json(serde_json::from_value(value).map_err(|_| {
        Error(StatusCode::BAD_GATEWAY, "代理测试响应无效。".into())
    })?))
}

#[utoipa::path(put,path="/api/v1/settings",request_body=VersionedSettings,responses((status=200,body=VersionedSettings),(status=422,description="自定义 CA 文件无效")))]
async fn save_settings(
    State(app): State<App>,
    Json(mut body): Json<VersionedSettings>,
) -> Result<Json<VersionedSettings>> {
    let _guard = app.writes.lock().await;
    store_settings(&app, &mut body).await?;
    Ok(Json(body))
}
pub(crate) async fn store_settings(app: &App, body: &mut VersionedSettings) -> Result<()> {
    body.settings.validate()?;
    let (_, current) = db::settings(&app.db).await?;
    if current.ca_bundle != body.settings.ca_bundle {
        crate::worker::validate_ca_bundle(body.settings.ca_bundle.as_deref())
            .map_err(|error| Error(StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    }
    if !app.external.restricted() {
        crate::workflow::canonicalize_rules(app, &mut body.settings.output_rules).await?;
    }
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let changed =
        sqlx::query("UPDATE settings SET value=?,revision=revision+1 WHERE id=1 AND revision=?")
            .bind(serde_json::to_string(&body.settings).map_err(|e| Error::bad(e.to_string()))?)
            .bind(body.revision)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    if changed == 0 {
        return Err(Error::conflict("设置已被修改，请刷新后重试"));
    }
    db::event(
        &mut tx,
        None,
        "settings.updated",
        json!({"revision":body.revision+1}),
    )
    .await?;
    tx.commit().await?;
    app.wake.notify_one();
    body.revision += 1;
    Ok(())
}
#[utoipa::path(post,path="/api/v1/media/{id}/plans",params(("id"=String,Path)),responses((status=201,body=Plan)))]
async fn create_plan(
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Plan>)> {
    let plan = if app.external.restricted() {
        organize::create(&app, &id).await?
    } else {
        organize::preview(&app, &id).await?
    };
    Ok((StatusCode::CREATED, Json(plan)))
}
#[utoipa::path(get,path="/api/v1/plans/{id}",params(("id"=String,Path)),responses((status=200,body=Plan)))]
async fn get_plan(State(app): State<App>, Path(id): Path<String>) -> Result<Json<Plan>> {
    Ok(Json(organize::load(&app.db, &id).await?))
}
#[utoipa::path(get,path="/api/v1/plans/{id}/journal",params(("id"=String,Path)),responses((status=200,body=Object)))]
async fn plan_journal(State(app): State<App>, Path(id): Path<String>) -> Result<Json<Value>> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM plans WHERE id=?)")
        .bind(&id)
        .fetch_one(&app.db)
        .await?;
    if !exists {
        return Err(Error::missing());
    }
    organize::load(&app.db, &id).await?;
    let rows = sqlx::query(
        "SELECT position,status,digest,detail FROM operations WHERE plan_id=? ORDER BY position",
    )
    .bind(&id)
    .fetch_all(&app.db)
    .await?;
    let operations:Vec<Value>=rows.iter().map(|row|json!({"position":row.get::<i64,_>("position"),"status":row.get::<String,_>("status"),"digest":row.get::<Option<String>,_>("digest"),"detail":row.get::<sqlx::types::Json<Value>,_>("detail").0})).collect();
    let rows=sqlx::query("SELECT position,checked_at,error FROM restore_checks WHERE plan_id=? ORDER BY id DESC LIMIT 100").bind(&id).fetch_all(&app.db).await?;
    let checks:Vec<Value>=rows.iter().map(|row|json!({"position":row.get::<i64,_>("position"),"checked_at":row.get::<i64,_>("checked_at"),"error":row.get::<Option<String>,_>("error")})).collect();
    Ok(Json(
        json!({"operations":operations,"restore_checks":checks,"live_file_check":false}),
    ))
}
#[utoipa::path(post,path="/api/v1/plans/{id}/confirm",params(("id"=String,Path)),responses((status=200,body=Plan)))]
async fn confirm_plan(State(app): State<App>, Path(id): Path<String>) -> Result<Json<Plan>> {
    Ok(Json(organize::confirm(&app, &id).await?))
}
#[utoipa::path(post,path="/api/v1/plans/{id}/abandon",params(("id"=String,Path)),responses((status=200,body=Plan)))]
async fn abandon_plan(State(app): State<App>, Path(id): Path<String>) -> Result<Json<Plan>> {
    Ok(Json(organize::abandon(&app, &id).await?))
}
#[utoipa::path(get,path="/api/v1/sources",responses((status=200,body=Object)))]
async fn sources(
    State(app): State<App>,
    axum::Extension(client): axum::Extension<auth::Client>,
) -> Result<Json<Value>> {
    source_list(&app, client.local).await
}
async fn source_list(app: &App, local: bool) -> Result<Json<Value>> {
    let (_, settings) = db::settings(&app.db).await?;
    let mut tx = app.db.begin().await?;
    let rows = sqlx::query("SELECT * FROM source_health")
        .fetch_all(&mut *tx)
        .await?;
    let probes: Vec<(String, String)> = sqlx::query_as(
        "SELECT json_extract(payload,'$.source'),status FROM jobs
         WHERE status IN ('queued','running') AND kind='probe' ORDER BY status DESC",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let local_login = local && crate::source_login::available();
    let sessions = app.logins.lock().await;
    let items:Vec<_>=SOURCES.iter().map(|source|{
        let row=rows.iter().find(|r|r.get::<String,_>("source")==*source);
        let descriptor=crate::registry::sources().iter().find(|item|item.id==*source).expect("registered source");
        let status=row.map(|r|r.get::<String,_>("status")).unwrap_or("unverified".into());
        let availability=match status.as_str(){"ok"=>"usable","blocked"|"client_upgrade_required"|"authentication_required"|"network_error"|"rate_limited"|"geoblocked"|"challenge_required"=>"blocked",_=>descriptor.acceptance.as_str()};
        let enabled=[&settings.sources,&settings.source_orders.cid,&settings.source_orders.fc2,&settings.source_orders.getchu,&settings.source_orders.gyutto].iter().any(|group|group.iter().any(|id|id==source));
        let probe_status = probes.iter().find(|(id,_)|id == *source).map(|(_,status)|status);
        json!({"id":source, "login_available":local_login && descriptor.login.is_some(), "login_state":sessions.status(source), "credentials_saved_at":crate::credentials::saved_at(app,source), "enabled":enabled,"status":status,"availability":availability,"capabilities":descriptor,"cooldown_until":row.map(|r|r.get::<i64,_>("cooldown_until")).unwrap_or(0),"error":row.and_then(|r|r.get::<Option<String>,_>("error")),"observed_at":row.and_then(|r|r.get::<Option<i64>,_>("observed_at")),"probe_status":probe_status})
    }).collect();
    Ok(Json(json!({"items":items})))
}
#[derive(Deserialize)]
struct Cursor {
    #[serde(default)]
    after: i64,
}
#[derive(Deserialize, ToSchema)]
struct Credentials {
    cookies: std::collections::BTreeMap<String, String>,
}
#[utoipa::path(put,path="/api/v1/sources/{id}/credentials",params(("id"=String,Path)),request_body=Credentials,responses((status=200,body=Object)))]
async fn save_credentials(
    State(app): State<App>,
    Path(source): Path<String>,
    Json(body): Json<Credentials>,
) -> Result<Json<Value>> {
    let sessions = app.logins.lock().await;
    if sessions.active(&source) {
        return Err(Error::conflict("请先完成或取消来源登录"));
    }
    let rows = crate::credentials::manual_cookies(&source, body.cookies)?;
    let _guard = app.writes.lock().await;
    crate::credentials::save(&app, &source, &rows, false)?;
    Ok(Json(json!({"saved":true})))
}
async fn events(
    State(app): State<App>,
    axum::Extension(client): axum::Extension<auth::Client>,
    headers: HeaderMap,
    Query(cursor): Query<Cursor>,
) -> Sse<impl Stream<Item = std::result::Result<SseEvent, Infallible>>> {
    event_stream(app, headers, cursor, Some(client), None)
}
fn event_stream(
    app: App,
    headers: HeaderMap,
    cursor: Cursor,
    client: Option<auth::Client>,
    guard: Option<external::access::StreamGuard>,
) -> Sse<impl Stream<Item = std::result::Result<SseEvent, Infallible>>> {
    let mut after = headers
        .get("last-event-id")
        .and_then(|x| x.to_str().ok())
        .and_then(|x| x.parse().ok())
        .unwrap_or(cursor.after);
    Sse::new(async_stream::stream!{
        loop{
            if app.stop.is_cancelled(){break;}
            if let Some(client)=client && !auth::state(&app, client, &headers).await.is_ok_and(|status| status.authenticated) {
                break;
            }
            if guard.as_ref().is_some_and(|g|g.streams.is_cancelled()||g.stop.is_cancelled()){break;}
            let bounds=sqlx::query("SELECT coalesce((SELECT min(id) FROM events),0) AS lo,coalesce((SELECT max(id) FROM events),0) AS hi").fetch_one(&app.db).await;
            if let Ok(bounds)=bounds{let lo:i64=bounds.get("lo");let hi:i64=bounds.get("hi");if after>hi||(after>0&&after<lo.saturating_sub(1)){after=hi;yield Ok(SseEvent::default().event("reset").id(after.to_string()).data("{}"));}}
            match sqlx::query_as::<_,Event>("SELECT * FROM events WHERE id>? ORDER BY id LIMIT 200").bind(after).fetch_all(&app.db).await{
                Ok(events)=>{for event in events{if guard.as_ref().is_some_and(|g|g.streams.is_cancelled()||g.stop.is_cancelled()){return;} after=event.id;if let Ok(value)=serde_json::to_string(&event){yield Ok(SseEvent::default().event("change").id(after.to_string()).data(value));}}},
                Err(_)=>break,
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("keepalive"))
}
async fn backup(State(app): State<App>) -> Result<Json<Value>> {
    let path = app.data.join("backups");
    std::fs::create_dir_all(&path).map_err(|e| Error::bad(e.to_string()))?;
    let name = format!("ottertrove-{}-{}.sqlite3", now(), id());
    db::backup(&app.db, &path.join(&name)).await?;
    Ok(Json(json!({"name":name,"location":"data/backups"})))
}
async fn download_backup(State(app): State<App>) -> Result<impl IntoResponse> {
    // Finish creating the snapshot even if the HTTP client disconnects mid-VACUUM.
    let (file, snapshot, length) = tokio::spawn(async move {
        let snapshot = tempfile::Builder::new()
            .prefix(".backup-export-")
            .tempdir_in(&app.data)?;
        let path = snapshot.path().join("backup.sqlite3");
        db::backup(&app.db, &path).await?;
        let file = tokio::fs::File::open(&path).await?;
        let length = file.metadata().await?.len();
        anyhow::Ok((file, snapshot, length))
    })
    .await
    .map_err(anyhow::Error::from)??;
    let stream = tokio_util::io::ReaderStream::new(file).map(move |chunk| {
        let _keep_snapshot = &snapshot;
        chunk
    });
    Ok((
        [
            (header::CONTENT_TYPE, "application/vnd.sqlite3".into()),
            (header::CONTENT_LENGTH, length.to_string()),
            (header::CACHE_CONTROL, "no-store".into()),
        ],
        Body::from_stream(stream),
    ))
}
async fn diagnostics(State(app): State<App>) -> Result<Json<Value>> {
    let jobs = sqlx::query("SELECT status,count(*) AS count FROM jobs GROUP BY status")
        .fetch_all(&app.db)
        .await?;
    let counts: serde_json::Map<String, Value> = jobs
        .iter()
        .map(|r| (r.get("status"), json!(r.get::<i64, _>("count"))))
        .collect();
    Ok(Json(
        json!({"version":env!("CARGO_PKG_VERSION"),"platform":std::env::consts::OS,"architecture":std::env::consts::ARCH,"jobs":counts,"paths_and_metadata":"redacted"}),
    ))
}
#[derive(Deserialize)]
struct ShutdownOptions {
    #[serde(default)]
    backup: bool,
}
async fn shutdown(
    State(app): State<App>,
    Query(options): Query<ShutdownOptions>,
) -> Result<Json<Value>> {
    if app.desktop_token.is_none() {
        return Err(Error::bad("服务器请使用进程管理器停止"));
    }
    let _guard = app.writes.lock().await;
    if options.backup {
        std::fs::write(app.data.join("update-backup-request"), b"1")
            .map_err(|e| Error::bad(e.to_string()))?;
    }
    app.stop.cancel();
    Ok(Json(json!({"draining":true})))
}
