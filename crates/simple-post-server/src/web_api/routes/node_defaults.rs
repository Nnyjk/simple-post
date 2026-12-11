//! 模块与集合的默认 Header / 鉴权：`GET /api/node-defaults` 与
//! `GET` / `PATCH /api/nodes/{id}/defaults`。
//!
//! 接口自己的 Header 与鉴权走 `/api/nodes/{id}/endpoint-detail`（它们住在
//! `endpoint_details` 行里），这一族只管模块与集合的那两份默认值。接口行只用后两项：
//! 停用了哪些上级 Header、是否停用上级鉴权——故对它带 `headers` / `auth` 的补丁回 400。

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    Json,
};
use serde_json::Value;

use crate::db;
use crate::db_async;
use crate::domain::NodeDefaultsPatch;

use super::super::{map_app_error, HttpErrorResponse, WebState};

/// 全部项目里配过继承项的节点：`GET /api/node-defaults`。
pub(crate) async fn node_defaults_list(
    State(s): State<Arc<WebState>>,
) -> Result<Json<Value>, HttpErrorResponse> {
    let pool = s.pool.clone();
    let out = db_async::run(move || crate::project_api::list_node_defaults(&pool))
        .await
        .map_err(map_app_error)?;
    Ok(Json(
        serde_json::to_value(&out).unwrap_or_else(|_| Value::Array(Vec::new())),
    ))
}

/// 读取一个节点的继承配置：`GET /api/nodes/{id}/defaults`
pub(crate) async fn node_defaults_get(
    State(s): State<Arc<WebState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, HttpErrorResponse> {
    let defaults = db_async::with_conn(&s.pool, move |c| db::nodes::get_defaults(c, &id))
        .await
        .map_err(map_app_error)?;
    Ok(Json(serde_json::to_value(&defaults).unwrap_or(Value::Null)))
}

/// 更新一个节点的继承配置：`PATCH /api/nodes/{id}/defaults`
pub(crate) async fn node_defaults_patch(
    State(s): State<Arc<WebState>>,
    Path(id): Path<String>,
    Json(patch): Json<NodeDefaultsPatch>,
) -> Result<Json<Value>, HttpErrorResponse> {
    let defaults = db_async::with_tx(&s.pool, move |c| {
        db::nodes::set_defaults(c, &id, patch.clone())
    })
    .await
    .map_err(map_app_error)?;
    Ok(Json(serde_json::to_value(&defaults).unwrap_or(Value::Null)))
}

#[cfg(test)]
#[path = "node_defaults_test.rs"]
mod tests;
