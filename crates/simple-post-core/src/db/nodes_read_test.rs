// 读：列表、单行查找、向上溯源、子树闭包、搜索与复制。

use super::nodes_fixtures::*;
use super::*;
use crate::db;
use crate::domain::{NodeDefaultsPatch, ResourceNodeType};
use crate::error::AppError;

#[test]
fn list_by_root_returns_only_that_projects_tree() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &module("p2", "m2", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);

    let got = db::with_conn(&pool, |c| list_by_root(c, "p1")).unwrap();
    let mut ids: Vec<&str> = got.iter().map(|n| n.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, vec!["c1", "m1"], "p2's module must not leak into p1");
}

#[test]
fn list_by_root_orders_siblings_by_sort_order() {
    // 这次读是扁平的而非分层的：`sort_order` 以父划定作用域，故一个模块与它的第一个
    // collection 都可以坐在 0 上，树形状由调用方按 parent_id 分桶重建。
    // 必须成立的是：兄弟节点按显示序回来。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "third", "m1", 2), None);
    put(&pool, &collection("p1", "first", "m1", 0), None);
    put(&pool, &collection("p1", "second", "m1", 1), None);

    let got = db::with_conn(&pool, |c| {
        list_by_root_and_type(c, "p1", ResourceNodeType::Collection)
    })
    .unwrap();
    let ids: Vec<&str> = got.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, vec!["first", "second", "third"]);
}

#[test]
fn list_by_root_and_type_filters() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    let (e, d) = endpoint("p1", "e1", "c1", 0);
    put(&pool, &e, Some(&d));

    let endpoints = db::with_conn(&pool, |c| {
        list_by_root_and_type(c, "p1", ResourceNodeType::Endpoint)
    })
    .unwrap();
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].id, "e1");

    let modules = db::with_conn(&pool, |c| {
        list_by_root_and_type(c, "p1", ResourceNodeType::Module)
    })
    .unwrap();
    assert_eq!(modules.len(), 1);
}

#[test]
fn root_id_of_is_one_lookup_for_every_type() {
    // 同一个答案，一次主键命中。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    let (e, d) = endpoint("p1", "e1", "c1", 0);
    put(&pool, &e, Some(&d));

    for id in ["m1", "c1", "e1"] {
        assert_eq!(
            db::with_conn(&pool, |c| root_id_of(c, id)).unwrap(),
            "p1",
            "root_id_of({id})"
        );
    }
    let err = db::with_conn(&pool, |c| root_id_of(c, "nope")).unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)), "got {err:?}");
}

#[test]
fn module_id_of_walks_up_to_the_owning_module() {
    // 值层是 `moduleBaseUrls[module]`，故这次查找决定一个 endpoint 取哪一格的地址
    // ——嵌套的 endpoint 必须穿过中间那个 collection 抵达它的模块。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &module("p1", "m2", 1), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    put(&pool, &collection("p1", "c2", "m1", 1), None);
    let (e, d) = endpoint("p1", "e1", "c2", 0);
    put(&pool, &e, Some(&d));
    // 直接挂在模块下、中间没有 collection 的 endpoint。
    let (direct, direct_detail) = endpoint("p1", "e2", "m2", 0);
    put(&pool, &direct, Some(&direct_detail));

    for (id, expected) in [("c1", "m1"), ("c2", "m1"), ("e1", "m1"), ("e2", "m2")] {
        let found = db::with_conn(&pool, |c| module_id_of(c, id)).unwrap();
        assert_eq!(found.as_deref(), Some(expected), "module_id_of({id})");
    }
}

#[test]
fn module_id_of_is_none_for_a_module_or_an_unknown_node() {
    // 两者都表示「这上面没有模块」，且都解析不到 base URL——但它们是不同的状态，故都不是错误。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    assert_eq!(
        db::with_conn(&pool, |c| module_id_of(c, "m1")).unwrap(),
        None,
        "a module is not under a module"
    );
    assert_eq!(
        db::with_conn(&pool, |c| module_id_of(c, "nope")).unwrap(),
        None
    );
}

#[test]
fn module_id_of_follows_an_endpoint_that_was_dragged_to_another_module() {
    // 地址住在 (环境 × 模块) 那一格里，故端点被拖到别的模块下时，它解析的那一格跟着
    // 端点走，而这次查找就是在测那个。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &module("p1", "m2", 1), None);
    let (e, d) = endpoint("p1", "e1", "m1", 0);
    put(&pool, &e, Some(&d));

    db::with_tx(&pool, |c| move_many(c, &["e1".to_string()], Some("m2"), 0)).unwrap();
    let found = db::with_conn(&pool, |c| module_id_of(c, "e1")).unwrap();
    assert_eq!(found.as_deref(), Some("m2"));
}

#[test]
fn module_id_of_terminates_on_a_cyclic_parent_chain() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    put(&pool, &collection("p1", "c2", "c1", 0), None);
    // 损坏的库或直接 SQL 才可能造出环；UNION 去重保证查询终止。
    db::with_conn(&pool, |c| {
        c.execute("UPDATE nodes SET parent_id = 'c2' WHERE id = 'c1'", [])
            .map_err(AppError::Sqlite)?;
        c.execute("UPDATE nodes SET parent_id = 'c1' WHERE id = 'c2'", [])
            .map_err(AppError::Sqlite)?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        db::with_conn(&pool, |c| module_id_of(c, "c1")).unwrap(),
        None
    );
}

#[test]
fn subtree_ids_walks_the_whole_closure() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    put(&pool, &collection("p1", "c2", "c1", 0), None);
    put(&pool, &collection("p1", "c3", "c2", 0), None);
    put(&pool, &collection("p1", "other", "m1", 1), None);

    let got = db::with_conn(&pool, |c| subtree_ids(c, &["c1".to_string()])).unwrap();
    let mut got = got;
    got.sort();
    assert_eq!(got, vec!["c1", "c2", "c3"]);
}

// 搜索与复制。两者都是取代 `/api/endpoints/search` 与
// `/api/endpoints/:id/duplicate` 的读路径所需要的。

#[test]
fn search_matches_node_name() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m_auth", 0), None);
    put(&pool, &collection("p1", "c_login", "m_auth", 0), None);

    let got = db::with_conn(&pool, |c| search(c, "login")).unwrap();
    let ids: Vec<&str> = got.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, vec!["c_login"]);
}

#[test]
fn search_reaches_into_endpoint_url() {
    // `url` 存在 endpoint_details，搜索必须关联表而非只查 nodes。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    let (mut e, d) = endpoint("p1", "e1", "c1", 0);
    e.name = "Fetch one".into();
    let mut d = d;
    d.url = "/users/:id/profile".into();
    put(&pool, &e, Some(&d));

    let got = db::with_conn(&pool, |c| search(c, "profile")).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, "e1");
}

#[test]
fn search_does_not_match_a_null_url_on_a_non_endpoint() {
    // 若无 `n.type = 'endpoint'` 守卫，模块与集合会因自身的 NULL url 列匹配到 LIKE。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    assert!(db::with_conn(&pool, |c| search(c, "e")).unwrap().is_empty());
}

#[test]
fn search_treats_like_wildcards_as_literal_text() {
    // 搜索词里的 `%` 与 `_` 按字面量匹配：当通配符用时，搜 `50%` 会命中整个库，
    // 搜 `a_c` 会命中 `abc`。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    let (e, d) = endpoint("p1", "e1", "c1", 0);
    put(&pool, &e, Some(&d));

    let got = db::with_conn(&pool, |c| search(c, "%")).unwrap();
    assert!(got.is_empty(), "% must not match every node: {got:?}");

    let got = db::with_conn(&pool, |c| search(c, "e_")).unwrap();
    assert!(got.is_empty(), "_ must not match one character: {got:?}");

    let got = db::with_conn(&pool, |c| search(c, "e1")).unwrap();
    assert_eq!(got.len(), 1, "a plain term still matches: {got:?}");
}

#[test]
fn search_paths_treats_like_wildcards_as_literal_text() {
    // 动态变量的数据源选择器走的是这条搜索路径，故它也得按字面量匹配。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    let (e, d) = endpoint("p1", "e1", "c1", 0);
    put(&pool, &e, Some(&d));

    let got = db::with_conn(&pool, |c| search_paths(c, "%", 10)).unwrap();
    assert!(got.is_empty(), "% must not match every endpoint: {got:?}");

    let got = db::with_conn(&pool, |c| search_paths(c, "e1", 10)).unwrap();
    assert_eq!(got.len(), 1, "a plain term still matches: {got:?}");
}

#[test]
fn duplicate_copies_the_endpoint_and_its_configuration() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    let (mut e, d) = endpoint("p1", "e1", "c1", 0);
    e.name = "Fetch one".into();
    let mut d = d;
    d.url = "/users".into();
    d.tags = vec!["a".into()];
    put(&pool, &e, Some(&d));
    // 原件停用了上级的某条 Header 与继承鉴权；副本必须沿用，否则它会重新应用上级配置。
    db::with_tx(&pool, |c| {
        set_defaults(
            c,
            "e1",
            NodeDefaultsPatch {
                disabled_headers: Some(vec!["h1".into(), "h2".into()]),
                auth_inherit_disabled: Some(true),
                ..Default::default()
            },
        )
    })
    .unwrap();

    let copy = db::with_tx(&pool, |c| duplicate(c, "e1", None)).unwrap();
    assert_ne!(copy.id, "e1", "a copy needs its own id");
    assert_eq!(copy.parent_id.as_deref(), Some("c1"), "same parent");
    assert_eq!(copy.name, "Fetch one (副本)");
    assert_eq!(
        copy.sort_order,
        e.sort_order + 1,
        "the copy lands next to the original, not at the tail"
    );

    let detail = db::with_conn(&pool, |c| crate::db::endpoint_details::get(c, &copy.id)).unwrap();
    assert_eq!(detail.node_id, copy.id);
    assert_eq!(detail.url, "/users");
    assert_eq!(detail.tags, vec!["a".to_string()]);

    let defaults = db::with_conn(&pool, |c| get_defaults(c, &copy.id)).unwrap();
    assert_eq!(defaults.node_id, copy.id);
    assert_eq!(defaults.disabled_headers, vec!["h1", "h2"]);
    assert!(defaults.auth_inherit_disabled);
}

#[test]
fn duplicate_refuses_a_non_endpoint() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    for id in ["m1", "c1"] {
        let err = db::with_tx(&pool, |c| duplicate(c, id, None)).unwrap_err();
        assert!(matches!(err, AppError::Validation(_)), "{id}: {err:?}");
    }
}

#[test]
fn duplicate_adopts_the_id_the_caller_chose() {
    // SPA 乐观复制并在调用返回前以此 id 重命名，故直接采纳 `new_id`，由 `create` 拒绝冲突。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    let (e, d) = endpoint("p1", "e1", "c1", 0);
    put(&pool, &e, Some(&d));

    let copy = db::with_tx(&pool, |c| duplicate(c, "e1", Some("picked-here"))).unwrap();
    assert_eq!(copy.id, "picked-here", "the caller's id is the row's id");
    assert_eq!(
        copy.name, "e1 (副本)",
        "the suffix is the UI's, not an English one"
    );

    // detail 行必须跟随相同 id，否则端点无法在界面打开。
    let detail = db::with_conn(&pool, |c| {
        crate::db::endpoint_details::get(c, "picked-here")
    })
    .unwrap();
    assert_eq!(detail.node_id, "picked-here");
    assert_eq!(
        db::with_conn(&pool, |c| get(c, "picked-here")).unwrap().id,
        "picked-here"
    );
}

#[test]
fn a_duplicate_lands_right_after_the_original() {
    // 副本紧跟原件：排在原件之后的兄弟整体后移一位，副本才有自己的位置。
    // 不移位的话副本与那个兄弟共用同一个 `sort_order`，读侧按 `(sort_order, id)`
    // 排序，兄弟排在副本前面，副本就落到了它后面。
    //
    // 兄弟的 id 刻意比副本的 id 小（`e2` 对 `e9-copy`）：排序的第二关键字是 id，
    // 故两个节点重号时谁在前由 id 决定。用例要能抓住「副本被挤到兄弟后面」，
    // 就得让兄弟的 id 排在副本前面。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    let (e, d) = endpoint("p1", "e9", "c1", 0);
    put(&pool, &e, Some(&d));
    let (e2, d2) = endpoint("p1", "e2", "c1", 1);
    put(&pool, &e2, Some(&d2));

    db::with_tx(&pool, |c| duplicate(c, "e9", Some("e9-copy"))).unwrap();

    let ids: Vec<String> = db::with_conn(&pool, |c| {
        list_by_root_and_type(c, "p1", ResourceNodeType::Endpoint)
    })
    .unwrap()
    .iter()
    .map(|n| n.id.clone())
    .collect();
    assert_eq!(ids, vec!["e9", "e9-copy", "e2"]);
}

#[test]
fn a_duplicate_lands_right_after_the_original_even_when_a_sibling_shares_its_sort_order() {
    // 同 `sort_order` 的兄弟读侧按 id 决胜。副本要落在原件**后面**，故那个同序的兄弟
    // 也得排在副本后面。旧做法「把排在原件之后的兄弟加一」漏掉了同序的兄弟（它不在
    // 「之后」里），副本就落到了它后面。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    let (e, d) = endpoint("p1", "e1", "c1", 0);
    put(&pool, &e, Some(&d));
    // 同序，且 id 比副本小。
    let (e2, d2) = endpoint("p1", "e2", "c1", 0);
    put(&pool, &e2, Some(&d2));

    db::with_tx(&pool, |c| duplicate(c, "e1", Some("e1-copy"))).unwrap();

    let ids: Vec<String> = db::with_conn(&pool, |c| {
        list_by_root_and_type(c, "p1", ResourceNodeType::Endpoint)
    })
    .unwrap()
    .iter()
    .map(|n| n.id.clone())
    .collect();
    assert_eq!(ids, vec!["e1", "e1-copy", "e2"]);
}

#[test]
fn a_duplicate_does_not_overflow_a_sibling_that_sits_at_the_integer_limit() {
    // 兄弟的 `sort_order` 已经是 `i64::MAX` 时，「加一」在 SQLite 里溢出成 REAL，
    // 而这一列读出来是 `i64`——那一行就读不出来了。压平重排没有这个问题。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    let (e, d) = endpoint("p1", "e1", "c1", 0);
    put(&pool, &e, Some(&d));
    let (e2, d2) = endpoint("p1", "e2", "c1", i64::MAX);
    put(&pool, &e2, Some(&d2));

    db::with_tx(&pool, |c| duplicate(c, "e1", Some("e1-copy"))).unwrap();

    let rows = db::with_conn(&pool, |c| {
        list_by_root_and_type(c, "p1", ResourceNodeType::Endpoint)
    })
    .unwrap();
    let ids: Vec<&str> = rows.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, vec!["e1", "e1-copy", "e2"]);
    // 槽位压成连续的 `0..N`，那一行读得出来。
    let e2 = rows.iter().find(|n| n.id == "e2").expect("e2 还在");
    assert_eq!(e2.sort_order, 2, "got {}", e2.sort_order);
}

// ---------------------------------------------------------------------------
// 共享样本：集合子树的端点清单与顺序
// ---------------------------------------------------------------------------
//
// 顺序规则由一份 JSON 钉住，TS 侧（应用内批量运行的 `collect`）读同一份文件。
// 两侧各写一遍遍历，故只有一份共享样本才能钉住它们没分叉。

/// 共享样本。放在仓库根的 `fixtures/` 下，TS 侧读同一份文件。
const COLLECTION_ORDER_FIXTURE: &str =
    include_str!("../../../../fixtures/collection-order-parity.json");

/// `deny_unknown_fields` 与 `rename_all` 一起上：前者把「键名对不上」从静默忽略变成
/// 响亮失败——serde 默认会忽略结构体里没有的键，于是样本里改了字段名而读取器没跟上时，
/// 那条断言会一条都没跑到却一直是绿的。
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CollectionOrderFixture {
    #[serde(rename = "$comment")]
    _comment: Option<String>,
    cases: Vec<CollectionOrderCase>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CollectionOrderCase {
    name: String,
    root: String,
    nodes: Vec<CollectionOrderNode>,
    expected: Vec<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CollectionOrderNode {
    id: String,
    root_id: String,
    parent_id: Option<String>,
    kind: String,
    name: String,
    sort_order: i64,
}

#[test]
fn ordered_subtree_endpoints_matches_the_shared_sample() {
    let fixture: CollectionOrderFixture = serde_json::from_str(COLLECTION_ORDER_FIXTURE)
        .expect("fixtures/collection-order-parity.json must parse");
    assert_eq!(
        fixture.cases.len(),
        8,
        "the shared sample must hold exactly 8 cases — a count change means the fixture moved, and both readers must follow"
    );
    for case in &fixture.cases {
        let (pool, _dir) = fresh_pool();
        seed_collection_order_case(&pool, case);
        let got = db::with_conn(&pool, |c| ordered_subtree_endpoints(c, &case.root))
            .unwrap_or_else(|e| panic!("case {:?}: {e}", case.name));
        let ids: Vec<&str> = got.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, case.expected, "case: {}", case.name);
    }
}

/// 把样本里的一棵树写进一个临时库。
///
/// 节点按「父先于子」插入：`nodes.parent_id` 是自引用外键，父不存在时插入会被拒。
fn seed_collection_order_case(pool: &db::DbPool, case: &CollectionOrderCase) {
    // 样本里用到的每个项目都要有一行，否则外键拒绝。
    let mut roots: Vec<&str> = case.nodes.iter().map(|n| n.root_id.as_str()).collect();
    roots.sort_unstable();
    roots.dedup();
    for root in roots {
        let exists = db::with_conn(pool, |c| Ok(db::projects::get(c, root).is_ok())).unwrap();
        if exists {
            continue;
        }
        db::with_tx(pool, |c| {
            db::projects::create(
                c,
                &crate::domain::Project {
                    id: root.into(),
                    name: root.into(),
                    description: None,
                    color: "#000000".into(),
                    created_at: 1,
                    updated_at: 1,
                },
            )
        })
        .unwrap();
    }

    let mut pending: Vec<&CollectionOrderNode> = case.nodes.iter().collect();
    let mut inserted: std::collections::HashSet<String> = std::collections::HashSet::new();
    while !pending.is_empty() {
        let mut rest: Vec<&CollectionOrderNode> = Vec::new();
        let mut progressed = false;
        for node in pending {
            let ready = node
                .parent_id
                .as_deref()
                .is_none_or(|parent| inserted.contains(parent));
            if !ready {
                rest.push(node);
                continue;
            }
            let kind = ResourceNodeType::parse(&node.kind)
                .unwrap_or_else(|| panic!("unknown node kind {:?}", node.kind));
            let resource = crate::domain::ResourceNode {
                id: node.id.clone(),
                root_id: node.root_id.clone(),
                parent_id: node.parent_id.clone(),
                kind,
                name: node.name.clone(),
                description: None,
                sort_order: node.sort_order,
                created_at: 1,
                updated_at: 1,
            };
            let detail_row = match kind {
                ResourceNodeType::Endpoint => Some(detail(&node.id)),
                _ => None,
            };
            put(pool, &resource, detail_row.as_ref());
            inserted.insert(node.id.clone());
            progressed = true;
        }
        assert!(
            progressed,
            "case {:?} has a node whose parent is not in the sample",
            case.name
        );
        pending = rest;
    }
}

#[test]
fn search_scoped_filters_by_project_and_kind() {
    // 两个项目各有同名节点：不带过滤时两边的都在，带上 root_id 或 kind 时只留对应的那批。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &module("p2", "m2", 0), None);
    // 节点 id 全库唯一，故同名不同 id：搜的是 `name`。
    let mut first = collection("p1", "c1", "m1", 0);
    first.name = "shared".into();
    put(&pool, &first, None);
    let mut second = collection("p2", "c2", "m2", 0);
    second.name = "shared".into();
    put(&pool, &second, None);

    let all = db::with_conn(&pool, |c| search(c, "shared")).unwrap();
    assert_eq!(all.len(), 2, "两个项目里的同名节点都命中：{all:?}");
    assert_eq!(all[0].root_id, "p1", "顺序仍按 root_id 升序");
    assert_eq!(all[1].root_id, "p2");

    let only_p2 = db::with_conn(&pool, |c| search_scoped(c, "shared", Some("p2"), None)).unwrap();
    let ids: Vec<&str> = only_p2.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, vec!["c2"]);
    assert_eq!(only_p2[0].root_id, "p2");

    let only_modules = db::with_conn(&pool, |c| {
        search_scoped(c, "shared", None, Some(ResourceNodeType::Module))
    })
    .unwrap();
    assert!(only_modules.is_empty(), "命中里没有模块：{only_modules:?}");

    let only_collections = db::with_conn(&pool, |c| {
        search_scoped(c, "shared", None, Some(ResourceNodeType::Collection))
    })
    .unwrap();
    assert_eq!(only_collections.len(), 2);
}

#[test]
fn search_paths_returns_every_ancestor_top_down() {
    // 路径是「项目 / 模块 / 集合…」：一次递归查询取齐祖先链，顺序自上而下。
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    put(&pool, &collection("p1", "c2", "c1", 0), None);
    let (e, d) = endpoint("p1", "e1", "c2", 0);
    put(&pool, &e, Some(&d));

    let hits = db::with_conn(&pool, |c| search_paths(c, "e1", 10)).unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].path, vec!["First", "m1", "c1", "c2"]);
}
