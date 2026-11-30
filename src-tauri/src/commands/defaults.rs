// ===========================================================================
// region: node defaults
// ===========================================================================
//
// 模块与集合上的默认 Header / 鉴权，以及它们关掉的上级条目。对应的 REST 路由在
// `web_api/routes/node_defaults.rs`；列表走 `crate::project_api::list_node_defaults`，读写走
// `crate::db::nodes`，两种传输共用同一实现。
//
// 接口自己的 Header 与鉴权不在这里：它们住在 `endpoint_details`，随
// `endpoint_detail_update` 一起改。接口行只用后两项（停用了哪些上级 Header、是否停用上级
// 鉴权），故对它带 `headers` / `auth` 的补丁会被拒。
//
// `patch` 整体作为结构体参数传入：缺席字段保持原值，显式传值则整项替换。

use tauri::State;

use crate::db::DbPool;
use crate::domain::{NodeDefaults, NodeDefaultsPatch};
use crate::error::AppError;

/// 全部项目里配过继承项的节点。渲染层 bootstrap 一次读回，与 `endpoint_details_list`
/// 同一条路径。
#[tauri::command]
pub fn node_defaults_list(state: State<DbPool>) -> Result<Vec<NodeDefaults>, AppError> {
    crate::project_api::list_node_defaults(&state)
}

/// 读一个节点的继承配置。节点不存在报错；没配过回一份全空的。
#[tauri::command]
pub fn node_defaults_get(state: State<DbPool>, node_id: String) -> Result<NodeDefaults, AppError> {
    crate::db::with_conn(&state, |c| crate::db::nodes::get_defaults(c, &node_id))
}

/// 改一个节点的继承配置。接口只能写后两项，带 `headers` / `auth` 会被拒。
#[tauri::command]
pub fn node_defaults_update(
    state: State<DbPool>,
    node_id: String,
    patch: NodeDefaultsPatch,
) -> Result<NodeDefaults, AppError> {
    crate::db::with_tx(&state, |c| {
        crate::db::nodes::set_defaults(c, &node_id, patch.clone())
    })
}
