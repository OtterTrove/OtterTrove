use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use ottertrove_engine::catalog::{self, CatalogQuery};
use serde_json::Value;

async fn post(f: &Fixture, path: &str, body: Value, status: u16) -> Value {
    let response = api::router(f.app.clone(), f._temp.path().into())
        .oneshot(
            Request::post(format!("/api/v1/{path}"))
                .header("host", "127.0.0.1")
                .header("authorization", "Bearer test-token")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let actual = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(actual, status, "{}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap_or_default()
}

async fn remove(f: &Fixture, body: Value) -> Value {
    post(f, "media/queue/remove", body, 200).await
}

fn page() -> CatalogQuery {
    CatalogQuery {
        limit: 50,
        ..Default::default()
    }
}

#[tokio::test]
async fn removal_survives_reopen_and_rescan_restores_identity_and_reviews() {
    let mut f = Fixture::new("copy").await;
    f.scan().await.unwrap();
    sqlx::query("UPDATE media SET reviewed='{\"title\":\"人工审阅\"}'")
        .execute(&f.app.db)
        .await
        .unwrap();
    let revision = db::media(&f.app.db, &f.media).await.unwrap().revision;
    let single = json!({"scope":"selected","media_ids":[f.media,f.media]});
    assert_eq!(
        remove(&f, single.clone()).await,
        json!({"removed":1,"retained":0})
    );
    assert_eq!(remove(&f, single).await["removed"], 0);
    f.app.db.close().await;
    drop(f._lock);
    (f.app.db, f._lock) = db::open(&f.app.data).await.unwrap();
    assert_eq!(catalog::media(&f.app, &page()).await.unwrap().total, 0);
    let summary = catalog::summary(&f.app, &page()).await.unwrap();
    assert_eq!(summary["total"], 0);
    assert_eq!(summary["attention"], json!([]));
    assert!(organize::create(&f.app, &f.media).await.is_err());
    for file in ["ABC-123-CD1.mkv", "ABC-123-CD2.mkv", "ABC-123.zh.srt"] {
        assert_eq!(
            fs::read_to_string(Path::new(&f.library.root).join(file)).unwrap(),
            format!("data for {file}")
        );
    }
    f.scan().await.unwrap();
    let result = catalog::media(&f.app, &page()).await.unwrap();
    assert_eq!(result.total, 1);
    let item = &result.items[0];
    assert_eq!(item.media.id, f.media);
    assert_eq!(item.media.reviewed["title"], "人工审阅");
    assert_eq!(item.media.revision, revision);
    assert_eq!(item.file_count, 3);
}

#[tokio::test]
async fn selected_removal_preserves_other_scrape_targets_and_clear_spans_pages() {
    let f = Fixture::new("copy").await;
    sqlx::query(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<240)
        INSERT INTO media(id,library_id,identifier,group_key) SELECT i,?,i,i FROM n",
    )
    .bind(&f.library.id)
    .execute(&f.app.db)
    .await
    .unwrap();
    let request = JobRequest::Scrape {
        media_ids: vec!["3".into(), f.media.clone(), "1".into()],
    };
    let (job, _) = scheduler::submit(&f.app, request.clone(), "shared")
        .await
        .unwrap();
    post(
        &f,
        "media/queue/remove",
        json!({"scope":"selected","media_ids":[]}),
        400,
    )
    .await;
    post(&f, "media/queue/remove", json!({}), 422).await;
    post(
        &f,
        "media/queue/remove",
        json!({"scope":"all","media_ids":["1"]}),
        422,
    )
    .await;
    assert_eq!(catalog::media(&f.app, &page()).await.unwrap().total, 241);
    let result = remove(&f, json!({"scope":"selected","media_ids":[f.media,"99"]})).await;
    assert_eq!(result, json!({"removed":2,"retained":0}));
    let pending: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
        .bind(&job)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(pending.status, "queued");
    assert_eq!(pending.payload["media_ids"], json!(["3", "1"]));
    assert_eq!(
        scheduler::submit(&f.app, request.clone(), "shared")
            .await
            .unwrap(),
        (job.clone(), false)
    );
    assert!(scheduler::submit(&f.app, request, "new").await.is_err());
    assert_eq!(remove(&f, json!({"scope":"all"})).await["removed"], 239);
    assert_eq!(catalog::media(&f.app, &page()).await.unwrap().total, 0);
    let cancelled: Job = sqlx::query_as("SELECT * FROM jobs WHERE id=?")
        .bind(&job)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(cancelled.status, "cancelled");
    assert!(cancelled.cancel_requested);
    post(&f, &format!("jobs/{job}/retry"), json!({}), 409).await;
}

#[tokio::test]
async fn queued_organization_is_cancelled_and_releases_paths_without_writing() {
    let f = Fixture::new("move").await;
    let (plan, job, _) = f.plan_job().await;
    assert_eq!(
        remove(&f, json!({"scope":"all"})).await,
        json!({"removed":1,"retained":0})
    );
    assert_eq!(
        organize::load(&f.app.db, &plan.id).await.unwrap().status,
        "abandoned"
    );
    let status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id=?")
        .bind(&job.id)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(status, "cancelled");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM path_reservations")
            .fetch_one(&f.app.db)
            .await
            .unwrap(),
        0
    );
    assert!(
        plan.operations
            .iter()
            .all(|op| !Path::new(&op.target).exists())
    );
    assert!(Path::new(&f.library.root).join("ABC-123-CD1.mkv").is_file());
    post(&f, &format!("jobs/{}/retry", job.id), json!({}), 409).await;
}

#[tokio::test]
async fn clearing_indexed_video_keeps_library_files_and_completed_job() {
    let f = Fixture::new("move").await;
    let (plan, job, settings) = f.plan_job().await;
    sqlx::query("UPDATE jobs SET status='running' WHERE id=?")
        .bind(&job.id)
        .execute(&f.app.db)
        .await
        .unwrap();
    let result = organize::execute(&f.app, &job, &plan.id, &settings)
        .await
        .unwrap();
    db::finish(&f.app.db, &job.id, "succeeded", result, None)
        .await
        .unwrap();
    let indexed = catalog::media(&f.app, &page()).await.unwrap();
    assert_eq!(indexed.items[0].stage, "in_library");
    let movies =
        || sqlx::query_as::<_, (String, String)>("SELECT id,files FROM library_movies ORDER BY id");
    let before = movies().fetch_all(&f.app.db).await.unwrap();
    assert!(!before.is_empty());
    assert_eq!(remove(&f, json!({"scope":"all"})).await["removed"], 1);
    assert_eq!(before, movies().fetch_all(&f.app.db).await.unwrap());
    assert!(
        plan.operations
            .iter()
            .all(|op| Path::new(&op.target).is_file())
    );
    assert_eq!(
        organize::load(&f.app.db, &plan.id).await.unwrap().status,
        "completed"
    );
    let status: String = sqlx::query_scalar("SELECT status FROM jobs WHERE id=?")
        .bind(&job.id)
        .fetch_one(&f.app.db)
        .await
        .unwrap();
    assert_eq!(status, "succeeded");
    f.scan().await.unwrap();
    assert_eq!(catalog::media(&f.app, &page()).await.unwrap().total, 0);
}

#[tokio::test]
async fn clear_keeps_running_jobs_and_unfinished_file_operations_visible() {
    let f = Fixture::new("copy").await;
    let (_, job, _) = f.plan_job().await;
    sqlx::query("INSERT INTO media(id,library_id,identifier,group_key) VALUES('busy',?1,'ABC','b'),('idle',?1,'DEF','i')")
        .bind(&f.library.id).execute(&f.app.db).await.unwrap();
    scheduler::submit(
        &f.app,
        JobRequest::Scrape {
            media_ids: vec!["busy".into()],
        },
        "active",
    )
    .await
    .unwrap();
    sqlx::query("UPDATE jobs SET status='running'")
        .execute(&f.app.db)
        .await
        .unwrap();
    assert_eq!(
        remove(&f, json!({"scope":"all"})).await,
        json!({"removed":1,"retained":2})
    );
    assert_eq!(catalog::media(&f.app, &page()).await.unwrap().total, 2);
    sqlx::query("UPDATE jobs SET status='needs_attention' WHERE id=?")
        .bind(job.id)
        .execute(&f.app.db)
        .await
        .unwrap();
    sqlx::query("UPDATE plans SET status='needs_attention'")
        .execute(&f.app.db)
        .await
        .unwrap();
    assert_eq!(
        remove(&f, json!({"scope":"selected","media_ids":[f.media]})).await,
        json!({"removed":0,"retained":1})
    );
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM path_reservations)")
            .fetch_one(&f.app.db)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn fresh_work_queue_contains_only_discovered_media() {
    let f = Fixture::new("copy").await;
    let result = catalog::media(&f.app, &page()).await.unwrap();
    assert_eq!(result.total, 1);
    assert_eq!(result.items[0].media.id, f.media);
    assert_eq!(result.items[0].stage, "scraped");
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT queue_removal IS NULL FROM media WHERE id=?"
        )
        .bind(&f.media)
        .fetch_one(&f.app.db)
        .await
        .unwrap()
    );
}
