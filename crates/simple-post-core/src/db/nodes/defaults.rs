//! `nodes` 上四列的读写：这一层的默认 Header / 鉴权，以及它关掉的上级条目。
//!
//! 接口自己的 Header 与鉴权在 `endpoint_details`，故接口行的前两列恒为默认值；`set_defaults`
//! 收到接口的这两项直接报错，写错位置的字段不会被静默丢弃。

use rusqlite::{params, Connection, Row};

use crate::domain::{AuthConfig, KeyValue, NodeDefaults, NodeDefaultsPatch};
use crate::error::AppError;

use super::super::json_col_err;

const COLUMNS: &str = "id, headers_json, auth_json, disabled_headers_json, auth_inherit_disabled";

/// 读一个节点的继承配置。节点不存在报 `NotFound`。
pub fn get_defaults(conn: &mut Connection, node_id: &str) -> Result<NodeDefaults, AppError> {
    let sql = format!("SELECT {COLUMNS} FROM nodes WHERE id = ?1");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params![node_id])?;
    match rows.next()? {
        Some(row) => row_to_defaults(row).map_err(AppError::Sqlite),
        None => Err(AppError::NotFound(format!("node {node_id}"))),
    }
}

/// 一个项目下配过任何一项的节点。四项全空的行被丢掉：每条节点都有一行默认值，
/// 把全空的也送回渲染层只是给每个节点发一份噪声。
pub fn list_defaults_by_root(
    conn: &mut Connection,
    root_id: &str,
) -> Result<Vec<NodeDefaults>, AppError> {
    let sql =
        format!("SELECT {COLUMNS} FROM nodes WHERE root_id = ?1 ORDER BY sort_order ASC, id ASC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![root_id], row_to_defaults)?;
    let mut out = Vec::new();
    for r in rows {
        let d = r.map_err(AppError::Sqlite)?;
        if !d.is_empty() {
            out.push(d);
        }
    }
    Ok(out)
}

/// 写一个节点的继承配置。
///
/// 接口只允许写后两项：它自己的 Header 与鉴权住在 `endpoint_details`，写到这里会既到不了
/// 发送路径、又把两处真相留在库里。
///
/// **不动 `updated_at`**：这是配置写入，与 `endpoint_details::update` 同一条纪律。
pub fn set_defaults(
    conn: &mut Connection,
    node_id: &str,
    patch: NodeDefaultsPatch,
) -> Result<NodeDefaults, AppError> {
    let kind: String = match conn.query_row(
        "SELECT type FROM nodes WHERE id = ?1",
        params![node_id],
        |row| row.get(0),
    ) {
        Ok(kind) => kind,
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            return Err(AppError::NotFound(format!("node {node_id}")));
        }
        Err(e) => return Err(AppError::Sqlite(e)),
    };
    if kind == "endpoint" && (patch.headers.is_some() || patch.auth.is_some()) {
        return Err(AppError::Validation(format!(
            "接口自己的 Header 与鉴权住在 endpoint-detail（节点 {node_id} 是 endpoint）"
        )));
    }

    let current = get_defaults(conn, node_id)?;
    let headers: Vec<KeyValue> = patch.headers.unwrap_or(current.headers);
    let auth: AuthConfig = patch.auth.unwrap_or(current.auth);
    let disabled_headers = patch.disabled_headers.unwrap_or(current.disabled_headers);
    let auth_inherit_disabled = patch
        .auth_inherit_disabled
        .unwrap_or(current.auth_inherit_disabled);

    conn.execute(
        "UPDATE nodes SET headers_json = ?2, auth_json = ?3, disabled_headers_json = ?4, \
         auth_inherit_disabled = ?5 WHERE id = ?1",
        params![
            node_id,
            serde_json::to_string(&headers)?,
            serde_json::to_string(&auth)?,
            serde_json::to_string(&disabled_headers)?,
            auth_inherit_disabled,
        ],
    )?;
    get_defaults(conn, node_id)
}

fn row_to_defaults(row: &Row<'_>) -> Result<NodeDefaults, rusqlite::Error> {
    let headers: Vec<KeyValue> = serde_json::from_str(&row.get::<_, String>(1)?)
        .map_err(|e| json_col_err("nodes.headers_json", e))?;
    let auth: AuthConfig = serde_json::from_str(&row.get::<_, String>(2)?)
        .map_err(|e| json_col_err("nodes.auth_json", e))?;
    let disabled_headers: Vec<String> = serde_json::from_str(&row.get::<_, String>(3)?)
        .map_err(|e| json_col_err("nodes.disabled_headers_json", e))?;
    Ok(NodeDefaults {
        node_id: row.get(0)?,
        headers,
        auth,
        disabled_headers,
        auth_inherit_disabled: row.get::<_, i64>(4)? != 0,
    })
}

// 测试。

#[cfg(test)]
#[path = "defaults_test.rs"]
mod defaults_tests;
