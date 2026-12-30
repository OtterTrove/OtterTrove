use crate::{
    App,
    auth::Client,
    credentials,
    error::{Error, Result},
};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct Sessions {
    active: Option<(String, CancellationToken)>,
    states: HashMap<String, &'static str>,
}
impl Sessions {
    pub fn status(&self, id: &str) -> &'static str {
        self.states.get(id).copied().unwrap_or("idle")
    }
    pub fn active(&self, id: &str) -> bool {
        self.active.as_ref().is_some_and(|(s, _)| s == id)
    }
    pub fn cancel_active(&self) {
        if let Some((_, t)) = &self.active {
            t.cancel();
        }
    }
}
fn helper() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut session = 0u32;
        if unsafe {
            windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(
                std::process::id(),
                &mut session,
            )
        } == 0
            || session == 0
        {
            return None;
        }
    }
    if !cfg!(windows) || !crate::directories::native_available() {
        return None;
    }
    let p = std::env::current_exe()
        .ok()?
        .parent()?
        .join("source-login/OtterTrove.SourceLogin.exe");
    p.is_file().then_some(p)
}
pub fn available() -> bool {
    helper().is_some()
}
fn local(client: Client) -> Result<()> {
    if client.local {
        Ok(())
    } else {
        Err(Error(
            StatusCode::FORBIDDEN,
            "来源登录窗口仅供已登录的本机用户使用".into(),
        ))
    }
}

#[utoipa::path(post,path="/api/v1/sources/{id}/login",params(("id"=String,Path)),responses((status=200,body=Object)))]
pub async fn start(
    State(app): State<App>,
    Extension(c): Extension<Client>,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    local(c)?;
    let p = credentials::policy(&id)?;
    let login = p
        .login
        .as_ref()
        .ok_or_else(|| Error::bad("此来源不支持网页登录"))?;
    let exe =
        helper().ok_or_else(|| Error::bad("此引擎没有可用的 Windows 登录窗口，请使用手动导入"))?;
    let cancel = app.stop.child_token();
    {
        let mut sessions = app.logins.lock().await;
        if sessions.active.is_some() {
            return Err(Error::conflict("已有来源登录窗口，请先完成或取消"));
        }
        sessions.active = Some((id.clone(), cancel.clone()));
        sessions.states.insert(id.clone(), "opening");
    }
    let policy = json!({"id":id,"url":login.url,"host":p.cookie_host,"required":login.required,"optional":login.optional});
    tokio::spawn(async move {
        let profile = app
            .data
            .join("login-sessions")
            .join(uuid::Uuid::new_v4().to_string());
        let state = run(&app, &id, &profile, policy, exe, &cancel)
            .await
            .unwrap_or("failed");
        {
            let mut sessions = app.logins.lock().await;
            sessions.states.insert(id, state);
            sessions.active = None;
        }
        // WebView2 can release its directory slightly after the form exits.
        for _ in 0..40 {
            match tokio::fs::remove_dir_all(&profile).await {
                Ok(()) => return,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
        tracing::warn!("登录窗口资料目录仍被占用，将在下次启动时清理");
    });
    Ok(Json(json!({"state":"opening"})))
}
async fn run(
    app: &App,
    id: &str,
    profile: &std::path::Path,
    mut policy: Value,
    exe: PathBuf,
    cancel: &CancellationToken,
) -> anyhow::Result<&'static str> {
    let root = profile
        .parent()
        .ok_or_else(|| anyhow::anyhow!("登录资料目录无效"))?;
    tokio::fs::create_dir_all(root).await?;
    anyhow::ensure!(!unsafe_dir(root), "登录资料目录不能是重解析点");
    tokio::fs::create_dir(profile).await?;
    policy["profile"] = json!(
        tokio::fs::canonicalize(profile)
            .await?
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
    );
    let mut cmd = Command::new(&exe);
    cmd.env_clear().current_dir(exe.parent().unwrap());
    for key in [
        "SystemRoot",
        "WINDIR",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "SystemDrive",
        "TEMP",
        "TMP",
        "PATH",
    ] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
    input.write_all(format!("{policy}\n").as_bytes()).await?;
    let timeout = tokio::time::sleep(Duration::from_secs(900));
    tokio::pin!(timeout);
    let outcome = loop {
        let line = tokio::select! {biased;
            _=cancel.cancelled()=>break "cancelled",
            _=&mut timeout=>break "expired",
            line=out.next_line()=>line?,
        };
        let Some(line) = line else {
            break if child.wait().await?.success() {
                "cancelled"
            } else {
                "failed"
            };
        };
        let event: Value =
            serde_json::from_str(&line).map_err(|_| anyhow::anyhow!("登录窗口通信失败"))?;
        match event["event"].as_str() {
            Some("opened") => {
                app.logins.lock().await.states.insert(id.into(), "open");
            }
            Some("capture") => {
                let rows: Option<Vec<credentials::Cookie>> =
                    serde_json::from_value(event["records"].clone()).ok();
                let _guard = app.writes.lock().await;
                if cancel.is_cancelled() {
                    break "cancelled";
                }
                if rows
                    .as_ref()
                    .is_some_and(|r| credentials::save(app, id, r, true).is_ok())
                {
                    let _ = input.write_all(b"saved\n").await;
                    break "saved";
                }
                input.write_all(b"retry\n").await?;
            }
            _ => break "failed",
        }
    };
    if outcome != "saved" {
        let _ = input.write_all(b"cancel\n").await;
    }
    drop(input);
    if tokio::time::timeout(Duration::from_secs(3), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
    Ok(outcome)
}
#[utoipa::path(delete,path="/api/v1/sources/{id}/login",params(("id"=String,Path)),responses((status=200,body=Object)))]
pub async fn cancel(
    State(app): State<App>,
    Extension(c): Extension<Client>,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    local(c)?;
    let sessions = app.logins.lock().await;
    if sessions.active(&id) {
        sessions.cancel_active();
    }
    Ok(Json(json!({"accepted":true})))
}
#[utoipa::path(delete,path="/api/v1/sources/{id}/credentials",params(("id"=String,Path)),responses((status=200,body=Object)))]
pub async fn clear(State(app): State<App>, Path(id): Path<String>) -> Result<Json<Value>> {
    credentials::policy(&id)?;
    let mut sessions = app.logins.lock().await;
    if sessions.active(&id) {
        return Err(Error::conflict("请先取消进行中的登录"));
    }
    let _guard = app.writes.lock().await;
    credentials::clear(&app, &id)?;
    sessions.states.remove(&id);
    Ok(Json(json!({"cleared":true})))
}
/// Called only while holding this data directory's exclusive engine lock.
pub fn clean_stale(data: &std::path::Path) {
    let root = data.join("login-sessions");
    if root.symlink_metadata().is_err() || unsafe_dir(&root) {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(root) {
        for e in entries.flatten() {
            if uuid::Uuid::parse_str(&e.file_name().to_string_lossy()).is_ok()
                && !unsafe_dir(&e.path())
            {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}
fn unsafe_dir(p: &std::path::Path) -> bool {
    let Ok(m) = p.symlink_metadata() else {
        return true;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    !m.is_dir() || m.is_symlink()
}
