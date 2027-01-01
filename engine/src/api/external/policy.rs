//! Enforce the external boundary on both newly generated and existing plans.
use super::*;
use crate::workflow::{self, Condition, MatchMode, MediaLibrary, OutputRule};
use anyhow::{Context, ensure};
use schemars::JsonSchema;

pub(crate) async fn mark(
    tx: &mut sqlx::SqliteConnection,
    id: &str,
) -> std::result::Result<(), sqlx::Error> {
    sqlx::query("INSERT OR IGNORE INTO external_jobs(job_id) VALUES(?)")
        .bind(id)
        .execute(tx)
        .await?;
    Ok(())
}
pub fn review(body: &Review) -> Result<()> {
    for field in [
        "cover",
        "big_cover",
        "preview_pics",
        "actress_pics",
        "preview_video",
        "url",
        "magnet",
    ] {
        if body.fields.get(field).is_some_and(|v| !v.is_null()) {
            return Err(Error::bad(format!(
                "外部应用只能清空或解除锁定网络资源字段 {field}"
            )));
        }
    }
    Ok(())
}
const OUTSIDE: &str = "计划输出不在已登记媒体库内，请在工作台处理";
pub(crate) async fn output(app: &App, root: &str) -> anyhow::Result<()> {
    let found: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM media_libraries WHERE path=?)")
            .bind(root)
            .fetch_one(&app.db)
            .await?;
    ensure!(found, "{OUTSIDE}");
    organize::check_root(FsPath::new(root))
}

pub(crate) async fn plan(app: &App, plan: &Plan) -> anyhow::Result<()> {
    let media = db::media(&app.db, &plan.media_id).await?;
    let work = workflow::active_work(&app.db, &media.library_id)
        .await
        .map_err(|_| anyhow::anyhow!("工作目录已移除"))?;
    let source = FsPath::new(&work.root);
    organize::check_root(source)?;
    let target = if plan.mode == "metadata_only" {
        ensure!(plan.destination.is_none(), "{OUTSIDE}");
        source
    } else {
        let root = plan
            .destination
            .as_ref()
            .map(|destination| &destination.root)
            .context(OUTSIDE)?;
        output(app, root).await?;
        FsPath::new(root)
    };
    for input in &plan.inputs {
        organize::authorized(source, FsPath::new(&input.path))?;
    }
    for op in &plan.operations {
        if let Some(path) = &op.source {
            organize::authorized(source, FsPath::new(path))?;
        }
        organize::authorized(target, FsPath::new(&op.target))?;
    }
    if plan
        .operations
        .iter()
        .any(|o| o.url.is_some() || !o.candidates.is_empty())
    {
        let rows: Vec<sqlx::types::Json<Value>> =
            sqlx::query_scalar("SELECT data FROM source_results WHERE media_id=? AND status='ok'")
                .bind(&plan.media_id)
                .fetch_all(&app.db)
                .await?;
        let trusted = |url: &str| {
            rows.iter().any(|row| {
                let data = &row["data"];
                data["cover"] == url
                    || data["big_cover"] == url
                    || data["preview_pics"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|v| v == url))
            })
        };
        for op in &plan.operations {
            ensure!(
                op.url.as_deref().is_none_or(trusted)
                    && op.candidates.iter().all(|c| trusted(&c.url)),
                "计划包含非来源图片，请在工作台处理"
            );
        }
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    name: String,
    enabled: bool,
    mode: MatchMode,
    conditions: Vec<Condition>,
    /// A null target denotes a locked workbench-only rule.
    media_library_id: Option<String>,
}
#[derive(Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Organization {
    revision: i64,
    naming: String,
    mode: String,
    nfo: bool,
    poster: bool,
    fanart: bool,
    extra_fanart: bool,
    ai_crop: bool,
    skip_source_verification: bool,
    output: OutputSettings,
    suffix: crate::suffix::SuffixSettings,
    sources: Vec<String>,
    source_orders: SourceOrders,
    output_rules: Vec<Rule>,
}
fn project(body: VersionedSettings, libs: &[MediaLibrary]) -> Organization {
    let settings = body.settings;
    Organization {
        revision: body.revision,
        naming: settings.naming,
        mode: settings.mode,
        nfo: settings.nfo,
        poster: settings.poster,
        fanart: settings.fanart,
        extra_fanart: settings.extra_fanart,
        ai_crop: settings.ai_crop,
        skip_source_verification: settings.skip_source_verification,
        output: settings.output,
        suffix: settings.suffix,
        sources: settings.sources,
        source_orders: settings.source_orders,
        output_rules: settings
            .output_rules
            .into_iter()
            .map(|r| Rule {
                name: r.name,
                enabled: r.enabled,
                mode: r.mode,
                conditions: r.conditions,
                media_library_id: libs.iter().find(|l| l.path == r.path).map(|l| l.id.clone()),
            })
            .collect(),
    }
}
#[utoipa::path(get,path="/v1/organization-settings",responses((status=200,body=Organization)))]
pub async fn organization(State(app): State<App>) -> Result<Json<Organization>> {
    let _guard = app.writes.lock().await;
    let (revision, settings) = db::settings(&app.db).await?;
    Ok(Json(project(
        VersionedSettings { revision, settings },
        &workflow::library_rows(&app.db).await?,
    )))
}
#[utoipa::path(put,path="/v1/organization-settings",request_body=Organization,responses((status=200,body=Organization)))]
pub async fn update(
    State(app): State<App>,
    Json(input): Json<Organization>,
) -> Result<Json<Organization>> {
    let _guard = app.writes.lock().await;
    let (revision, mut settings) = db::settings(&app.db).await?;
    if revision != input.revision {
        return Err(Error::conflict("设置已变化，请重新读取"));
    }
    let libs = workflow::library_rows(&app.db).await?;
    let mut rules = Vec::new();
    for (index, old) in settings.output_rules.iter().enumerate() {
        if !libs.iter().any(|l| l.path == old.path)
            && input
                .output_rules
                .get(index)
                .is_none_or(|r| r.media_library_id.is_some())
        {
            return Err(Error::bad("不能移除或移动库外规则"));
        }
    }
    for (index, r) in input.output_rules.into_iter().enumerate() {
        let path = if let Some(id) = &r.media_library_id {
            let lib = libs
                .iter()
                .find(|l| l.id == *id)
                .ok_or_else(|| Error::bad("媒体库未登记"))?;
            let (actual, exists) = workflow::check_output(&app, &lib.path).await?;
            if !exists || actual != FsPath::new(&lib.path) {
                return Err(Error::conflict("媒体库路径已变化或不可用"));
            }
            lib.path.clone()
        } else {
            let old = settings
                .output_rules
                .get(index)
                .filter(|old| !libs.iter().any(|l| l.path == old.path))
                .ok_or_else(|| Error::bad("分流目标必须指定已登记媒体库 ID"))?;
            if r.name != old.name
                || r.enabled != old.enabled
                || json!(&r.mode) != json!(&old.mode)
                || json!(&r.conditions) != json!(&old.conditions)
            {
                return Err(Error::bad("不能修改库外规则"));
            }
            rules.push(old.clone());
            continue;
        };
        rules.push(OutputRule {
            name: r.name,
            enabled: r.enabled,
            mode: r.mode,
            conditions: r.conditions,
            path,
        });
    }
    settings.output_rules = rules;
    settings.naming = input.naming;
    settings.mode = input.mode;
    settings.nfo = input.nfo;
    settings.poster = input.poster;
    settings.fanart = input.fanart;
    settings.extra_fanart = input.extra_fanart;
    settings.ai_crop = input.ai_crop;
    settings.skip_source_verification = input.skip_source_verification;
    settings.output = input.output;
    settings.suffix = input.suffix;
    settings.sources = input.sources;
    settings.source_orders = input.source_orders;
    let mut body = VersionedSettings { revision, settings };
    store_settings(&app, &mut body).await?;
    Ok(Json(project(body, &libs)))
}
