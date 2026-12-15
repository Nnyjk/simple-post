//! 一条 request 落成一个 endpoint：URL 拆成 path / params / 这条自己的地址，其余字段各归各处。

use serde_json::{Map, Value};
use simple_post_core::domain::{parse_http_method, AuthConfig, KeyValue, ResponseDefinition};

use crate::diagnostics::Diagnostic;
use crate::ir::{IrEndpoint, IrScripts};
use crate::spec::normalize_media;

use super::auth::parse_auth_or_inherit;
use super::body::parse_body;
use super::template::scan_templates;
use super::{description_text, field_text, flag, kv_list, Ctx};

pub(super) fn build_endpoint(
    item: &Map<String, Value>,
    req: &Map<String, Value>,
    name: String,
    ptr: &str,
    scripts: IrScripts,
    inherited_auth: &AuthConfig,
    ctx: &mut Ctx,
) -> Option<IrEndpoint> {
    let Some(url_value) = req.get("url") else {
        ctx.diagnostics.push(Diagnostic::error(
            format!("{ptr}/request"),
            "request 没有 url，已跳过这一条",
        ));
        return None;
    };

    let method_text = field_text(req, "method").unwrap_or_default();
    let method = match parse_http_method(&method_text) {
        Ok(m) => m,
        Err(e) => {
            ctx.diagnostics.push(
                Diagnostic::error(
                    format!("{ptr}/request/method"),
                    format!("method 不可用（{e}），已跳过这一条"),
                )
                .dropping(method_text),
            );
            return None;
        }
    };

    let url = UrlParts::new(url_value, &format!("{ptr}/request/url"), ctx);

    let endpoint = IrEndpoint {
        key: format!("{ptr}/request"),
        name,
        description: description_text(req.get("description")),
        method,
        path: url.path,
        // 拆出来的 host 是这一条自己的地址。模块那一格放得下一个地址，故模块里的
        // 第一个地址交给模块，其余的留给各自的端点。
        base_url_override: url.host,
        params: url.params,
        headers: kv_list(req.get("header"), &format!("{ptr}/request/header"), ctx),
        body: parse_body(req, &format!("{ptr}/request/body"), ctx),
        auth: parse_auth_or_inherit(req, inherited_auth, &format!("{ptr}/request/auth"), ctx),
        // 响应示例挂在**条目**上，不在 `request` 里。
        responses: responses_of(item, ptr, ctx),
        tags: Vec::new(),
        scripts,
        ..Default::default()
    };
    scan_templates(&endpoint, ptr, ctx);
    Some(endpoint)
}

// -------------------------------------------------------------------------
// 响应示例 —— `item.response[]` 落成响应定义
// -------------------------------------------------------------------------

/// Postman 的响应示例 → 响应定义，一条示例一条定义。
///
/// 示例里正好有定义需要的那几格：`code` 是状态码、`status` 是那句 `OK`、`header` 里有
/// Content-Type、`body` 是正文原文。`schema` 永远是空的——Postman 没有响应 schema 这个构造，
/// 从正文反推一份 schema 就是猜。
///
/// 丢掉的逐项点名：`cookie`、`originalRequest`、示例自己的名字，以及 Content-Type 之外的
/// 响应头，本仓库的响应定义各只有一格。
fn responses_of(item: &Map<String, Value>, ptr: &str, ctx: &mut Ctx) -> Vec<ResponseDefinition> {
    let Some(Value::Array(list)) = item.get("response") else {
        return Vec::new();
    };
    let mut out: Vec<ResponseDefinition> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (i, entry) in list.iter().enumerate() {
        let slot = format!("{ptr}/response/{i}");
        let Some(response) = entry.as_object() else {
            ctx.diagnostics
                .push(Diagnostic::warn(&slot, "响应示例不是对象，已跳过"));
            continue;
        };

        let code = response
            .get("code")
            .and_then(Value::as_i64)
            .unwrap_or_default();
        let status = code.to_string();
        if !simple_post_core::domain::is_response_status(&status) {
            ctx.diagnostics.push(
                Diagnostic::warn(
                    &slot,
                    "响应示例没有可用的 code。status 必须是三位状态码形状，这一条已跳过",
                )
                .dropping(
                    response
                        .get("code")
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "(缺)".to_string()),
                ),
            );
            continue;
        }
        if seen.contains(&status) {
            ctx.diagnostics.push(
                Diagnostic::warn(
                    &slot,
                    "同一个状态码在这里出现第二次。一份定义里每个状态码只留一条，这条示例已跳过",
                )
                .dropping(status.clone()),
            );
            continue;
        }
        seen.push(status.clone());

        let mut content_type = String::new();
        if let Some(Value::Array(headers)) = response.get("header") {
            for (j, header) in headers.iter().enumerate() {
                let Some(header) = header.as_object() else {
                    continue;
                };
                let key = header
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let value = header
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if key.eq_ignore_ascii_case("content-type") && content_type.is_empty() {
                    // 参数（`; charset=utf-8`）属于这份报文，不属于「这个响应是什么类型」。
                    let media = normalize_media(value);
                    if simple_post_core::domain::is_media_type(&media) {
                        content_type = media;
                    } else {
                        ctx.diagnostics.push(
                            Diagnostic::warn(
                                format!("{slot}/header/{j}"),
                                "Content-Type 不是合法的 media type（要写成 `type/subtype`），这一格留空",
                            )
                            .dropping(format!("{key}: {value}")),
                        );
                    }
                } else {
                    ctx.diagnostics.push(
                        Diagnostic::warn(
                            format!("{slot}/header/{j}"),
                            "响应头在响应定义里没有对应字段，已丢弃",
                        )
                        .dropping(format!("{key}: {value}")),
                    );
                }
            }
        }

        for key in [
            "cookie",
            "originalRequest",
            "name",
            "_postman_previewlanguage",
        ] {
            if let Some(dropped) = response.get(key).filter(|v| !v.is_null()) {
                ctx.diagnostics.push(
                    Diagnostic::warn(
                        format!("{slot}/{key}"),
                        "响应示例里的这一项在本仓库的响应定义里没有对应字段，已丢弃",
                    )
                    .dropping(truncate(dropped)),
                );
            }
        }

        out.push(ResponseDefinition {
            // id 由落库那一侧铸：导入只负责内容。
            id: String::new(),
            status,
            description: field_text(response, "status").unwrap_or_default(),
            content_type,
            schema: None,
            example: response
                .get("body")
                .and_then(Value::as_str)
                .filter(|body| !body.is_empty())
                .map(str::to_string),
        });
    }
    out
}

/// 诊断里点名丢掉的东西时要有个长度上限：一份响应体可以是几 MB。
fn truncate(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    match text.char_indices().nth(120) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

// -------------------------------------------------------------------------
// URL —— 拆成 path + params + 这条自己的地址
// -------------------------------------------------------------------------

/// URL 的三段落法：path-only 的路径、query 参数、以及这台机器的地址。
struct UrlParts {
    path: String,
    params: Vec<KeyValue>,
    /// 拆出来的 host 前缀（带 scheme）。`None` = 这条 URL 里没有 host。
    host: Option<String>,
}

impl UrlParts {
    fn new(value: &Value, ptr: &str, ctx: &mut Ctx) -> Self {
        // `url` 可以是整条字符串，也可以是拆开的对象；后者才带 query[] 的 disabled 位。
        let obj = value.as_object();
        let raw = match value {
            Value::String(s) => Some(s.clone()),
            Value::Object(o) => field_text(o, "raw")
                .filter(|s| !s.is_empty())
                .or_else(|| rebuild_raw(o)),
            _ => None,
        };

        let Some(raw) = raw.filter(|r| !r.is_empty()) else {
            return Self {
                path: String::new(),
                params: Vec::new(),
                host: None,
            };
        };

        let (protocol, authority, rest) = split_authority(&raw);
        let rest = rest.split('#').next().unwrap_or("");
        let (path_part, query) = match rest.split_once('?') {
            Some((p, q)) => (p, q),
            None => (rest, ""),
        };
        // 对象形态的 `query[]` 带 disabled 位，比从 raw 切出来的字符串更可信。
        let params = obj
            .and_then(query_params)
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| parse_query_string(query));

        match authority {
            // 占位符 host（`{{baseUrl}}/users`、`https://{{host}}/users`）照样拆成端点自己的
            // 地址：整串留在 path 里会在发送前被拼到模块地址后面，把请求送去另一台主机。
            Some(host) if !host.is_empty() => Self {
                path: path_part.to_string(),
                params,
                host: Some(match protocol.filter(|p| !p.is_empty()) {
                    Some(p) => format!("{p}://{host}"),
                    None => host.to_string(),
                }),
            },
            _ => {
                ctx.diagnostics.push(
                    Diagnostic::warn(
                        ptr,
                        "URL 里没有 host（相对地址），无法生成地址；整串保留在 path 里",
                    )
                    .dropping(raw.clone()),
                );
                Self {
                    path: path_part.to_string(),
                    params,
                    host: None,
                }
            }
        }
    }
}

/// `protocol` + `host` + `path` → 一条 raw，供 [`split_authority`] 统一处理。
///
/// 缺 protocol 时按原样拼（没有 `://`），后续自然落进「相对地址」分支并出诊断。
pub(super) fn rebuild_raw(o: &Map<String, Value>) -> Option<String> {
    let mut host = match o.get("host") {
        Some(Value::Array(a)) => join_host(a),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    // `port` 是 Postman URL 对象里独立的一格；不带上它，非默认端口会在没有 raw 时丢掉。
    if let Some(port) = field_text(o, "port").filter(|p| !p.is_empty()) {
        if !host.is_empty() && !host.ends_with(&format!(":{port}")) {
            host.push(':');
            host.push_str(&port);
        }
    }
    let path = match o.get("path") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("/"),
        Some(Value::String(s)) => s.trim_start_matches('/').to_string(),
        _ => String::new(),
    };

    let mut raw = String::new();
    if let Some(p) = field_text(o, "protocol").filter(|p| !p.is_empty()) {
        raw.push_str(&p);
        raw.push_str("://");
    }
    raw.push_str(&host);
    if !path.is_empty() {
        if !raw.is_empty() && !host.is_empty() {
            raw.push('/');
        }
        raw.push_str(&path);
    }
    Some(raw)
}

/// host 数组拼回主机名。`["localhost", "8080"]` 的末位是端口；但 `["127", "0", "0", "1"]`
/// 四段全数字是 IPv4，按端口拼会得到不存在的主机 `127.0.0:1`。
fn join_host(arr: &[Value]) -> String {
    let parts: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
    if let Some((last, head)) = parts.split_last() {
        if !head.is_empty() && !last.is_empty() && last.chars().all(|c| c.is_ascii_digit()) {
            let all_numeric = parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
            // 四段数字是 IPv4 地址，不是「三段主机 + 端口」。
            if all_numeric && head.len() == 3 {
                return parts.join(".");
            }
            return format!("{}:{}", head.join("."), last);
        }
    }
    parts.join(".")
}

/// `(protocol, authority, 余下部分)`。
///
/// 没有 `://` 时，前导占位符（`{{baseUrl}}/users`、`{{host}}:8443/users`）仍是一个 authority：
/// 把整串当相对路径会在发送前被拼到模块地址后。没有 scheme 也不是占位符 host 时 authority
/// 为 `None`。
fn split_authority(raw: &str) -> (Option<&str>, Option<&str>, &str) {
    if raw.starts_with("{{") {
        if let Some(close) = raw.find("}}") {
            let after = &raw[close + 2..];
            let is_authority = after.is_empty()
                || after.starts_with(['/', '?', '#'])
                || (after.starts_with(':') && !after.starts_with("://"));
            if is_authority {
                // 从占位符之后找 authority 的终点；占位符名字里的字符不参与切分。
                let end = raw[close + 2..]
                    .find(['/', '?', '#'])
                    .map(|i| close + 2 + i)
                    .unwrap_or(raw.len());
                return (None, Some(&raw[..end]), &raw[end..]);
            }
        }
    }
    let Some(i) = raw.find("://") else {
        return (None, None, raw);
    };
    let rest = &raw[i + 3..];
    match rest.find(['/', '?']) {
        Some(j) => (Some(&raw[..i]), Some(&rest[..j]), &rest[j..]),
        None => (Some(&raw[..i]), Some(rest), ""),
    }
}

/// 对象形态的 `query[]`。
fn query_params(o: &Map<String, Value>) -> Option<Vec<KeyValue>> {
    let arr = o.get("query")?.as_array()?;
    Some(
        arr.iter()
            .map(|e| {
                let e = e.as_object();
                KeyValue {
                    key: e.and_then(|e| field_text(e, "key")).unwrap_or_default(),
                    value: e.and_then(|e| field_text(e, "value")).unwrap_or_default(),
                    enabled: !e.is_some_and(|e| flag(e, "disabled")),
                    ..Default::default()
                }
            })
            .collect(),
    )
}

/// raw 里切出来的 `a=1&b=2`。
fn parse_query_string(q: &str) -> Vec<KeyValue> {
    q.split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            KeyValue {
                key: k.to_string(),
                value: v.to_string(),
                enabled: true,
                ..Default::default()
            }
        })
        .collect()
}
