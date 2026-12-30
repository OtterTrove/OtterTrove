//! Versioned service credentials. Values are never returned by the HTTP API.
use crate::{App, registry};
use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Write,
    path::Path,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    pub secure: bool,
    pub expires: Option<i64>,
}
pub fn policy(id: &str) -> Result<&'static registry::SourceDescriptor> {
    registry::sources()
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| anyhow!("未知来源"))
}
fn challenge_cookie(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "cf_clearance"
        || name.starts_with("cf_chl_")
        || name.starts_with("__cf")
        || name == "_cfuvid"
}
pub fn key_value(k: &str, v: &str) -> bool {
    !k.is_empty()
        && k.len() <= 200
        && k.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c))
        && v.len() <= 16384
        && v.bytes().all(|c| (0x21..=0x7e).contains(&c) && c != b';')
}
pub fn validate(id: &str, rows: &[Cookie], captured: bool) -> Result<()> {
    let p = policy(id)?;
    ensure!(!rows.is_empty() && rows.len() <= 100, "没有可保存的凭据");
    let mut keys = HashSet::new();
    for c in rows {
        ensure!(
            !challenge_cookie(&c.name),
            "不能导入 Cloudflare 验证或放行 Cookie"
        );
        ensure!(
            key_value(&c.name, &c.value)
                && !c.value.is_empty()
                && c.path.starts_with('/')
                && c.path.len() <= 2048
                && !c.path.chars().any(char::is_control),
            "Cookie 格式无效"
        );
        ensure!(
            c.domain == p.cookie_host
                || (!c.host_only && p.cookie_host.strip_prefix("www.") == Some(&c.domain)),
            "Cookie 域名不匹配"
        );
        ensure!(keys.insert((&c.name, &c.domain, &c.path)), "重复的 Cookie");
        if captured {
            let login = p
                .login
                .as_ref()
                .ok_or_else(|| anyhow!("来源不支持网页登录"))?;
            ensure!(
                login.required.contains(&c.name) || login.optional.contains(&c.name),
                "非账号 Cookie"
            );
            ensure!(
                c.expires.is_none_or(|t| t > crate::model::now()),
                "登录已过期"
            );
        }
    }
    if captured {
        ensure!(
            p.login
                .as_ref()
                .unwrap()
                .required
                .iter()
                .all(|k| rows.iter().any(|c| &c.name == k)),
            "缺少账号 Cookie"
        );
    }
    Ok(())
}
pub fn manual_cookies(id: &str, v: BTreeMap<String, String>) -> Result<Vec<Cookie>> {
    let p = policy(id)?;
    Ok(v.into_iter()
        .map(|(name, value)| Cookie {
            name,
            value,
            domain: p.cookie_host.clone(),
            host_only: true,
            path: "/".into(),
            secure: true,
            expires: None,
        })
        .collect())
}
fn file(app: &App, id: &str) -> std::path::PathBuf {
    app.data.join("secrets").join(format!("{id}.json"))
}
pub fn saved_at(app: &App, id: &str) -> Option<u64> {
    policy(id).ok()?;
    fs::metadata(file(app, id))
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}
pub fn clear(app: &App, id: &str) -> Result<()> {
    policy(id)?;
    match fs::remove_file(file(app, id)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
pub fn load(app: &App, id: &str) -> Result<Option<Vec<Cookie>>> {
    policy(id)?;
    let bytes = match fs::read(file(app, id)) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| anyhow!("无法读取来源凭据"))?;
    let rows: Vec<Cookie> = unseal(v)?;
    validate(id, &rows, false)?;
    Ok(Some(rows))
}
pub fn save(app: &App, id: &str, rows: &[Cookie], captured: bool) -> Result<()> {
    validate(id, rows, captured)?;
    write_sealed(&file(app, id), &rows)
}

pub fn translation_key_path(app: &App, engine: &str) -> Result<std::path::PathBuf> {
    ensure!(
        matches!(engine, "openai" | "claude" | "azure" | "baidu"),
        "此翻译引擎不使用密钥"
    );
    Ok(app
        .data
        .join("secrets")
        .join("translation")
        .join(format!("{engine}.json")))
}

pub fn translation_key(app: &App, engine: &str) -> Result<Option<String>> {
    if engine == "google" {
        return Ok(None);
    }
    let bytes = match fs::read(translation_key_path(app, engine)?) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let value = serde_json::from_slice(&bytes).map_err(|_| anyhow!("无法读取翻译密钥"))?;
    Ok(Some(unseal(value)?))
}

pub fn save_translation_key(app: &App, engine: &str, key: &str) -> Result<()> {
    ensure!(
        !key.is_empty() && key.len() <= 4096 && key.bytes().all(|b| b.is_ascii_graphic()),
        "密钥必须为 1–4096 个可见 ASCII 字符"
    );
    write_sealed(&translation_key_path(app, engine)?, &key)
}

pub fn clear_translation_key(app: &App, engine: &str) -> Result<()> {
    match fs::remove_file(translation_key_path(app, engine)?) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn unseal<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
    ensure!(value["version"] == 2, "不支持的凭据版本");
    #[cfg(windows)]
    let raw = {
        let ciphertext = hex::decode(
            value["dpapi"]
                .as_str()
                .ok_or_else(|| anyhow!("缺少加密凭据"))?,
        )
        .map_err(|_| anyhow!("凭据文件无效"))?;
        crypt(&ciphertext, false)?
    };
    #[cfg(not(windows))]
    let raw = serde_json::to_vec(&value["records"])?;
    serde_json::from_slice(&raw).map_err(|_| anyhow!("凭据内容无效"))
}

pub(crate) fn write_sealed<T: Serialize>(path: &Path, records: &T) -> Result<()> {
    #[cfg(windows)]
    let v = json!({"version":2,"dpapi":hex::encode(crypt(&serde_json::to_vec(records)?,true)?)});
    #[cfg(not(windows))]
    let v = json!({"version":2,"records":records});
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    atomic_write(parent, path, &serde_json::to_vec(&v)?)
}
fn atomic_write(parent: &Path, dst: &Path, data: &[u8]) -> Result<()> {
    let tmp = parent.join(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    let r = (|| -> Result<()> {
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, dst)?;
        Ok(())
    })();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}
#[cfg(windows)]
fn crypt(data: &[u8], protect: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into()?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut out = unsafe { std::mem::zeroed::<CRYPT_INTEGER_BLOB>() };

    let ok = unsafe {
        if protect {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    if ok == 0 {
        anyhow::bail!("无法使用当前 Windows 账户保护或读取凭据");
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe {
        LocalFree(out.pbData.cast());
    }
    Ok(bytes)
}
