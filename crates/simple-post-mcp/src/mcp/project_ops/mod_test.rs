use super::*;
use crate::mcp::AppState;
use simple_post_core::error::AppError;
use simple_post_core::permissions::Permission;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

/// 每次调用自增，用来在同毫秒内构造多个 state() 时区分临时目录
/// （cargo 默认并行跑测试）。
static STATE_COUNTER: AtomicU32 = AtomicU32::new(0);

fn state() -> std::sync::Arc<AppState> {
    let id = STATE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "simple-post-mcp-project-ops-test-{}-{}-{}",
        std::process::id(),
        simple_post_core::domain::now_ms(),
        id
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::sync::Arc::new(crate::mcp::AppState {
        pool: simple_post_core::db::init(&dir).unwrap(),
        started_at: Instant::now(),
    })
}

#[tokio::test]
async fn project_create_rejects_empty_name() {
    let res = project::tool_project_create(&state(), serde_json::json!({ "name": "  " })).await;
    assert!(matches!(res, Err(AppError::Validation(_))));
}

#[tokio::test]
async fn module_move_preserves_collections_and_endpoints() {
    // 回归网，防一次真实的数据丢失。`module_move` 一度是「删掉重建」，
    // 而 `collections.module_id` / `endpoints.collection_id` 都是 `ON DELETE CASCADE`，
    // 搬一个**有内容**的模块会连带悄悄销毁它下面所有集合、以及那些集合下的所有端点。
    // 改用一次真实的 `project_id` UPDATE 就不再有这个后果。
    use simple_post_core::db::{endpoint_details, nodes, permissions, projects};
    use simple_post_core::domain::{
        EndpointDetail, Project, RequestBody, ResourceNode, ResourceNodeType,
    };
    use simple_post_core::permissions::Permission;

    let st = state();

    /// `Project` 没有 `Default`（每个字段都有意义），所以手工造这次移动所需的
    /// 两行最小数据。
    fn mk() -> Project {
        Project {
            id: String::new(),
            name: String::new(),
            description: None,
            color: String::new(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn node(root: &str, id: &str, kind: ResourceNodeType, parent: Option<&str>) -> ResourceNode {
        ResourceNode {
            id: id.into(),
            root_id: root.into(),
            parent_id: parent.map(String::from),
            kind,
            name: "n".into(),
            description: None,
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    simple_post_core::db::with_tx(&st.pool, |c| {
        projects::create(
            c,
            &Project {
                id: "p_move_a".into(),
                name: "A".into(),
                ..mk()
            },
        )?;
        projects::create(
            c,
            &Project {
                id: "p_move_b".into(),
                name: "B".into(),
                ..mk()
            },
        )?;
        nodes::create(
            c,
            &ResourceNode {
                sort_order: 0,
                ..node("p_move_a", "m_move", ResourceNodeType::Module, None)
            },
            None,
        )?;
        // 在源项目里留一个同胞，好让测试看清搬走之后空出来的位置。
        nodes::create(
            c,
            &ResourceNode {
                sort_order: 1,
                ..node("p_move_a", "m_stays", ResourceNodeType::Module, None)
            },
            None,
        )?;
        // 目标项目里先放两个模块，这样请求的插入位置才有意义，而不是被夹到一个空列表上。
        for (id, order) in [("m_b0", 0), ("m_b1", 1)] {
            nodes::create(
                c,
                &ResourceNode {
                    sort_order: order,
                    ..node("p_move_b", id, ResourceNodeType::Module, None)
                },
                None,
            )?;
        }
        nodes::create(
            c,
            &node(
                "p_move_a",
                "c_move",
                ResourceNodeType::Collection,
                Some("m_move"),
            ),
            None,
        )?;
        nodes::create(
            c,
            &node(
                "p_move_a",
                "e_move",
                ResourceNodeType::Endpoint,
                Some("c_move"),
            ),
            Some(&EndpointDetail {
                node_id: "e_move".into(),
                method: simple_post_core::domain::HttpMethod::Get,
                url: "/x".into(),
                base_url_override: None,
                params: vec![],
                path_params: vec![],
                headers: vec![],
                body: RequestBody::default(),
                auth: Default::default(),
                docs: None,
                notes: None,
                tags: vec![],
                pre_request_script: None,
                test_script: None,
                tls: None,
                responses: vec![],
                protocol: Default::default(),
                graphql: None,
            }),
        )?;
        // 按项目的那扇门默认 `read_call`，低于移动要求的 `full`。必须在项目行存在
        // 之后才设 —— `agent_permissions.project_id` 是指向 projects 的外键。
        // 移动要两边都过门，故源项目也得给 `full`。
        permissions::set(c, "p_move_a", Permission::Full)?;
        permissions::set(c, "p_move_b", Permission::Full)?;
        Ok(())
    })
    .unwrap();

    // 把它移到目标项目模块列表的中间。
    module::tool_module_move(
        &st,
        serde_json::json!({
            "module_id": "m_move",
            "new_project_id": "p_move_b",
            "new_sort_order": 1
        }),
    )
    .await
    .expect("module_move should succeed");

    // 模块保留了 id，且现在归属目标项目。
    let after = simple_post_core::db::with_conn(&st.pool, |c| nodes::get(c, "m_move"))
        .expect("module must still exist under its original id");
    assert_eq!(after.root_id, "p_move_b");
    assert_eq!(after.sort_order, 1);

    // 两个项目的顶层排序都保持连续：目标侧在插入处合拢，被离开的那个项目里也不会在
    // 模块原先的位置留下空洞。
    let top_level = |root: &str| {
        simple_post_core::db::with_conn(&st.pool, |c| {
            simple_post_core::db::nodes::list_by_root_and_type(c, root, ResourceNodeType::Module)
        })
        .unwrap()
        .into_iter()
        .map(|n| (n.id, n.sort_order))
        .collect::<Vec<_>>()
    };
    assert_eq!(
        top_level("p_move_b"),
        vec![("m_b0".into(), 0), ("m_move".into(), 1), ("m_b1".into(), 2)],
        "the destination's modules must close around the inserted one"
    );
    assert_eq!(
        top_level("p_move_a"),
        vec![("m_stays".into(), 0)],
        "the project being left must not keep a gap in its sort_order"
    );

    // 关键：子行在移动中存活，且它们的 `root_id` 跟着一起重新推导。只更新模块行
    // ——`root_id` 布局之前的版本只能这么表达——会把整棵子树归到旧项目名下，让
    // `list_by_root` 看不见。
    let c_after = simple_post_core::db::with_conn(&st.pool, |c| nodes::get(c, "c_move"))
        .expect("collection must survive the module move");
    assert_eq!(c_after.parent_id.as_deref(), Some("m_move"));
    assert_eq!(c_after.root_id, "p_move_b");

    let e_after = simple_post_core::db::with_conn(&st.pool, |c| nodes::get(c, "e_move"))
        .expect("endpoint must survive the module move");
    assert_eq!(e_after.parent_id.as_deref(), Some("c_move"));
    assert_eq!(e_after.root_id, "p_move_b");

    // 端点的请求配置现在另存一张表，必须跟着一起搬过去。
    let detail = simple_post_core::db::with_conn(&st.pool, |c| endpoint_details::get(c, "e_move"))
        .expect("endpoint detail must survive the module move");
    assert_eq!(detail.url, "/x");
}

#[tokio::test]
async fn endpoint_create_rejects_empty_url() {
    let res = endpoint::tool_endpoint_create(
        &state(),
        serde_json::json!({
            "collection_id": "c1",
            "name": "n",
            "method": "GET",
            "url": ""
        }),
    )
    .await;
    assert!(matches!(res, Err(AppError::Validation(_))));
}

#[tokio::test]
async fn endpoint_create_accepts_a_module_parent() {
    // 一个不需要自己集合的端点。约束矩阵之所以给端点列出两种父类型，正是为了不必先
    // 造一个用完即弃的集合；而 MCP 工具要能建出与 UI 一样的树，所以 `module_id` 与
    // `collection_id` 一样被接受。
    use simple_post_core::db::{endpoint_details, nodes, permissions, projects};
    use simple_post_core::domain::{Project, ResourceNode, ResourceNodeType};
    use simple_post_core::permissions::Permission;

    let st = state();

    fn mk() -> Project {
        Project {
            id: String::new(),
            name: String::new(),
            description: None,
            color: String::new(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn node(root: &str, id: &str, kind: ResourceNodeType, parent: Option<&str>) -> ResourceNode {
        ResourceNode {
            id: id.into(),
            root_id: root.into(),
            parent_id: parent.map(String::from),
            kind,
            name: "n".into(),
            description: None,
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    simple_post_core::db::with_tx(&st.pool, |c| {
        projects::create(
            c,
            &Project {
                id: "p_ep".into(),
                name: "P".into(),
                ..mk()
            },
        )?;
        nodes::create(
            c,
            &node("p_ep", "m_ep", ResourceNodeType::Module, None),
            None,
        )?;
        // 按项目的那扇门默认 `read_call`，低于创建要求的 `full`。
        permissions::set(c, "p_ep", Permission::Full)?;
        Ok(())
    })
    .unwrap();

    let res = endpoint::tool_endpoint_create(
        &st,
        serde_json::json!({
            "module_id": "m_ep",
            "name": "root endpoint",
            "method": "GET",
            "url": "/x"
        }),
    )
    .await
    .expect("creating an endpoint under a module must succeed");

    let crate::mcp::CallToolContent::Text { text } = &res.content[0];
    let created: serde_json::Value = serde_json::from_str(text).expect("json result");
    // `EndpointResource` 把 node 摊平，所以它的字段与 `detail` 平级。
    assert_eq!(created["kind"], "endpoint");
    assert_eq!(created["parentId"], "m_ep");
    assert_eq!(created["rootId"], "p_ep");

    // detail 行必须与 node 一起落库，否则树上会留一行打不开的东西。
    let id = created["id"].as_str().expect("node id").to_string();
    assert_eq!(
        simple_post_core::db::with_conn(&st.pool, |c| endpoint_details::get(c, &id))
            .expect("detail row")
            .url,
        "/x"
    );
}

#[tokio::test]
async fn endpoint_create_requires_some_parent() {
    // 两个父 id 都没给：没有父级的端点不构成一棵树，所以这是输入错误 —— 不是权限
    // 拒绝。
    let res = endpoint::tool_endpoint_create(
        &state(),
        serde_json::json!({
            "name": "n",
            "method": "GET",
            "url": "/x"
        }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::Validation(_))),
        "expected Validation rejection, got {res:?}"
    );
}

#[tokio::test]
async fn endpoint_create_rejects_unknown_method_gracefully() {
    // method 为空是畸形 HTTP —— 应当报 `Validation` 错误（LLM / UI 拿到
    // `is_error=true` 文本），而不是 panic 或把垃圾写进库。`PROPFIND` /
    // `FROBNICATE` 这类自定义形状的动词仍会以 `HttpMethod::Custom` 放行。
    let res = endpoint::tool_endpoint_create(
        &state(),
        serde_json::json!({
            "collection_id": "c1",
            "name": "n",
            "method": "",
            "url": "/x"
        }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::Validation(_))),
        "expected Validation rejection, got {res:?}"
    );
}

/// `parse_body_mode` 住在 `endpoint.rs`（只被 `endpoint_create` 用）。
/// 经由 `endpoint` 子模块的可见性来测 —— 其实它是文件私有的，所以用一个测试专用的薄
/// 包装重新暴露出来。
#[test]
fn parse_body_mode_known_values() {
    // 经 `super::endpoint::__test_parse_body_mode`（下方定义的仅测试再导出）访问该
    // 辅助函数，免得为了测试把 `parse_body_mode` 提成 `pub(super)` 给生产代码看。
    assert!(super::endpoint::__test_parse_body_mode("json").is_ok());
    assert!(super::endpoint::__test_parse_body_mode("form").is_ok());
    assert!(super::endpoint::__test_parse_body_mode("raw").is_ok());
    assert!(super::endpoint::__test_parse_body_mode("multipart").is_ok());
    assert!(super::endpoint::__test_parse_body_mode("none").is_ok());
    assert!(super::endpoint::__test_parse_body_mode("wat").is_err());
}

#[test]
fn build_auth_handles_each_kind() {
    let none = super::endpoint::__test_build_auth(Some("none"), None).unwrap();
    assert_eq!(none.kind, simple_post_core::domain::AuthType::None);

    let bearer = super::endpoint::__test_build_auth(
        Some("bearer"),
        Some(serde_json::json!({"bearer": "tok"})),
    )
    .unwrap();
    assert_eq!(bearer.kind, simple_post_core::domain::AuthType::Bearer);

    let unknown = super::endpoint::__test_build_auth(Some("magic"), None);
    assert!(unknown.is_err());
}

/// 字段名写错必须是能指名的错误，且一行都不许落库。
#[tokio::test]
async fn project_update_rejects_a_misspelled_key_and_leaves_the_row_alone() {
    use simple_post_core::db::{permissions, projects};
    use simple_post_core::domain::{Permission, Project};

    let st = state();
    simple_post_core::db::with_tx(&st.pool, |c| {
        projects::create(
            c,
            &Project {
                id: "p_patch".into(),
                name: "orig".into(),
                description: Some("keep".into()),
                color: "#101010".into(),
                created_at: 0,
                updated_at: 0,
            },
        )?;
        permissions::set(c, "p_patch", Permission::Full)
    })
    .unwrap();

    let res = project::tool_project_update(
        &st,
        serde_json::json!({ "project_id": "p_patch", "patch": { "nmae": "renamed" } }),
    )
    .await;

    match &res {
        Err(AppError::Validation(msg)) => assert!(
            msg.contains("nmae"),
            "错误文案必须点出写错的键，实际是：{msg}"
        ),
        other => panic!("拼错的键必须被拒绝，而不是静默成功：{other:?}"),
    }

    let stored =
        simple_post_core::db::with_conn(&st.pool, |c| projects::get(c, "p_patch")).unwrap();
    assert_eq!(stored.name, "orig");
    assert_eq!(stored.description.as_deref(), Some("keep"));
    assert_eq!(stored.color, "#101010");
}

/// `project_get` 的结果改一个字段后整行传回：成功，未点名的字段保持原值。
#[tokio::test]
async fn project_update_accepts_a_row_that_was_read_back() {
    use simple_post_core::db::{permissions, projects};
    use simple_post_core::domain::{Permission, Project};

    let st = state();
    simple_post_core::db::with_tx(&st.pool, |c| {
        projects::create(
            c,
            &Project {
                id: "p_round".into(),
                name: "orig".into(),
                description: Some("keep".into()),
                color: "#202020".into(),
                created_at: 0,
                updated_at: 0,
            },
        )?;
        permissions::set(c, "p_round", Permission::Full)
    })
    .unwrap();

    let before =
        simple_post_core::db::with_conn(&st.pool, |c| projects::get(c, "p_round")).unwrap();
    let mut row = serde_json::to_value(&before).unwrap();
    row["name"] = serde_json::json!("renamed");

    project::tool_project_update(
        &st,
        serde_json::json!({ "project_id": "p_round", "patch": row }),
    )
    .await
    .expect("整行回传必须成功");

    let after = simple_post_core::db::with_conn(&st.pool, |c| projects::get(c, "p_round")).unwrap();
    assert_eq!(after.name, "renamed");
    assert_eq!(after.id, before.id);
    assert_eq!(
        after.description, before.description,
        "未点名的字段必须保持原值"
    );
    assert_eq!(after.color, before.color, "未点名的字段必须保持原值");
}

// =========================================================================
// 移动的两侧权限门
// =========================================================================
//
// `move_many` / `move_to_root` 会把整棵子树的 `root_id` 改成新父的项目，故一次移动
// 同时动到源项目与目标项目。只查一边时，另一个项目的写权限形同虚设。

/// 两个项目各带一棵最小子树（模块 → 集合），两侧权限行由调用方给。
fn seed_move_projects(st: &AppState, source: Permission, destination: Permission) {
    use simple_post_core::db::{nodes, permissions, projects};
    use simple_post_core::domain::{Project, ResourceNode, ResourceNodeType};

    fn project(id: &str, name: &str) -> Project {
        Project {
            id: id.into(),
            name: name.into(),
            description: None,
            color: String::new(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn node(root: &str, id: &str, kind: ResourceNodeType, parent: Option<&str>) -> ResourceNode {
        ResourceNode {
            id: id.into(),
            root_id: root.into(),
            parent_id: parent.map(String::from),
            kind,
            name: "n".into(),
            description: None,
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    simple_post_core::db::with_tx(&st.pool, |c| {
        projects::create(c, &project("p_src", "src"))?;
        projects::create(c, &project("p_dst", "dst"))?;
        nodes::create(
            c,
            &node("p_src", "m_src", ResourceNodeType::Module, None),
            None,
        )?;
        nodes::create(
            c,
            &node("p_dst", "m_dst", ResourceNodeType::Module, None),
            None,
        )?;
        nodes::create(
            c,
            &node(
                "p_src",
                "c_src",
                ResourceNodeType::Collection,
                Some("m_src"),
            ),
            None,
        )?;
        nodes::create(
            c,
            &node(
                "p_dst",
                "c_dst",
                ResourceNodeType::Collection,
                Some("m_dst"),
            ),
            None,
        )?;
        permissions::set(c, "p_src", source)?;
        permissions::set(c, "p_dst", destination)?;
        Ok(())
    })
    .unwrap();
}

fn stored_node(st: &AppState, id: &str) -> simple_post_core::domain::ResourceNode {
    simple_post_core::db::with_conn(&st.pool, |c| simple_post_core::db::nodes::get(c, id)).unwrap()
}

#[tokio::test]
async fn module_move_is_denied_when_the_source_project_lacks_write_access() {
    let st = state();
    seed_move_projects(&st, Permission::Read, Permission::Full);

    let res = module::tool_module_move(
        &st,
        serde_json::json!({ "module_id": "m_src", "new_project_id": "p_dst" }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::PermissionDenied(_))),
        "moving out of a read-only project must be denied, got {res:?}"
    );

    let after = stored_node(&st, "m_src");
    assert_eq!(
        after.root_id, "p_src",
        "denied move must not rewrite root_id"
    );
    assert_eq!(after.parent_id, None);
}

#[tokio::test]
async fn module_move_is_denied_when_the_destination_project_lacks_write_access() {
    let st = state();
    seed_move_projects(&st, Permission::Full, Permission::Read);

    let res = module::tool_module_move(
        &st,
        serde_json::json!({ "module_id": "m_src", "new_project_id": "p_dst" }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::PermissionDenied(_))),
        "moving into a read-only project must be denied, got {res:?}"
    );

    let after = stored_node(&st, "m_src");
    assert_eq!(
        after.root_id, "p_src",
        "denied move must not rewrite root_id"
    );
    assert_eq!(after.parent_id, None);
}

#[tokio::test]
async fn collection_move_is_denied_when_the_destination_project_lacks_write_access() {
    let st = state();
    seed_move_projects(&st, Permission::Full, Permission::Read);

    let res = collection::tool_collection_move(
        &st,
        serde_json::json!({ "collection_id": "c_src", "new_module_id": "m_dst" }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::PermissionDenied(_))),
        "moving into a read-only project must be denied, got {res:?}"
    );

    let after = stored_node(&st, "c_src");
    assert_eq!(after.parent_id.as_deref(), Some("m_src"));
    assert_eq!(
        after.root_id, "p_src",
        "denied move must not rewrite root_id"
    );
}

#[tokio::test]
async fn collection_move_is_denied_when_the_source_project_lacks_write_access() {
    let st = state();
    seed_move_projects(&st, Permission::Read, Permission::Full);

    let res = collection::tool_collection_move(
        &st,
        serde_json::json!({
            "collection_id": "c_src",
            "new_module_id": "m_dst",
            "new_parent_collection_id": "c_dst"
        }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::PermissionDenied(_))),
        "moving out of a read-only project must be denied, got {res:?}"
    );

    let after = stored_node(&st, "c_src");
    assert_eq!(after.parent_id.as_deref(), Some("m_src"));
    assert_eq!(
        after.root_id, "p_src",
        "denied move must not rewrite root_id"
    );
}

// =========================================================================
// `collection_update` 的两道门：目标项目与补丁类型
// =========================================================================
//
// `nodes::update` 带 `parent_id` 时会重挂整棵子树，故更新与移动一样同时动到两个
// 项目；只查源项目时，目标项目的写权限形同虚设。

#[tokio::test]
async fn collection_update_is_denied_when_the_new_parent_project_lacks_write_access() {
    let st = state();
    seed_move_projects(&st, Permission::Full, Permission::Read);

    let res = collection::tool_collection_update(
        &st,
        serde_json::json!({
            "collection_id": "c_src",
            "patch": { "parentCollectionId": "c_dst" }
        }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::PermissionDenied(_))),
        "改挂到只读项目必须被拒，得到 {res:?}"
    );

    let after = stored_node(&st, "c_src");
    assert_eq!(
        after.parent_id.as_deref(),
        Some("m_src"),
        "被拒的更新不得改父"
    );
    assert_eq!(after.root_id, "p_src", "被拒的更新不得改 root_id");
}

/// 补丁字段类型不对要报出字段名，且库里那一列保持原值 —— 静默当成「清空」会让
/// 调用方以为改成功了。
#[tokio::test]
async fn collection_update_rejects_a_patch_field_of_the_wrong_type() {
    let st = state();
    seed_move_projects(&st, Permission::Full, Permission::Full);

    let res = collection::tool_collection_update(
        &st,
        serde_json::json!({
            "collection_id": "c_src",
            "patch": { "sortOrder": "first" }
        }),
    )
    .await;
    match &res {
        Err(AppError::Validation(msg)) => assert!(
            msg.contains("sortOrder"),
            "错误文案要点出字段名，实际是：{msg}"
        ),
        other => panic!("类型不对的补丁必须被拒，而不是写空：{other:?}"),
    }

    let after = stored_node(&st, "c_src");
    assert_eq!(after.sort_order, 0, "被拒的更新不得留下半份改动");
}

#[tokio::test]
async fn collection_update_rejects_missing_null_or_empty_patch() {
    let st = state();
    seed_move_projects(&st, Permission::Full, Permission::Full);

    for args in [
        serde_json::json!({ "collection_id": "c_src" }),
        serde_json::json!({ "collection_id": "c_src", "patch": null }),
        serde_json::json!({ "collection_id": "c_src", "patch": {} }),
    ] {
        let res = collection::tool_collection_update(&st, args.clone()).await;
        assert!(
            matches!(res, Err(AppError::Validation(_))),
            "collection_update with {args} must be rejected, got {res:?}"
        );
    }
}

#[tokio::test]
async fn collection_update_rejects_unknown_patch_fields() {
    let st = state();
    seed_move_projects(&st, Permission::Full, Permission::Full);

    let res = collection::tool_collection_update(
        &st,
        serde_json::json!({
            "collection_id": "c_src",
            "patch": { "bogusField": true, "name": "changed" }
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(msg.contains("bogusField"), "got: {msg}");
    assert_eq!(stored_node(&st, "c_src").name, "n");
}

#[tokio::test]
async fn collection_update_accepts_snake_case_patch_aliases() {
    let st = state();
    seed_move_projects(&st, Permission::Full, Permission::Full);

    collection::tool_collection_update(
        &st,
        serde_json::json!({
            "collection_id": "c_src",
            "patch": { "parent_collection_id": "c_dst", "sort_order": 4, "name": "moved" }
        }),
    )
    .await
    .expect("snake_case aliases must be accepted");

    let after = stored_node(&st, "c_src");
    assert_eq!(after.parent_id.as_deref(), Some("c_dst"));
    assert_eq!(after.root_id, "p_dst");
    assert_eq!(after.sort_order, 4);
    assert_eq!(after.name, "moved");
}
