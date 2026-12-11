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
            let mut val = serde_json::json!({
                "ok": true,
                "status": api.status,
                "status_text": parsed.status_text,
                "duration_ms": api.duration_ms,
                "size_bytes": parsed.size_bytes,
                "headers": api.headers,
                "content_type": api.content_type,
                "method": api.method,
                "url": api.url,
                "truncated": resp.truncated,
            });
            // 正文只发一份：能解析成 JSON 的给结构化那份，其余的给原文。两样都给等于
            // 把同样的字节在上下文里写两遍，长正文直接翻倍。
            if let Value::Object(map) = &mut val {
                match parsed.body_json {
                    Some(json_body) => {
                        map.insert("body_json".into(), json_body);
                    }
                    None => {
                        map.insert("body".into(), Value::String(api.body));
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
