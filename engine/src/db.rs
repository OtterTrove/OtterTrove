use crate::model::*;
use anyhow::Context;
use fs2::FileExt;
use serde_json::{Value, json};
use sqlx::{
    Connection, Row, SqliteConnection, SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use std::{
    fs::File,
    path::Path,
    time::Duration,
};

mod schema;
pub use schema::validate_schema;

pub const DATABASE_NAME: &str = "ottertrove.sqlite3";

pub fn has_database_sidecars(path: &Path) -> std::io::Result<bool> {
    let name = path.file_name().unwrap_or_default();
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = name.to_os_string();
        sidecar.push(suffix);
        if path.with_file_name(sidecar).try_exists()? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub async fn replace_database_file(stage: &Path, target: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
        };
        // An indexer or scanner may briefly hold a handle without delete sharing.
        for _ in 0..10 {
            match std::fs::rename(stage, target) {
                Err(error)
                    if matches!(
                        error.raw_os_error().map(|code| code as u32),
                        Some(ERROR_ACCESS_DENIED | ERROR_LOCK_VIOLATION | ERROR_SHARING_VIOLATION)
                    ) =>
                {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                result => return result,
            }
        }
    }
    std::fs::rename(stage, target)
}

pub async fn open(dir: &Path) -> anyhow::Result<(SqlitePool, File)> {
    std::fs::create_dir_all(dir)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("engine.lock"))?;
    lock.try_lock_exclusive()
        .context("该数据目录已有运行中的核心服务")?;
    let path = dir.join(DATABASE_NAME);
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .foreign_keys(true)
        .synchronous(SqliteSynchronous::Full)
        .busy_timeout(Duration::from_secs(15));
    // Inspect existing databases through a read-only connection before opening for writes.
    let initialized = if path.try_exists()? {
        let mut connection =
            SqliteConnection::connect_with(&options.clone().read_only(true)).await?;
        let result = schema::check_new_or_current(&mut connection).await;
        connection.close().await?;
        result?
    } else {
        false
    };
    if !initialized {
        let mut connection =
            SqliteConnection::connect_with(&options.clone().create_if_missing(true)).await?;
        let result = schema::initialize(&mut connection).await;
        connection.close().await?;
        result?;
    }
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options.journal_mode(SqliteJournalMode::Wal))
        .await?;
    Ok((pool, lock))
}
pub async fn backup(db: &SqlitePool, path: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(!path.exists(), "备份目标已存在");
    sqlx::query("VACUUM INTO ?")
        .bind(path.to_string_lossy().as_ref())
        .execute(db)
        .await?;
    Ok(())
}
/// A database snapshot cannot roll back filesystem effects. Record discrepancies
/// before a restored database can claim success or dispatch more file operations.
pub async fn reconcile_restored(db: &SqlitePool) -> anyhow::Result<usize> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM plans WHERE status IN ('confirmed','executing','needs_attention','completed')")
        .fetch_all(db).await?;
    let mut discrepancies = 0;
    for id in ids {
        let plan = crate::organize::load(db, &id).await?;
        let skip_source_verification = crate::organize::snapshot(db, &plan)
            .await?
            .skip_source_verification;
        let mut checks = Vec::new();
        for (index, op) in plan.operations.iter().enumerate() {
            let row =
                sqlx::query("SELECT status,digest,detail->'$.native_move' AS native_move FROM operations WHERE plan_id=? AND position=?")
                    .bind(&id)
                    .bind(index as i64)
                    .fetch_optional(db)
                    .await?;
            let committed = row.as_ref().is_some_and(|r| {
                matches!(
                    r.get::<&str, _>("status"),
                    "publishing" | "published" | "deleting" | "done"
                )
            });
            let mut expected = row
                .as_ref()
                .and_then(|r| r.get::<Option<String>, _>("digest"))
                .or_else(|| op.digest.clone());
            // A completed plan records the original publication. Its tracked
            // sidecars can subsequently be refreshed by a library job.
            if plan.status == "completed"
                && matches!(op.kind.as_str(), "nfo" | "poster" | "poster_copy")
            {
                let latest: Option<String> = sqlx::query_scalar(
                    "SELECT digest FROM media_artifacts WHERE path=? AND plan_id=? AND kind=? AND digest IS NOT NULL",
                ).bind(&op.target).bind(&id).bind(&op.kind).fetch_optional(db).await?;
                expected = latest.or(expected);
            }
            let target = std::path::PathBuf::from(&op.target);
            let source = op.source.as_ref().map(std::path::PathBuf::from);
            let source_expected = op.digest.clone();
            let source_size = op.size;
            let source_modified = op.modified.clone();
            let native_move = row.as_ref().and_then(|r| {
                r.get::<Option<sqlx::types::Json<crate::organize::native_move::Identity>>, _>(
                    "native_move",
                )
            });
            let operation = op.clone();
            let check = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                if committed && target.exists() {
                    if let Some(identity) = native_move {
                        return identity.0.verify(&operation, &target);
                    }
                    anyhow::ensure!(
                        Some(crate::organize::digest(&target)?) == expected,
                        "已提交目标内容与日志不符"
                    );
                } else if committed {
                    // 'publishing' may have crashed before rename; a valid source
                    // or stage is left for the ordinary journal reconciler.
                    anyhow::bail!("已记录提交意图的目标不存在，需要接续核对");
                } else if let Some(source) = source {
                    if let Some(identity) = native_move {
                        return identity.0.verify(&operation, &source);
                    }
                    if !skip_source_verification {
                        if source_expected.is_none() && row.is_none() {
                            return crate::organize::check_fingerprint(
                                &source,
                                source_size,
                                source_modified.as_deref().context("缺少源文件快照")?,
                            );
                        }
                        anyhow::ensure!(
                            Some(crate::organize::digest(&source)?) == source_expected,
                            "源文件内容与计划快照不符"
                        );
                    }
                }
                Ok(())
            })
            .await?;
            checks.push((index as i64, check.err().map(|error| error.to_string())));
        }
        let has_errors = checks.iter().any(|(_, error)| error.is_some());
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        for (position, error) in checks {
            sqlx::query("INSERT INTO restore_checks(plan_id,position,error) VALUES(?,?,?)")
                .bind(&id)
                .bind(position)
                .bind(error)
                .execute(&mut *tx)
                .await?;
        }
        if has_errors || plan.status == "executing" {
            discrepancies += 1;
            sqlx::query("UPDATE plans SET status='needs_attention' WHERE id=?")
                .bind(&id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE jobs SET status='needs_attention',error='备份恢复后文件现状需要核对',updated_at=unixepoch() WHERE kind='organize' AND json_extract(payload,'$.plan_id')=? AND status!='cancelled'")
                .bind(&id).execute(&mut *tx).await?;
        }
        event(
            &mut tx,
            None,
            "plan.restore_checked",
            json!({"plan_id":id,"needs_attention":has_errors || plan.status=="executing"}),
        )
        .await?;
        tx.commit().await?;
    }
    Ok(discrepancies)
}
pub async fn settings(db: &SqlitePool) -> anyhow::Result<(i64, Settings)> {
    let row = sqlx::query("SELECT revision,value FROM settings WHERE id=1")
        .fetch_one(db)
        .await?;
    Ok((
        row.get("revision"),
        serde_json::from_str(row.get::<&str, _>("value"))?,
    ))
}
pub async fn event(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    job: Option<&str>,
    kind: &str,
    data: Value,
) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO events(job_id,kind,data) VALUES(?,?,?)")
        .bind(job)
        .bind(kind)
        .bind(data.to_string())
        .execute(&mut **tx)
        .await?;
    Ok(())
}
pub async fn finish(
    db: &SqlitePool,
    job: &str,
    status: &str,
    result: Value,
    error: Option<String>,
) -> anyhow::Result<()> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let changed = sqlx::query("UPDATE jobs SET status=?,result=?,error=?,updated_at=unixepoch() WHERE id=? AND status='running'")
        .bind(status)
        .bind(result.to_string())
        .bind(&error)
        .bind(job)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    // A reset can cancel a job after its worker has released the media lock.
    if changed == 0 {
        return Ok(());
    }
    event(
        &mut tx,
        Some(job),
        "job.updated",
        json!({"status":status,"error":error}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}
pub async fn cancelled(db: &SqlitePool, job: &str) -> anyhow::Result<bool> {
    Ok(
        sqlx::query_scalar::<_, bool>("SELECT cancel_requested FROM jobs WHERE id=?")
            .bind(job)
            .fetch_one(db)
            .await?,
    )
}
pub async fn media(db: &SqlitePool, id: &str) -> anyhow::Result<Media> {
    Ok(sqlx::query_as("SELECT * FROM media WHERE id=?")
        .bind(id)
        .fetch_one(db)
        .await?)
}
pub async fn files(db: &SqlitePool, id: &str) -> anyhow::Result<Vec<MediaFile>> {
    Ok(
        sqlx::query_as("SELECT * FROM files WHERE media_id=? ORDER BY path")
            .bind(id)
            .fetch_all(db)
            .await?,
    )
}
pub async fn library(db: &SqlitePool, id: &str) -> anyhow::Result<Library> {
    Ok(sqlx::query_as("SELECT * FROM libraries WHERE id=?")
        .bind(id)
        .fetch_one(db)
        .await?)
}
