//! `HttpResult` → `CallToolResult` 的结果封装。
//!
//! 成功给干净的 JSON 信封（必要时附 `_base_url` / `_missing_vars`）；失败走
//! `is_error: true`，LLM 读得到消息才能恢复。两个工具共用，所以输出形状一致。

use serde_json::Value;

use crate::mcp::CallToolResult;
use simple_post_core::domain::ApiResponse;
use simple_post_core::domain::ScriptOutcome;
use simple_post_core::http_executor::{HttpResponse, HttpResult};
/// `HttpResult` → `CallToolResult`。成功给干净的 JSON 信封（必要时附
/// `_base_url` / `_missing_vars`）；失败走 `is_error: true`，LLM 读得到消息才能恢复。
pub(super) fn build_result_envelope(
    method: &str,
    url: &str,
    result: &HttpResult,
    base_url: Option<String>,
    missing: Option<Vec<String>>,
    script: Option<ScriptOutcome>,
) -> CallToolResult {
    match &result.response {
        Some(resp) => {
            let api = http_response_to_api(resp, method, url);
            let parsed = crate::response_parse::parse(
                &api.body,
                &api.content_type,
                api.status,
                &header_pairs_to_tuples(&api.headers),
            );
            // 二进制响应在传输层是 `body = ""` + `body_base64`，实际字节数与截断标记
            // 只在 `HttpResponse` 上；`parse` 收到的空 body 算不出它们。
            let body_base64 = api.body_base64.clone();
            let size_bytes = if resp.size_bytes > 0 {
                resp.size_bytes
            } else if let Some(encoded) = body_base64.as_deref() {
                use base64::Engine as _;
                base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .map(|bytes| bytes.len() as u64)
                    .unwrap_or(parsed.size_bytes)
            } else {
                parsed.size_bytes
            };
            let mut val = serde_json::json!({
                "ok": true,
                "status": api.status,
                "status_text": parsed.status_text,
                "duration_ms": api.duration_ms,
                "size_bytes": size_bytes,
                "headers": api.headers,
                "content_type": api.content_type,
                "method": api.method,
                "url": api.url,
                "truncated": resp.truncated,
            });
            // 正文只发一份：能解析成 JSON 的给结构化那份，其余的给原文；二进制给
            // `body_base64`，不再塞一个空的 `body` 字段冒充正文。
            if let Value::Object(map) = &mut val {
                if let Some(encoded) = body_base64 {
                    map.insert("body_base64".into(), Value::String(encoded));
                } else {
                    match parsed.body_json {
                        Some(json_body) => {
                            map.insert("body_json".into(), json_body);
                        }
                        None => {
                            map.insert("body".into(), Value::String(api.body));
                        }
                    }
                }
            }
            if let Some(b) = base_url {
                if !b.is_empty() {
                    if let Value::Object(map) = &mut val {
                        map.insert("_base_url".into(), Value::String(b));
                    }
                }
            }
            if let Some(m) = missing {
                if !m.is_empty() {
                    if let Value::Object(map) = &mut val {
                        map.insert(
                            "_missing_vars".into(),
                            serde_json::to_value(m).unwrap_or(Value::Null),
                        );
                    }
                }
            }
            // 脚本的产出：断言、日志、错误与写回的环境变量。
            // 脚本失败**不**改写 `ok` —— 请求本身成了就是成了，脚本的事单独说。
            if let Some(s) = script {
                if let Value::Object(map) = &mut val {
                    map.insert(
                        "_script".into(),
                        serde_json::to_value(s).unwrap_or(Value::Null),
                    );
                }
            }
            CallToolResult::json(val)
        }
        None => {
            let err = result.error.as_ref().cloned().unwrap_or(
                simple_post_core::http_executor::HttpError {
                    kind: "unknown".into(),
                    message: "no response and no error".into(),
                },
            );
            CallToolResult::err(format!("{}: {}", err.kind, err.message))
        }
    }
}

pub(super) fn http_response_to_api(resp: &HttpResponse, method: &str, url: &str) -> ApiResponse {
    ApiResponse {
        status: resp.status,
        status_text: resp.status_text.clone(),
        duration_ms: resp.duration_ms as u64,
        size_bytes: resp.size_bytes,
        headers: resp.headers.clone(),
        body: resp.body.clone(),
        body_base64: resp.body_base64.clone(),
        body_json: None,
        content_type: resp.content_type.clone(),
        error: None,
        method: simple_post_core::domain::parse_http_method(method).ok(),
        url: Some(url.to_string()),
    }
}

pub(super) fn header_pairs_to_tuples(pairs: &[[String; 2]]) -> Vec<(String, String)> {
    pairs.iter().map(|p| (p[0].clone(), p[1].clone())).collect()
}
