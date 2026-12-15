//! 环境域 MCP 工具 —— 共 7 个。
//!
//! 每个工具都是同一套四步：解析 `arguments`（小型 serde 类型）→ 过
//! `simple_post_core::permissions::require` → 委托 `simple_post_core::db::environments::*` → 用
//! `CallToolResult::json` 包成单个 text content 块回给 LLM。
//!
//! 这里**没有**「切换当前环境」的工具：当前环境是每个客户端自己的实时状态，落库会让
//! web 端多个人互相踩。MCP 侧改为**逐次点名**——`api_call_endpoint` 与
//! `api_run_request` 都收一个可选的环境 id，没点名就用项目的默认环境。

use serde::Deserialize;
use serde_json::{json, Value};

use crate::mcp::{arg_str, AppState, CallToolResult, ToolEntry};
use crate::tool_fn;
use simple_post_core::domain::{EnvironmentPatch, RewriteRule};
use simple_post_core::error::AppError;

// =========================================================================
// 私有 Args 形状
// =========================================================================

#[derive(Debug, Deserialize)]
struct ProjectIdArgs {
    project_id: String,
}

#[derive(Debug, Deserialize)]
struct CreateEnvArgs {
    project_id: String,
    name: String,
    /// 已经有同名环境时怎么办。缺省是 `reuse`。
    #[serde(default)]
    if_exists: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UpdateEnvArgs {
    env_id: String,
    /// 直接反序列化成补丁类型：字段名写错会在这里报 `unknown field`，而不是被逐字段
    /// `.get()` 静默忽略后返回「成功但什么都没改」。身份字段（`id` / `projectId` /
    /// `createdAt`）在补丁类型里声明过，故「取回 → 改一处 → 整行传回」照旧走得通。
    #[serde(default)]
    patch: Option<EnvironmentPatch>,
}

#[derive(Debug, Deserialize)]
struct SetVarArgs {
    env_id: String,
    key: String,
    value: String,
}

#[derive(Debug, Deserialize)]
struct SetBaseUrlArgs {
    env_id: String,
    /// 要写入的模块。地址住在 (环境 × 模块) 这一格 —— 两个模块可以指向两个不同 host。
    module_id: String,
    /// 模块地址。不能为空串。
    url: String,
    /// 有序的路径前缀改写规则：按顺序匹配端点**自己 URL** 的路径前缀，命中首条即停止。
    ///
    /// 缺席 = 这一格的规则保持不变；`[]` 或全空白占位行 = 清空规则。
    #[serde(default)]
    rewrites: Option<Vec<RewriteRule>>,
}

// =========================================================================
// 公共：dispatch 表片段
// =========================================================================

/// 被 `mcp::mod::tool_table` 调一次的 7 行 env_* 记录。
pub(crate) fn table() -> Vec<ToolEntry> {
    vec![
        ToolEntry {
            name: "env_list",
            description: "List all environments in a project.",
            schema: json!({
                "type": "object",
                "properties": { "project_id": { "type": "string" } },
                "required": ["project_id"],
                "additionalProperties": false,
            }),
            func: tool_fn!(tool_env_list),
        },
        ToolEntry {
            name: "env_get_default",
            description: "Return the project's default environment — the earliest one created — if any. A request that names no environment is resolved against it.",
            schema: json!({
                "type": "object",
                "properties": { "project_id": { "type": "string" } },
                "required": ["project_id"],
                "additionalProperties": false,
            }),
            func: tool_fn!(tool_env_get_default),
        },
        ToolEntry {
            name: "env_create",
            description: "Create an environment in a project. if_exists=reuse (the default) returns the existing environment with the same name instead of creating a second one.",
            schema: json!({
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "name": { "type": "string" },
                    "if_exists": {
                        "type": "string",
                        "enum": ["reuse", "error", "duplicate"],
                        "description": "What to do when the project already has an environment with this name. \"reuse\" (default) returns the existing one; \"error\" refuses; \"duplicate\" creates a second one."
                    }
                },
                "required": ["project_id", "name"],
                "additionalProperties": false,
            }),
            func: tool_fn!(tool_env_create),
        },
        ToolEntry {
            name: "env_update",
            description: "Update an environment's name, moduleBaseUrls, variables and disabledVariables. Each map is replaced as a whole, not merged: send the complete set the environment should end up with. To change one variable use env_set_var.",
            schema: json!({
                "type": "object",
                "properties": {
                    "env_id": { "type": "string" },
                    "patch": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string" },
                            "moduleBaseUrls": {
                                "type": "object",
                                "description": "Replaces the whole map, keyed by module id. Each leaf is that (environment x module) cell: {\"url\": \"<module address>\", \"rewrites\": [{\"from\": \"<path prefix>\", \"to\": \"<replacement prefix>\"}]}. A cell that is absent here means no base URL for that module, because that cell never inherits."
                            },
                            "variables": {
                                "type": "object",
                                "description": "Replaces the whole variable map. A variable that is absent here is removed."
                            },
                            "disabledVariables": {
                                "type": "array",
                                "items": { "type": "string" },
                                "description": "Replaces the whole set of disabled variable names. A disabled variable is still stored and shown but does not take part in substitution."
                            }
                        },
                        "additionalProperties": true
                    }
                },
                "required": ["env_id", "patch"],
                "additionalProperties": false,
            }),
            func: tool_fn!(tool_env_update),
        },
        ToolEntry {
            name: "env_delete",
            description: "Delete an environment by id. Endpoints do not bind an environment, so nothing else changes; a request that still names this environment resolves without an environment at all — no base URL, no substituted variables — so name another one or omit the name to get the project's default environment.",
            schema: json!({
                "type": "object",
                "properties": { "env_id": { "type": "string" } },
                "required": ["env_id"],
                "additionalProperties": false,
            }),
            func: tool_fn!(tool_env_delete),
        },
        ToolEntry {
            name: "env_set_var",
            description: "Set (or replace) a single variable in an environment.",
            schema: json!({
                "type": "object",
                "properties": {
                    "env_id": { "type": "string" },
                    "key": { "type": "string" },
                    "value": { "type": "string" }
                },
                "required": ["env_id", "key", "value"],
                "additionalProperties": false,
            }),
            func: tool_fn!(tool_env_set_var),
        },
        ToolEntry {
            name: "env_set_baseurl",
            description: "Set the URL one module has in one environment — the (environment x module) cell. That cell never inherits, so an unwritten cell means the request goes out without a base URL. url must not be empty. rewrites is the ordered list of path prefix rewrites for that cell; omit it to keep the cell's rules, or pass [] to clear them.",
            schema: json!({
                "type": "object",
                "properties": {
                    "env_id": { "type": "string" },
                    "module_id": { "type": "string" },
                    "url": { "type": "string" },
                    "rewrites": {
                        "type": "array",
                        "description": "Ordered path prefix rewrites; first match wins. Omit to keep; [] clears.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "from": { "type": "string" },
                                "to": { "type": "string" }
                            },
                            "required": ["from", "to"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["env_id", "module_id", "url"],
                "additionalProperties": false,
            }),
            func: tool_fn!(tool_env_set_baseurl),
        },
    ]
}

// =========================================================================
// 工具实现
// =========================================================================

async fn tool_env_list(state: &AppState, args: Value) -> Result<CallToolResult, AppError> {
    let a: ProjectIdArgs = serde_json::from_value(args)
        .map_err(|e| AppError::Validation(format!("env_list args: {e}")))?;
    crate::mcp::check_permission(&state.pool, &a.project_id, "env_list").await?;
    let project_id = a.project_id.clone();
    let envs = crate::mcp::http_ops::db_async(&state.pool, move |c| {
        simple_post_core::db::environments::list_by_project(c, &project_id)
    })
    .await?;
    Ok(CallToolResult::json(envs))
}

async fn tool_env_get_default(state: &AppState, args: Value) -> Result<CallToolResult, AppError> {
    let a: ProjectIdArgs = serde_json::from_value(args)
        .map_err(|e| AppError::Validation(format!("env_get_default args: {e}")))?;
    crate::mcp::check_permission(&state.pool, &a.project_id, "env_get_default").await?;
    let project_id = a.project_id.clone();
    let env = crate::mcp::http_ops::db_async(&state.pool, move |c| {
        simple_post_core::db::environments::get_default(c, &project_id)
    })
    .await?;
    Ok(CallToolResult::json(env))
}

async fn tool_env_create(state: &AppState, args: Value) -> Result<CallToolResult, AppError> {
    let a: CreateEnvArgs = serde_json::from_value(args)
        .map_err(|e| AppError::Validation(format!("env_create args: {e}")))?;
    if a.name.trim().is_empty() {
        return Err(AppError::Validation("name must not be empty".into()));
    }
    let if_exists = simple_post_core::spec::IfExists::parse(a.if_exists.as_deref().unwrap_or(""))?;
    crate::mcp::check_permission(&state.pool, &a.project_id, "env_create").await?;

    // 「按名找或建」与 id 的生成都在 `core::spec`，REST 路由与桌面 command 共用。
    let project_id = a.project_id.clone();
    let name = a.name.clone();
    let resolved = crate::mcp::http_ops::db_async_tx(&state.pool, move |c| {
        simple_post_core::spec::resolve_environment(c, &project_id, &name, if_exists)
    })
    .await?;
    let resolved_id = resolved.id.clone();
    let stored = crate::mcp::http_ops::db_async(&state.pool, move |c| {
        simple_post_core::db::environments::get(c, &resolved_id)
    })
    .await?;
    let mut out = serde_json::to_value(&stored)
        .map_err(|e| AppError::Validation(format!("environment response: {e}")))?;
    out["created"] = json!(resolved.created);
    Ok(CallToolResult::json(out))
}

async fn tool_env_update(state: &AppState, args: Value) -> Result<CallToolResult, AppError> {
    let a: UpdateEnvArgs = serde_json::from_value(args)
        .map_err(|e| AppError::Validation(format!("env_update: {e}")))?;
    // 先查出所属项目，按项目那扇门才对得上键。写死字面量 "global" 会撞上默认的
    // `ReadCall` 档位，把每一次写都静默拒掉。
    let env_id = a.env_id.clone();
    let project_id = crate::mcp::http_ops::db_async(&state.pool, move |c| {
        simple_post_core::db::environments::lookup_project_id(c, &env_id)
    })
    .await?;
    crate::mcp::check_permission(&state.pool, &project_id, "env_update").await?;

    // 缺键 = 不动，值 = 整份替换；这层语义住在 `EnvironmentPatch` 上，handler 只负责
    // 把对象原样交下去。身份字段由写路径自己盖，带上来也不写。
    let patch = a.patch.unwrap_or_default();
    let env_id = a.env_id.clone();
    let env = crate::mcp::http_ops::db_async(&state.pool, move |c| {
        simple_post_core::db::environments::update(c, &env_id, patch)
    })
    .await?;
    Ok(CallToolResult::json(env))
}

#[cfg(test)]
#[path = "env_ops_test.rs"]
mod tests;

async fn tool_env_delete(state: &AppState, args: Value) -> Result<CallToolResult, AppError> {
    let env_id = arg_str(&args, "env_id")?.to_string();
    // 理由同 tool_env_update —— 过门前先查所属项目。
    let lookup_env_id = env_id.clone();
    let project_id = crate::mcp::http_ops::db_async(&state.pool, move |c| {
        simple_post_core::db::environments::lookup_project_id(c, &lookup_env_id)
    })
    .await?;
    crate::mcp::check_permission(&state.pool, &project_id, "env_delete").await?;
    let delete_env_id = env_id.clone();
    crate::mcp::http_ops::db_async_tx(&state.pool, move |c| {
        simple_post_core::db::environments::delete(c, &delete_env_id)
    })
    .await?;
    Ok(CallToolResult::json(json!({ "deleted": env_id })))
}

async fn tool_env_set_var(state: &AppState, args: Value) -> Result<CallToolResult, AppError> {
    let a: SetVarArgs = serde_json::from_value(args)
        .map_err(|e| AppError::Validation(format!("env_set_var args: {e}")))?;
    // 过门前先查所属项目，门才对得上键。
    let env_id = a.env_id.clone();
    let project_id = crate::mcp::http_ops::db_async(&state.pool, move |c| {
        simple_post_core::db::environments::lookup_project_id(c, &env_id)
    })
    .await?;
    crate::mcp::check_permission(&state.pool, &project_id, "env_update").await?;

    // 单个键的 upsert 必须在事务里「读 — 并 key — 写」：事务外的先读后写会让并发
    // 写入各自基于旧 map 覆盖对方新增的键。`set_var` 自带这条事务契约。
    let env_id = a.env_id.clone();
    let key = a.key.clone();
    let value = a.value.clone();
    crate::mcp::http_ops::db_async_tx(&state.pool, move |c| {
        simple_post_core::db::environments::set_var(c, &env_id, &key, Some(&value))
    })
    .await?;

    Ok(CallToolResult::json(json!({
        "env_id": a.env_id,
        "key": a.key,
        "value": a.value,
    })))
}

async fn tool_env_set_baseurl(state: &AppState, args: Value) -> Result<CallToolResult, AppError> {
    let a: SetBaseUrlArgs = serde_json::from_value(args)
        .map_err(|e| AppError::Validation(format!("env_set_baseurl args: {e}")))?;
    if a.url.trim().is_empty() {
        return Err(AppError::Validation("url must not be empty".into()));
    }
    // 过门前先查所属项目，门才对得上键。
    let env_id = a.env_id.clone();
    let project_id = crate::mcp::http_ops::db_async(&state.pool, move |c| {
        simple_post_core::db::environments::lookup_project_id(c, &env_id)
    })
    .await?;
    crate::mcp::check_permission(&state.pool, &project_id, "env_update").await?;

    // 那一格（环境 × 模块）由 `set_module_base_url` 写：整张 map 是一个 JSON 列，
    // 一次原子 UPDATE 才不会让读者看到半张 map。`rewrites` 缺席 = 那一格的规则不动，
    // `[]` 或全空白占位行 = 清空规则。
    //
    // 写之前核对模块归属：那一格以模块 id 为键，跨项目的模块 id 会让用户在自己的环境
    // 里凭空多出一格不属于它的地址。
    let env_id = a.env_id.clone();
    let module_id = a.module_id.clone();
    let url = a.url.clone();
    let rewrites = a.rewrites.clone();
    let env = crate::mcp::http_ops::db_async_tx(&state.pool, move |c| {
        let owner = simple_post_core::db::nodes::root_id_of(c, &module_id)?;
        if owner != project_id {
            return Err(AppError::PermissionDenied(format!(
                "module `{}` belongs to project `{}`, not to the project of environment `{}`",
                module_id, owner, env_id
            )));
        }
        simple_post_core::db::environments::set_module_base_url(
            c,
            &env_id,
            &module_id,
            Some(&url),
            rewrites.as_deref(),
        )
    })
    .await?;

    Ok(CallToolResult::json(env))
}
