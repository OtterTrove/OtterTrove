//! Read models for the workbench. Filtering happens before pagination.
use crate::{
    App,
    error::{Error, Result},
    model::*,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{QueryBuilder, Sqlite};
use utoipa::ToSchema;

const TITLE: &str = "CASE WHEN json_type(m.reviewed,'$.title') IS NOT NULL THEN coalesce(json_extract(m.reviewed,'$.title'),'') ELSE coalesce(json_extract(m.metadata,'$.title'),'') END";
const PHASE: &str = "CASE WHEN EXISTS(SELECT 1 FROM plans p WHERE p.media_id=m.id AND p.status IN ('executing','needs_attention')) THEN 'needs_attention' WHEN m.identifier='' THEN 'unidentified' WHEN m.grouping_state!='ready' OR EXISTS(SELECT 1 FROM files f WHERE f.media_id=m.id AND f.presence='missing') THEN 'needs_review' WHEN m.organized=1 THEN 'organized' WHEN trim(CAST((CASE WHEN json_type(m.reviewed,'$.title') IS NOT NULL THEN coalesce(json_extract(m.reviewed,'$.title'),'') ELSE coalesce(json_extract(m.metadata,'$.title'),'') END) AS TEXT))='' THEN 'unscraped' ELSE 'review' END";
// Match the library index by video path. Copies are tracked as artifacts, while
// moves and in-place videos can also be matched through their file records.
const INDEXED_MEDIA: &str = "WITH indexed_paths AS MATERIALIZED (
    SELECT DISTINCT json_extract(v.value,'$.path') AS path
    FROM library_movies lm, json_each(lm.files) v
), indexed_media AS MATERIALIZED (
    SELECT f.media_id FROM indexed_paths i JOIN files f ON f.path=i.path
    WHERE f.kind='video' AND f.presence='present'
    UNION
    SELECT a.media_id FROM indexed_paths i JOIN media_artifacts a ON a.path=i.path
    WHERE a.kind='media'
)";
const STAGE: &str = "CASE WHEN m.id IN (SELECT media_id FROM indexed_media) THEN 'in_library'
    WHEN trim(coalesce(json_extract(m.metadata,'$.title'),''))<>'' THEN 'scraped'
    ELSE 'not_scraped' END";
const ACTIVITY: &str = ", active_media AS MATERIALIZED (
    SELECT ids.value AS media_id, CASE WHEN j.status='running' AND s.status='running' THEN 2 ELSE 1 END AS priority,
        j.id AS job_id, j.rowid AS job_order, NULL AS plan_id, 0 AS stale
    FROM jobs j JOIN json_each(j.payload,'$.media_ids') ids
    LEFT JOIN steps s ON s.job_id=j.id AND s.name=ids.value
    WHERE j.kind='scrape' AND j.status IN ('queued','running')
        AND coalesce(s.status,'') NOT IN ('succeeded','failed','cancelled')
        AND NOT EXISTS (SELECT 1 FROM metadata_revisions r
            WHERE r.job_id=j.id AND r.media_id=ids.value AND r.reason='scrape')
    UNION ALL
    SELECT p.media_id, CASE
        WHEN j.kind='reset_organize' THEN CASE j.status WHEN 'running' THEN 7 ELSE 6 END
        WHEN j.status='running' THEN 5 WHEN j.status='queued' THEN 4 ELSE 3 END,
        j.id, j.rowid, p.id,
        p.status='confirmed' AND (
            p.media_revision<>m.revision OR p.config_revision<>(SELECT revision FROM settings WHERE id=1)
        )
    FROM jobs j JOIN plans p ON p.id=json_extract(j.payload,'$.plan_id')
    JOIN media m ON m.id=p.media_id
    WHERE (j.kind='organize' AND j.status IN ('queued','running','needs_attention')
        AND p.status IN ('confirmed','executing','needs_attention'))
        OR (j.kind='reset_organize' AND j.status IN ('queued','running'))
), media_activity AS MATERIALIZED (
    SELECT *, row_number() OVER (PARTITION BY media_id ORDER BY priority DESC, job_order DESC) AS latest
    FROM active_media
)";
const MEDIA_COLUMNS: &str = " SELECT m.*, (SELECT count(*) FROM files f WHERE f.media_id=m.id AND f.presence!='excluded') AS file_count, ";
const ACTIVITY_COLUMN: &str = "CASE media_activity.priority
    WHEN 1 THEN 'scrape_queued' WHEN 2 THEN 'scraping'
    WHEN 3 THEN CASE media_activity.stale WHEN 1 THEN 'organize_stale' ELSE 'organize_attention' END
    WHEN 4 THEN 'organize_queued' WHEN 5 THEN 'organizing'
    WHEN 6 THEN 'reset_queued' WHEN 7 THEN 'resetting'
    ELSE '' END AS activity";

pub(crate) async fn scrape_pending(db: &sqlx::SqlitePool, media_id: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM jobs j JOIN json_each(j.payload,'$.media_ids') ids
          LEFT JOIN steps s ON s.job_id=j.id AND s.name=ids.value
          WHERE j.kind='scrape' AND j.status IN ('queued','running') AND ids.value=?
            AND coalesce(s.status,'') NOT IN ('succeeded','failed','cancelled')
            AND NOT EXISTS (SELECT 1 FROM metadata_revisions r WHERE r.job_id=j.id
              AND r.media_id=ids.value AND r.reason='scrape'))",
    )
    .bind(media_id)
    .fetch_one(db)
    .await?)
}

#[derive(Default, Deserialize, schemars::JsonSchema)]
pub struct CatalogQuery {
    #[serde(default)]
    pub offset: i64,
    #[serde(default = "default_limit")]
    pub limit: i64,
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub library_id: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub plan_id: String,
    #[serde(default)]
    pub view: String,
}
fn default_limit() -> i64 {
    50
}
impl CatalogQuery {
    pub fn check(&self) -> Result<()> {
        if self.offset < 0
            || !(1..=200).contains(&self.limit)
            || self.q.len() > 200
            || self.library_id.len() > 100
            || self.plan_id.len() > 100
            || ![
                "",
                "all",
                "attention",
                "unidentified",
                "needs_review",
                "unscraped",
                "review",
                "organized",
                "needs_attention",
            ]
            .contains(&self.phase.as_str())
            || !["", "not_scraped", "scraped", "in_library"].contains(&self.stage.as_str())
            || ![
                "",
                "scan",
                "scrape",
                "organize",
                "reset_organize",
                "probe",
                "index_library",
                "rescrape_library",
                "preview_nfo_mappings",
                "apply_nfo_mappings",
            ]
            .contains(&self.kind.as_str())
            || ![
                "",
                "queued",
                "running",
                "succeeded",
                "partially_completed",
                "completed_with_warnings",
                "failed",
                "needs_attention",
                "cancelled",
            ]
            .contains(&self.status.as_str())
        {
            return Err(Error::bad("列表筛选或分页参数无效"));
        }
        Ok(())
    }
}
#[derive(Serialize, sqlx::FromRow, ToSchema)]
pub struct MediaItem {
    #[serde(flatten)]
    #[sqlx(flatten)]
    pub media: Media,
    pub file_count: i64,
    pub phase: String,
    pub stage: String,
    pub activity: String,
    pub activity_plan_id: Option<String>,
    pub activity_job_id: Option<String>,
}
#[derive(Serialize, ToSchema)]
pub struct PageMedia {
    pub items: Vec<MediaItem>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}

fn media_where(builder: &mut QueryBuilder<'_, Sqlite>, query: &CatalogQuery) {
    builder.push(" WHERE m.queue_removal IS NULL");
    if !query.library_id.is_empty() {
        builder
            .push(" AND m.library_id=")
            .push_bind(query.library_id.clone());
    }
    if !query.q.is_empty() {
        builder
            .push(" AND instr(lower(m.identifier || ' ' || CAST((")
            .push(TITLE)
            .push(
                ") AS TEXT) || ' ' || coalesce(json_extract(m.identification,'$.raw'),'')),lower(",
            )
            .push_bind(query.q.clone())
            .push("))>0");
    }
    if query.phase == "attention" {
        builder
            .push(" AND (")
            .push(PHASE)
            .push(") IN ('needs_attention','unidentified','needs_review','review')");
    } else if !query.phase.is_empty() && query.phase != "all" {
        builder
            .push(" AND (")
            .push(PHASE)
            .push(")=")
            .push_bind(query.phase.clone());
    }
    if !query.stage.is_empty() {
        builder
            .push(" AND (")
            .push(STAGE)
            .push(")=")
            .push_bind(query.stage.clone());
    }
}
fn media_rows() -> QueryBuilder<'static, Sqlite> {
    let mut builder = QueryBuilder::new(INDEXED_MEDIA);
    builder
        .push(ACTIVITY)
        .push(MEDIA_COLUMNS)
        .push(PHASE)
        .push(" AS phase, ")
        .push(STAGE)
        .push(" AS stage, ")
        .push(ACTIVITY_COLUMN)
        .push(", media_activity.plan_id AS activity_plan_id, media_activity.job_id AS activity_job_id")
        .push(" FROM media m LEFT JOIN media_activity ON media_activity.media_id=m.id AND media_activity.latest=1");
    builder
}
pub async fn media(app: &App, query: &CatalogQuery) -> Result<PageMedia> {
    query.check()?;
    let mut select = media_rows();
    media_where(&mut select, query);
    select
        .push(" ORDER BY m.rowid DESC LIMIT ")
        .push_bind(query.limit)
        .push(" OFFSET ")
        .push_bind(query.offset);
    let mut tx = app.db.begin().await?;
    let items = select
        .build_query_as::<MediaItem>()
        .fetch_all(&mut *tx)
        .await?;
    let mut count = QueryBuilder::new(INDEXED_MEDIA);
    count.push(" SELECT count(*) FROM media m");
    media_where(&mut count, query);
    let total = count.build_query_scalar().fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(PageMedia {
        items,
        total,
        offset: query.offset,
        limit: query.limit,
    })
}
fn jobs_where(builder: &mut QueryBuilder<'_, Sqlite>, query: &CatalogQuery) {
    builder.push(" WHERE 1=1");
    if !query.status.is_empty() {
        builder
            .push(" AND j.status=")
            .push_bind(query.status.clone());
    }
    if !query.plan_id.is_empty() {
        builder
            .push(" AND json_extract(j.payload,'$.plan_id')=")
            .push_bind(query.plan_id.clone());
    }
    if !query.kind.is_empty() {
        builder.push(" AND j.kind=").push_bind(query.kind.clone());
    }
    if !query.library_id.is_empty() {
        builder.push(" AND (json_extract(j.payload,'$.library_id')=").push_bind(query.library_id.clone())
          .push(" OR json_extract(j.payload,'$.media_library_id')=").push_bind(query.library_id.clone())
          .push(" OR EXISTS(SELECT 1 FROM json_each(j.payload,'$.selection.movie_ids') ids JOIN library_movies lm ON lm.id=ids.value WHERE lm.library_id=").push_bind(query.library_id.clone()).push(")")
          .push(" OR EXISTS(SELECT 1 FROM json_each(j.payload,'$.media_ids') ids JOIN media m ON m.id=ids.value WHERE m.library_id=").push_bind(query.library_id.clone())
          .push(") OR EXISTS(SELECT 1 FROM plans p JOIN media m ON p.media_id=m.id WHERE p.id=json_extract(j.payload,'$.plan_id') AND m.library_id=").push_bind(query.library_id.clone()).push("))");
    }
}
pub async fn jobs(app: &App, query: &CatalogQuery) -> Result<(Vec<Job>, i64)> {
    query.check()?;
    let mut select = QueryBuilder::new("SELECT j.* FROM jobs j");
    jobs_where(&mut select, query);
    select
        .push(" ORDER BY j.created_at DESC,j.rowid DESC LIMIT ")
        .push_bind(query.limit)
        .push(" OFFSET ")
        .push_bind(query.offset);
    let mut tx = app.db.begin().await?;
    let mut items = select.build_query_as::<Job>().fetch_all(&mut *tx).await?;
    job_names(&mut tx, &mut items, false).await?;
    let mut count = QueryBuilder::new("SELECT count(*) FROM jobs j");
    jobs_where(&mut count, query);
    let total = count.build_query_scalar().fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok((items, total))
}

// Resolve only the requested page. Keep execution payloads, including old jobs,
// intact and use the plan's original source even after a move or regrouping.
pub(crate) async fn job_names(
    db: &mut sqlx::SqliteConnection,
    jobs: &mut [Job],
    detail: bool,
) -> Result<()> {
    let mut targets = Vec::new();
    for (index, job) in jobs.iter().enumerate() {
        let payload = &job.payload;
        for key in ["plan_id", "library_id", "media_library_id"] {
            if let Some(id) = payload[key].as_str() {
                targets.push((index, key, id));
            }
        }
        if let Some(ids) = payload["media_ids"].as_array() {
            let limit = if detail { ids.len() } else { 2 };
            for id in ids.iter().take(limit).filter_map(Value::as_str) {
                targets.push((index, "media_id", id));
            }
        }
        if let Some(ids) = payload["selection"]["movie_ids"].as_array() {
            for id in ids.iter().take(2).filter_map(Value::as_str) {
                targets.push((index, "movie_id", id));
            }
        }
        if detail
            && let Some(result) = &job.result
            && let Some(warnings) = result["warnings"].as_array()
        {
            for id in warnings.iter().filter_map(|w| w["media_id"].as_str()) {
                targets.push((index, "media_id", id));
            }
        }
    }
    if targets.is_empty() {
        return Ok(());
    }
    let rows = sqlx::query_as::<_, (i64, String, String, Option<String>)>(
        "WITH targets AS (
            SELECT value->>0 AS idx, value->>1 AS kind, value->>2 AS id FROM json_each(?)
        )
        SELECT t.idx,t.id,coalesce(w.name,l.name,nullif(lm.identifier,''),lm.title,
            nullif(m.identifier,''),CAST(coalesce(json_extract(m.reviewed,'$.title'),
            json_extract(m.metadata,'$.title')) AS TEXT),''),
            coalesce(
                (SELECT coalesce(op.value->>'source',op.value->>'path')
                 FROM json_each(p.value,CASE WHEN p.value->>'mode'='metadata_only'
                     THEN '$.inputs' ELSE '$.operations' END) op
                 LEFT JOIN files f ON f.path IN (op.value->>'source',op.value->>'path',op.value->>'target')
                 WHERE coalesce(op.value->>'source',op.value->>'path') IS NOT NULL
                 ORDER BY f.kind='video' DESC,op.key LIMIT 1),
                (SELECT path FROM files WHERE media_id=m.id AND presence!='excluded'
                 ORDER BY kind='video' DESC,presence='present' DESC,disc,path LIMIT 1))
        FROM targets t
        LEFT JOIN libraries w ON t.kind='library_id' AND w.id=t.id
        LEFT JOIN media_libraries l ON t.kind='media_library_id' AND l.id=t.id
        LEFT JOIN library_movies lm ON t.kind='movie_id' AND lm.id=t.id
        LEFT JOIN plans p ON t.kind='plan_id' AND p.id=t.id
        LEFT JOIN media m ON m.id=CASE WHEN t.kind='media_id' THEN t.id ELSE p.media_id END",
    )
    .bind(sqlx::types::Json(targets))
    .fetch_all(db)
    .await?;
    for (index, id, name, path) in rows {
        let file = path
            .as_deref()
            .and_then(|p| p.rsplit(['/', '\\']).next())
            .unwrap_or("");
        let name = name.trim();
        let label = if file.is_empty() {
            name.to_owned()
        } else if name.is_empty()
            || file
                .to_ascii_lowercase()
                .contains(&name.to_ascii_lowercase())
        {
            file.to_owned()
        } else {
            format!("{name} · {file}")
        };
        if !label.is_empty() && label != id {
            jobs[index as usize].target_names.insert(id, label);
        }
    }
    Ok(())
}

pub async fn summary(app: &App, query: &CatalogQuery) -> Result<Value> {
    query.check()?;
    if query.view == "queue" {
        // Keep this poll independent of media classification and large job manifests.
        let mut counts = QueryBuilder::new("SELECT j.status,count(*) FROM jobs j");
        jobs_where(
            &mut counts,
            &CatalogQuery {
                library_id: query.library_id.clone(),
                ..Default::default()
            },
        );
        counts.push(" AND j.status IN ('queued','running') GROUP BY j.status");
        let values = counts
            .build_query_as::<(String, i64)>()
            .fetch_all(&app.db)
            .await?;
        let mut response =
            json!({"job_counts":values.into_iter().collect::<std::collections::BTreeMap<_,_>>()});
        if query.library_id.is_empty() && !app.external.restricted() {
            let active = app.progress.snapshot();
            if !active.is_empty() {
                response["active"] = json!(active);
            }
        }
        return Ok(response);
    }
    if !query.view.is_empty() {
        return Err(Error::bad("未知的工作台视图"));
    }
    let scope = CatalogQuery {
        library_id: query.library_id.clone(),
        limit: 12,
        ..CatalogQuery::default()
    };
    let mut counts = QueryBuilder::new(INDEXED_MEDIA);
    counts
        .push(" SELECT ")
        .push(PHASE)
        .push(" AS phase, ")
        .push(STAGE)
        .push(" AS stage,count(*) FROM media m");
    media_where(&mut counts, &scope);
    counts.push(" GROUP BY phase,stage");
    let mut tx = app.db.begin().await?;
    let counts = counts
        .build_query_as::<(String, String, i64)>()
        .fetch_all(&mut *tx)
        .await?;
    let mut media_counts = std::collections::BTreeMap::new();
    let mut stage_counts = std::collections::BTreeMap::new();
    let mut total = 0;
    for (phase, stage, count) in counts {
        *media_counts.entry(phase).or_insert(0) += count;
        *stage_counts.entry(stage).or_insert(0) += count;
        total += count;
    }
    let mut job_counts = QueryBuilder::new("SELECT j.status,count(*) FROM jobs j");
    jobs_where(&mut job_counts, &scope);
    job_counts.push(" GROUP BY j.status");
    let job_counts = job_counts
        .build_query_as::<(String, i64)>()
        .fetch_all(&mut *tx)
        .await?;
    let mut attention = media_rows();
    media_where(
        &mut attention,
        &CatalogQuery {
            phase: "attention".into(),
            ..scope
        },
    );
    attention.push(" ORDER BY CASE (").push(PHASE).push(") WHEN 'needs_attention' THEN 0 WHEN 'unidentified' THEN 1 WHEN 'needs_review' THEN 2 ELSE 3 END,m.rowid DESC LIMIT 12");
    let attention = attention
        .build_query_as::<MediaItem>()
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(
        json!({"library_id":query.library_id,"as_of":now(),"total":total,"media_counts":media_counts,"stage_counts":stage_counts,"job_counts":job_counts.into_iter().collect::<std::collections::BTreeMap<_,_>>(),"attention":attention}),
    )
}
