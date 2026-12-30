use crate::{
    auth::Client,
    error::{Error, Result},
};
use axum::{Extension, Json, extract::Query, http::StatusCode};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use tokio::sync::Semaphore;

#[derive(Deserialize)]
pub struct Browse {
    path: Option<PathBuf>,
}
#[derive(Serialize)]
pub struct Directory {
    name: String,
    path: PathBuf,
}

fn roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        // The mask contains drive letters only; no drive contents are read here.
        let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
        (0..26)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| PathBuf::from(format!("{}:/", (b'A' + i) as char)))
            .collect()
    }
    #[cfg(not(windows))]
    {
        vec![PathBuf::from("/")]
    }
}
fn list(path: Option<&Path>) -> Result<Vec<Directory>> {
    let Some(path) = path else {
        return Ok(roots()
            .into_iter()
            .map(|path| Directory {
                name: path.display().to_string(),
                path,
            })
            .collect());
    };
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(Error::bad("请选择绝对目录路径"));
    }
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
    {
        return Err(Error::bad("目录树从本机盘符展开；网络共享可手动输入"));
    }
    let entries = std::fs::read_dir(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            Error(StatusCode::FORBIDDEN, "没有读取此目录的权限".into())
        }
        std::io::ErrorKind::NotFound => {
            Error(StatusCode::NOT_FOUND, "目录不存在或挂载已断开".into())
        }
        _ => Error::bad("无法打开此目录"),
    })?;
    let mut dirs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| Error::bad("无法读取目录项，请重试"))?;
        if !entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            continue;
        }
        if let Ok(name) = entry.file_name().into_string() {
            dirs.push(Directory {
                name,
                path: entry.path(),
            });
        }
    }
    dirs.sort_by_cached_key(|e| e.name.to_lowercase());
    Ok(dirs)
}
pub async fn browse(Query(query): Query<Browse>) -> Result<Json<Vec<Directory>>> {
    Ok(Json(
        tokio::task::spawn_blocking(move || list(query.path.as_deref()))
            .await
            .map_err(|_| Error::bad("目录读取失败"))??,
    ))
}

static PICKER: Semaphore = Semaphore::const_new(1);
/// A loopback client of a headless Linux service still needs the server directory tree.
pub fn native_available() -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    {
        true
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        use std::os::unix::fs::PermissionsExt;
        ["DISPLAY", "WAYLAND_DISPLAY"]
            .iter()
            .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
            && std::env::var_os("PATH").is_some_and(|paths| {
                std::env::split_paths(&paths).any(|p| {
                    p.join("zenity")
                        .metadata()
                        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                })
            })
    }
}
pub async fn pick(Extension(client): Extension<Client>) -> Result<Json<Option<String>>> {
    pick_local(client, Picker::Folder).await
}

pub async fn pick_ca(Extension(client): Extension<Client>) -> Result<Json<Option<String>>> {
    pick_local(client, Picker::Certificate).await
}

#[derive(Clone, Copy)]
enum Picker {
    Folder,
    Certificate,
}

impl Picker {
    fn unavailable(self) -> Error {
        Error::bad(match self {
            Self::Folder => "系统选择器不可用，请使用目录树或输入绝对路径",
            Self::Certificate => "系统文件选择器不可用，请输入证书文件的绝对路径",
        })
    }
}

async fn pick_local(client: Client, picker: Picker) -> Result<Json<Option<String>>> {
    if !client.local {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "系统选择器仅供本机访问".into(),
        ));
    }
    if !native_available() {
        return Err(picker.unavailable());
    }
    let permit = PICKER
        .try_acquire()
        .map_err(|_| Error::conflict("已有系统选择器打开"))?;
    // Keep the permit until the dialog closes even if the browser disconnects.
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        native_pick(picker).map(Json)
    })
    .await
    .map_err(|_| picker.unavailable())?
}
#[cfg(windows)]
fn native_pick(picker: Picker) -> Result<Option<String>> {
    use windows::{
        Win32::{
            Foundation::ERROR_CANCELLED,
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, CoUninitialize,
            },
            UI::HiDpi::{
                DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                SetThreadDpiAwarenessContext,
            },
            UI::Shell::{
                Common::COMDLG_FILTERSPEC, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
                FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
                SIGDN_FILESYSPATH,
            },
        },
        core::{HRESULT, w},
    };
    // The Tokio blocking pool reuses threads. Scope per-monitor scaling to
    // this dialog and restore the previous context after COM teardown.
    struct PreviousDpi(DPI_AWARENESS_CONTEXT);
    impl Drop for PreviousDpi {
        fn drop(&mut self) {
            unsafe {
                let _ = SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    fn show(picker: Picker) -> windows::core::Result<Option<String>> {
        // The modal shell dialog runs on this blocking thread. Release COM objects
        // before uninitializing its STA, including on cancel and error paths.
        unsafe {
            let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            if previous.0.is_null() {
                return Err(windows::core::Error::from_win32());
            }
            let _dpi = PreviousDpi(previous);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _apartment = Apartment;
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(
                dialog.GetOptions()?
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR
                    | match picker {
                        Picker::Folder => FOS_PICKFOLDERS,
                        Picker::Certificate => FOS_FILEMUSTEXIST,
                    },
            )?;
            match picker {
                Picker::Folder => dialog.SetTitle(w!("选择媒体库文件夹"))?,
                Picker::Certificate => {
                    dialog.SetTitle(w!("选择 CA 证书"))?;
                    dialog.SetFileTypes(&[
                        COMDLG_FILTERSPEC {
                            pszName: w!("PEM 证书"),
                            pszSpec: w!("*.pem;*.crt;*.cer"),
                        },
                        COMDLG_FILTERSPEC {
                            pszName: w!("所有文件"),
                            pszSpec: w!("*.*"),
                        },
                    ])?;
                }
            }
            match dialog.Show(None) {
                Err(err) if err.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => {
                    return Ok(None);
                }
                result => result?,
            }
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0.cast()));
            Ok(Some(path?))
        }
    }
    show(picker).map_err(|err| {
        tracing::warn!(hresult = err.code().0, "Windows picker failed");
        picker.unavailable()
    })
}

#[cfg(not(windows))]
fn native_pick(picker: Picker) -> Result<Option<String>> {
    use std::process::Command;
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("/usr/bin/osascript");
        c.args([
            "-e",
            "try",
            "-e",
            match picker {
                Picker::Folder => "POSIX path of (choose folder)",
                Picker::Certificate => "POSIX path of (choose file with prompt \"选择 CA 证书\")",
            },
            "-e",
            "on error number -128",
            "-e",
            "return \"\"",
            "-e",
            "end try",
        ]);
        c
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut cmd = {
        let mut c = Command::new("zenity");
        c.arg("--file-selection");
        match picker {
            Picker::Folder => c.arg("--directory"),
            Picker::Certificate => c.args([
                "--title=选择 CA 证书",
                "--file-filter=PEM 证书 | *.pem *.crt *.cer",
                "--file-filter=所有文件 | *",
            ]),
        };
        c
    };
    let out = cmd.output().map_err(|_| picker.unavailable())?;
    #[cfg(not(any(windows, target_os = "macos")))]
    if out.status.code() == Some(1) && out.stderr.is_empty() {
        return Ok(None);
    }
    if !out.status.success() {
        return Err(picker.unavailable());
    }
    let raw = String::from_utf8(out.stdout).map_err(|_| Error::bad("路径编码无效"))?;
    #[cfg(not(windows))]
    let raw = raw.strip_suffix('\n').unwrap_or(&raw).to_owned();
    Ok((!raw.is_empty()).then_some(raw))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lists_only_direct_children() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("媒体/child")).unwrap();
        std::fs::write(tmp.path().join("note.txt"), "").unwrap();
        let found = list(Some(tmp.path())).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "媒体");
        assert!(list(Some(Path::new("../"))).is_err());
        assert!(!list(None).unwrap().is_empty());
    }
}
