use super::*;

#[derive(Deserialize, ToSchema)]
#[serde(tag = "scope", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum QueueRemoval {
    Selected { media_ids: Vec<String> },
    All {},
}

#[derive(Serialize, ToSchema)]
pub(super) struct QueueRemovalResult {
    removed: u64,
    retained: i64,
}

/// Remove entries from file organization without deleting files, reviews or job history.
#[utoipa::path(post, path="/api/v1/media/queue/remove", request_body=QueueRemoval,
    responses((status=200, body=QueueRemovalResult)))]
pub(super) async fn remove(
    State(app): State<App>,
    Json(request): Json<QueueRemoval>,
) -> Result<Json<QueueRemovalResult>> {
    let selection = match request {
        QueueRemoval::All {} => None,
        QueueRemoval::Selected { media_ids } => {
            if media_ids.is_empty() || media_ids.iter().any(|id| id.trim().is_empty()) {
                return Err(Error::bad("请选择要移出队列的条目"));
            }
            Some(sqlx::types::Json(media_ids))
        }
    };
    // Claiming a job and removing its targets must be mutually exclusive. The
    // removal ID scopes all subsequent writes, even when clearing many pages.
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let removal = id();
    let removed = sqlx::query(
        "WITH protected AS (
            SELECT ids.value FROM jobs j, json_each(j.payload,'$.media_ids') ids
            WHERE j.kind='scrape' AND j.status='running'
              AND NOT EXISTS (SELECT 1 FROM steps s WHERE s.job_id=j.id AND s.name=ids.value
                              AND s.status IN ('succeeded','failed','cancelled'))
              AND NOT EXISTS (SELECT 1 FROM metadata_revisions r
                              WHERE r.job_id=j.id AND r.media_id=ids.value AND r.reason='scrape')
            UNION
            SELECT p.media_id FROM jobs j JOIN plans p ON p.id=j.payload->>'plan_id'
            WHERE (j.kind='organize' AND j.status='running')
               OR (j.kind='reset_organize' AND j.status IN ('queued','running'))
            UNION
            SELECT p.media_id FROM plans p
            WHERE p.status IN ('executing','needs_attention')
               OR (p.status='confirmed' AND EXISTS(SELECT 1 FROM operations WHERE plan_id=p.id))
        )
        UPDATE media SET queue_removal=?1
        WHERE queue_removal IS NULL AND (?2 IS NULL OR id IN (SELECT value FROM json_each(?2)))
          AND id NOT IN (SELECT * FROM protected)",
    )
    .bind(&removal)
    .bind(&selection)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    let retained = sqlx::query_scalar(
        "SELECT count(*) FROM media WHERE queue_removal IS NULL
         AND (?1 IS NULL OR id IN (SELECT value FROM json_each(?1)))",
    )
    .bind(selection)
    .fetch_one(&mut *tx)
    .await?;
    let result = QueueRemovalResult { removed, retained };
    if removed != 0 {
        remove_pending_jobs(&mut tx, &removal).await?;
        db::event(&mut tx, None, "media.removed", json!(result)).await?;
    }
    tx.commit().await?;
    Ok(Json(result))
}

async fn remove_pending_jobs(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    removal: &str,
) -> Result<()> {
    // Only untouched plans can reach this point. Release their reservations
    // without running the reset path, which may touch staged files.
    let mut cancelled: Vec<String> = sqlx::query_scalar(
        "UPDATE jobs SET status='cancelled',cancel_requested=1,updated_at=unixepoch()
         WHERE kind='organize' AND status IN ('queued','needs_attention') AND payload->>'plan_id' IN (
             SELECT p.id FROM plans p JOIN media m ON m.id=p.media_id
             WHERE m.queue_removal=? AND p.status='confirmed'
         ) RETURNING id",
    )
    .bind(removal)
    .fetch_all(&mut **tx)
    .await?;
    sqlx::query(
        "DELETE FROM path_reservations WHERE plan_id IN (
            SELECT p.id FROM plans p JOIN media m ON m.id=p.media_id
            WHERE m.queue_removal=? AND p.status='confirmed'
        )",
    )
    .bind(removal)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE plans SET status='abandoned' WHERE status IN ('draft','confirmed')
         AND media_id IN (SELECT id FROM media WHERE queue_removal=?)",
    )
    .bind(removal)
    .execute(&mut **tx)
    .await?;

    // Preserve order and unrelated targets in a shared, still queued scrape.
    // Keep the original request hash for retries of the submission itself.
    let batches: Vec<(String, String)> = sqlx::query_as(
        "SELECT j.id, json_group_array(ids.value ORDER BY ids.key)
            FILTER (WHERE m.queue_removal IS NOT ?1)
         FROM jobs j, json_each(j.payload,'$.media_ids') ids
         LEFT JOIN media m ON m.id=ids.value
         WHERE j.kind='scrape' AND j.status='queued'
         GROUP BY j.id HAVING count(*) FILTER (WHERE m.queue_removal=?1)>0",
    )
    .bind(removal)
    .fetch_all(&mut **tx)
    .await?;
    for (job_id, remaining) in batches {
        if remaining == "[]" {
            sqlx::query("UPDATE jobs SET status='cancelled',cancel_requested=1,updated_at=unixepoch() WHERE id=?")
                .bind(&job_id).execute(&mut **tx).await?;
            cancelled.push(job_id);
        } else {
            sqlx::query("UPDATE jobs SET payload=json_set(payload,'$.media_ids',json(?)),updated_at=unixepoch() WHERE id=?")
                .bind(remaining).bind(&job_id).execute(&mut **tx).await?;
            db::event(tx, Some(&job_id), "job.updated", json!({"status":"queued"})).await?;
        }
    }
    for job_id in cancelled {
        db::event(tx, Some(&job_id), "job.cancel_requested", json!({})).await?;
    }
    Ok(())
}
