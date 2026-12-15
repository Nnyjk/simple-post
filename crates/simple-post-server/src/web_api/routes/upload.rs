//! `/api/http/send-upload` 一族：浏览器选中的文件字节随请求一起上来。
//!
//! 桌面形态的文件分片只有本机路径，执行层按路径现读；浏览器的 `<input type=file>` 只给出
//! 一个 `File` 句柄，读不到用户磁盘上的路径。故这三条路由把文件字节放在 `multipart/form-data`
//! 里，与信封同一次请求送上来：
//!
//! - 第一个分片恒为 `request`：与 `/api/http/send` 同一份 JSON 信封，文件分片带 `size`。
//! - 其余分片按分片序号依次是各文件内容，字节原样。
//!
//! 服务端只做接力：信封有界地流式读全（超过上限直接 413），随后边收边把字节转成 [`UploadFrame`] 交给执行器，
//! 文件不落盘、不整段进内存。

use std::sync::Arc;

use axum::{
    extract::{multipart::Field, Multipart, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use tokio::sync::mpsc;

use simple_post_core::multipart::{UploadFrame, UploadReceiver};
use simple_post_core::stream;

use super::nodes::{scripted_input, send_progress_response};
use super::stream::{sink_into, sse_response, stream_input, DOWNLINK_CAPACITY};
use crate::dto::SendOutcomeDto;
use crate::web_api::dto::{HttpSendBody, HttpStreamBody};
use crate::web_api::error::map_app_error;
use crate::web_api::WebState;

/// 信封与文件字节之间的有界队列。反压要一路传回浏览器：队列满时 pump 停止从 socket 读，
/// 浏览器的 `fetch` 随之减速，这段延迟只占一条队列的内存。
const UPLOAD_QUEUE: usize = 4;

/// 上传路线的请求体上限 = `/send-progress` 那个信封上限 + 文件总长上限。
///
/// 真正的语义线仍是 `MAX_REQUEST_BODY_BYTES`（装配后的总长由 core 再查一遍），这个数只决定
/// axum 会不会把合法请求拦在默认的 2 MB 上。
pub(crate) const UPLOAD_BODY_LIMIT_BYTES: usize =
    128 * 1024 * 1024 + simple_post_core::http_executor::MAX_REQUEST_BODY_BYTES;

/// `request` 分片（JSON 信封）的显式上限。信封里可以内联一个不超过
/// `MAX_REQUEST_BODY_BYTES` 的文本请求体（JSON 转义后还会变大），故留到 128 MiB；
/// 文件字节不在这里，它们在后续分片里流式通过。
#[cfg(not(test))]
const UPLOAD_REQUEST_FIELD_LIMIT_BYTES: usize = 128 * 1024 * 1024;

/// 测试里把信封上限调小，才能在真实路由上验证超限返回 413，而不用传 128 MiB。
#[cfg(test)]
const UPLOAD_REQUEST_FIELD_LIMIT_BYTES: usize = 64 * 1024;

/// `POST /api/http/send-upload`：与 `/api/http/send` 同一个响应信封。
pub(crate) async fn http_send_upload(
    State(s): State<Arc<WebState>>,
    multipart: Multipart,
) -> Result<Json<SendOutcomeDto>, Response> {
    let (raw, uploads) = split_request(multipart).await?;
    let body: HttpSendBody = parse_envelope(&raw).map_err(|e| map_app_error(e).into_response())?;
    let mut input = scripted_input(body);
    input.uploads = Some(uploads);
    let outcome = crate::script::send_with_scripts(&s.pool, input)
        .await
        .map_err(|e| map_app_error(e).into_response())?;
    Ok(Json(SendOutcomeDto::from(outcome)))
}

/// `POST /api/http/send-upload-progress`：同 `/api/http/send-progress`，文件字节从分片里来。
pub(crate) async fn http_send_upload_progress(
    State(s): State<Arc<WebState>>,
    multipart: Multipart,
) -> Result<Response, Response> {
    let (raw, uploads) = split_request(multipart).await?;
    let body: HttpSendBody = parse_envelope(&raw).map_err(|e| map_app_error(e).into_response())?;
    let mut input = scripted_input(body);
    input.uploads = Some(uploads);
    Ok(send_progress_response(s, input))
}

/// `POST /api/http/stream-upload`：同 `/api/http/stream`，文件字节从分片里来。
pub(crate) async fn http_stream_upload(multipart: Multipart) -> Result<Response, Response> {
    let (raw, uploads) = split_request(multipart).await?;
    let body: HttpStreamBody =
        parse_envelope(&raw).map_err(|e| map_app_error(e).into_response())?;
    if body.stream_id.trim().is_empty() {
        return Err(map_app_error(simple_post_core::error::AppError::Validation(
            "streamId 不能为空：取消这条流时要用它".into(),
        ))
        .into_response());
    }

    let id = body.stream_id;
    let cancel_id = id.clone();
    let (tx, rx) = mpsc::channel::<stream::StreamEvent>(DOWNLINK_CAPACITY);
    stream::try_spawn_with_uploads(
        id,
        stream_input(body.request),
        sink_into(tx, cancel_id),
        Some(uploads),
    )
    .map_err(|e| map_app_error(e).into_response())?;
    Ok(sse_response(rx))
}

fn parse_envelope<T: serde::de::DeserializeOwned>(
    raw: &str,
) -> Result<T, simple_post_core::error::AppError> {
    serde_json::from_str(raw).map_err(|e| {
        simple_post_core::error::AppError::Validation(format!(
            "`request` 分片不是合法的 JSON 信封：{e}"
        ))
    })
}

/// 读出信封，把剩下的分片交给 pump 边收边发。
///
/// 两个阶段不能并行：pump 要独占 `Multipart`（`Field` 借它），故信封必须先整段读完。
/// 信封是原始 JSON、不含文件字节，但依然逐块累加并受
/// [`UPLOAD_REQUEST_FIELD_LIMIT_BYTES`] 约束：超限立即返回 413，不把整个字段读进内存。
async fn split_request(mut multipart: Multipart) -> Result<(String, UploadReceiver), Response> {
    let first = multipart
        .next_field()
        .await
        .map_err(|e| map_app_error(bad_multipart(e)).into_response())?
        .ok_or_else(|| {
            map_app_error(simple_post_core::error::AppError::Validation(
                "请求体是一个空的 multipart：第一个分片必须是 `request`".into(),
            ))
            .into_response()
        })?;
    if first.name() != Some("request") {
        return Err(
            map_app_error(simple_post_core::error::AppError::Validation(format!(
                "第一个分片必须叫 `request`，收到的是 {:?}",
                first.name()
            )))
            .into_response(),
        );
    }
    let raw = read_request_field(first).await?;

    let (tx, rx) = mpsc::channel::<UploadFrame>(UPLOAD_QUEUE);
    tokio::spawn(pump(multipart, tx));
    Ok((raw, rx))
}

async fn read_request_field(mut field: Field<'_>) -> Result<String, Response> {
    let mut buf = Vec::new();
    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|e| map_app_error(bad_multipart(e)).into_response())?
    {
        if buf.len().saturating_add(chunk.len()) > UPLOAD_REQUEST_FIELD_LIMIT_BYTES {
            return Err(request_too_large_response());
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf).map_err(|_| {
        map_app_error(simple_post_core::error::AppError::Validation(
            "`request` 分片不是合法的 UTF-8".into(),
        ))
        .into_response()
    })
}

fn request_too_large_response() -> Response {
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        Json(serde_json::json!({
            "code": "payload_too_large",
            "message": format!(
                "`request` 分片超过上限 {} 字节",
                UPLOAD_REQUEST_FIELD_LIMIT_BYTES
            ),
        })),
    )
        .into_response()
}

fn bad_multipart(e: axum::extract::multipart::MultipartError) -> simple_post_core::error::AppError {
    simple_post_core::error::AppError::Validation(format!("multipart 解析失败：{e}"))
}

/// 分片 → 字节帧。每个分片发 `Part`，逐块发 `Data`，收尾发 `End`；`End` 的个数就是执行器
/// 认得的分片序号。
///
/// 任一环节断开都只是**停下**，不补、不重试：接收端（执行器）按声明长度校验实收字节，
/// 短了就是错误，这里再写一个零长度的 `End` 只会把「传输截断」伪装成「空文件」。
///
/// 多出来的分片（信封里没声明的文件）只被丢弃：`Content-Length` 与发出的字节只由信封里的
/// `size` 决定，这些字节进不了那次请求，故它们不会破坏线格式。
async fn pump(mut multipart: Multipart, tx: mpsc::Sender<UploadFrame>) {
    loop {
        let Ok(Some(mut field)) = multipart.next_field().await else {
            return;
        };
        if tx.send(UploadFrame::Part).await.is_err() {
            return;
        }
        loop {
            match field.chunk().await {
                Ok(Some(bytes)) => {
                    if tx.send(UploadFrame::Data(bytes)).await.is_err() {
                        return;
                    }
                }
                Ok(None) => break,
                Err(_) => return,
            }
        }
        if tx.send(UploadFrame::End).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
#[path = "upload_test.rs"]
mod upload_tests;
