//! MCP 网关工具：`api_search` 按需返回底层工具目录与 schema，`api_call` 转发到底层工具。
//!
//! `tools/list` 只暴露这两个网关工具，48 个底层工具留在注册表里供 `tools/call` 与
//! `api_call` 调用；底层 handler、Gate A 与逐项目权限门不在这里重写。

use serde::Deserialize;
use serde_json::{json, Value};
use simple_post_core::error::AppError;
use simple_post_core::permissions::{resolve_capability, CapabilityPolicy};

use super::protocol::{CallToolResult, ToolDescriptor, ToolEntry};
use super::registry::{required_capability, tool_table};
use super::state::AppState;

pub(crate) const SEARCH_NAME: &str = "api_search";
pub(crate) const CALL_NAME: &str = "api_call";

/// 网关工具名判定。`api_call` 用它拒绝递归调用网关工具，目录也用它排除网关自身。
pub(crate) fn is_gateway_tool(name: &str) -> bool {
    matches!(name, SEARCH_NAME | CALL_NAME)
}

pub(crate) fn table() -> Vec<ToolEntry> {
    vec![
        ToolEntry {
            name: SEARCH_NAME,
            description: "Search Simple Post operations by keyword or exact names and fetch their inputSchema on demand. Returns {tools, missing} filtered by the global policy. Prefer composite operations (spec_upsert, endpoint_create with collection_path, project_create with if_exists=reuse) over multi-step CRUD. Run tools via api_call.",
            schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Space-separated keywords matched against tool names and descriptions."
                    },
                    "names": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Exact tool names to fetch together; takes precedence over query and returns full schemas."
                    },
                    "include_schema": {
                        "type": "boolean",
                        "description": "Include inputSchema for query results. Omit for the compact name/description index."
                    }
                }
            }),
            func: crate::tool_fn!(tool_api_search),
        },
        ToolEntry {
            name: CALL_NAME,
            description: "Execute a Simple Post operation by name with arguments matching its inputSchema. Use api_search first to discover names and fetch schemas; api_call cannot invoke gateway tools.",
            schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "Underlying tool name returned by api_search."
                    },
                    "arguments": {
                        "type": "object",
                        "description": "Arguments matching that tool's inputSchema."
                    }
                },
                "required": ["name"]
            }),
            func: crate::tool_fn!(tool_api_call),
        },
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    names: Option<Vec<String>>,
    #[serde(default)]
    include_schema: bool,
}

fn descriptor_json(e: &ToolEntry, include_schema: bool) -> Value {
    if include_schema {
        serde_json::to_value(ToolDescriptor {
            name: e.name.to_string(),
            description: e.description.to_string(),
            input_schema: e.schema.clone(),
        })
        .unwrap_or(Value::Null)
    } else {
        json!({ "name": e.name, "description": e.description })
    }
}

async fn tool_api_search(state: &AppState, args: Value) -> Result<CallToolResult, AppError> {
    let args: SearchArgs = serde_json::from_value(args)
        .map_err(|e| AppError::Validation(format!("invalid api_search arguments: {e}")))?;
    let policy = resolve_capability(&state.pool)
        .await
        .unwrap_or(CapabilityPolicy::default());
    // 目录只列当前策略放行的底层工具，与 dispatch 的 Gate A 判定保持同一口径。
    let allowed: Vec<&ToolEntry> = tool_table()
        .iter()
        .filter(|e| {
            !is_gateway_tool(e.name)
                && required_capability(e.name)
                    .map(|req| policy.satisfies(req))
                    .unwrap_or(false)
        })
        .collect();

    let mut items = Vec::new();
    let mut missing = Vec::new();
    if let Some(names) = &args.names {
        let mut seen = std::collections::HashSet::new();
        for name in names {
            if !seen.insert(name.as_str()) {
                continue;
            }
            match allowed.iter().find(|e| e.name == name.as_str()) {
                Some(e) => items.push(descriptor_json(e, true)),
                None => missing.push(json!(name)),
            }
        }
    } else {
        let terms: Vec<String> = args
            .query
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        for e in allowed {
            let hay = format!("{} {}", e.name, e.description).to_lowercase();
            if terms.iter().all(|t| hay.contains(t.as_str())) {
                items.push(descriptor_json(e, args.include_schema));
            }
        }
    }

    Ok(CallToolResult::json(
        json!({ "tools": items, "missing": missing }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CallArgs {
    name: String,
    #[serde(default)]
    arguments: Option<Value>,
}

async fn tool_api_call(state: &AppState, args: Value) -> Result<CallToolResult, AppError> {
    let args: CallArgs = serde_json::from_value(args)
        .map_err(|e| AppError::Validation(format!("invalid api_call arguments: {e}")))?;
    let name = args.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation(
            "api_call requires a non-empty 'name'".to_string(),
        ));
    }
    if is_gateway_tool(name) {
        return Err(AppError::Validation(format!(
            "api_call cannot invoke gateway tool '{name}'"
        )));
    }
    // 复用顶层 dispatch：内层工具在这里重过 Gate A（按内层 REQUIRED_CAPABILITY），
    // handler 内部再按自己的内层工具名过逐项目权限门。
    super::dispatch(state, name, args.arguments.unwrap_or_else(|| json!({}))).await
}
