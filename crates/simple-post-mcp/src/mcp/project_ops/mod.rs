//! project / module / collection / endpoint / spec MCP 工具，共
//! 5 + 5 + 5 + 9 + 1 = **25 个**。
//!
//! ## 命名
//!
//! [`simple_post_core::permissions::required_permission`] 按**工具名**映射到
//! `Permission` 档位（`Read` < `ReadCall` < `Full`）。真正发外网请求的那个工具在
//! 本 crate 里叫 `api_call_endpoint`，落在 `ReadCall`。
//!
//! ## 过门策略
//!
//! 参数里直接带 `project_id` 的照传。`endpoint_get` / `_delete` / `_duplicate` /
//! `_move` / `_search` 这类只给 endpoint 或 node id 的，先查出所属项目再过门。
//!
//! ## 文件分工
//!
//! `table()` 按固定顺序把各分类的 `register(&mut v)` 拼起来，`tools/list` 的顺序
//! 因此稳定。调用方仍是 `use crate::mcp::project_ops::*` 再取 `table()`。

use serde::Deserialize;
use simple_post_core::domain::{ResourceNode, ResourceNodeType};
use simple_post_core::error::AppError;

use crate::mcp::ToolEntry;

pub(super) mod collection;
// `pub(crate)`：`crate::spec::ops` 要用 `endpoint::missing_pieces` —— 那条判据要调
// `variable_fill::resolve_base_url`，而它在 mcp crate 里，故这条判据不能住在 core。
pub(crate) mod endpoint;
pub(super) mod module;
pub(super) mod project;
pub(super) mod spec;

/// 节点型工具在写/删之前核对自己的目标语义。
///
/// 节点的 `kind` 决定它下面挂着什么；拿错 id 去删/改会作用到整棵子树或另一类资源，
/// 所以在权限检查与任何写入之前先返回 `Validation`。
pub(super) fn require_node_kind(
    tool: &str,
    node: &ResourceNode,
    expected: &[ResourceNodeType],
) -> Result<(), AppError> {
    if expected.contains(&node.kind) {
        return Ok(());
    }
    let expected = expected
        .iter()
        .map(ResourceNodeType::as_str)
        .collect::<Vec<_>>()
        .join(" or ");
    Err(AppError::Validation(format!(
        "{tool}: node '{}' is a {}, expected {expected}",
        node.id,
        node.kind.as_str()
    )))
}

/// 手工解析的 patch 与 schema 的 `additionalProperties: false` 对齐：不认识的键
/// 必须报错，不能被静默忽略。
pub(super) fn reject_unknown_patch_fields(
    tool: &str,
    patch: &serde_json::Value,
    known: &[&str],
) -> Result<(), AppError> {
    let Some(map) = patch.as_object() else {
        return Ok(());
    };
    for key in map.keys() {
        if !known.contains(&key.as_str()) {
            return Err(AppError::Validation(format!(
                "{tool}: unknown patch field '{key}'; accepted fields: {}",
                known.join(", ")
            )));
        }
    }
    Ok(())
}

// =========================================================================
// 跨子模块共用的 Args 形状
// =========================================================================
//
// `ProjectIdArgs` 被 `project_get` / `module_list` 共用，`ModuleIdArgs` 被
// `collection_list` 共用。集中放在这里，各实体子模块就能
// `use super::*`，专心写自己的 Args。

#[derive(Debug, Deserialize)]
pub(super) struct ProjectIdArgs {
    pub project_id: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct ModuleIdArgs {
    pub module_id: String,
}

// =========================================================================
// dispatch 表
// =========================================================================

/// 拼好的 dispatch 表，顺序固定：projects (5) → modules (5) → collections (5)
/// → endpoints (9) → spec (1)。各子模块的 `register()` 只推自己那一段，
/// 这里拼起来，调用方拿到含全部 25 条的单个 `table()`。
pub(crate) fn table() -> Vec<ToolEntry> {
    let mut v = Vec::with_capacity(32);

    // ---- projects (5) ----
    project::register(&mut v);

    // ---- modules (5) ----
    module::register(&mut v);

    // ---- collections (5) ----
    collection::register(&mut v);

    // ---- endpoints (9) ----
    endpoint::register(&mut v);

    // ---- spec (1) ----
    spec::register(&mut v);

    v
}

// =========================================================================
// 测试
// =========================================================================

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
