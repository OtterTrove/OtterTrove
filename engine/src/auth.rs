use crate::{
    App,
    error::{Error, Result},
    model::*,
};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}
pub fn equal(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
#[derive(Clone, Copy)]
pub struct Client {
    pub(crate) local: bool,
    native: bool,
}

fn client(app: &App, h: &HeaderMap, peer: Option<std::net::SocketAddr>) -> Client {
    let host = h
        .get("host")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<axum::http::uri::Authority>().ok());
    let local_host = host.as_ref().is_some_and(|v| {
        matches!(v.host(), "localhost" | "127.0.0.1" | "[::1]") && !v.as_str().contains('@')
    });
    let forwarded = h.keys().any(|k| {
        k.as_str().starts_with("x-forwarded-")
            || matches!(k.as_str(), "forwarded" | "x-real-ip" | "via")
    });
    let native = app
        .desktop_token
        .as_deref()
        .zip(
            h.get("x-ottertrove-native")
                .and_then(|v| v.to_str().ok())
                .or_else(|| bearer(h)),
        )
        .is_some_and(|(a, b)| equal(a, b));
    // Browser-only loopback access requires our custom header (cross-origin requests preflight).
    let local = local_host
        && !forwarded
        && peer.is_some_and(|p| p.ip().is_loopback())
        && (native
            || (app.desktop_token.is_none()
                && h.get("x-ottertrove-local").is_some_and(|v| v == "1")));
    Client { local, native }
}
fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get("authorization")?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}
fn session(h: &HeaderMap) -> &str {
    bearer(h)
        .or_else(|| {
            h.get("cookie")?
                .to_str()
                .ok()?
                .split(';')
                .map(str::trim)
                .find_map(|s| s.strip_prefix("ottertrove_session="))
        })
        .unwrap_or("")
}
pub(crate) async fn state(app: &App, c: Client, h: &HeaderMap) -> Result<AuthStatus> {
    let row: Option<(bool, bool, bool)> = sqlx::query_as(
        "SELECT allow_local, password_hash<>'', EXISTS(SELECT 1 FROM sessions \
         WHERE token_hash=? AND expires_at>unixepoch()) FROM admin WHERE id=1",
    )
    .bind(hash(session(h)))
    .fetch_optional(&app.db)
    .await?;
    let (allow_local, has_password, valid) = row.unwrap_or_default();
    let automatic = c.local && allow_local;
    Ok(AuthStatus {
        initialized: row.is_some(),
        desktop: app.desktop_token.is_some(),
        authenticated: automatic || valid,
        local_available: c.local,
        allow_local,
        has_password,
        automatic,
    })
}
pub async fn middleware(
    State(app): State<App>,
    mut request: Request,
    next: Next,
) -> Result<Response> {
    let path = request.uri().path();
    if !path.starts_with("/api/") {
        return Ok(next.run(request).await);
    }
    let h = request.headers();
    if h.contains_key("x-api-key") || bearer(h).is_some_and(|s| s.starts_with("ott_")) {
        return Err(Error(
            StatusCode::UNAUTHORIZED,
            "外部应用密钥不能用于工作台".into(),
        ));
    }
    let c = client(
        &app,
        h,
        request
            .extensions()
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|v| v.0),
    );
    let host = h.get("host").and_then(|v| v.to_str().ok()).unwrap_or("");
    if app.desktop_token.is_some()
        && !host
            .parse::<axum::http::uri::Authority>()
            .ok()
            .is_some_and(|a| {
                matches!(a.host(), "localhost" | "127.0.0.1" | "[::1]") && !a.as_str().contains('@')
            })
    {
        return Err(Error(StatusCode::FORBIDDEN, "Host 不被允许".into()));
    }
    if let Some(origin) = h.get("origin") {
        let origin = origin.to_str().map_err(|_| Error::bad("无效来源"))?;
        if origin != format!("http://{host}")
            && origin != format!("https://{host}")
            && app.allowed_origin.as_deref() != Some(origin)
        {
            return Err(Error(StatusCode::FORBIDDEN, "来源不被允许".into()));
        }
    }
    if !matches!(
        path,
        "/api/v1/auth/status" | "/api/v1/auth/setup" | "/api/v1/auth/login" | "/api/v1/health"
    ) {
        let status = state(&app, c, h).await?;
        // Native process management must still work while the desktop UI is locked.
        if !(status.authenticated || c.native && path == "/api/v1/shutdown") {
            return Err(Error(StatusCode::UNAUTHORIZED, "请先登录".into()));
        }
    }
    request.extensions_mut().insert(c);
    Ok(next.run(request).await)
}
#[derive(Deserialize, utoipa::ToSchema)]
pub struct PasswordRequest {
    pub password: String,
}
#[derive(Deserialize)]
pub struct AccessRequest {
    pub allow_local: bool,
    #[serde(default)]
    pub password: Option<String>,
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PasswordUpdate {
    Change {
        current_password: String,
        new_password: String,
    },
    Remove {
        current_password: String,
    },
}
#[derive(Deserialize)]
pub struct SetupRequest {
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub allow_local: bool,
}
#[derive(Serialize, utoipa::ToSchema)]
pub struct AuthStatus {
    pub initialized: bool,
    pub desktop: bool,
    pub authenticated: bool,
    pub local_available: bool,
    pub allow_local: bool,
    pub has_password: bool,
    pub automatic: bool,
}
pub async fn status(
    State(app): State<App>,
    axum::Extension(c): axum::Extension<Client>,
    h: HeaderMap,
) -> Result<Json<AuthStatus>> {
    Ok(Json(state(&app, c, &h).await?))
}
async fn encode_password(password: String) -> Result<String> {
    if password.is_empty() || password.len() > 256 {
        return Err(Error::bad("请输入非空密码，最多 256 字节"));
    }
    Ok(tokio::task::spawn_blocking(move || {
        let salt = SaltString::encode_b64(uuid::Uuid::new_v4().as_bytes())
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|e| anyhow::anyhow!(e.to_string()))
    })
    .await
    .map_err(|e| Error::bad(e.to_string()))??)
}
pub async fn save_access(
    State(app): State<App>,
    axum::Extension(c): axum::Extension<Client>,
    headers: HeaderMap,
    Json(body): Json<AccessRequest>,
) -> Result<Json<Value>> {
    let _guard = app.writes.lock().await;
    require_session(&app, c, &headers).await?;
    let stored: String = sqlx::query_scalar("SELECT password_hash FROM admin WHERE id=1")
        .fetch_one(&app.db)
        .await?;
    // This form can add the first password but cannot replace an existing credential.
    let digest = match body.password {
        Some(p) if stored.is_empty() && c.local => encode_password(p).await?,
        Some(_) => return Err(Error::bad("只能在本机为未设置密码的工作台添加密码")),
        None => stored,
    };
    if !body.allow_local && digest.is_empty() {
        return Err(Error::bad("关闭本机免密前，请先设置密码"));
    }
    sqlx::query("UPDATE admin SET allow_local=?,password_hash=? WHERE id=1")
        .bind(body.allow_local)
        .bind(digest)
        .execute(&app.db)
        .await?;
    Ok(Json(json!({"saved":true})))
}
async fn require_session(app: &App, c: Client, headers: &HeaderMap) -> Result<()> {
    if !state(app, c, headers).await?.authenticated {
        return Err(Error(StatusCode::UNAUTHORIZED, "请先登录".into()));
    }
    Ok(())
}

async fn verify_password(password: String, stored: String) -> Result<bool> {
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&stored).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
    })
    .await
    .map_err(|e| Error::bad(e.to_string()))
}

pub async fn update_password(
    State(app): State<App>,
    axum::Extension(c): axum::Extension<Client>,
    headers: HeaderMap,
    Json(body): Json<PasswordUpdate>,
) -> Result<(HeaderMap, Json<Value>)> {
    let (current, new) = match body {
        PasswordUpdate::Change {
            current_password,
            new_password,
        } => {
            if new_password.is_empty() || new_password.len() > 256 {
                return Err(Error::bad("请输入非空密码，最多 256 字节"));
            }
            if equal(&current_password, &new_password) {
                return Err(Error::bad("新密码必须与当前密码不同"));
            }
            (current_password, Some(new_password))
        }
        PasswordUpdate::Remove { current_password } => {
            if !c.local {
                return Err(Error(StatusCode::FORBIDDEN, "请在主机本机移除密码".into()));
            }
            (current_password, None)
        }
    };
    if current.is_empty() || current.len() > 256 {
        return Err(Error::bad("请输入有效的当前密码"));
    }
    let stored: String = sqlx::query_scalar("SELECT password_hash FROM admin WHERE id=1")
        .fetch_one(&app.db)
        .await?;
    if stored.is_empty() {
        return Err(Error::conflict("当前未设置密码，请刷新登录设置"));
    }
    rate_limit(&app).await?;
    if !verify_password(current, stored.clone()).await? {
        return Err(Error::bad("当前密码不正确"));
    }
    let digest = match new {
        Some(password) => encode_password(password).await?,
        None => String::new(),
    };
    let has_password = !digest.is_empty();
    let token = has_password.then(|| format!("{}{}", id(), id()));
    let response_headers = session_headers(token.as_deref())?;

    let _guard = app.writes.lock().await;
    require_session(&app, c, &headers).await?;
    let mut tx = app.db.begin().await?;
    let allow_local: Option<bool> = sqlx::query_scalar(
        "UPDATE admin SET password_hash=?, allow_local=(allow_local OR ?) \
         WHERE id=1 AND password_hash=? RETURNING allow_local",
    )
    .bind(digest)
    .bind(!has_password)
    .bind(stored)
    .fetch_optional(&mut *tx)
    .await?;
    let allow_local = allow_local.ok_or_else(|| Error::conflict("密码已变更，请刷新登录设置"))?;
    sqlx::query("DELETE FROM sessions")
        .execute(&mut *tx)
        .await?;
    if let Some(token) = &token {
        insert_session(&mut tx, token).await?;
    }
    tx.commit().await?;

    let mut result = json!({"allow_local": allow_local, "has_password": has_password});
    if c.native
        && let Some(token) = token
    {
        result["session"] = json!(token);
    }
    Ok((response_headers, Json(result)))
}
async fn rate_limit(app: &App) -> Result<()> {
    let mut attempts = app.auth_attempts.lock().await;
    attempts.retain(|time| time.elapsed().as_secs() < 60);
    if attempts.len() >= 10 {
        return Err(Error(
            StatusCode::TOO_MANY_REQUESTS,
            "尝试次数过多，请稍后重试".into(),
        ));
    }
    attempts.push(std::time::Instant::now());
    Ok(())
}
pub async fn setup(
    State(app): State<App>,
    axum::Extension(c): axum::Extension<Client>,
    headers: HeaderMap,
    Json(body): Json<SetupRequest>,
) -> Result<Json<Value>> {
    rate_limit(&app).await?;
    let token = headers
        .get("x-ottertrove-setup-token")
        .and_then(|x| x.to_str().ok())
        .unwrap_or("");
    if !c.native && !equal(token, &app.bootstrap_token) {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "初始化令牌无效；请查看数据目录的 setup-token 文件".into(),
        ));
    }
    let _guard = app.writes.lock().await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM admin")
        .fetch_one(&app.db)
        .await?;
    if count > 0 {
        return Err(Error::conflict("管理员已经初始化"));
    }
    let password_hash = match body.password {
        Some(p) => encode_password(p).await?,
        None if body.allow_local && c.local => String::new(),
        None => return Err(Error::bad("不设密码仅适用于本机免密访问")),
    };
    sqlx::query("INSERT INTO admin(id,password_hash,allow_local) VALUES(1,?,?)")
        .bind(password_hash)
        .bind(body.allow_local)
        .execute(&app.db)
        .await?;
    Ok(Json(json!({"initialized":true})))
}
pub async fn login(
    State(app): State<App>,
    axum::Extension(c): axum::Extension<Client>,
    Json(body): Json<PasswordRequest>,
) -> Result<(HeaderMap, Json<Value>)> {
    rate_limit(&app).await?;
    if body.password.len() > 256 {
        return Err(Error::bad("密码过长"));
    }
    let stored: Option<String> = sqlx::query_scalar("SELECT password_hash FROM admin WHERE id=1")
        .fetch_optional(&app.db)
        .await?;
    let stored = stored.ok_or_else(|| Error::bad("请先初始化管理员"))?;
    if !verify_password(body.password, stored.clone()).await? {
        return Err(Error(StatusCode::UNAUTHORIZED, "密码不正确".into()));
    }
    let token = format!("{}{}", id(), id());
    let headers = session_headers(Some(&token))?;
    let _guard = app.writes.lock().await;
    let mut tx = app.db.begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO sessions(token_hash,expires_at) \
         SELECT ?,unixepoch()+604800 FROM admin WHERE id=1 AND password_hash=?",
    )
    .bind(hash(&token))
    .bind(stored)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(Error(
            StatusCode::UNAUTHORIZED,
            "密码已变更，请重新输入".into(),
        ));
    }
    sqlx::query("DELETE FROM sessions WHERE expires_at<=unixepoch()")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((
        headers,
        Json(if c.native {
            json!({"authenticated":true,"session":token})
        } else {
            json!({"authenticated":true})
        }),
    ))
}

async fn insert_session(connection: &mut sqlx::SqliteConnection, token: &str) -> Result<()> {
    sqlx::query("INSERT INTO sessions(token_hash,expires_at) VALUES(?,unixepoch()+604800)")
        .bind(hash(token))
        .execute(connection)
        .await?;
    Ok(())
}

fn session_headers(token: Option<&str>) -> Result<HeaderMap> {
    let lifespan = if token.is_some() { 604800 } else { 0 };
    let token = token.unwrap_or_default();
    let mut headers = HeaderMap::new();
    headers.insert(
        "set-cookie",
        format!(
            "ottertrove_session={token}; HttpOnly; SameSite=Strict; Path=/api/v1; Max-Age={lifespan}"
        )
        .parse()
        .map_err(|_| Error::bad("会话生成失败"))?,
    );
    Ok(headers)
}
pub async fn logout(
    State(app): State<App>,
    axum::Extension(client): axum::Extension<Client>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<Value>)> {
    if client.local {
        app.logins.lock().await.cancel_active();
    }
    let _guard = app.writes.lock().await;
    sqlx::query("DELETE FROM sessions WHERE token_hash=?")
        .bind(hash(session(&headers)))
        .execute(&app.db)
        .await?;
    Ok((session_headers(None)?, Json(json!({"authenticated":false}))))
}
