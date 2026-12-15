//! `nodes` 表的写路径：插入、部分更新、删除与 endpoint 复制。
//!
//! `parent_id` 的改动绕道 [`reparent`]，因为移动正是必须同时保住类型矩阵与子树 `root_id`
//! 的那个操作。

use rusqlite::{params, Connection};

use crate::domain::{
    EndpointDetail, NodeDefaultsPatch, ResourceNode, ResourceNodePatch, ResourceNodeType,
};
use crate::error::AppError;

use super::placement::{check_detail_agreement, validate_placement};
use super::read::get;
use super::tree::move_many;

/// 插入一个节点；类型需要时连同它的 `endpoint_details` 行。两半一起落：缺 detail 行的节点、
/// 或缺节点的 detail 行，都是没有读者走得动的树。调用方为 endpoint 提供 `detail`，其余必须
/// 传 `None`——[`check_detail_agreement`] 在插入前强制。
pub fn create(
    conn: &mut Connection,
    node: &ResourceNode,
    detail: Option<&EndpointDetail>,
) -> Result<ResourceNode, AppError> {
    check_detail_agreement(node, detail)?;
    validate_placement(conn, node.kind, node.parent_id.as_deref(), &node.root_id)?;

    conn.execute(
        "INSERT INTO nodes \
         (id, root_id, parent_id, type, name, description, sort_order, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            node.id,
            node.root_id,
            node.parent_id,
            node.kind.as_str(),
            node.name,
            node.description,
            node.sort_order,
            node.created_at,
            node.updated_at,
        ],
    )?;
    if let Some(d) = detail {
        super::super::endpoint_details::create(conn, d)?;
    }
    Ok(node.clone())
}

/// 在同一父下复制一个 endpoint 及其配置。只限 endpoint：模块或 collection 的「副本」是个空壳。
/// 配置有两处：`endpoint_details` 行，以及 `nodes` 上「停用了哪些上级条目」的两列
/// （`disabled_headers` 与 `auth_inherit_disabled`）。后者不复制的话，副本会重新应用
/// 原件特意关掉的继承配置。
///
/// **必须在 `db::with_tx` 内调用**——节点、它的 detail 行与这两列必须一起写入，否则副本打不开。
///
/// `new_id` 让调用方命名副本；`None` 在此生成一个，那正无状态调用方（MCP 工具）要的。桌面 UI
/// 传自己的 id，因为它做的是**乐观**复制：在本调用返回之前就把行写进 store、激活标签页并把
/// 用户直接送进重命名——此处生成的 id 会来得太晚，标签页会指向一行不存在的记录。
pub fn duplicate(
    conn: &mut Connection,
    id: &str,
    new_id: Option<&str>,
) -> Result<ResourceNode, AppError> {
    let node = get(conn, id)?;
    if node.kind != ResourceNodeType::Endpoint {
        return Err(AppError::Validation(format!(
            "only an endpoint can be duplicated; node {id} is a {}",
            node.kind.as_str()
        )));
    }
    let detail = super::super::endpoint_details::get(conn, id)?;
    let defaults = super::defaults::get_defaults(conn, id)?;
    let now = crate::domain::now_ms();
    let copy_id = new_id
        .map(str::to_string)
        .unwrap_or_else(crate::domain::uid);
    // 端点必然有父：类型矩阵不允许端点落在项目顶层，`validate_placement` 在写入时强制了
    // 这一点，故这一行只在库里被改坏时才走不到。
    if node.parent_id.is_none() {
        return Err(AppError::Validation(format!(
            "endpoint {id} has no parent node"
        )));
    }
    // 副本紧跟原件，故同父兄弟先按显示序压成 `0..N`，副本再插到原件后面占一个槽位。
    //
    // 直接「把排在原件之后的兄弟加一」有两个洞：
    // 1. 与原件同 `sort_order` 的兄弟不在「之后」里，故不被后移，副本落到它后面；
    // 2. 兄弟的 `sort_order` 已是 `i64::MAX` 时，加一在 SQLite 里溢出成 REAL，
    //    而这一列读出来是 `i64`，那一行就读不出来了。
    // 压平之后槽位是 `0..N`，加一不会溢出，同序的兄弟也一并排好。
    let mut order = super::tree::sibling_ids(conn, &node)?;
    let at = order
        .iter()
        .position(|x| x == &node.id)
        .unwrap_or(order.len().saturating_sub(1));
    order.insert(at + 1, copy_id.clone());
    // 副本还没有行，故先写已有兄弟的槽位，副本自己的槽位在下面创建时写。
    let mut update = conn.prepare("UPDATE nodes SET sort_order = ?1 WHERE id = ?2")?;
    for (i, sid) in order.iter().enumerate() {
        if sid != &copy_id {
            update.execute(params![i as i64, sid])?;
        }
    }
    drop(update);
    let copy = ResourceNode {
        id: copy_id,
        // 用「 (副本)」而非英文标记：这一行的名字是用户在中文界面里读到的东西，而 SPA 乐观
        // 写入时用的是同一个后缀——两者不一致会让副本看起来在创建后一刻自己改了名。
        name: format!("{} (副本)", node.name),
        // 紧跟原件之后，不是队尾：把副本排到队尾，会让人正看着的 endpoint 复制后
        // 从光标底下跑掉。
        sort_order: (at + 1) as i64,
        created_at: now,
        updated_at: now,
        ..node
    };
    let copied_detail = EndpointDetail {
        node_id: copy.id.clone(),
        ..detail
    };
    create(conn, &copy, Some(&copied_detail))?;
    // 副本沿用原件「停用了哪些上级条目」：接口行的前两列恒为默认值，故只写后两列，
    // 这正是 `set_defaults` 对 endpoint 允许的范围。
    super::defaults::set_defaults(
        conn,
        &copy.id,
        NodeDefaultsPatch {
            disabled_headers: Some(defaults.disabled_headers),
            auth_inherit_disabled: Some(defaults.auth_inherit_disabled),
            ..Default::default()
        },
    )?;
    get(conn, &copy.id)
}

/// 结构列的部分更新。
/// `parent_id` 绕道 [`reparent`] 而非直接写入，因为移动正是必须同时保住类型矩阵与子树
/// `root_id` 的那个操作——直接 UPDATE `parent_id` 两样都做不到。
pub fn update(
    conn: &mut Connection,
    id: &str,
    patch: ResourceNodePatch,
) -> Result<ResourceNode, AppError> {
    // 单独取名，好与它调用的 `reparent` 函数区分开。
    let reparent_to = patch.parent_id.clone();
    let sort_order = patch.sort_order;

    // 逐列拼装而非从固定列表来，因为每个字段都各自可选，而 `description` 上的双层 Option
    // 还要区分「保持不动」与「清空」。
    let mut named: Vec<&str> = Vec::new();
    let mut binds: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(n) = &patch.name {
        named.push("name");
        binds.push(rusqlite::types::Value::Text(n.clone()));
    }
    if let Some(d) = &patch.description {
        named.push("description");
        binds.push(match d {
            Some(v) => rusqlite::types::Value::Text(v.clone()),
            None => rusqlite::types::Value::Null,
        });
    }

    if !named.is_empty() {
        let assignments = named
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} = ?{}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        binds.push(rusqlite::types::Value::Text(id.to_string()));
        let sql = format!("UPDATE nodes SET {assignments} WHERE id = ?{}", binds.len());
        let rows = conn.execute(&sql, rusqlite::params_from_iter(binds.iter()))?;
        if rows == 0 {
            return Err(AppError::NotFound(format!("node {id}")));
        }
    }

    match reparent_to {
        // reparent_to 缺席：没人要求移动，sort_order 可以直接写。
        None => {
            if let Some(s) = sort_order {
                conn.execute(
                    "UPDATE nodes SET sort_order = ?1 WHERE id = ?2",
                    params![s, id],
                )?;
            }
        }
        Some(new_parent) => {
            // `reparent` 会把节点按旧兄弟序号重排；显式给的 sort_order 在移动之后写，
            // 才不会被移动覆盖。
            reparent(conn, id, new_parent.as_deref())?;
            if let Some(s) = sort_order {
                conn.execute(
                    "UPDATE nodes SET sort_order = ?1 WHERE id = ?2",
                    params![s, id],
                )?;
            }
        }
    }

    get(conn, id)
}

/// 把节点移到新父下，且不改变它在兄弟中的位置。
/// [`move_many`] 的薄封装，好让单节点移动与多选拖拽不会分叉——环检查、类型矩阵与
/// `root_id` 级联全在一处。
pub fn reparent(
    conn: &mut Connection,
    id: &str,
    new_parent_id: Option<&str>,
) -> Result<(), AppError> {
    let node = get(conn, id)?;
    // 保持节点当前的位置：读出它在旧兄弟中的序号，用到新集合上复用。
    let index = super::tree::sibling_index(conn, &node, id)?;
    move_many(
        conn,
        std::slice::from_ref(&id.to_string()),
        new_parent_id,
        index,
    )
}

/// 删除一个节点及其整棵子树。
/// `parent_id` 上的 `ON DELETE CASCADE` 负责拆除，`projects` 上的 `root_id` 级联负责删项目。
/// 本函数唯一多做的事是把不存在的 id 报出来，而不是静默成功。
pub fn delete(conn: &mut Connection, id: &str) -> Result<(), AppError> {
    let rows = conn.execute("DELETE FROM nodes WHERE id = ?1", params![id])?;
    if rows == 0 {
        return Err(AppError::NotFound(format!("node {id}")));
    }
    Ok(())
}
