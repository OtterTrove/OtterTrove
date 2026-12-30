use anyhow::{Context, ensure};
use clap::{Parser, Subcommand};
use ottertrove_engine::{App, api, db, model::*, scheduler, worker};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;
use utoipa::OpenApi;

#[derive(Parser)]
#[command(version, about = "OtterTrove — durable media organization")]
struct Args {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    Serve {
        #[arg(long)]
        data_dir: Option<PathBuf>,
        #[arg(long, default_value = "127.0.0.1:8765")]
        listen: String,
        #[arg(long, default_value = "python")]
        worker_python: String,
        #[arg(long, default_value = "worker/worker.py")]
        worker_script: PathBuf,
        #[arg(long, default_value = "ui/dist")]
        dist: PathBuf,
        #[arg(long, hide = true)]
        desktop_token_stdin: bool,
        #[arg(long)]
        allowed_origin: Option<String>,
    },
    Openapi {
        #[arg(long)]
        external: bool,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    Request {
        #[arg(long, default_value = "http://127.0.0.1:8765")]
        url: String,
        #[arg(long)]
        token: Option<String>,
        /// Read the bearer token from the first line of standard input.
        #[arg(long, conflicts_with_all = ["token", "password_stdin"])]
        token_stdin: bool,
        /// Read the administrator password from the first line of standard input.
        #[arg(long, conflicts_with = "token")]
        password_stdin: bool,
        #[arg(long, default_value = "GET")]
        method: String,
        #[arg(long)]
        path: String,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    Restore {
        #[arg(long)]
        data_dir: PathBuf,
        #[arg(long)]
        backup: PathBuf,
        /// Validate the backup without writing to the current data directory.
        #[arg(long, conflicts_with = "desktop")]
        check: bool,
        #[arg(long, hide = true)]
        desktop: bool,
    },
}
fn stdin_secret() -> anyhow::Result<String> {
    let mut value = String::new();
    std::io::stdin().read_line(&mut value)?;
    let value = value.trim_end_matches(['\r', '\n']);
    ensure!(!value.is_empty(), "标准输入未提供凭据");
    Ok(value.into())
}
fn private_file(path: &std::path::Path, value: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(value.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

async fn check_snapshot(db: &sqlx::SqlitePool) -> anyhow::Result<()> {
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(db)
        .await?;
    ensure!(integrity == "ok", "备份完整性检查失败");
    db::validate_schema(db).await
}

async fn restore(
    data: &Path,
    backup: &Path,
    check: bool,
    desktop: bool,
) -> anyhow::Result<serde_json::Value> {
    use fs2::FileExt;
    use sqlx::{
        SqlitePool,
        sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
    };

    ensure!(data.is_dir(), "数据目录不存在");
    let source = backup.canonicalize().context("无法打开所选备份")?;
    ensure!(source.is_file(), "请选择数据库备份文件");
    let lock = if check {
        None
    } else {
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(data.join("engine.lock"))?;
        lock.try_lock_exclusive()
            .context("恢复前必须停止核心服务")?;
        Some(lock)
    };
    let target = data.join(db::DATABASE_NAME);
    ensure!(
        !target.try_exists()? || !same_file::is_same_file(&source, &target)?,
        "备份不能为当前数据库"
    );
    let source_db =
        SqlitePool::connect_with(SqliteConnectOptions::new().filename(source).read_only(true))
            .await
            .context("无法读取备份数据库")?;
    if check {
        let result = check_snapshot(&source_db).await;
        source_db.close().await;
        result.context("备份校验失败")?;
        return Ok(json!({"valid":true}));
    }

    let stage_dir = tempfile::Builder::new()
        .prefix(".restore-")
        .tempdir_in(data)?;
    let stage = stage_dir.path().join(db::DATABASE_NAME);
    // A VACUUM snapshot includes committed WAL pages. Validate the exact copy to be installed.
    let copied = db::backup(&source_db, &stage).await;
    source_db.close().await;
    copied.context("无法暂存所选备份")?;
    let staged = SqlitePool::connect_with(
        SqliteConnectOptions::new()
            .filename(&stage)
            .journal_mode(SqliteJournalMode::Delete),
    )
    .await?;
    let prepared = async {
        check_snapshot(&staged).await.context("备份校验失败")?;
        db::settings(&staged).await.context("备份中的工作空间设置无效")?;
        let discrepancies = db::reconcile_restored(&staged).await?;
        let paused = if desktop {
            sqlx::query("DELETE FROM sessions").execute(&staged).await?;
            sqlx::query("UPDATE jobs SET status='needs_attention',error='从备份恢复的未完成任务，请核对后手动重试',updated_at=unixepoch() WHERE status IN ('queued','running')")
                .execute(&staged).await?.rows_affected()
        } else {
            0
        };
        anyhow::Ok((discrepancies, paused))
    }.await;
    staged.close().await;
    let (discrepancies, paused) = prepared?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(&stage)?
        .sync_all()?;

    let current = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::new().filename(&target))
        .await?;
    let recovery = data.join(format!("before-restore-{}.sqlite3", id()));
    let preserved = async {
        db::backup(&current, &recovery)
            .await
            .context("无法保存恢复前的数据库")?;
        let (busy, _, _): (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
            .fetch_one(&current)
            .await?;
        ensure!(busy == 0, "当前数据库仍在使用，无法恢复");
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode=DELETE")
            .fetch_one(&current)
            .await?;
        ensure!(mode == "delete", "无法关闭当前数据库的 WAL 模式");
        anyhow::Ok(())
    }
    .await;
    current.close().await;
    preserved?;
    ensure!(
        !db::has_database_sidecars(&target)?,
        "当前数据库的 WAL 或 SHM 文件仍在使用，无法恢复"
    );
    std::fs::OpenOptions::new()
        .write(true)
        .open(&recovery)?
        .sync_all()?;
    // The staged file is on the same filesystem, so the current path is replaced in one rename.
    db::replace_database_file(&stage, &target)
        .await
        .context("无法替换当前数据库")?;
    drop(lock);
    Ok(
        json!({"restored":true,"recovery_backup":recovery,"plans_needing_attention":discrepancies,"paused_jobs":paused,"filesystem_operations":"已核对计划文件，接续执行仍须逐步校验操作日志"}),
    )
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "ottertrove_engine=info,tower_http=warn".into()),
        )
        .init();
    match Args::parse().command {
        Command::Openapi { output, external } => {
            let text = if external {
                serde_json::to_string_pretty(&api::external::contract())?
            } else {
                api::Contract::openapi().to_pretty_json()?
            };
            if let Some(path) = output {
                std::fs::write(path, text)?;
            } else {
                println!("{text}");
            }
        }
        Command::Request {
            url,
            token,
            token_stdin,
            password_stdin,
            method,
            path,
            body,
            idempotency_key,
        } => {
            ensure!(
                path.starts_with("/api/v1/"),
                "path must start with /api/v1/"
            );
            let client = reqwest::Client::builder().cookie_store(true).build()?;
            if password_stdin {
                let password = stdin_secret()?;
                client
                    .post(format!("{}/api/v1/auth/login", url.trim_end_matches('/')))
                    .json(&json!({"password":password}))
                    .send()
                    .await?
                    .error_for_status()?;
            }
            let mut req = client.request(
                method.parse()?,
                format!("{}{path}", url.trim_end_matches('/')),
            );
            let token = if token_stdin {
                Some(stdin_secret()?)
            } else {
                token
            };
            if let Some(token) = token {
                req = req.bearer_auth(token);
            }
            if let Some(body) = body {
                let value: serde_json::Value = serde_json::from_str(&body)?;
                req = req.json(&value);
            }
            if let Some(key) = idempotency_key {
                req = req.header("Idempotency-Key", key);
            }
            let response = req.send().await?;
            let status = response.status();
            println!("{}", response.text().await?);
            ensure!(status.is_success(), "request failed: {status}");
        }
        Command::Restore {
            data_dir,
            backup,
            check,
            desktop,
        } => {
            println!("{}", restore(&data_dir, &backup, check, desktop).await?);
        }
        Command::Serve {
            data_dir,
            listen,
            worker_python,
            worker_script,
            dist,
            desktop_token_stdin,
            allowed_origin,
        } => {
            let address: std::net::SocketAddr = listen.parse()?;
            let data_dir = data_dir.unwrap_or_else(|| PathBuf::from(".ottertrove"));
            ensure!(
                !desktop_token_stdin || address.ip().is_loopback(),
                "桌面服务只能监听回环地址"
            );
            let desktop_token = desktop_token_stdin.then(stdin_secret).transpose()?;
            if let Some(origin) = &allowed_origin {
                let _ = origin.parse::<axum::http::HeaderValue>()?;
            }
            let (db, _lock) = db::open(&data_dir).await?;
            let data = std::fs::canonicalize(&data_dir)?;
            let setup = data.join("setup-token");
            if !setup.exists() {
                private_file(&setup, &format!("{}{}", id(), id()))?;
            }
            let bootstrap_token = std::fs::read_to_string(&setup)?;
            let script = std::fs::canonicalize(worker_script)
                .context("Python 适配程序不存在；请配置 --worker-script")?;
            let stop = CancellationToken::new();
            ottertrove_engine::source_login::clean_stale(&data);
            let app = App {
                external: Default::default(),
                db: db.clone(),
                data,
                worker: worker::Pool::new(worker_python, script),
                wake: Arc::new(Notify::new()),
                writes: Arc::new(Mutex::new(())),
                executions: Arc::default(),
                stop: stop.clone(),
                desktop_token,
                bootstrap_token,
                allowed_origin,
                logins: Default::default(),
                progress: Default::default(),
                auth_attempts: Arc::new(Mutex::new(Vec::new())),
            };
            let listener = tokio::net::TcpListener::bind(address).await?;
            let local = listener.local_addr()?;
            if let Err(error) = ottertrove_engine::workflow::index_at_start(&app).await {
                tracing::warn!(%error, "could not queue initial media library indexes");
            }
            let mut runner = tokio::spawn(scheduler::run(app.clone()));
            let external = app.external.clone();
            external.start(&app).await;
            println!(
                "{}",
                json!({"event":"ready","address":format!("http://{local}"),"version":env!("CARGO_PKG_VERSION")})
            );
            let signal = stop.clone();
            tokio::spawn(async move {
                #[cfg(unix)]
                {
                    let mut terminate =
                        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                            .expect("SIGTERM handler");
                    tokio::select! {_=tokio::signal::ctrl_c()=>{},_=terminate.recv()=>{}}
                }
                #[cfg(not(unix))]
                let _ = tokio::signal::ctrl_c().await;
                signal.cancel();
            });
            let retention = app.clone();
            let maintenance = tokio::spawn(async move {
                if let Err(error) =
                    ottertrove_engine::library_index::recover_plan_updates(&retention).await
                {
                    tracing::warn!(%error, "could not recover media library index updates");
                }
                loop {
                    tokio::select! {_ = retention.stop.cancelled()=>break,_=tokio::time::sleep(std::time::Duration::from_secs(3600))=>{let _=sqlx::query("DELETE FROM events WHERE id<(SELECT max(id)-10000 FROM events) AND created_at<unixepoch()-604800").execute(&retention.db).await;let _=sqlx::query("DELETE FROM sessions WHERE expires_at<unixepoch()").execute(&retention.db).await;}}
                }
            });
            let exit_data = app.data.clone();
            let server = axum::serve(
                listener,
                api::router(app, dist)
                    .into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .with_graceful_shutdown(stop.clone().cancelled_owned())
            .into_future();
            tokio::pin!(server);
            tokio::select! {
                result=&mut server=>{result?;stop.cancel();runner.await??;},
                result=&mut runner=>{stop.cancel();result??;server.await?;},
            }
            external.shutdown().await;
            let _ = maintenance.await;
            let marker = exit_data.join("update-backup-request");
            if marker.exists() {
                let backups = exit_data.join("backups");
                std::fs::create_dir_all(&backups)?;
                db::backup(
                    &db,
                    &backups.join(format!("before-update-{}.sqlite3", id())),
                )
                .await?;
                std::fs::remove_file(marker)?;
            }
            db.close().await;
        }
    }
    Ok(())
}
