use super::{Connection, DialogExt, EngineConfig, Manager, Runtime};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::ExitStatus,
    thread,
    time::{Duration, Instant},
};

#[derive(Serialize)]
pub(super) struct Selection {
    id: String,
    path: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Report {
    recovery_backup: PathBuf,
    plans_needing_attention: u64,
    paused_jobs: u64,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(super) enum Outcome {
    Restored { report: Report },
    Failed { message: String },
    RestartFailed { message: String },
}

fn authenticate(runtime: &Runtime, session_token: &str) -> Result<(Client, Connection), String> {
    let connection = runtime.connection()?;
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|error| error.to_string())?;
    let state: serde_json::Value = client
        .get(format!("{}/api/v1/auth/status", connection.address))
        .bearer_auth(session_token)
        .header("x-ottertrove-native", &connection.token)
        .send()
        .and_then(|res| res.error_for_status()?.json())
        .map_err(|error| format!("无法验证当前登录：{error}"))?;
    if state["authenticated"] != true {
        return Err("请先登录工作台".into());
    }
    Ok((client, connection))
}

fn run_restore(
    config: &EngineConfig,
    path: &Path,
    check: bool,
) -> Result<serde_json::Value, String> {
    let output = config
        .command()
        .arg("restore")
        .arg("--data-dir")
        .arg(&config.data)
        .arg("--backup")
        .arg(path)
        .arg(if check { "--check" } else { "--desktop" })
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(stderr.trim().trim_start_matches("Error: ").to_owned());
    }
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

#[tauri::command]
pub(super) async fn prepare_restore(
    window: tauri::WebviewWindow,
    session_token: String,
) -> Result<Option<Selection>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = window.state::<Runtime>();
        let _maintenance = runtime.maintenance()?;
        authenticate(&runtime, &session_token)?;
        *runtime.pending_restore.lock().map_err(|e| e.to_string())? = None;
        let Some(file) = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("选择数据库备份")
            .add_filter("SQLite 数据库", &["sqlite3", "db", "sqlite"])
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path = file.into_path().map_err(|error| error.to_string())?;
        run_restore(&runtime.config, &path, true)?;
        let id = uuid::Uuid::new_v4().to_string();
        let display = path.to_string_lossy().into_owned();
        *runtime.pending_restore.lock().map_err(|e| e.to_string())? = Some((id.clone(), path));
        Ok(Some(Selection { id, path: display }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(super) fn discard_restore(
    runtime: tauri::State<'_, Runtime>,
    selection_id: String,
) -> Result<(), String> {
    let mut pending = runtime.pending_restore.lock().map_err(|e| e.to_string())?;
    if pending.as_ref().is_some_and(|(id, _)| *id == selection_id) {
        *pending = None;
    }
    Ok(())
}

fn stop_engine(
    runtime: &Runtime,
    client: &Client,
    connection: &Connection,
) -> Result<ExitStatus, String> {
    let response = client
        .post(format!("{}/api/v1/shutdown", connection.address))
        .bearer_auth(&connection.token)
        .send()
        .and_then(|res| res.error_for_status());
    let mut engine = runtime.engine.lock().map_err(|e| e.to_string())?;
    if let Err(error) = response {
        // The core can close the HTTP connection immediately after accepting shutdown.
        let deadline = Instant::now() + Duration::from_secs(2);
        let process = engine.as_mut().ok_or("核心服务尚未启动")?;
        while process
            .child
            .try_wait()
            .map_err(|e| e.to_string())?
            .is_none()
        {
            if Instant::now() >= deadline {
                return Err(format!("无法确认核心服务已停止：{error}"));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    let mut process = engine.take().ok_or("核心服务尚未启动")?;
    drop(engine);
    process.child.wait().map_err(|error| error.to_string())
}

#[tauri::command]
pub(super) async fn restore_database(
    app: tauri::AppHandle,
    selection_id: String,
    session_token: String,
) -> Result<Outcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<Runtime>();
        let _maintenance = runtime.maintenance()?;
        let (client, connection) = authenticate(&runtime, &session_token)?;
        let backup = {
            let mut pending = runtime.pending_restore.lock().map_err(|e| e.to_string())?;
            if pending.as_ref().is_none_or(|(id, _)| *id != selection_id) {
                return Err("备份选择已失效，请重新选择".into());
            }
            pending.take().unwrap().1
        };

        let stopped = stop_engine(&runtime, &client, &connection)?;
        let result = if stopped.success() {
            run_restore(&runtime.config, &backup, false)
        } else {
            Err("核心服务未正常停止，原数据库已保留。请查看核心服务日志。".into())
        };
        match runtime.config.start() {
            Ok(engine) => *runtime.engine.lock().map_err(|e| e.to_string())? = Some(engine),
            Err(error) => {
                let status = match &result {
                    Ok(value) => format!(
                        "数据库已恢复。恢复前副本保存在 {}。",
                        value["recovery_backup"].as_str().unwrap_or_default()
                    ),
                    Err(message) => format!("数据库恢复失败：{message}。"),
                };
                return Ok(Outcome::RestartFailed {
                    message: format!(
                        "{status}核心服务重新启动失败，请关闭并重新打开客户端。{error}"
                    ),
                });
            }
        }
        Ok(match result {
            Ok(value) => Outcome::Restored {
                report: serde_json::from_value(value).map_err(|error| error.to_string())?,
            },
            Err(message) => Outcome::Failed { message },
        })
    })
    .await
    .map_err(|error| error.to_string())?
}
