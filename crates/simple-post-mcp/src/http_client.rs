// HTTP 客户端实现：crates/simple-post-mcp/src/http_client.rs
//
// 访问运行中的 `simple-post serve-web` 的 `reqwest::Client` 薄封装，
// 持有 bearer 密码，调用方不必逐个方法往下传。
//
// 方法一律 `async fn`：lib 已经通过 `simple-post-core::http_executor`
// 带进了异步 client，没有开启 `reqwest::blocking`。

use reqwest::{header, Client, StatusCode};
use serde_json::Value;

use crate::error::{http_status_to_rpc_code, ClientError};

/// 桥一次请求的等待上限。
///
/// 桥只是 stdio 与 `serve-web` 之间的一跳，真正等多久由请求自己决定：集合批量执行里
/// 一条慢端点（脚本、大响应、对方 30 秒才回）不该被桥先掐断。这里只留一个有限上限，
/// 兜住「对端挂死不回」。
pub const BRIDGE_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1800);

#[derive(Debug, Clone)]
pub struct WebClient {
    base_url: String,
    password: Option<String>,
    inner: Client,
}

impl WebClient {
    /// `base_url` 写 `http://host:port`（尾斜杠内部会 trim）；
    /// `password` 来自 `--password` / `SIMPLE_POST_WEB_PASSWORD`。
    pub fn new(base_url: impl Into<String>, password: Option<String>) -> Self {
        let base_url = base_url.into();
        let mut builder = Client::builder()
            .pool_max_idle_per_host(4)
            .timeout(BRIDGE_REQUEST_TIMEOUT);
        // `base_url` 落在本机时才绕开代理：桥连的是自己那个守护进程的 loopback 监听口，
        // 系统代理（Windows 注册表 / `HTTP_PROXY`）会把这一跳接走，桥就再也连不上它自己
        // 起的服务。远端 `--url` 指向别的机器时保留环境里的代理 —— 那正是它出去要用的那一层。
        if is_loopback_base(&base_url) {
            builder = builder.no_proxy();
        }
        let inner = builder.build().expect("reqwest::Client builder");
        Self {
            base_url,
            password,
            inner,
        }
    }

    /// POST 一帧 JSON-RPC 到 `/mcp`，原样返回 body；解析交给调用方
    /// （stdio_loop）。
    pub async fn post_mcp(&self, frame: &Value) -> Result<Value, ClientError> {
        let url = format!("{}/mcp", self.base_url.trim_end_matches('/'));
        let mut req = self.inner.post(&url);
        if let Some(token) = self.password.as_deref() {
            req = req.bearer_auth(token);
        }
        let resp = req
            .header(header::CONTENT_TYPE, "application/json")
            .json(frame)
            .send()
            .await?;
        let status = resp.status();
        let body = read_body(resp).await?;
        finish(status, body)
    }

    /// 存活探测 —— GET `/mcp/healthz`，返回解析后的 JSON。供
    /// `--transport=http` 起一个最小 HTTP 面给 curl 检查。
    pub async fn healthz(&self) -> Result<Value, ClientError> {
        let url = format!("{}/mcp/healthz", self.base_url.trim_end_matches('/'));
        let mut req = self.inner.get(&url);
        if let Some(token) = self.password.as_deref() {
            req = req.bearer_auth(token);
        }
        let resp = req.send().await?;
        let status = resp.status();
        let body = read_body(resp).await?;
        finish(status, body)
    }
}

/// 读正文。2xx 读失败照旧是传输错误；非 2xx 读失败仍是后端的拒绝，把状态码留住，
/// 正文位置写明它读不出来 —— 否则一个截断的错误页会把 `Backend { status }` 变成
/// `ClientError::Transport`，调用方就分不清「服务没起来」与「服务拒绝了」。
async fn read_body(resp: reqwest::Response) -> Result<Value, ClientError> {
    let status = resp.status();
    match resp.text().await {
        Ok(text) => Ok(serde_json::from_str(&text).unwrap_or(Value::String(text))),
        Err(e) if !status.is_success() => Err(ClientError::Backend {
            status: status.as_u16(),
            body: format!("(the error body could not be read: {e})"),
        }),
        Err(e) => Err(e.into()),
    }
}

/// 两个端点共同的收尾：2xx 原样返回 body，否则包成 `Backend`。
///
/// 正文一律先按文本读、解析不了就作为 `Value::String` 带着 —— 后端拒绝时回的多是
/// HTML 错误页，`resp.json()` 会把那段文本吞掉，让错误里只剩 `"null"`。
fn finish(status: StatusCode, body: Value) -> Result<Value, ClientError> {
    if status.is_success() {
        return Ok(body);
    }
    Err(ClientError::Backend {
        status: status.as_u16(),
        // 解析失败的那份已经被当作字符串留下，错误里要的是原文而不是再套一层引号。
        body: match body {
            Value::String(text) => text,
            other => other.to_string(),
        },
    })
}

/// `base_url` 是否指向本机？
///
/// host 判定复用 [`simple_post_core::domain::is_loopback_host`]，与守护进程的 Host 守卫
/// 认同一组名字（`127.0.0.1` / `localhost` / `[::1]`）。解析不出来的按远端处理 —— 保留
/// 代理，正是改动前的行为。
fn is_loopback_base(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url) else {
        return false;
    };
    url.host_str()
        .is_some_and(simple_post_core::domain::is_loopback_host)
}

/// 把 `ClientError` 折成 stdio loop 写到 stdout 的 JSON-RPC `error` 块。
/// 401/403 → -32001（鉴权）；其余 4xx/5xx → -32000；其他 → -32603。
pub fn to_rpc_error(err: ClientError) -> (i64, String) {
    match &err {
        ClientError::Backend { status, body } => (http_status_to_rpc_code(*status), body.clone()),
        ClientError::Http(msg) => (-32603, format!("transport: {msg}")),
        ClientError::Stdio(msg) => (-32603, format!("stdio: {msg}")),
        ClientError::BadFrame(msg) => (-32700, format!("parse error: {msg}")),
    }
}

#[cfg(test)]
#[path = "http_client_test.rs"]
mod tests;
