//! `servers[0].url` 的拆分：host 进模块或端点那一格，basePath 留在 path 上。

use serde_json::{Map, Value};

use crate::diagnostics::Diagnostic;

use super::{Ctx, DocServers, DocView};

/// 文档级 `servers[0]` → host + basePath。
pub(super) fn doc_servers(value: Option<&Value>, ctx: &mut Ctx) -> DocServers {
    let none = DocServers {
        host: None,
        base_path: String::new(),
    };
    let Some(Value::Array(list)) = value else {
        if value.is_some() {
            ctx.diagnostics.push(Diagnostic::warn(
                "/servers",
                "servers 不是数组，已按没有地址导入",
            ));
        }
        return none;
    };
    let Some(server) = first_server(list, ctx, "/servers") else {
        return none;
    };
    DocServers {
        host: server.host,
        base_path: server.base_path,
    }
}

/// path-item / operation 级 `servers[0]` → (端点自己的 host, path 前缀)。
///
/// 优先级按 OpenAPI：operation > path item > 文档根。命中的这一层一旦给出可用的
/// `servers`，就完全覆盖低层——包括根地址的 basePath；相对地址（无 host）时交回
/// `Some(String::new())`，让端点不再套用模块那一格的 host。
///
/// 没有可用的高层 `servers` 时返回 `(None, 根 basePath)`，端点继续用模块那一格。
pub(super) fn endpoint_servers(
    ctx: &mut Ctx,
    view: &DocView,
    item: &Map<String, Value>,
    operation: &Map<String, Value>,
    item_pointer: &str,
    operation_pointer: &str,
) -> (Option<String>, String) {
    let layers = [
        (
            operation.get("servers"),
            format!("{operation_pointer}/servers"),
        ),
        (item.get("servers"), format!("{item_pointer}/servers")),
    ];
    for (raw, pointer) in layers {
        let Some(raw) = raw else {
            continue;
        };
        let Some(list) = raw.as_array() else {
            ctx.diagnostics.push(Diagnostic::warn(
                &pointer,
                "servers 不是数组，已忽略这一层的 servers",
            ));
            continue;
        };
        let Some(server) = first_server(list, ctx, &pointer) else {
            continue;
        };
        return (Some(server.host.unwrap_or_default()), server.base_path);
    }
    (None, view.servers.base_path.clone())
}

struct ServerAddress {
    host: Option<String>,
    base_path: String,
}

/// 取 `servers[0]`；空数组按默认服务器 `/` 处理（无 host、无前缀）。
fn first_server(list: &[Value], ctx: &mut Ctx, pointer: &str) -> Option<ServerAddress> {
    let Some(first) = list.first() else {
        return Some(ServerAddress {
            host: None,
            base_path: String::new(),
        });
    };
    let url = first.get("url").and_then(Value::as_str);
    let Some(url) = url else {
        ctx.diagnostics.push(Diagnostic::warn(
            format!("{pointer}/0"),
            "servers[0] 没有 url，已按没有地址导入",
        ));
        return None;
    };

    // 一个地址格只放得下一个服务器，多服务器在这套模型里没有可写的位置。
    for extra in list.iter().skip(1) {
        ctx.diagnostics.push(
            Diagnostic::warn(pointer, "多服务器无法导入，只取第一个").dropping(
                extra
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or("（没有 url）")
                    .to_string(),
            ),
        );
    }

    let (host, base_path) = split_server_url(url);
    let host = if host.is_empty() {
        ctx.diagnostics.push(Diagnostic::warn(
            format!("{pointer}/0"),
            "server url 里没有 host，前缀保留在路径上",
        ));
        None
    } else {
        Some(host)
    };
    Some(ServerAddress { host, base_path })
}

/// 将服务地址切分为 host 与 base_path，例如 `https://api.example.com/v2` → (`https://api.example.com`, `/v2`)。
/// 没有 host（`/v2` 这样的相对写法）时 host 为空串，basePath 照留。
fn split_server_url(url: &str) -> (String, String) {
    let trimmed = url.trim();
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    // scheme 属于 URL 而不属于路径，故 host 要带着它。
    let scheme_end = without_query.find("://").map(|at| at + 3).unwrap_or(0);
    let rest = &without_query[scheme_end..];
    let end = rest.find('/').unwrap_or(rest.len());
    (
        without_query[..scheme_end + end].to_string(),
        rest[end..].trim_end_matches('/').to_string(),
    )
}
