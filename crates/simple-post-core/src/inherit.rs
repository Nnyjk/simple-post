//! Header 与鉴权的继承链：模块 → 集合 → 子集合 → 接口。
//!
//! `nodes` 表的四列存每一层的默认 Header / 鉴权与停用记录（[`crate::domain::NodeDefaults`]），
//! 接口自己的 Header 与鉴权在 `endpoint_details`。合并规则有两处实现：`core::inherit` 与
//! `src/lib/inherit.ts`，由 `fixtures/inheritance-parity.json` 对账。

use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension};

use crate::db;
use crate::domain::{AuthConfig, AuthType, EndpointDetail, KeyValue, ResourceNodeType};
use crate::error::AppError;

/// 继承链上的一环。`headers` / `auth` 是这一层自己配的那份，`disabled_headers` 是它在自己的
/// 位置上关掉的上级 Header id。
#[derive(Debug, Clone)]
pub struct ChainNode {
    pub node_id: String,
    pub name: String,
    pub kind: ResourceNodeType,
    pub headers: Vec<KeyValue>,
    pub auth: AuthConfig,
    pub disabled_headers: Vec<String>,
    pub auth_inherit_disabled: bool,
}

/// 沿 `parent_id` 上溯并反转成外 → 内（模块在最前，请求者在最后）。
///
/// 末端的接口用 `endpoint_details` 覆盖自己的 `headers` / `auth`：接口行在 `nodes` 的对应列
/// 恒为默认值。
pub fn chain(conn: &mut Connection, node_id: &str) -> Result<Vec<ChainNode>, AppError> {
    let mut rows: Vec<(String, String, ResourceNodeType)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut current: Option<String> = Some(node_id.to_string());
    while let Some(id) = current {
        // `seen` 防环：树是用户可拖的，环不该让这里死循环。
        if !seen.insert(id.clone()) {
            break;
        }
        let row: Option<(String, Option<String>, String, String)> = conn
            .query_row(
                "SELECT id, parent_id, type, name FROM nodes WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((id, parent_id, kind, name)) = row else {
            break;
        };
        let Some(kind) = ResourceNodeType::parse(&kind) else {
            break;
        };
        rows.push((id, name, kind));
        current = parent_id;
    }
    if rows.is_empty() {
        return Err(AppError::NotFound(format!("node {node_id}")));
    }
    rows.reverse();

    let mut out = Vec::with_capacity(rows.len());
    for (id, name, kind) in rows {
        let defaults = db::nodes::get_defaults(conn, &id)?;
        let (headers, auth) = if kind == ResourceNodeType::Endpoint {
            match db::endpoint_details::get(conn, &id) {
                Ok(detail) => (detail.headers, detail.auth),
                // 草稿接口没落库 detail 行；此时它自己没有 Header / 鉴权。
                Err(AppError::NotFound(_)) => (Vec::new(), AuthConfig::default()),
                Err(e) => return Err(e),
            }
        } else {
            (defaults.headers, defaults.auth)
        };
        out.push(ChainNode {
            node_id: id,
            name,
            kind,
            headers,
            auth,
            disabled_headers: defaults.disabled_headers,
            auth_inherit_disabled: defaults.auth_inherit_disabled,
        });
    }
    Ok(out)
}

/// 线上生效的 Header 列表。
///
/// 1. 从外到内遍历，跳过 `enabled == false` 与 `key` 为空的行；
/// 2. 某行的 owner（它所属的链下标）之后、到链尾（含请求者）之间只要有任一节点把它的 `id`
///    列在 `disabled_headers` 里，这行整条不参与；
/// 3. 键按 `to_ascii_lowercase()` 比较：先收本节点所有合格行的键集合，把 `out` 里这些键的
///    条目全部删掉，再把本节点合格行按原序全部写入。跨层同名由靠内节点整组压过靠外节点，
///    同一层内重名逐条保留、保持行序。
pub fn effective_headers(chain: &[ChainNode]) -> Vec<KeyValue> {
    let mut out: Vec<KeyValue> = Vec::new();
    for (owner, node) in chain.iter().enumerate() {
        let kept: Vec<&KeyValue> = node
            .headers
            .iter()
            .filter(|line| line.enabled && !line.key.is_empty())
            .filter(|line| !is_disabled_after(chain, owner, &line.id))
            .collect();
        let keys: HashSet<String> = kept
            .iter()
            .map(|line| line.key.to_ascii_lowercase())
            .collect();
        out.retain(|prev| !keys.contains(&prev.key.to_ascii_lowercase()));
        out.extend(kept.into_iter().cloned());
    }
    out
}

/// 生效的鉴权：从内向外找第一个 `kind != none` 的节点；它在链上之后若有人
/// `auth_inherit_disabled`，整条链就没有鉴权。
pub fn effective_auth(chain: &[ChainNode]) -> AuthConfig {
    let Some((owner, node)) = chain
        .iter()
        .enumerate()
        .rev()
        .find(|(_, n)| n.auth.kind != AuthType::None)
    else {
        return AuthConfig::default();
    };
    if chain[owner + 1..].iter().any(|n| n.auth_inherit_disabled) {
        return AuthConfig::default();
    }
    node.auth.clone()
}

/// 把继承结果写进一份接口配置，供发送与预览路径共用。
pub fn apply(conn: &mut Connection, detail: &mut EndpointDetail) -> Result<(), AppError> {
    let c = chain(conn, &detail.node_id)?;
    detail.headers = effective_headers(&c);
    detail.auth = effective_auth(&c);
    Ok(())
}

/// `id` 这一行所属的节点之后，有没有节点把它停用。
fn is_disabled_after(chain: &[ChainNode], owner: usize, id: &str) -> bool {
    chain[owner + 1..]
        .iter()
        .any(|n| n.disabled_headers.iter().any(|d| d == id))
}

// 测试。

#[cfg(test)]
#[path = "inherit_test.rs"]
mod inherit_tests;

#[cfg(test)]
#[path = "inherit/parity_test.rs"]
mod parity_tests;
