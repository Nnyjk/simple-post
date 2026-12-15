//! WebSocket 会话：帧的收发与事件流。
//!
//! 会话与 HTTP 请求是两条路：WS 没有「一次请求/一次响应」的边界，帧也不进 `response_history`。
//! `connect` 立刻返回，建连、读写、关闭都在后台任务里发生，事件按 `WsEvent` 推给出口。
//!
//! # TLS
//!
//! WSS 与 HTTPS 用同一份 `TlsSettings`（`core::tls::resolve` 合成的全局默认 + 端点覆盖）：
//! 三项都没配时用内置的 Mozilla 根证书集；`ca_certificate_path` 里的证书**追加**到内置根
//! 之后（不是替换）；客户端证书与私钥一起给出时用于 mTLS；`skip_verify` 打开时信任链不
//! 参与，校验器全部放行。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::Connector;

use crate::domain::TlsSettings;
use crate::error::AppError;
use crate::http_executor::{check_url, checked_target_addrs, OutboundPolicy, UrlVerdict};

/// 建连超时。与 `http_executor` 的总超时不是一回事：WS 建连之后要一直开着。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 单次写入或发送关闭帧的超时。对端不读导致 TCP 发送缓冲区满时，没有它整个命令循环
/// （包括后续的 `Close`）会被一条卡住的 `send` 永远占着。
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// 上行队列的容量。写循环跟不上时，无界队列会把待发帧堆在内存里；有界取 256（与下行
/// 队列同量级），满时 `try_send` 立刻报错而不是让调用方挂住。
const UPLINK_CAPACITY: usize = 256;

/// 一帧的去向或一条控制指令。
enum Command {
    Text(String),
    Binary(Vec<u8>),
    Close(Option<u16>, String),
}

/// 事件出口。返回 `false` 表示接收端已经不要了（浏览器断开、Channel 关闭）。
pub type WsSink = Box<dyn FnMut(WsEvent) -> bool + Send + 'static>;

/// 会话注册表：id 由调用方铸造，`send` / `close` 靠它找到写端。
static SESSIONS: OnceLock<Mutex<HashMap<String, mpsc::Sender<Command>>>> = OnceLock::new();

fn sessions() -> &'static Mutex<HashMap<String, mpsc::Sender<Command>>> {
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 中毒的锁照样能读能写：里面只是一个 `HashMap`，没有会被打断的复合不变量。
fn sessions_lock() -> std::sync::MutexGuard<'static, HashMap<String, mpsc::Sender<Command>>> {
    sessions().lock().unwrap_or_else(|e| e.into_inner())
}

/// 一条事件。`type` 判别四种形状，字段名与 `src/lib/stream-transport/types.ts` 逐字一致。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum WsEvent {
    /// 连接状态。只有 `connecting` 与 `open`；断开是单独的 `closed`。
    State { state: String },
    /// 一帧。文本在 `data`，二进制在 `base64`（`bytes` 是原始字节数）。
    Frame {
        direction: String,
        kind: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        base64: Option<String>,
        bytes: u64,
        at: u64,
    },
    /// 连接结束。没有收到关闭帧时 `code` 为 `None`。
    Closed {
        code: Option<u16>,
        reason: String,
        at: u64,
    },
    /// 建连或读写失败。
    Error { kind: String, message: String },
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 发起一条会话。函数返回时写端已登记，故紧接着的 `send` 不会丢。
///
/// TLS 由调用方用 `tls::resolve` 合成后传来：`skip_verify` 会整份替换校验器（此时内置根
/// 不参与）；否则内置 Mozilla 根在前、`ca_certificate_path` 的证书追加在后；客户端证书
/// 与私钥必须成对。错误都指到具体文件路径。
pub fn connect(
    id: String,
    url: String,
    headers: Vec<(String, String)>,
    protocols: Vec<String>,
    tls: Option<TlsSettings>,
    sink: WsSink,
) {
    connect_with_policy(
        id,
        url,
        headers,
        protocols,
        tls,
        sink,
        OutboundPolicy::from_env(),
    )
}

/// 同 [`connect`]，但显式传入出站策略。生产入口用环境读取的策略；测试直接用它验证
/// 严格策略下的拒绝路径，不必改动进程级环境变量。
pub(crate) fn connect_with_policy(
    id: String,
    url: String,
    headers: Vec<(String, String)>,
    protocols: Vec<String>,
    tls: Option<TlsSettings>,
    sink: WsSink,
    policy: OutboundPolicy,
) {
    let (tx, rx) = mpsc::channel(UPLINK_CAPACITY);
    let own = tx.clone();
    // 同 id 的旧会话先让位：渲染层重连时沿用同一个 id。旧任务自己握着 `own` 一份强引用，
    // 光把注册表换成新的不会让它的 `recv()` 变成 `None`，故必须显式投一条 `Close`——旧任务
    // 收到后发关闭帧、报一条 `Closed` 再收尾。它的 `finish` 有 `same_channel` 兜着，摘不掉
    // 刚登记的这条。
    if let Some(previous) = sessions_lock().insert(id.clone(), tx) {
        let close = Command::Close(Some(1000), "会话已被同一 id 的新连接取代".into());
        if let Err(mpsc::error::TrySendError::Full(close)) = previous.try_send(close) {
            // 队列满时不能在这里等：交给后台任务排队，旧会话在写循环腾出空位后收到 `Close`。
            tokio::spawn(async move {
                let _ = previous.send(close).await;
            });
        }
    }
    tokio::spawn(run_session(
        SessionSpec {
            id,
            url,
            headers,
            protocols,
            tls,
            policy,
        },
        sink,
        rx,
        own,
    ));
}

/// 发送一帧。会话不存在时报 `NotFound`；上行队列满时报 `Validation`，HTTP 路由据此回 400。
pub fn send(
    id: &str,
    kind: &str,
    data: Option<&str>,
    base64: Option<&str>,
) -> Result<(), AppError> {
    let command = match kind {
        "text" => {
            // 文本帧只能走 `data`：给了 `base64` 说明调用方把两种载荷混在一起了，静默发一个
            // 空文本帧会让面板显示「发出去了」而服务端什么都没收到。
            if base64.is_some_and(|s| !s.trim().is_empty()) {
                return Err(AppError::Validation(
                    "kind=text 时只给 data；base64 是二进制帧的字段".into(),
                ));
            }
            Command::Text(data.unwrap_or_default().to_string())
        }
        "binary" => {
            let raw = base64
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| AppError::Validation("kind=binary 时必须给 base64".into()))?;
            Command::Binary(
                base64::engine::general_purpose::STANDARD
                    .decode(raw.as_bytes())
                    .map_err(|e| AppError::Validation(format!("base64 解码失败：{e}")))?,
            )
        }
        other => {
            return Err(AppError::Validation(format!(
                "unknown frame kind {other:?}; expected \"text\" or \"binary\""
            )))
        }
    };
    let sender = sessions_lock()
        .get(id)
        .cloned()
        .ok_or_else(|| AppError::NotFound(format!("websocket session {id}")))?;
    enqueue(&sender, command, id)
}

/// 关闭一条会话。`code` 缺席时发一个正常的空关闭帧。
pub fn close(id: &str, code: Option<u16>, reason: &str) -> Result<(), AppError> {
    let sender = sessions_lock()
        .get(id)
        .cloned()
        .ok_or_else(|| AppError::NotFound(format!("websocket session {id}")))?;
    enqueue(&sender, Command::Close(code, reason.to_string()), id)
}

/// 关闭一条会话，但**保证送达**：队列满时不丢命令，等写循环腾出空位再投。
///
/// 收尾路径用它：`CloseOnDrop` 丢不了返回值，若这里像 [`close`] 那样在满队时报错，那条
/// `Close` 就永远不发了——读循环还在等下一条下行事件，会话于是留在注册表里。
pub fn close_deferred(id: &str, code: Option<u16>, reason: &str) {
    let Some(sender) = sessions_lock().get(id).cloned() else {
        return;
    };
    let command = Command::Close(code, reason.to_string());
    match sender.try_send(command) {
        Ok(()) | Err(mpsc::error::TrySendError::Closed(_)) => {}
        Err(mpsc::error::TrySendError::Full(command)) => {
            // 接收端随后消失时 `send` 直接返回错误，这个任务随之结束。
            tokio::spawn(async move {
                let _ = sender.send(command).await;
            });
        }
    }
}

/// 往会话的上行队列投一条命令：队列满与接收端消失都是明确的错误，不阻塞调用方。
fn enqueue(sender: &mpsc::Sender<Command>, command: Command, id: &str) -> Result<(), AppError> {
    match sender.try_send(command) {
        Ok(()) => Ok(()),
        Err(mpsc::error::TrySendError::Full(_)) => Err(AppError::Validation(format!(
            "websocket session {id} 的发送队列已满"
        ))),
        Err(mpsc::error::TrySendError::Closed(_)) => {
            Err(AppError::NotFound(format!("websocket session {id}")))
        }
    }
}

fn emit(sink: &mut WsSink, event: WsEvent) -> bool {
    sink(event)
}

/// 写出一帧失败的两类原因：连接已坏，或写入超时（对端不读、发送缓冲区满）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WriteFailure {
    Closed,
    Timeout,
}

/// 带超时地写一帧。`run_session` 的每条上行写都走这里，故一条卡住的写不会占住命令
/// 循环、拖死后续的 `Close` 与会话清理。
async fn write_with_timeout<S>(
    write: &mut S,
    message: Message,
    timeout: Duration,
) -> Result<(), WriteFailure>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    match tokio::time::timeout(timeout, write.send(message)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err(WriteFailure::Closed),
        Err(_) => Err(WriteFailure::Timeout),
    }
}

fn write_timeout_event() -> WsEvent {
    WsEvent::Error {
        kind: "timeout".into(),
        message: format!("WebSocket 写入超过 {} 秒", WRITE_TIMEOUT.as_secs()),
    }
}

/// 一次建连要带的东西。参数多了之后单独成结构，`run_session` 才好读。
struct SessionSpec {
    id: String,
    url: String,
    headers: Vec<(String, String)>,
    protocols: Vec<String>,
    tls: Option<TlsSettings>,
    policy: OutboundPolicy,
}

async fn run_session(
    spec: SessionSpec,
    mut sink: WsSink,
    mut commands: mpsc::Receiver<Command>,
    own: mpsc::Sender<Command>,
) {
    let SessionSpec {
        id,
        url,
        headers,
        protocols,
        tls,
        policy,
    } = spec;
    if !emit(
        &mut sink,
        WsEvent::State {
            state: "connecting".into(),
        },
    ) {
        finish(&id, &own);
        return;
    }

    // 与 SSE 走同一条出站策略：WS 也不能被当成打到内网（含 169.254.169.254 的云元数据）的
    // 通道。严格策略下先解析主机名并校验全部地址，后续直接在这些地址上拨号；必须赶在拨号
    // 之前；此时 `connecting` 已经报过，故这里只报错、不补 `closed`。
    let resolved = match tokio::time::timeout(CONNECT_TIMEOUT, check_ws_url_resolved(&url, policy))
        .await
    {
        Err(_) => {
            emit(
                &mut sink,
                WsEvent::Error {
                    kind: "timeout".into(),
                    message: format!("WebSocket 主机名解析超过 {} 秒", CONNECT_TIMEOUT.as_secs()),
                },
            );
            finish(&id, &own);
            return;
        }
        Ok(Err(reason)) => {
            emit(
                &mut sink,
                WsEvent::Error {
                    kind: "protocol".into(),
                    message: reason,
                },
            );
            finish(&id, &own);
            return;
        }
        Ok(Ok(addrs)) => addrs,
    };

    let request = match build_request(&url, &headers, &protocols) {
        Ok(request) => request,
        Err(message) => {
            emit(
                &mut sink,
                WsEvent::Error {
                    kind: "protocol".into(),
                    message: message.to_string(),
                },
            );
            finish(&id, &own);
            return;
        }
    };

    let tls = tls.unwrap_or_default();
    let connector = match ws_connector(&tls) {
        Ok(connector) => connector,
        Err(message) => {
            emit(
                &mut sink,
                WsEvent::Error {
                    kind: "protocol".into(),
                    message: message.to_string(),
                },
            );
            finish(&id, &own);
            return;
        }
    };

    let config = Some(WebSocketConfig::default());
    let handshake = tokio::time::timeout(CONNECT_TIMEOUT, async {
        match resolved {
            // 默认策略保持原路径：不预解析，交给 tokio-tungstenite 自己连。
            None => {
                tokio_tungstenite::connect_async_tls_with_config(request, config, false, connector)
                    .await
            }
            // 严格策略：只拨已经校验过的地址，不再做第二次 DNS 查询（消除解析与拨号之间
            // 的 rebinding 窗口）。TLS 的 server name 仍从请求 URL 取。
            Some(addrs) => {
                let tcp = tokio::net::TcpStream::connect(addrs.as_slice())
                    .await
                    .map_err(tokio_tungstenite::tungstenite::Error::Io)?;
                tokio_tungstenite::client_async_tls_with_config(request, tcp, config, connector)
                    .await
            }
        }
    })
    .await;

    let ws = match handshake {
        Err(_) => {
            emit(
                &mut sink,
                WsEvent::Error {
                    kind: "timeout".into(),
                    message: format!("WebSocket 建连超过 {} 秒", CONNECT_TIMEOUT.as_secs()),
                },
            );
            finish(&id, &own);
            return;
        }
        Ok(Err(e)) => {
            emit(
                &mut sink,
                WsEvent::Error {
                    kind: "network".into(),
                    message: e.to_string(),
                },
            );
            finish(&id, &own);
            return;
        }
        Ok(Ok((ws, _response))) => ws,
    };

    if !emit(
        &mut sink,
        WsEvent::State {
            state: "open".into(),
        },
    ) {
        finish(&id, &own);
        return;
    }

    let (mut write, mut read) = ws.split();
    let mut close_event: Option<WsEvent> = None;

    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else { break };
                match command {
                    Command::Text(text) => {
                        if let Err(failure) = write_with_timeout(
                            &mut write,
                            Message::Text(text.clone().into()),
                            WRITE_TIMEOUT,
                        )
                        .await
                        {
                            if failure == WriteFailure::Timeout {
                                emit(&mut sink, write_timeout_event());
                                finish(&id, &own);
                                return;
                            }
                            break;
                        }
                        let bytes = text.len() as u64;
                        if !emit(&mut sink, WsEvent::Frame {
                            direction: "out".into(),
                            kind: "text".into(),
                            data: Some(text),
                            base64: None,
                            bytes,
                            at: now_ms(),
                        }) {
                            break;
                        }
                    }
                    Command::Binary(bytes) => {
                        if let Err(failure) = write_with_timeout(
                            &mut write,
                            Message::Binary(bytes.clone().into()),
                            WRITE_TIMEOUT,
                        )
                        .await
                        {
                            if failure == WriteFailure::Timeout {
                                emit(&mut sink, write_timeout_event());
                                finish(&id, &own);
                                return;
                            }
                            break;
                        }
                        let size = bytes.len() as u64;
                        if !emit(&mut sink, WsEvent::Frame {
                            direction: "out".into(),
                            kind: "binary".into(),
                            data: None,
                            base64: Some(base64::engine::general_purpose::STANDARD.encode(&bytes)),
                            bytes: size,
                            at: now_ms(),
                        }) {
                            break;
                        }
                    }
                    Command::Close(code, reason) => {
                        let frame = tokio_tungstenite::tungstenite::protocol::CloseFrame {
                            code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::from(code.unwrap_or(1000)),
                            reason: reason.clone().into(),
                        };
                        // 关闭帧同样限时：对端不读时不能把收尾卡死。超时也照常报 `Closed`，
                        // 本地会话终止即可，不再等远端确认。
                        let _ = write_with_timeout(
                            &mut write,
                            Message::Close(Some(frame)),
                            WRITE_TIMEOUT,
                        )
                        .await;
                        close_event = Some(WsEvent::Closed { code: Some(code.unwrap_or(1000)), reason, at: now_ms() });
                        break;
                    }
                }
            }
            message = read.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        let bytes = text.len() as u64;
                        if !emit(&mut sink, WsEvent::Frame {
                            direction: "in".into(),
                            kind: "text".into(),
                            data: Some(text.to_string()),
                            base64: None,
                            bytes,
                            at: now_ms(),
                        }) {
                            break;
                        }
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        let size = bytes.len() as u64;
                        if !emit(&mut sink, WsEvent::Frame {
                            direction: "in".into(),
                            kind: "binary".into(),
                            data: None,
                            base64: Some(base64::engine::general_purpose::STANDARD.encode(&bytes)),
                            bytes: size,
                            at: now_ms(),
                        }) {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(frame))) => {
                        let (code, reason) = match frame {
                            Some(frame) => (Some(u16::from(frame.code)), frame.reason.to_string()),
                            None => (None, String::new()),
                        };
                        close_event = Some(WsEvent::Closed { code, reason, at: now_ms() });
                        break;
                    }
                    // Ping 要回 Pong；Pong 与其它协议消息对渲染层没有意义。
                    Some(Ok(Message::Ping(payload))) => {
                        if let Err(failure) =
                            write_with_timeout(&mut write, Message::Pong(payload), WRITE_TIMEOUT)
                                .await
                        {
                            if failure == WriteFailure::Timeout {
                                emit(&mut sink, write_timeout_event());
                                finish(&id, &own);
                                return;
                            }
                            break;
                        }
                    }
                    Some(Ok(_)) => {}
                    // 读侧断了：`Error` 已经让面板显示「连接失败」，再补一条 `Closed` 会被
                    // `wsClosed` 覆盖成「未连接」，与建连失败的显示不一致。故就地收尾。
                    Some(Err(e)) => {
                        emit(&mut sink, WsEvent::Error { kind: "network".into(), message: e.to_string() });
                        finish(&id, &own);
                        return;
                    }
                    None => break,
                }
            }
        }
    }

    // 走到这里只有正常收尾：对端发了 `Close`（已经备好事件）、eof，或写端坏了。读侧错误在
    // 上面就地 return，不会触发此处的关闭事件回退分支。
    emit(
        &mut sink,
        close_event.unwrap_or(WsEvent::Closed {
            code: None,
            reason: String::new(),
            at: now_ms(),
        }),
    );
    finish(&id, &own);
}

/// 从注册表摘掉自己。只有仍是自己那条时才移除，避免把重连后的新会话删掉。
fn finish(id: &str, own: &mpsc::Sender<Command>) {
    let mut map = sessions_lock();
    // 只有仍是自己那条时才移除：重连沿用同一个 id，旧任务的收尾不能把新会话删掉。
    if map.get(id).is_some_and(|current| current.same_channel(own)) {
        map.remove(id);
    }
}

/// 与 SSE / 普通发送同一条出站判定，只是 WS 的 scheme 不同。
///
/// [`check_url`] 的入口是 HTTP，只认 `http`/`https`；换成等价的那一对再过它。
/// 测试用这个同步入口核对 scheme 与拒绝理由的替换。
#[cfg(test)]
fn check_ws_url(url: &str, policy: OutboundPolicy) -> UrlVerdict {
    let probe = http_probe(url);
    match check_url(&probe, policy) {
        UrlVerdict::Refused(reason) => UrlVerdict::Refused(reason.replace(&probe, url)),
        UrlVerdict::Allowed => UrlVerdict::Allowed,
    }
}

/// 严格策略下解析并校验 WS 主机名的全部地址，返回可直接拨号的地址列表（默认策略返回
/// `None`，沿用原路径）；拒绝理由里显示调用方给的 `ws://`/`wss://` URL。
async fn check_ws_url_resolved(
    url: &str,
    policy: OutboundPolicy,
) -> Result<Option<Vec<std::net::SocketAddr>>, String> {
    let probe = http_probe(url);
    if let UrlVerdict::Refused(reason) = check_url(&probe, policy) {
        return Err(reason.replace(&probe, url));
    }
    checked_target_addrs(&probe, policy)
        .await
        .map_err(|reason| reason.replace(&probe, url))
}

/// 把 `ws`/`wss` 换成 `http`/`https`，其余原样。scheme 大小写不敏感（RFC 3986 3.1），故按
/// 小写形态认前缀，切片仍用原串——前缀是 ASCII，长度不受大小写影响。
fn http_probe(url: &str) -> String {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("ws://") {
        format!("http://{}", &url["ws://".len()..])
    } else if lower.starts_with("wss://") {
        format!("https://{}", &url["wss://".len()..])
    } else {
        url.to_string()
    }
}

fn build_request(
    url: &str,
    headers: &[(String, String)],
    protocols: &[String],
) -> Result<tokio_tungstenite::tungstenite::handshake::client::Request, String> {
    let mut request = url
        .into_client_request()
        .map_err(|e| format!("WebSocket URL 无效：{e}"))?;
    {
        let map = request.headers_mut();
        for (name, value) in headers {
            let name = tokio_tungstenite::tungstenite::http::HeaderName::try_from(name.as_str())
                .map_err(|e| format!("WebSocket header 名无效（{name}）：{e}"))?;
            let value = tokio_tungstenite::tungstenite::http::HeaderValue::try_from(value.as_str())
                .map_err(|e| format!("WebSocket header 值无效（{name}）：{e}"))?;
            map.append(name, value);
        }
        if !protocols.is_empty() {
            let joined = protocols.join(", ");
            let value = tokio_tungstenite::tungstenite::http::HeaderValue::from_str(&joined)
                .map_err(|e| format!("子协议无效：{e}"))?;
            map.append(
                tokio_tungstenite::tungstenite::http::header::SEC_WEBSOCKET_PROTOCOL,
                value,
            );
        }
    }
    Ok(request)
}

/// `None` = 用 `tokio-tungstenite` 内置的 Mozilla 根证书。
///
/// 只有三项都没配且没开 `skip_verify` 才返回 `None`；其余情况自建一份 rustls 配置，
/// 根的语义与 `tls::apply_to_builder` 相同：内置根在前，自定义 CA 追加在后。
fn ws_connector(tls: &TlsSettings) -> Result<Option<Connector>, AppError> {
    let ca = crate::tls::non_empty(&tls.ca_certificate_path);
    let cert = crate::tls::non_empty(&tls.client_certificate_path);
    let key = crate::tls::non_empty(&tls.client_key_path);
    if !tls.skip_verify && ca.is_none() && cert.is_none() && key.is_none() {
        return Ok(None);
    }

    let builder = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| AppError::Validation(format!("WS 的 rustls 无法启用默认协议版本: {e}")))?;

    let builder = if tls.skip_verify {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAny))
    } else {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        if let Some(path) = ca {
            let pem = crate::tls::normalise_pem_boundaries(&crate::tls::read_pem(path, "CA 证书")?);
            let certs = rustls_pemfile::certs(&mut std::io::Cursor::new(&pem))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| AppError::Validation(format!("CA 证书文件 {path} 解析失败: {e}")))?;
            if certs.is_empty() {
                return Err(AppError::Validation(format!(
                    "CA 证书文件 {path} 里没有可用的证书"
                )));
            }
            for cert in &certs {
                roots.add(cert.clone()).map_err(|e| {
                    AppError::Validation(format!("CA 证书文件 {path} 里的证书无法加入信任库: {e}"))
                })?;
            }
        }
        builder.with_root_certificates(roots)
    };

    let config = match (cert, key) {
        (Some(cert_path), Some(key_path)) => {
            let cert_pem = crate::tls::normalise_pem_boundaries(&crate::tls::read_pem(
                cert_path,
                "客户端证书",
            )?);
            let certs = rustls_pemfile::certs(&mut std::io::Cursor::new(&cert_pem))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| {
                    AppError::Validation(format!("客户端证书文件 {cert_path} 解析失败: {e}"))
                })?;
            if certs.is_empty() {
                return Err(AppError::Validation(format!(
                    "客户端证书文件 {cert_path} 里没有可用的证书"
                )));
            }
            let key_pem = crate::tls::normalise_pem_boundaries(&crate::tls::read_pem(
                key_path,
                "客户端私钥",
            )?);
            let key = rustls_pemfile::private_key(&mut std::io::Cursor::new(&key_pem))
                .map_err(|e| {
                    AppError::Validation(format!("客户端私钥文件 {key_path} 解析失败: {e}"))
                })?
                .ok_or_else(|| {
                    AppError::Validation(format!("客户端私钥文件 {key_path} 里没有私钥"))
                })?;
            builder.with_client_auth_cert(certs, key).map_err(|e| {
                AppError::Validation(format!(
                    "客户端证书与私钥无法组成一对（{cert_path} 与 {key_path}）: {e}"
                ))
            })?
        }
        (Some(cert_path), None) => {
            return Err(AppError::Validation(format!(
                "填了客户端证书路径 {cert_path} 却没有客户端私钥路径：证书要连着私钥一起出示"
            )));
        }
        (None, Some(key_path)) => {
            return Err(AppError::Validation(format!(
                "填了客户端私钥路径 {key_path} 却没有客户端证书路径：证书要连着私钥一起出示"
            )));
        }
        (None, None) => builder.with_no_client_auth(),
    };
    Ok(Some(Connector::Rustls(Arc::new(config))))
}

/// 关掉证书与主机名校验的校验器。
///
/// 不挂根证书：校验器已经全部放行，加根也没有意义。TLS 1.2 与 1.3 都开，老服务端也能连。
#[derive(Debug)]
struct AcceptAny;

impl rustls::client::danger::ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
#[path = "ws_test.rs"]
mod tests;
