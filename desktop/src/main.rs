#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[path = "../../shared/release.rs"]
mod release;
mod restore;
mod updates;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

#[derive(Clone, serde::Serialize)]
struct Connection {
    address: String,
    token: String,
}
struct Runtime {
    config: EngineConfig,
    engine: Mutex<Option<EngineProcess>>,
    pending_restore: Mutex<Option<(String, PathBuf)>>,
    closing: AtomicBool,
    exit_ready: AtomicBool,
}

struct EngineConfig {
    program: PathBuf,
    worker: PathBuf,
    script: PathBuf,
    data: PathBuf,
    dist: PathBuf,
    token: String,
}

struct EngineProcess {
    connection: Connection,
    child: Child,
    #[cfg(windows)]
    _job: ProcessJob,
}

struct Maintenance<'a>(&'a AtomicBool);
impl Drop for Maintenance<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Runtime {
    fn connection(&self) -> Result<Connection, String> {
        self.engine
            .lock()
            .map_err(|e| e.to_string())?
            .as_ref()
            .map(|engine| engine.connection.clone())
            .ok_or_else(|| "核心服务尚未启动".into())
    }

    fn maintenance(&self) -> Result<Maintenance<'_>, String> {
        if self.closing.swap(true, Ordering::SeqCst) {
            return Err("客户端正在停止核心服务，请稍候".into());
        }
        Ok(Maintenance(&self.closing))
    }

    fn shutdown_for_exit(&self) -> Result<(), String> {
        let process = self
            .engine
            .lock()
            .map_err(|error| error.to_string())?
            .take();
        if let Some(mut engine) = process
            && let Err(error) = engine.shutdown_for_exit()
        {
            *self.engine.lock().map_err(|error| error.to_string())? = Some(engine);
            return Err(error);
        }
        Ok(())
    }
}

impl EngineProcess {
    fn shutdown_for_exit(&mut self) -> Result<(), String> {
        if self
            .child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some()
        {
            return Ok(());
        }
        let response = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .and_then(|client| {
                client
                    .post(format!("{}/api/v1/shutdown", self.connection.address))
                    .bearer_auth(&self.connection.token)
                    .send()
            })
            .and_then(|response| response.error_for_status())
            .map(|_| ());
        if let Err(error) = response {
            // Shutdown can close the connection before the response reaches the desktop.
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                if self
                    .child
                    .try_wait()
                    .map_err(|error| error.to_string())?
                    .is_some()
                {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err(format!("无法确认核心服务已停止：{error}"));
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        self.child.wait().map_err(|error| error.to_string())?;
        Ok(())
    }
}

#[cfg(windows)]
struct ProcessJob(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
unsafe impl Send for ProcessJob {}
#[cfg(windows)]
unsafe impl Sync for ProcessJob {}
#[cfg(windows)]
impl Drop for ProcessJob {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
#[cfg(windows)]
fn contain(child: &Child) -> std::io::Result<ProcessJob> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::*;
    unsafe {
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let job = ProcessJob(handle);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            &limits as *const _ as _,
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(handle, child.as_raw_handle() as _) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(job)
    }
}
#[tauri::command]
fn connection(runtime: tauri::State<'_, Runtime>) -> Result<Connection, String> {
    runtime.connection()
}
#[tauri::command]
async fn choose_directory(app: tauri::AppHandle) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .blocking_pick_folder()
            .map(|file| {
                file.into_path()
                    .map(|path| path.to_string_lossy().into())
                    .map_err(|error| error.to_string())
            })
            .transpose()
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn choose_ca_certificate(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("选择 CA 证书")
            .add_filter("PEM 证书", &["pem", "crt", "cer"])
            .add_filter("所有文件", &["*"])
            .blocking_pick_file()
            .map(|file| {
                file.into_path()
                    .map_err(|error| error.to_string())?
                    .into_os_string()
                    .into_string()
                    .map_err(|_| "路径编码无效".to_owned())
            })
            .transpose()
    })
    .await
    .map_err(|error| error.to_string())?
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum ExportKind {
    Backup,
    Diagnostics,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum ExportResult {
    Saved,
    Cancelled,
    Unauthorized,
}

// Send measured bytes to the invoking webview without flooding the IPC queue.
type TransferChannel = tauri::ipc::Channel<(u64, Option<u64>)>;
fn transfer_reporter(channel: TransferChannel) -> impl FnMut(usize, Option<u64>) {
    let mut sent = 0u64;
    let mut last = None;
    move |chunk, total| {
        sent += chunk as u64;
        let now = Instant::now();
        if last.is_none_or(|prev| now.duration_since(prev) >= Duration::from_millis(250))
            || Some(sent) == total
        {
            let _ = channel.send((sent, total));
            last = Some(now);
        }
    }
}

#[tauri::command]
async fn save_export(
    window: tauri::WebviewWindow,
    runtime: tauri::State<'_, Runtime>,
    kind: ExportKind,
    progress: TransferChannel,
    session_token: String,
) -> Result<ExportResult, String> {
    use reqwest::{Method, StatusCode};

    let connection = runtime.connection()?;
    let data = runtime.config.data.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (title, description, extension, name, method, route) = match kind {
            ExportKind::Backup => (
                "保存数据库备份",
                "SQLite 数据库",
                "sqlite3",
                "ottertrove-backup.sqlite3",
                Method::POST,
                "backup/download",
            ),
            ExportKind::Diagnostics => (
                "保存诊断 JSON",
                "JSON 文件",
                "json",
                "ottertrove-diagnostics.json",
                Method::GET,
                "diagnostics",
            ),
        };
        let Some(file) = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title(title)
            .set_file_name(name)
            .add_filter(description, &[extension])
            .blocking_save_file()
        else {
            return Ok(ExportResult::Cancelled);
        };
        let path = file.into_path().map_err(|error| error.to_string())?;
        let directory = path.parent().ok_or("保存路径无效")?;
        let name = path.file_name().ok_or("保存文件名无效")?;
        let directory = directory
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if directory == data.canonicalize().map_err(|error| error.to_string())?
            && [
                "ottertrove.sqlite3",
                "ottertrove.sqlite3-shm",
                "ottertrove.sqlite3-wal",
                "engine.lock",
            ]
            .iter()
            .any(|reserved| name.eq_ignore_ascii_case(reserved))
        {
            return Err("请选择其他文件名，不能覆盖正在使用的数据库文件".into());
        }
        let path = directory.join(name);
        let replace = path.try_exists().map_err(|error| error.to_string())?;
        let mut response = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(None)
            .build()
            .and_then(|client| {
                client
                    .request(method, format!("{}/api/v1/{route}", connection.address))
                    .bearer_auth(session_token)
                    .header("x-ottertrove-native", connection.token)
                    .send()
            })
            .map_err(|error| error.to_string())?;
        if response.status() == StatusCode::UNAUTHORIZED {
            return Ok(ExportResult::Unauthorized);
        }
        if !response.status().is_success() {
            let status = response.status();
            return Err(response
                .json::<serde_json::Value>()
                .ok()
                .and_then(|body| body["error"]["message"].as_str().map(str::to_owned))
                .unwrap_or_else(|| format!("请求失败 ({status})")));
        }
        let mut staged =
            tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
        let total = response.content_length();
        let mut report = transfer_reporter(progress);
        let mut buf = vec![0; 128 * 1024];
        loop {
            let count =
                std::io::Read::read(&mut response, &mut buf).map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            staged
                .write_all(&buf[..count])
                .map_err(|error| error.to_string())?;
            report(count, total);
        }
        staged
            .as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        if replace {
            staged.persist(path)
        } else {
            staged.persist_noclobber(path)
        }
        .map_err(|error| error.to_string())?;
        Ok(ExportResult::Saved)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn open_release(tag: String) -> Result<(), String> {
    release::parse_tag(&tag).ok_or("版本标签无效")?;
    open::that_detached(release::release_url(&tag)).map_err(|e| e.to_string())
}

#[tauri::command]
async fn check_update(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    if !updates::configured(&app) {
        return Ok(serde_json::json!({"configured":false}));
    }
    let update = updates::available(&app).await?;
    Ok(match update {
        Some(update) => {
            serde_json::json!({"configured":true,"version":update.version,"body":update.body})
        }
        None => serde_json::json!({"configured":true,"current":true}),
    })
}

#[tauri::command]
async fn install_update(
    app: tauri::AppHandle,
    progress: TransferChannel,
    version: String,
) -> Result<(), String> {
    if !updates::configured(&app) {
        return Err("此构建未配置签名更新".into());
    }
    let runtime = app.state::<Runtime>();
    let client = reqwest::Client::new();
    if let Some(update) = updates::available(&app).await? {
        if update.version != version {
            return Err("可安装版本已变化，请重新检查更新。".into());
        }
        // Complete download and signature validation while the engine still runs.
        let bytes = update
            .download(transfer_reporter(progress), || {})
            .await
            .map_err(|e| e.to_string())?;
        let maintenance = runtime.maintenance()?;
        let connection = runtime.connection()?;
        client
            .post(format!(
                "{}/api/v1/shutdown?backup=true",
                connection.address
            ))
            .bearer_auth(&connection.token)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?;
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
            let runtime = handle.state::<Runtime>();
            let engine = runtime.engine.lock().map_err(|e| e.to_string())?.take();
            if let Some(mut process) = engine {
                let status = process.child.wait().map_err(|e| e.to_string())?;
                if !status.success() {
                    return Err("核心服务备份或停止失败，未安装更新；请重启工作台查看日志".into());
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| e.to_string())??;
        update.install(bytes).map_err(|e| e.to_string())?;
        drop(maintenance);
        app.restart();
    }
    Err("此版本已不可用，请重新检查更新。".into())
}
fn start(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(window) = app.get_webview_window("main") {
        let icon = tauri::image::Image::new(include_bytes!("../icons/taskbar.rgba"), 48, 48);
        window.set_icon(icon)?;
    }
    let resource = app.path().resource_dir()?.join("runtime");
    let development = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let packaged = resource.join("ottertrove-engine.exe");
    let engine = if !tauri::is_dev() && packaged.exists() {
        packaged
    } else {
        development.join("target/debug/ottertrove-engine.exe")
    };
    #[cfg(debug_assertions)]
    let engine = std::env::var_os("OTTERTROVE_DEV_ENGINE")
        .map(std::path::PathBuf::from)
        .unwrap_or(engine);
    let worker = resource.join("worker/ottertrove-worker.exe");
    let (worker_command, worker_script) = if !tauri::is_dev() && worker.exists() {
        (worker.clone(), worker)
    } else {
        (
            development.join("worker/.venv/Scripts/python.exe"),
            development.join("worker/worker.py"),
        )
    };
    let data = app.path().app_local_data_dir()?;
    #[cfg(debug_assertions)]
    let data = std::env::var_os("OTTERTROVE_DEV_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or(data);
    let config = EngineConfig {
        program: engine,
        worker: worker_command,
        script: worker_script,
        data,
        dist: development.join("ui/dist"),
        token: format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4()),
    };
    std::fs::create_dir_all(&config.data)?;
    let engine = config.start()?;
    app.manage(Runtime {
        config,
        engine: Mutex::new(Some(engine)),
        pending_restore: Mutex::new(None),
        closing: AtomicBool::new(false),
        exit_ready: AtomicBool::new(false),
    });
    Ok(())
}

impl EngineConfig {
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        command
    }

    fn start(&self) -> Result<EngineProcess, Box<dyn std::error::Error>> {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.data.join("engine.log"))?;
        let mut command = self.command();
        command
            .args(["serve", "--listen", "127.0.0.1:0", "--data-dir"])
            .arg(&self.data)
            .arg("--worker-python")
            .arg(&self.worker)
            .arg("--worker-script")
            .arg(&self.script)
            .arg("--dist")
            .arg(&self.dist);
        command
            .arg("--desktop-token-stdin")
            .arg("--allowed-origin")
            .arg(if tauri::is_dev() {
                "http://127.0.0.1:15174"
            } else {
                "http://tauri.localhost"
            })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log);
        let mut child = command.spawn()?;
        #[cfg(windows)]
        let job = match contain(&child) {
            Ok(job) => job,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.into());
            }
        };
        let send_token = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("无法打开核心服务启动通道"))
            .and_then(|mut pipe| writeln!(pipe, "{}", self.token));
        if let Err(error) = send_token {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error.into());
        }
        let output = child.stdout.take().ok_or("无法读取服务启动状态")?;
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&line)
                    && value["event"] == "ready"
                {
                    let _ = sender.send(value);
                    break;
                }
            }
        });
        let address = match receiver
            .recv_timeout(Duration::from_secs(30))
            .map_err(|error| error.to_string())
            .and_then(|ready| {
                ready["address"]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "服务地址无效".into())
            }) {
            Ok(address) => address,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "核心服务未就绪，请查看 {}: {error}",
                    self.data.join("engine.log").display()
                )
                .into());
            }
        };
        Ok(EngineProcess {
            connection: Connection {
                address,
                token: self.token.clone(),
            },
            child,
            #[cfg(windows)]
            _job: job,
        })
    }
}
fn begin_shutdown(app: &tauri::AppHandle, runtime: &Runtime) {
    if runtime.closing.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = app.emit("engine-draining", true);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<Runtime>();
        match runtime.shutdown_for_exit() {
            Ok(()) => {
                // AppHandle::exit sends a second ExitRequested event.
                runtime.exit_ready.store(true, Ordering::SeqCst);
                app.exit(0);
            }
            Err(error) => {
                let _ = app.emit("engine-draining", false);
                runtime.closing.store(false, Ordering::SeqCst);
                let mut dialog = app
                    .dialog()
                    .message(format!("{error}\n请稍后再关闭窗口。"))
                    .title("未能退出片獭")
                    .kind(MessageDialogKind::Error);
                if let Some(window) = app.get_webview_window("main") {
                    dialog = dialog.parent(&window);
                }
                dialog.show(|_| {});
            }
        }
    });
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_updater::Builder::new()
                .default_version_comparator(|current, remote| {
                    (!current.pre.is_empty() || remote.version.pre.is_empty())
                        && release::precedence(remote.version) > release::precedence(current)
                })
                .build(),
        )
        .setup(start)
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
                && let Some(runtime) = window.try_state::<Runtime>()
            {
                api.prevent_close();
                begin_shutdown(window.app_handle(), &runtime);
            }
        })
        .invoke_handler(tauri::generate_handler![
            connection,
            choose_directory,
            choose_ca_certificate,
            save_export,
            restore::prepare_restore,
            restore::discard_restore,
            restore::restore_database,
            check_update,
            open_release,
            install_update
        ])
        .build(tauri::generate_context!())
        .expect("OtterTrove 桌面启动失败")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { code, api, .. } = event
                && code != Some(tauri::RESTART_EXIT_CODE)
                && let Some(runtime) = app.try_state::<Runtime>()
                && !runtime.exit_ready.load(Ordering::SeqCst)
            {
                api.prevent_exit();
                begin_shutdown(app, &runtime);
            }
        });
}
