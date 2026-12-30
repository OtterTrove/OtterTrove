//! Independent allowlisted API. Both transports run with the same restricted App.
use super::*;
use crate::{
    library_index,
    playground::{self, PreviewRequest},
    workflow,
};
use tokio_util::sync::CancellationToken;
pub(crate) mod access;
mod mcp;
pub(crate) mod policy;
pub use access::Access;

fn routes(app: App, stop: CancellationToken) -> Router {
    let rpc = mcp::service(app.clone(), stop);
    Router::new()
        .route("/mcp", axum::routing::post_service(rpc))
        .route("/v1/health", get(status))
        .route("/v1/capabilities", get(status))
        .route("/v1/openapi.json", get(openapi))
        .route("/v1/workbench", get(workbench))
        .route("/v1/work-directories", get(workflow::works))
        .route("/v1/media-libraries", get(workflow::libraries))
        .route("/v1/media", get(media))
        .route("/v1/media/{id}", get(media_detail))
        .route("/v1/media/{id}/review", put(review))
        .route("/v1/media/{id}/files", put(repair_group))
        .route("/v1/media/{id}/translation", put(review_translation))
        .route("/v1/media/{id}/history", get(media_history))
        .route("/v1/media/{id}/plans", post(create_plan))
        .route("/v1/identify", post(identify))
        .route("/v1/settings/suffix-preview", post(preview_suffix))
        .route(
            "/v1/playground",
            post(preview).layer(DefaultBodyLimit::max(65536)),
        )
        .route("/v1/sources", get(source_status))
        .route(
            "/v1/organization-settings",
            get(policy::organization).put(policy::update),
        )
        .route("/v1/plans/{id}", get(get_plan))
        .route("/v1/plans/{id}/confirm", post(confirm_plan))
        .route("/v1/plans/{id}/abandon", post(abandon_plan))
        .route("/v1/plans/{id}/journal", get(plan_journal))
        .route("/v1/jobs", get(jobs).post(create_job))
        .route("/v1/jobs/{id}", get(job_detail))
        .route("/v1/jobs/{id}/retry", post(retry))
        .route("/v1/jobs/{id}/cancel", post(cancel))
        .route("/v1/library-movies", get(library_index::movies))
        .route("/v1/library-movies/{id}", get(library_index::detail))
        .route(
            "/v1/library-filter-values",
            get(library_index::filter_values),
        )
        .route("/v1/events", get(changes))
        .fallback(|| async { Error::missing() })
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .with_state(app)
}
#[utoipa::path(get,path="/v1/openapi.json",responses((status=200,body=Object)))]
async fn openapi() -> Json<Value> {
    Json(contract())
}
#[utoipa::path(get,path="/v1/health",responses((status=200,body=Object)))]
async fn status() -> Json<Value> {
    Json(
        json!({"application":"OtterTrove","version":env!("CARGO_PKG_VERSION"),"api_version":1,
        "job_kinds":["scan","scrape","organize","probe","index_library","rescrape_library"],
        "modes":["copy","move","hardlink","metadata_only"],"registered_directories_only":true}),
    )
}
#[utoipa::path(post,path="/v1/identify",request_body=PreviewRequest,responses((status=200,body=Object)))]
async fn identify(
    State(app): State<App>,
    Json(input): Json<PreviewRequest>,
) -> Result<Json<Value>> {
    playground::identify(&app, input).await
}
#[utoipa::path(post,path="/v1/playground",request_body=PreviewRequest,responses((status=200,body=Object)))]
async fn preview(State(app): State<App>, Json(input): Json<PreviewRequest>) -> Result<Json<Value>> {
    let mut stream = Box::pin(playground::preview_values(app, input).await?);
    let mut events = Vec::new();
    let mut bytes = 0;
    while let Some(value) = stream.next().await {
        bytes += value.to_string().len();
        if bytes > 4 * 1024 * 1024 {
            return Err(Error::bad("预览结果过大，请减少文件数量"));
        }
        events.push(value);
    }
    Ok(Json(json!({"events":events})))
}
#[utoipa::path(get,path="/v1/sources",responses((status=200,body=Object)))]
async fn source_status(State(app): State<App>) -> Result<Json<Value>> {
    let Json(mut list) = source_list(&app, false).await?;
    if let Some(items) = list["items"].as_array_mut() {
        for item in items.iter_mut().filter_map(Value::as_object_mut) {
            for key in ["login_available", "login_state", "credentials_saved_at"] {
                item.remove(key);
            }
        }
    }
    Ok(Json(list))
}
#[utoipa::path(get,path="/v1/events",params(("after"=Option<i64>,Query),("Last-Event-ID"=Option<i64>,Header)),responses((status=200,content_type="text/event-stream",body=String)))]
async fn changes(
    State(app): State<App>,
    headers: HeaderMap,
    Query(cursor): Query<Cursor>,
    axum::Extension(guard): axum::Extension<access::StreamGuard>,
) -> impl IntoResponse {
    event_stream(app, headers, cursor, None, Some(guard))
}

#[derive(OpenApi)]
#[openapi(
    paths(
        openapi,
        status,
        identify,
        preview,
        source_status,
        changes,
        policy::organization,
        policy::update,
        super::workbench,
        crate::workflow::works,
        crate::workflow::libraries,
        super::media,
        super::media_detail,
        super::review,
        super::repair_group,
        super::review_translation,
        super::media_history,
        super::create_plan,
        super::preview_suffix,
        super::get_plan,
        super::confirm_plan,
        super::abandon_plan,
        super::plan_journal,
        super::jobs,
        super::create_job,
        super::job_detail,
        super::cancel,
        super::retry,
        crate::library_index::movies,
        crate::library_index::detail,
        crate::library_index::filter_values
    ),
    components(schemas(JobRequest, Job, Media, MediaFile, Plan, Operation, Event))
)]
struct ExternalContract;
pub fn contract() -> Value {
    let mut doc = json!(ExternalContract::openapi());
    doc["info"]["title"] = json!("OtterTrove External API");
    doc["info"]["description"] = json!(
        "Use a single API key header when verification is enabled. Local exemption is controlled by the workbench. Submit jobs with a unique Idempotency-Key and poll /v1/jobs/{id}."
    );
    doc["components"]["securitySchemes"] = json!({
        "bearer":{"type":"http","scheme":"bearer"},"apiKey":{"type":"apiKey","name":"X-API-Key","in":"header"}
    });
    doc["security"] = json!([{"bearer":[]},{"apiKey":[]},{}]);
    doc["components"]["schemas"]["ApiError"] = json!({"type":"object","required":["error"],"properties":{"error":{"type":"object","required":["code","message"],"properties":{"code":{"type":"integer"},"message":{"type":"string"}}}}});
    let mut paths = serde_json::Map::new();
    for (path, mut methods) in doc["paths"].take().as_object().unwrap().clone() {
        for operation in methods.as_object_mut().unwrap().values_mut() {
            for (code, description) in [
                ("400", "Invalid input"),
                ("401", "API key required"),
                ("403", "Access denied"),
                ("404", "Not found"),
                ("409", "Revision or state conflict"),
                ("413", "Request too large"),
                ("415", "Expected application/json"),
                ("422", "Invalid fields"),
                ("429", "Too many attempts"),
                ("500", "Engine error"),
            ] {
                operation["responses"][code] = json!({"description":description,"content":{"application/json":{"schema":{"$ref":"#/components/schemas/ApiError"}}}});
            }
        }
        paths.insert(path.trim_start_matches("/api").to_owned(), methods);
    }
    let mut capabilities = paths["/v1/health"].clone();
    capabilities["get"]["operationId"] = json!("capabilities");
    paths.insert("/v1/capabilities".into(), capabilities);
    doc["paths"] = Value::Object(paths);
    doc
}
