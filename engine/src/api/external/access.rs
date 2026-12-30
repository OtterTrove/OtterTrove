//! The workbench owns this controller. The external listener never mounts its routes.
use super::*;
use axum::{
    extract::{ConnectInfo, Request},
    middleware::{self, Next},
    response::Response,
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Instant,
};
use tokio::{
    net::TcpListener,
    sync::{Mutex, RwLock},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    http: bool,
    mcp: bool,
    remote: bool,
    port: u16,
    require_key: bool,
    require_local_key: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            http: false,
            mcp: false,
            remote: false,
            port: 8766,
            require_key: true,
            require_local_key: true,
        }
    }
}
impl Config {
    fn address(&self) -> Option<SocketAddr> {
        (self.http || self.mcp).then(|| {
            SocketAddr::from((
                if self.remote {
                    [0, 0, 0, 0]
                } else {
                    [127, 0, 0, 1]
                },
                self.port,
            ))
        })
    }
}

#[derive(Clone, Serialize, Deserialize, ToSchema)]
pub struct KeyInfo {
    id: String,
    name: String,
    created_at: i64,
    last_used_at: Option<i64>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Key {
    info: KeyInfo,
    digest: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Store {
    config: Config,
    keys: Vec<Key>,
    revision: i64,
}
impl Store {
    fn path(app: &App) -> PathBuf {
        app.data.join("secrets/external-access.json")
    }
    fn read(app: &App) -> anyhow::Result<Self> {
        let file = Self::path(app);
        if !file.try_exists()? {
            return Ok(Self::default());
        }
        let store: Self =
            crate::credentials::unseal(serde_json::from_slice(&std::fs::read(file)?)?)?;
        anyhow::ensure!(store.config.port != 0, "外部端口无效");
        Ok(store)
    }
    fn persist(&self, app: &App) -> Result<()> {
        crate::credentials::write_sealed(&Self::path(app), self).map_err(|_| {
            Error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "无法保存外部应用设置，请检查数据目录权限".into(),
            )
        })
    }
}

#[derive(Default)]
struct Controller {
    tasks: JoinSet<()>,
    serving: Option<(SocketAddr, CancellationToken)>,
    error: Option<String>,
    unreadable: bool,
}
#[derive(Default)]
struct Live {
    store: Store,
    streams: CancellationToken,
}
impl Live {
    fn replace(&mut self, store: Store) {
        self.store = store;
        std::mem::take(&mut self.streams).cancel();
    }
}
#[derive(Default)]
struct Shared {
    controller: Mutex<Controller>,
    live: RwLock<Live>,
    failures: Mutex<std::collections::VecDeque<(IpAddr, Instant)>>,
}
#[derive(Clone, Default)]
pub struct Access {
    shared: Arc<Shared>,
    restricted: bool,
}
impl Access {
    pub fn restricted(&self) -> bool {
        self.restricted
    }
    pub async fn start(&self, app: &App) {
        let mut ctl = self.shared.controller.lock().await;
        let store = match Store::read(app) {
            Ok(v) => v,
            Err(_) => {
                ctl.unreadable = true;
                ctl.error = Some("无法读取外部应用凭据，请检查当前账户和文件权限后重启".into());
                return;
            }
        };
        let addr = store.config.address();
        self.shared.live.write().await.replace(store);
        if let Some(addr) = addr {
            if !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM admin)")
                .fetch_one(&app.db)
                .await
                .unwrap_or(false)
            {
                ctl.error = Some("请先初始化管理员，再保存外部应用设置".into());
                return;
            }
            match TcpListener::bind(addr).await {
                Ok(listener) => ctl.launch(app, addr, listener),
                Err(_) => ctl.error = Some(bind_error(addr).1),
            }
        }
    }
    pub async fn shutdown(&self) {
        let mut ctl = self.shared.controller.lock().await;
        ctl.stop();
        while ctl.tasks.join_next().await.is_some() {}
    }
}
fn bind_error(addr: SocketAddr) -> Error {
    Error::conflict(format!("无法监听 {addr}，请检查端口占用和权限"))
}
impl Controller {
    fn writable(&self) -> Result<()> {
        if self.unreadable {
            return Err(Error::conflict("外部应用凭据无法读取，未覆盖原文件"));
        }
        Ok(())
    }
    fn stop(&mut self) {
        if let Some((_, token)) = self.serving.take() {
            token.cancel();
        }
    }
    fn launch(&mut self, app: &App, addr: SocketAddr, listener: TcpListener) {
        while self.tasks.try_join_next().is_some() {}
        let token = app.stop.child_token();
        self.serving = Some((addr, token.clone()));
        let mut app = app.clone();
        app.external.restricted = true;
        let service = super::routes(app.clone(), token.clone())
            .layer(middleware::from_fn_with_state(app, authorize))
            .layer(axum::Extension(token.clone()))
            .into_make_service_with_connect_info::<SocketAddr>();
        self.tasks.spawn(async move {
            if axum::serve(listener, service)
                .with_graceful_shutdown(token.clone().cancelled_owned())
                .await
                .is_err()
            {
                tracing::warn!("external listener stopped unexpectedly");
            }
            token.cancel();
        });
    }
    fn status(&self, store: &Store) -> Status {
        let address = self
            .serving
            .as_ref()
            .filter(|(_, t)| !t.is_cancelled())
            .map(|(a, _)| a.to_string());
        let error = self.error.clone().or_else(|| {
            (store.config.address().is_some() && address.is_none())
                .then(|| "服务已停止，请重新保存设置".into())
        });
        Status {
            config: store.config.clone(),
            revision: store.revision,
            keys: store.keys.iter().map(|k| k.info.clone()).collect(),
            address,
            error,
        }
    }
}
#[derive(Serialize, ToSchema)]
pub struct Status {
    config: Config,
    revision: i64,
    keys: Vec<KeyInfo>,
    address: Option<String>,
    error: Option<String>,
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Change {
    config: Config,
    revision: i64,
    #[serde(default)]
    confirm_insecure: bool,
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateKey {
    name: String,
}
#[derive(Serialize, ToSchema)]
pub struct CreatedKey {
    key: String,
    info: KeyInfo,
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/external-access", get(status).put(save))
        .route("/api/v1/external-access/keys", post(create_key))
        .route(
            "/api/v1/external-access/keys/{id}",
            axum::routing::delete(revoke_key),
        )
        .layer(tower_http::set_header::SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        ))
}
#[utoipa::path(get,path="/api/v1/external-access",responses((status=200,body=Status)))]
pub async fn status(State(app): State<App>) -> Json<Status> {
    let shared = &app.external.shared;
    let ctl = shared.controller.lock().await;
    Json(ctl.status(&shared.live.read().await.store))
}
// A wildcard socket and loopback socket on the same port cannot coexist.
// Wait for the old accept loop to release it, without waiting for in-flight jobs.
async fn rebind(addr: SocketAddr) -> Result<TcpListener> {
    for _ in 0..10 {
        if let Ok(listener) = TcpListener::bind(addr).await {
            return Ok(listener);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Err(bind_error(addr))
}
#[utoipa::path(put,path="/api/v1/external-access",request_body=Change,responses((status=200,body=Status),(status=409,description="端口冲突或版本过期")))]
pub async fn save(State(app): State<App>, Json(change): Json<Change>) -> Result<Json<Status>> {
    let config = change.config;
    if config.port == 0 {
        return Err(Error::bad("端口须在 1–65535 之间"));
    }
    if config.remote
        && !config.require_key
        && config.address().is_some()
        && !change.confirm_insecure
    {
        return Err(Error::bad("请确认允许远程客户端免验证执行整理"));
    }
    // Binding and persisting must finish even if the browser disconnects.
    tokio::spawn(async move {
        let shared = &app.external.shared;
        let mut ctl = shared.controller.lock().await;
        ctl.writable()?;
        let mut live = shared.live.write().await;
        if live.store.revision != change.revision {
            return Err(Error::conflict("接入设置已变化，请重新读取"));
        }
        let mut next = live.store.clone();
        next.revision += 1;
        next.config = config;
        let old = ctl
            .serving
            .as_ref()
            .filter(|(_, t)| !t.is_cancelled())
            .map(|(a, _)| *a);
        let new = next.config.address();
        let same_port = old != new && old.zip(new).is_some_and(|(a, b)| a.port() == b.port());
        if same_port {
            ctl.stop();
        }
        let applied = async {
            let listener = if let Some(addr) = new.filter(|_| old != new) {
                Some((addr, rebind(addr).await?))
            } else {
                None
            };
            next.persist(&app)?;
            Ok::<_, Error>(listener)
        }
        .await;
        match applied {
            Ok(listener) => {
                if old != new {
                    ctl.stop();
                }
                live.replace(next);
                if let Some((addr, socket)) = listener {
                    ctl.launch(&app, addr, socket);
                }
                ctl.error = None;
                Ok(Json(ctl.status(&live.store)))
            }
            Err(e) => {
                if let Some(addr) = old.filter(|_| same_port) {
                    match rebind(addr).await {
                        Ok(socket) => ctl.launch(&app, addr, socket),
                        Err(failure) => ctl.error = Some(failure.1),
                    }
                }
                Err(e)
            }
        }
    })
    .await
    .map_err(|_| Error::conflict("保存接入设置失败，请重新读取"))?
}
#[utoipa::path(post,path="/api/v1/external-access/keys",request_body=CreateKey,responses((status=201,body=CreatedKey)))]
pub async fn create_key(
    State(app): State<App>,
    Json(input): Json<CreateKey>,
) -> Result<(StatusCode, Json<CreatedKey>)> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(Error::bad("请输入 1–80 个字符的密钥名称"));
    }
    let shared = &app.external.shared;
    let ctl = shared.controller.lock().await;
    ctl.writable()?;
    let mut live = shared.live.write().await;
    let mut next = live.store.clone();
    if next.keys.len() >= 100 {
        return Err(Error::bad("最多保留 100 把密钥"));
    }
    let info = KeyInfo {
        id: id(),
        name: name.into(),
        created_at: now(),
        last_used_at: None,
    };
    let key = format!("ott_{}{}", id(), id());
    next.keys.push(Key {
        info: info.clone(),
        digest: auth::hash(&key),
    });
    next.persist(&app)?;
    live.store = next;
    Ok((StatusCode::CREATED, Json(CreatedKey { key, info })))
}
#[utoipa::path(delete,path="/api/v1/external-access/keys/{id}",params(("id"=String,Path)),responses((status=204)))]
pub async fn revoke_key(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode> {
    let shared = &app.external.shared;
    let ctl = shared.controller.lock().await;
    ctl.writable()?;
    let mut live = shared.live.write().await;
    let mut next = live.store.clone();
    next.keys.retain(|k| k.info.id != id);
    if next.keys.len() == live.store.keys.len() {
        return Err(Error::missing());
    }
    next.persist(&app)?;
    live.replace(next);
    Ok(StatusCode::NO_CONTENT)
}

fn local_request(peer: SocketAddr, h: &HeaderMap, config: &Config) -> Result<bool> {
    let host = h
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<axum::http::uri::Authority>().ok())
        .filter(|a| !a.as_str().contains('@') && h.get_all(header::HOST).iter().count() == 1)
        .ok_or_else(|| Error::bad("Host 无效"))?;
    let local_host = matches!(host.host(), "127.0.0.1" | "localhost" | "[::1]");
    // API clients send no Origin. Reject cross-origin browser requests and non-IP
    // authorities (including DNS rebinding names). Proxies pass the upstream Host.
    if !local_host && host.host().parse::<IpAddr>().is_err() || h.contains_key(header::ORIGIN) {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "不允许的 Host 或 Origin".into(),
        ));
    }
    let forwarded = h.keys().any(|k| {
        k.as_str().starts_with("x-forwarded-")
            || matches!(k.as_str(), "forwarded" | "x-real-ip" | "via")
    });
    let local =
        peer.ip().is_loopback() && local_host && !forwarded && host.port_u16() == Some(config.port);
    if !config.remote && !local {
        return Err(Error(StatusCode::FORBIDDEN, "仅允许本机直连".into()));
    }
    Ok(local)
}
fn supplied(h: &HeaderMap) -> Option<&str> {
    if h.get_all(header::AUTHORIZATION).iter().count() + h.get_all("x-api-key").iter().count() != 1
    {
        return None;
    }
    h.get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .or_else(|| {
            h.get(header::AUTHORIZATION)?
                .to_str()
                .ok()?
                .strip_prefix("Bearer ")
        })
}
async fn authorize(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut req: Request,
    next: Next,
) -> Result<Response> {
    let stop = req
        .extensions()
        .get::<CancellationToken>()
        .expect("listener stop token")
        .clone();
    let mcp = req.uri().path() == "/mcp";
    let streams = match check_access(&app, peer, req.uri(), req.headers(), &stop).await {
        Ok(streams) => streams,
        Err(error) => {
            // Closing a socket with unread POST data can reset the connection
            // before a Windows client receives the authentication response.
            let _ = tokio::time::timeout(
                Duration::from_secs(1),
                axum::body::to_bytes(req.into_body(), 65536),
            )
            .await;
            return Err(error);
        }
    };
    for header in ["authorization", "x-api-key", "cookie"] {
        req.headers_mut().remove(header);
    }
    req.extensions_mut().insert(StreamGuard { streams, stop });
    let mut response = next.run(req).await;
    normalize_response(mcp, &mut response);
    Ok(response)
}

async fn check_access(
    app: &App,
    peer: SocketAddr,
    uri: &axum::http::Uri,
    headers: &HeaderMap,
    stop: &CancellationToken,
) -> Result<CancellationToken> {
    let shared = &app.external.shared;
    let mut live = shared.live.write().await;
    let config = &live.store.config;
    let path = uri.path();
    let mcp = path == "/mcp";
    if stop.is_cancelled() || !(mcp && config.mcp || path.starts_with("/v1/") && config.http) {
        return Err(Error::missing());
    }
    let local = local_request(peer, headers, config)?;
    if axum::extract::Query::<Vec<(String, String)>>::try_from_uri(uri).is_ok_and(|q| {
        q.iter().any(|(k, _)| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "api_key"
                    | "apikey"
                    | "api-key"
                    | "key"
                    | "access_token"
                    | "token"
                    | "authorization"
                    | "x-api-key"
            )
        })
    }) {
        return Err(Error::bad("密钥仅允许通过请求头传递"));
    }
    if config.require_key
        && (!local
            || config.require_local_key
            || headers.contains_key(header::AUTHORIZATION)
            || headers.contains_key("x-api-key"))
    {
        let mut failures = shared.failures.lock().await;
        while failures
            .front()
            .is_some_and(|(_, t)| t.elapsed().as_secs() >= 60)
        {
            failures.pop_front();
        }
        if failures.iter().filter(|(ip, _)| *ip == peer.ip()).count() >= 20 {
            return Err(Error(
                StatusCode::TOO_MANY_REQUESTS,
                "密钥验证失败次数过多，请稍后重试".into(),
            ));
        }
        let digest = auth::hash(supplied(headers).unwrap_or_default());
        let Some(key) = live
            .store
            .keys
            .iter_mut()
            .find(|k| auth::equal(&k.digest, &digest))
        else {
            if failures.len() >= 4096 {
                failures.pop_front();
            }
            failures.push_back((peer.ip(), Instant::now()));
            return Err(Error(StatusCode::UNAUTHORIZED, "需要有效的 API Key".into()));
        };
        let time = now();
        let flush = key
            .info
            .last_used_at
            .is_none_or(|prev| prev / 60 != time / 60);
        key.info.last_used_at = Some(time);
        if flush && live.store.persist(app).is_err() {
            tracing::warn!("could not save key activity");
        }
    }
    Ok(live.streams.clone())
}

fn normalize_response(mcp: bool, response: &mut Response) {
    let status = response.status();
    // Axum extractors otherwise send plain text (sometimes including user input).
    if !mcp
        && status.is_client_error()
        && !response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().starts_with(b"application/json"))
    {
        let message = match status {
            StatusCode::METHOD_NOT_ALLOWED => "此路径不支持该请求方法",
            StatusCode::PAYLOAD_TOO_LARGE => "请求内容过大",
            StatusCode::UNSUPPORTED_MEDIA_TYPE => "请使用 application/json 请求体",
            StatusCode::UNPROCESSABLE_ENTITY => "请求字段与接口定义不符",
            _ => "请求路径、查询参数或 JSON 格式无效",
        };
        let mut error = Error(status, message.into()).into_response();
        if let Some(allow) = response.headers_mut().remove(header::ALLOW) {
            error.headers_mut().insert(header::ALLOW, allow);
        }
        *response = error;
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
}
#[derive(Clone)]
pub(crate) struct StreamGuard {
    pub streams: CancellationToken,
    pub stop: CancellationToken,
}
