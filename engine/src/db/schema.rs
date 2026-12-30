use anyhow::{Context, ensure};
use sqlx::{Connection, SqliteConnection, SqlitePool};

const INITIAL_SCHEMA: &str = include_str!("schema.sql");
const APPLICATION_ID: i32 = 0x4f545452; // OTTR
const CURRENT_VERSION: i32 = 16;

async fn version(conn: &mut SqliteConnection) -> sqlx::Result<(i32, i32)> {
    sqlx::query_as(
        "SELECT application_id, user_version FROM pragma_application_id(), pragma_user_version()",
    )
    .fetch_one(conn)
    .await
}

pub async fn validate_schema(db: &SqlitePool) -> anyhow::Result<()> {
    let mut conn = db.acquire().await?;
    ensure!(
        version(&mut conn).await? == (APPLICATION_ID, CURRENT_VERSION),
        "备份数据库格式与当前程序不匹配"
    );
    Ok(())
}

pub(super) async fn check_new_or_current(conn: &mut SqliteConnection) -> anyhow::Result<bool> {
    let current = version(conn).await?;
    if current == (APPLICATION_ID, CURRENT_VERSION) {
        return Ok(true);
    }
    ensure!(
        current == (0, 0),
        "数据库格式与当前程序不匹配，请指定空的数据目录"
    );
    let has_objects: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*')",
    )
    .fetch_one(conn)
    .await?;
    ensure!(
        !has_objects,
        "数据库格式与当前程序不匹配，请指定空的数据目录"
    );
    Ok(false)
}

pub(super) async fn initialize(conn: &mut SqliteConnection) -> anyhow::Result<()> {
    let mut tx = conn.begin_with("BEGIN IMMEDIATE").await?;
    if check_new_or_current(&mut tx).await? {
        return Ok(());
    }
    sqlx::raw_sql(INITIAL_SCHEMA)
        .execute(&mut *tx)
        .await
        .context("无法初始化数据库结构")?;
    sqlx::raw_sql(&format!(
        "PRAGMA application_id = {APPLICATION_ID}; PRAGMA user_version = {CURRENT_VERSION};"
    ))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
