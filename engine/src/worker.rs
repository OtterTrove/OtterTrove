use crate::model::Settings;
use serde_json::{Value, json};
use std::{path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{Mutex, Semaphore},
};

const MAX_FRAME: usize = 4 * 1024 * 1024;
struct Worker {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}
impl Worker {
    async fn start(command: &str, script: &std::path::Path) -> anyhow::Result<Self> {
        let mut cmd = Command::new(command);
        if script.extension().is_some_and(|s| s == "py") {
            cmd.arg("-u").arg(script);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);
        cmd.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1");
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let mut child = cmd.spawn()?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("worker stdin unavailable"))?;
        let output = BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| anyhow::anyhow!("worker stdout unavailable"))?,
        );
        Ok(Self {
            child,
            input,
            output,
        })
    }
    async fn call(
        &mut self,
        method: &str,
        params: Value,
        deadline_ms: u64,
    ) -> anyhow::Result<Value> {
        let id = crate::model::id();
        let line =
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params,"protocol_version":2,"deadline_ms":deadline_ms})
                .to_string()
                + "\n";
        self.input.write_all(line.as_bytes()).await?;
        self.input.flush().await?;
        let mut buffer = Vec::new();
        loop {
            let chunk = self.output.fill_buf().await?;
            anyhow::ensure!(!chunk.is_empty(), "适配进程意外退出");
            let end = chunk
                .iter()
                .position(|&c| c == b'\n')
                .map(|n| n + 1)
                .unwrap_or(chunk.len());
            anyhow::ensure!(buffer.len() + end <= MAX_FRAME, "适配进程消息超过限制");
            buffer.extend_from_slice(&chunk[..end]);
            self.output.consume(end);
            if buffer.last() == Some(&b'\n') {
                break;
            }
        }
        let response: Value = serde_json::from_slice(&buffer)?;
        anyhow::ensure!(
            response["id"] == id
                && response["jsonrpc"] == "2.0"
                && response["protocol_version"] == 2,
            "适配进程协议不匹配"
        );
        if let Some(error) = response.get("error") {
            anyhow::bail!("{}", error);
        }
        response
            .get("result")
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("适配进程缺少结果"))
    }
}
#[derive(Clone)]
pub struct Pool {
    command: Arc<String>,
    script: Arc<PathBuf>,
    idle: Arc<Mutex<Vec<Worker>>>,
    permits: Arc<Semaphore>,
    sources: Arc<Mutex<std::collections::HashMap<String, Arc<Mutex<()>>>>>,
}
impl Pool {
    pub fn new(command: String, script: PathBuf) -> Self {
        Self {
            command: Arc::new(command),
            script: Arc::new(script),
            idle: Arc::new(Mutex::new(Vec::new())),
            permits: Arc::new(Semaphore::new(4)),
            sources: Arc::new(Mutex::new(std::collections::HashMap::new())),
        }
    }
    pub async fn source_lock(&self, source: &str) -> Arc<Mutex<()>> {
        self.sources
            .lock()
            .await
            .entry(source.into())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> anyhow::Result<Value> {
        let deadline = tokio::time::Instant::now() + timeout;
        let deadline_ms = u64::try_from(
            (std::time::SystemTime::now() + timeout)
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis(),
        )?;
        let _permit = tokio::time::timeout_at(deadline, self.permits.acquire()).await??;
        let existing = self.idle.lock().await.pop();
        let mut worker = match existing {
            Some(w) => w,
            None => {
                tokio::time::timeout_at(deadline, Worker::start(&self.command, &self.script))
                    .await??
            }
        };
        let outcome =
            tokio::time::timeout_at(deadline, worker.call(method, params, deadline_ms)).await;
        match outcome {
            Ok(Ok(value)) => {
                self.idle.lock().await.push(worker);
                Ok(value)
            }
            Ok(Err(error)) => {
                let _ = worker.child.kill().await;
                Err(error)
            }
            Err(error) => {
                let _ = worker.child.kill().await;
                Err(error.into())
            }
        }
    }
    pub async fn scrape(
        &self,
        source: &str,
        identifier: &str,
        settings: &Settings,
    ) -> anyhow::Result<Value> {
        self.call(
            "scrape",
            json!({"source":source,"identifier":identifier,"identification":crate::identifier::parse_text(identifier),"settings":context(settings)}),
            Duration::from_secs(settings.timeout_seconds + 5),
        )
        .await
    }
    pub async fn close(&self) {
        for mut worker in self.idle.lock().await.drain(..) {
            let _ = worker.child.kill().await;
        }
    }
}
pub fn context(settings: &Settings) -> Value {
    network_context(
        settings.proxy.as_deref(),
        settings.timeout_seconds,
        settings.disable_tls_verification,
        settings.ca_bundle.as_deref(),
    )
}
pub fn network_context(
    proxy: Option<&str>,
    timeout_seconds: u64,
    disable_tls_verification: bool,
    ca_bundle: Option<&str>,
) -> Value {
    let mut value = json!({
        "proxy": proxy,
        "timeout_seconds": timeout_seconds,
        "extra_requests": false,
        "disable_tls_verification": disable_tls_verification,
    });
    if !disable_tls_verification && let Some(ca) = ca_bundle {
        value["ca_bundle"] = json!(ca);
    }
    value
}

pub fn validate_ca_bundle(path: Option<&str>) -> anyhow::Result<()> {
    use std::io::Read;
    let Some(path) = path else { return Ok(()) };
    let path = std::path::Path::new(path);
    anyhow::ensure!(
        path.is_absolute() && path.is_file(),
        "请填写核心服务可读取的 PEM 证书文件绝对路径"
    );
    const LIMIT: u64 = 1024 * 1024;
    let mut pem = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut pem))
        .map_err(|_| anyhow::anyhow!("核心服务无法读取此 PEM 证书文件"))?;
    anyhow::ensure!(pem.len() as u64 <= LIMIT, "证书文件不能超过 1 MiB");
    let certificates = reqwest::Certificate::from_pem_bundle(&pem)
        .map_err(|_| anyhow::anyhow!("证书文件必须包含有效的 PEM 证书"))?;
    anyhow::ensure!(!certificates.is_empty(), "证书文件必须包含有效的 PEM 证书");
    Ok(())
}
