//! `nodes` 表的读路径：列表、单行查找、子树与向上溯源。
//!
//! 父子矩阵住在 [`ResourceNodeType::may_under`]，写路径每次写入时执行；`schema.sql`
//! 另有配套触发器作为第二道防线。

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::domain::{ResourceNode, ResourceNodeType};
use crate::error::AppError;

const COLUMNS: &str = "id, root_id, parent_id, type, name, description, sort_order, \
                       created_at, updated_at";

/// 同一份列表，为要 join 第二张表的查询加上表限定。
const COLUMNS_N: &str = "n.id, n.root_id, n.parent_id, n.type, n.name, n.description, \
                         n.sort_order, n.created_at, n.updated_at";

/// 一个项目下的全部节点，按显示序排列。
/// 只取该项目，而不像无过滤的整库读取那样把整个数据库都拖回来。
pub fn list_by_root(conn: &mut Connection, root_id: &str) -> Result<Vec<ResourceNode>, AppError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM nodes WHERE root_id = ?1 \
         ORDER BY sort_order ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![root_id], row_to_node)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(AppError::Sqlite)?);
    }
    Ok(out)
}

/// 一个项目下某种类型的全部节点。
/// `resource_type` 是插值而非绑定，因为 [`ResourceNodeType::as_str`] 从三个字面量的封闭集合
/// 返回——没有用户可控的字符串进入 SQL。
pub fn list_by_root_and_type(
    conn: &mut Connection,
    root_id: &str,
    resource_type: ResourceNodeType,
) -> Result<Vec<ResourceNode>, AppError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM nodes WHERE root_id = ?1 AND type = ?2 \
         ORDER BY sort_order ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![root_id, resource_type.as_str()], row_to_node)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(AppError::Sqlite)?);
    }
    Ok(out)
}

/// 全库节点。供 MCP 的 list 工具使用：它们应答的是调用方指名的项目，而非 UI 当前激活的那个。
pub fn list_all(conn: &mut Connection) -> Result<Vec<ResourceNode>, AppError> {
    let sql = format!("SELECT {COLUMNS} FROM nodes ORDER BY root_id ASC, sort_order ASC, id ASC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], row_to_node)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(AppError::Sqlite)?);
    }
    Ok(out)
}

/// 把搜索词转成 LIKE 的模式串：用户输入里的 `%` 与 `_` 按字面量匹配，不当通配符。
/// 转义字符取 `!` 而不是反斜杠，故 SQL 与 Rust 字面量都不必处理反斜杠转义。
fn like_pattern(q: &str) -> String {
    let mut out = String::with_capacity(q.len() + 2);
    out.push('%');
    for ch in q.chars() {
        if ch == '!' || ch == '%' || ch == '_' {
            out.push('!');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

/// 对树做子串搜索。
/// endpoint 的 `url` 在 `endpoint_details`，故此处得 join 才能触及——配置被拆出去的同一个
/// 理由。模块与 collection 没有 url，`n.type = 'endpoint'` 这道守卫免得匹配上 null 列。
/// 只想只读的话 `with_conn` 足够；调用方若还要读命中 endpoint 的详情，则必须在
/// `db::with_tx` 内调用——join 本身是只读的。
pub fn search(conn: &mut Connection, q: &str) -> Result<Vec<ResourceNode>, AppError> {
    search_scoped(conn, q, None, None)
}

/// 同 [`search`]，可再按项目（`root_id`）与节点类型收窄。两个过滤都可缺席。
///
/// 过滤条件走绑定参数而不是拼进 SQL：`root_id` 是调用方给的值，`kind` 由
/// [`ResourceNodeType::as_str`] 收敛成三个字面量之一。
pub fn search_scoped(
    conn: &mut Connection,
    q: &str,
    root_id: Option<&str>,
    kind: Option<ResourceNodeType>,
) -> Result<Vec<ResourceNode>, AppError> {
    let pattern = like_pattern(q);
    let sql = format!(
        "SELECT {COLUMNS_N} FROM nodes n \
         LEFT JOIN endpoint_details e ON e.node_id = n.id \
         WHERE (n.name LIKE ?1 ESCAPE '!' OR n.description LIKE ?1 ESCAPE '!' \
            OR (n.type = 'endpoint' AND e.url LIKE ?1 ESCAPE '!')) \
           AND (?2 IS NULL OR n.root_id = ?2) \
           AND (?3 IS NULL OR n.type = ?3) \
         ORDER BY n.root_id ASC, n.sort_order ASC, n.id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![pattern, root_id, kind.map(|k| k.as_str())],
        row_to_node,
    )?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(AppError::Sqlite)?);
    }
    Ok(out)
}

pub fn get(conn: &mut Connection, id: &str) -> Result<ResourceNode, AppError> {
    let sql = format!("SELECT {COLUMNS} FROM nodes WHERE id = ?1");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params![id])?;
    match rows.next()? {
        Some(row) => row_to_node(row).map_err(AppError::Sqlite),
        None => Err(AppError::NotFound(format!("node {id}"))),
    }
}

/// 一个节点所属的项目，一次查完。
/// `db::permissions` 里逐项目权限门的第一步，故每个会改动的 MCP 工具都会跑到它。
pub fn root_id_of(conn: &mut Connection, id: &str) -> Result<String, AppError> {
    conn.query_row(
        "SELECT root_id FROM nodes WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )
    .map_err(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => AppError::NotFound(format!("node {id}")),
        other => AppError::Sqlite(other),
    })
}

/// 某节点挂在哪个模块下，不在模块下则为 `None`。除模块本身外每个节点上方恰有一个模块，
/// 而 endpoint 配置的 base URL 正以该模块为键，故解析一个 endpoint 的 URL 要先问这个节点属于
/// 哪个模块。这是树上的问题而非该行自身的属性，故不像 `root_id` 那样反范式化。
///
/// `None` 是真实答案而非失败：该节点自身可能就是模块，或者根本不存在。向上遍历跳过节点自身，
/// 故模块不会被当成自己的答案。
pub fn module_id_of(conn: &mut Connection, id: &str) -> Result<Option<String>, AppError> {
    let found: Option<String> = conn
        .query_row(
            "WITH RECURSIVE up(id, parent_id, type) AS ( \
                 SELECT p.id, p.parent_id, p.type \
                 FROM nodes n JOIN nodes p ON p.id = n.parent_id \
                 WHERE n.id = ?1 \
                 UNION \
                 SELECT p.id, p.parent_id, p.type \
                 FROM nodes p JOIN up ON p.id = up.parent_id \
             ) \
             SELECT id FROM up WHERE type = 'module' LIMIT 1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found)
}

/// 节点的类型，或 `NotFound`。
pub fn type_of(conn: &mut Connection, id: &str) -> Result<ResourceNodeType, AppError> {
    let raw: String = conn
        .query_row("SELECT type FROM nodes WHERE id = ?1", params![id], |r| {
            r.get(0)
        })
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => AppError::NotFound(format!("node {id}")),
            other => AppError::Sqlite(other),
        })?;
    ResourceNodeType::parse(&raw).ok_or_else(|| {
        // CHECK 约束应当使这不可达；如实报出，好过把未知类型映射到某个随便的变体上。
        AppError::Db(format!("node {id} has unrecognised type {raw:?}"))
    })
}

/// `roots` 加上每个 root 的全部后代，BFS 序稳定。
/// 用 `UNION` 而非 `UNION ALL`，使数据中已存在的环终止遍历而不是永远绕圈。本函数之上
/// 没有人在写入时防环，故这里必须是那个能防的地方。
pub fn subtree_ids(conn: &mut Connection, roots: &[String]) -> Result<Vec<String>, AppError> {
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    let mut sql = String::from("WITH RECURSIVE sub(id) AS (");
    for (i, _) in roots.iter().enumerate() {
        if i > 0 {
            sql.push_str(" UNION ");
        }
        sql.push_str(&format!("SELECT id FROM nodes WHERE id = ?{}", i + 1));
    }
    sql.push_str(
        " UNION SELECT c.id FROM nodes c \
         JOIN sub ON c.parent_id = sub.id) \
         SELECT id FROM sub",
    );
    let mut stmt = conn.prepare(&sql)?;
    let ids: Vec<String> = stmt
        .query_map(rusqlite::params_from_iter(roots.iter()), |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}

/// 某个容器节点子树下的全部端点，按**树的显示顺序**排。顺序与界面渲染的那一套一致
/// （渲染侧见 `src/features/project-tree/tree-utils.ts` 的 `buildTree`）：
///
///   1. 容器**直接持有**的接口，按 `(sort_order, id)`；
///   2. 然后容器**直接持有**的子集合，按 `(sort_order, id)`，逐个递归——子集合自己的接口先出，
///      然后才是它的子集合。
///
/// 故这不是纯粹的深度优先前序：一个集合的接口全部出完，才轮到它的第一个子集合。
/// `root_id` 指向的节点不存在时返回空列表（不是错误）。
pub fn ordered_subtree_endpoints(
    conn: &mut Connection,
    root_id: &str,
) -> Result<Vec<ResourceNode>, AppError> {
    // 递归 CTE 取回整棵子树（含根自己）。用 `UNION` 而非 `UNION ALL`：数据里若已存在
    // 环，`UNION` 会终止遍历，而 `UNION ALL` 会永远绕圈——与 `subtree_ids` 同一处置。
    //
    // 排序在 Rust 侧做，不在 SQL 里：`sort_order` 是 `INTEGER NOT NULL` 而没有非负约束，
    // 把它拼成字符串路径再比大小，负数会排到正数前面去。
    let sql = "WITH RECURSIVE sub(id, root_id, parent_id, type, name, description, sort_order, \
                      created_at, updated_at) AS ( \
                   SELECT id, root_id, parent_id, type, name, description, sort_order, \
                          created_at, updated_at \
                   FROM nodes WHERE id = ?1 \
                   UNION \
                   SELECT n.id, n.root_id, n.parent_id, n.type, n.name, n.description, \
                          n.sort_order, n.created_at, n.updated_at \
                   FROM nodes n JOIN sub ON n.parent_id = sub.id \
               ) \
               SELECT id, root_id, parent_id, type, name, description, sort_order, \
                      created_at, updated_at FROM sub";
    let mut stmt = conn.prepare(sql)?;
    let nodes = stmt
        .query_map(params![root_id], row_to_node)?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    // 父 → 子。同一父下的兄弟按 `(sort_order, id)` 排，与 `list_by_root` 与
    // `list_children` 的 `ORDER BY sort_order ASC, id ASC` 一致。
    let mut children: HashMap<String, Vec<ResourceNode>> = HashMap::new();
    let mut root_node: Option<ResourceNode> = None;
    for node in nodes {
        if node.id == root_id {
            root_node = Some(node.clone());
        }
        if let Some(parent) = node.parent_id.clone() {
            children.entry(parent).or_default().push(node);
        }
    }
    for bucket in children.values_mut() {
        bucket.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    // 根自己是端点时没有子树可言，直接回答它自己。
    let Some(root) = root_node else {
        return Ok(Vec::new());
    };
    if root.kind == ResourceNodeType::Endpoint {
        return Ok(vec![root]);
    }

    let mut out: Vec<ResourceNode> = Vec::new();
    // 栈里放「待展开的容器」，第一个就是根自己——根自己直接持有的接口也要出。
    // `seen` 防环：父子关系由用户拖拽决定，数据里出现环时这里不能绕圈。
    let mut seen: HashSet<String> = HashSet::new();
    let mut stack: Vec<ResourceNode> = vec![root];
    while let Some(container) = stack.pop() {
        if !seen.insert(container.id.clone()) {
            continue;
        }
        // 本容器直接持有的接口先出。
        for child in children
            .get(&container.id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            if child.kind == ResourceNodeType::Endpoint {
                out.push(child.clone());
            }
        }
        // 再把它的子集合压栈（逆序压，弹出时才是正序）。
        push_containers(&mut stack, &children, &container.id);
    }
    Ok(out)
}

/// 把 `parent_id` 的子集合按 `(sort_order, id)` 的**逆序**压进栈——栈是后进先出，
/// 逆序压入才能让弹出时是正序。
fn push_containers(
    stack: &mut Vec<ResourceNode>,
    children: &HashMap<String, Vec<ResourceNode>>,
    parent_id: &str,
) {
    let Some(kids) = children.get(parent_id) else {
        return;
    };
    let mut containers: Vec<ResourceNode> = kids
        .iter()
        .filter(|k| k.kind == ResourceNodeType::Collection)
        .cloned()
        .collect();
    containers.reverse();
    stack.extend(containers);
}

/// 一个节点的直接子节点，按显示序排列。`kind` 可收窄到单一类型。非递归：要整棵子树，用
/// [`subtree_ids`] 配 [`list_by_root_and_type`]，或从根沿父回溯。
pub fn list_children(
    conn: &mut Connection,
    parent_id: &str,
    kind: Option<ResourceNodeType>,
) -> Result<Vec<ResourceNode>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, root_id, parent_id, type, name, description, sort_order, created_at, updated_at \
         FROM nodes WHERE parent_id = ?1 ORDER BY sort_order ASC, id ASC",
    )?;
    let rows = stmt
        .query_map(params![parent_id], row_to_node)?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    Ok(match kind {
        Some(k) => rows.into_iter().filter(|n| n.kind == k).collect(),
        None => rows,
    })
}

/// 跨全部项目按名字/描述/URL 搜索**接口**，并带上它所在的完整路径。
///
/// 只搜接口：动态变量的数据源只可能是一个接口，故选择器只需要这一类命中。路径是
/// 「项目 / 模块 / 集合…」，用户在一个很大的工作区里找一条接口时需要知道它在谁底下。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub node: ResourceNode,
    /// 从项目到直接父节点的名字，自上而下。
    pub path: Vec<String>,
}

/// 一次向上溯源最多取多少层祖先。数据里的环会让无上限的递归永远转下去。
const MAX_ANCESTOR_DEPTH: usize = 64;

/// 搜索接口并返回它们的路径。最多返回 `limit` 条。
pub fn search_paths(
    conn: &mut Connection,
    q: &str,
    limit: usize,
) -> Result<Vec<SearchHit>, AppError> {
    let pattern = like_pattern(q);
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS_N}, pr.name FROM nodes n \
         LEFT JOIN endpoint_details e ON e.node_id = n.id \
         LEFT JOIN projects pr ON pr.id = n.root_id \
         WHERE n.type = 'endpoint' \
           AND (n.name LIKE ?1 ESCAPE '!' OR n.description LIKE ?1 ESCAPE '!' OR e.url LIKE ?1 ESCAPE '!') \
         ORDER BY n.root_id ASC, n.sort_order ASC, n.id ASC \
         LIMIT {}",
        limit.clamp(1, 200)
    ))?;
    let hits = stmt
        .query_map(params![pattern], |row| {
            let node = row_to_node(row)?;
            let project_name: Option<String> = row.get(9)?;
            Ok((node, project_name))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    if hits.is_empty() {
        return Ok(Vec::new());
    }

    // 一条递归查询取齐所有命中的祖先链：逐条向上查是 N+1，且逐级的失败被丢掉时路径只会
    // 静默变短。`depth` 从直接父节点起算，`ORDER BY depth DESC` 即自上而下。
    let placeholders = (2..hits.len() + 2)
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut chain_stmt = conn.prepare(&format!(
        "WITH RECURSIVE chain(node_id, ancestor_id, depth) AS ( \
             SELECT n.id, n.parent_id, 0 FROM nodes n WHERE n.id IN ({placeholders}) \
             UNION ALL \
             SELECT c.node_id, p.parent_id, c.depth + 1 FROM chain c \
               JOIN nodes p ON p.id = c.ancestor_id \
              WHERE c.depth + 1 < {MAX_ANCESTOR_DEPTH} \
         ) \
         SELECT c.node_id, a.name FROM chain c JOIN nodes a ON a.id = c.ancestor_id \
         ORDER BY c.node_id ASC, c.depth DESC"
    ))?;
    let mut binds: Vec<rusqlite::types::Value> = Vec::with_capacity(hits.len() + 1);
    binds.push(pattern.into());
    for (node, _) in &hits {
        binds.push(node.id.clone().into());
    }
    let mut chains: HashMap<String, Vec<String>> = HashMap::new();
    let rows = chain_stmt.query_map(rusqlite::params_from_iter(binds.iter()), |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (node_id, name) = row?;
        chains.entry(node_id).or_default().push(name);
    }
    drop(chain_stmt);

    let mut out = Vec::with_capacity(hits.len());
    for (node, project_name) in hits {
        let mut path = Vec::with_capacity(1);
        if let Some(name) = project_name {
            path.push(name);
        }
        path.extend(chains.remove(&node.id).unwrap_or_default());
        out.push(SearchHit { node, path });
    }
    Ok(out)
}

pub(crate) fn row_to_node(row: &Row<'_>) -> Result<ResourceNode, rusqlite::Error> {
    let type_str: String = row.get(3)?;
    let kind = ResourceNodeType::parse(&type_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(super::super::JsonColError(format!(
                "type: unrecognised node type {type_str:?}"
            ))),
        )
    })?;
    Ok(ResourceNode {
        id: row.get(0)?,
        root_id: row.get(1)?,
        parent_id: row.get(2)?,
        kind,
        name: row.get(4)?,
        description: row.get(5)?,
        sort_order: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}
