//! 动态变量 MCP 工具的测试。
//!
//! 定义是**全局**的，故这批测试不按项目分桶：创建与列出都不带项目参数，权限门落在
//! 「数据源接口所属的项目」上。

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Instant;

use serde_json::json;

use super::super::{
    dispatch, registered_tool_names, required_capability, AppState, CallToolResult,
};
use simple_post_core::db;
use simple_post_core::domain::{
    AuthConfig, EndpointDetail, Environment, HttpMethod, Permission, Project, RequestBody,
    ResourceNode, ResourceNodeType,
};
use simple_post_core::permissions::Capability;

/// 一份最小可用的内联数据源。定义必须有一个数据源，故测试里的定义都带它。
const INLINE_SOURCE: &str = r#"{"method":"GET","url":"http://127.0.0.1:9/points"}"#;

/// 每次调用自增，用来在同毫秒内构造多个 state() 时区分临时目录。
static STATE_COUNTER: AtomicU32 = AtomicU32::new(0);

/// 一个含两个项目的测试库。每个项目下各有一个模块与一个接口，p1 另有一个环境。
///
/// 两个项目的 agent 权限给同一档位，故写工具是否可用由测试自己决定。
///
/// 全局能力档位默认是 `read_only`（缺行即如此），故这里显式写成 `full_access`——
/// 否则连 `dynamic_var_create` 都会被能力门挡下，而那与本文件要验的东西无关。
fn test_state(permission: Permission) -> Arc<AppState> {
    test_state_pair(permission, permission)
}

/// 两个项目各给各的权限档位。
///
/// 权限门落在数据源接口所属的项目上，故只有当两个项目档位不同时，才能验出
/// 「只能写其中一个项目的数据源」这类按项目区分的行为。
fn test_state_pair(p1_permission: Permission, p2_permission: Permission) -> Arc<AppState> {
    let id = STATE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "simple-post-mcp-dynamic-test-{}-{}-{}",
        std::process::id(),
        simple_post_core::domain::now_ms(),
        id
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let pool = simple_post_core::db::init(&dir).unwrap();
    db::with_tx(&pool, |c| {
        for (project_id, project_name) in [("p1", "First"), ("p2", "Second")] {
            db::projects::create(
                c,
                &Project {
                    id: project_id.into(),
                    name: project_name.into(),
                    description: None,
                    color: "#000000".into(),
                    created_at: 1,
                    updated_at: 1,
                },
            )?;
        }
        db::permissions::set(c, "p1", p1_permission)?;
        db::permissions::set(c, "p2", p2_permission)?;
        db::preferences::set_mcp_policy(
            c,
            simple_post_core::permissions::CapabilityPolicy::FullAccess,
        )?;

        // p1 的树：一个模块下一个接口。
        db::nodes::create(
            c,
            &ResourceNode {
                id: "m1".into(),
                root_id: "p1".into(),
                parent_id: None,
                kind: ResourceNodeType::Module,
                name: "模块".into(),
                description: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            },
            None,
        )?;
        db::nodes::create(
            c,
            &ResourceNode {
                id: "e1".into(),
                root_id: "p1".into(),
                parent_id: Some("m1".into()),
                kind: ResourceNodeType::Endpoint,
                name: "取数接口".into(),
                description: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            },
            Some(&EndpointDetail {
                node_id: "e1".into(),
                method: HttpMethod::Get,
                url: "/points".into(),
                base_url_override: None,
                params: vec![],
                path_params: vec![],
                headers: vec![],
                body: RequestBody::default(),
                auth: AuthConfig::default(),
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
        db::environments::create(
            c,
            &Environment {
                id: "env1".into(),
                project_id: "p1".into(),
                name: "dev".into(),
                created_at: 0,
                module_base_urls: Default::default(),
                variables: Default::default(),
                disabled_variables: vec![],
            },
        )?;
        // p2 的树：一个模块下一个接口。改指数据源到 p2 的接口时，写入目标就是它。
        db::nodes::create(
            c,
            &ResourceNode {
                id: "m2".into(),
                root_id: "p2".into(),
                parent_id: None,
                kind: ResourceNodeType::Module,
                name: "另一个模块".into(),
                description: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            },
            None,
        )?;
        db::nodes::create(
            c,
            &ResourceNode {
                id: "e2".into(),
                root_id: "p2".into(),
                parent_id: Some("m2".into()),
                kind: ResourceNodeType::Endpoint,
                name: "另一个项目的取数接口".into(),
                description: None,
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
            },
            Some(&EndpointDetail {
                node_id: "e2".into(),
                method: HttpMethod::Get,
                url: "/points".into(),
                base_url_override: None,
                params: vec![],
                path_params: vec![],
                headers: vec![],
                body: RequestBody::default(),
                auth: AuthConfig::default(),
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
        Ok(())
    })
    .unwrap();
    Arc::new(AppState {
        pool,
        started_at: Instant::now(),
    })
}

/// 工具返回的文本内容。
fn text_of(result: CallToolResult) -> String {
    let content = serde_json::to_value(&result).expect("序列化");
    content["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// 列出工具返回的数组。
fn listed_of(result: CallToolResult) -> Vec<serde_json::Value> {
    serde_json::from_str::<serde_json::Value>(&text_of(result))
        .expect("json")
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[test]
fn the_seven_tools_are_registered_with_a_capability_row() {
    let names = registered_tool_names();
    for expected in [
        "dynamic_var_list",
        "dynamic_var_get",
        "dynamic_var_create",
        "dynamic_var_update",
        "dynamic_var_delete",
        "dynamic_var_resolve",
        "dynamic_var_set_override",
    ] {
        assert!(names.iter().any(|n| n == expected), "缺少工具 {expected}");
        assert!(
            required_capability(expected).is_some(),
            "{expected} 缺 REQUIRED_CAPABILITY 行"
        );
    }
}

#[test]
fn the_resolve_tool_demands_the_send_capability() {
    assert_eq!(
        required_capability("dynamic_var_resolve"),
        Some(Capability::Send)
    );
    assert_eq!(
        required_capability("dynamic_var_list"),
        Some(Capability::Read)
    );
}

#[tokio::test]
async fn creating_and_listing_a_definition_round_trips() {
    let state = test_state(Permission::Full);
    let created = dispatch(
        &state,
        "dynamic_var_create",
        json!({
            "project_id": "p1",
            "name": "sns",
            "extract_path": "$.list",
            "source_inline_json": INLINE_SOURCE,
            "ttl_seconds": 120,
        }),
    )
    .await
    .expect("创建");
    let created_text = text_of(created);
    assert!(created_text.contains("sns"), "{created_text}");

    let listed = dispatch(&state, "dynamic_var_list", json!({}))
        .await
        .expect("列出");
    let listed_text = text_of(listed);
    assert!(listed_text.contains("sns"), "{listed_text}");
    assert!(listed_text.contains("120"), "{listed_text}");
}

#[tokio::test]
async fn a_definition_belongs_to_its_project() {
    // 定义挂在项目里：创建时点名项目，列出来时也带着它。
    let state = test_state(Permission::Full);
    dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_inline_json": INLINE_SOURCE }),
    )
    .await
    .expect("创建");

    let listed = dispatch(&state, "dynamic_var_list", json!({}))
        .await
        .expect("列出");
    let entries = listed_of(listed);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["projectId"], "p1", "{:?}", entries[0]);
}

#[tokio::test]
async fn the_same_name_can_live_in_two_projects() {
    // 项目作用域的意义：不同项目可以有同名变量而互不覆盖。
    let state = test_state(Permission::Full);
    for project_id in ["p1", "p2"] {
        dispatch(
            &state,
            "dynamic_var_create",
            json!({
                "project_id": project_id,
                "name": "sns",
                "source_inline_json": INLINE_SOURCE,
            }),
        )
        .await
        .expect("创建");
    }

    let listed = dispatch(&state, "dynamic_var_list", json!({}))
        .await
        .expect("列出");
    let entries = listed_of(listed);
    assert_eq!(entries.len(), 2, "两个项目各有一条同名定义：{entries:?}");

    // 按项目列：各自只看到自己那条。
    let only_p1 = dispatch(&state, "dynamic_var_list", json!({ "project_id": "p1" }))
        .await
        .expect("列出 p1");
    let p1_entries = listed_of(only_p1);
    assert_eq!(p1_entries.len(), 1);
    assert_eq!(p1_entries[0]["projectId"], "p1");
}

#[tokio::test]
async fn the_same_name_twice_in_one_project_is_refused() {
    // 项目内名字唯一：第二次创建该被拒，而不是覆盖第一条。
    let state = test_state(Permission::Full);
    dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_inline_json": INLINE_SOURCE }),
    )
    .await
    .expect("创建");

    let err = dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_inline_json": INLINE_SOURCE }),
    )
    .await
    .expect_err("同名不该能存两条");
    assert!(err.to_string().contains("validation"), "{err}");
}

#[tokio::test]
async fn an_illegal_name_is_refused() {
    let state = test_state(Permission::Full);
    let err = dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns-list" }),
    )
    .await
    .expect_err("带连字符的名字应该被拒");
    assert!(err.to_string().contains("validation"), "{err}");
}

#[tokio::test]
async fn a_read_only_project_cannot_create_a_definition_over_its_own_endpoint() {
    // 权限门落在数据源接口所属的项目上：数据源接口在只读项目里，创建就该被拒。
    let state = test_state(Permission::Read);
    let err = dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_endpoint_id": "e1" }),
    )
    .await
    .expect_err("只读项目不该能写");
    assert!(err.to_string().contains("permission denied"), "{err}");
}

#[tokio::test]
async fn an_inline_source_still_needs_the_owning_project_to_allow_it() {
    // 内联请求没有**数据源**项目可落，但定义仍挂在项目里，故归属项目那道门照旧：
    // 只读项目里写不了定义。
    let state = test_state(Permission::Read);
    let err = dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_inline_json": INLINE_SOURCE }),
    )
    .await
    .expect_err("只读项目不该能写");
    assert!(err.to_string().contains("permission denied"), "{err}");
}

#[tokio::test]
async fn updating_and_deleting_a_definition_work() {
    let state = test_state(Permission::Full);
    let created = dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_inline_json": INLINE_SOURCE }),
    )
    .await
    .expect("创建");
    let id = serde_json::from_str::<serde_json::Value>(&text_of(created)).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let updated = dispatch(
        &state,
        "dynamic_var_update",
        json!({
            "definition_id": id,
            "patch": { "name": "factors", "ttlSeconds": 30 }
        }),
    )
    .await
    .expect("改");
    let updated_text = text_of(updated);
    assert!(updated_text.contains("factors"), "{updated_text}");
    assert!(updated_text.contains("30"), "{updated_text}");

    dispatch(&state, "dynamic_var_delete", json!({ "definition_id": id }))
        .await
        .expect("删");
    let listed = dispatch(&state, "dynamic_var_list", json!({}))
        .await
        .expect("列出");
    assert!(!text_of(listed).contains("factors"));
}

#[tokio::test]
async fn an_override_is_written_and_cleared() {
    let state = test_state(Permission::Full);
    let created = dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_inline_json": INLINE_SOURCE }),
    )
    .await
    .expect("创建");
    let id = serde_json::from_str::<serde_json::Value>(&text_of(created)).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let set = dispatch(
        &state,
        "dynamic_var_set_override",
        json!({ "definition_id": id, "value": "[{\"code\":\"A001\"}]" }),
    )
    .await
    .expect("写覆盖值");
    let set_text = text_of(set);
    assert!(set_text.contains("A001"), "{set_text}");
    assert!(set_text.contains("override"), "{set_text}");

    let cleared = dispatch(
        &state,
        "dynamic_var_set_override",
        json!({ "definition_id": id, "value": null }),
    )
    .await
    .expect("清覆盖值");
    let cleared_text = text_of(cleared);
    assert!(!cleared_text.contains("A001"), "{cleared_text}");
}

#[tokio::test]
async fn an_override_of_an_inline_definition_lands_on_the_key_the_resolve_reads() {
    // 写与读必须落在同一个环境键上。内联数据源没有环境，那个键就是空串——
    // 否则手动指定的值落在别处，解析看不见它。
    let state = test_state(Permission::Full);
    dispatch(
        &state,
        "dynamic_var_create",
        json!({
            "project_id": "p1",
            "name": "sns",
            "source_inline_json": INLINE_SOURCE
        }),
    )
    .await
    .expect("创建");
    let created = dispatch(&state, "dynamic_var_list", json!({}))
        .await
        .expect("列出");
    let listed = serde_json::from_str::<serde_json::Value>(&text_of(created)).expect("json");
    let id = listed[0]["id"].as_str().expect("id").to_string();

    crate::dynamic::ops::set_override(
        &state.pool,
        &id,
        Some("[{\"code\":\"Z999\"}]".to_string()),
        None,
        true,
        None,
    )
    .expect("写覆盖值");

    let resolution =
        crate::dynamic::ops::resolve(&state.pool, Some("p1"), &["sns".to_string()], false, None)
            .await
            .expect("解析");
    assert_eq!(
        resolution.values.get("sns").map(String::as_str),
        Some("[{\"code\":\"Z999\"}]"),
        "解析应当拿到手动指定的值"
    );
}

#[tokio::test]
async fn an_override_lands_on_the_definitions_own_environment() {
    // 数据源接口在 p1，p1 有一个环境 env1。取数环境由定义自己推导，故覆盖值落在
    // (定义 × env1) 那一格上，解析从同一格读它。
    let state = test_state(Permission::Full);
    dispatch(
        &state,
        "dynamic_var_create",
        json!({
            "project_id": "p1",
            "name": "sns",
            "source_endpoint_id": "e1"
        }),
    )
    .await
    .expect("创建");
    let listed = dispatch(&state, "dynamic_var_list", json!({}))
        .await
        .expect("列出");
    let entries = listed_of(listed);
    assert_eq!(entries[0]["effectiveEnvironmentId"], "env1");
    let id = entries[0]["id"].as_str().expect("id").to_string();

    crate::dynamic::ops::set_override(
        &state.pool,
        &id,
        Some("[{\"code\":\"Z999\"}]".to_string()),
        None,
        true,
        None,
    )
    .expect("写覆盖值");

    let resolution =
        crate::dynamic::ops::resolve(&state.pool, Some("p1"), &["sns".to_string()], false, None)
            .await
            .expect("解析");
    assert_eq!(
        resolution.values.get("sns").map(String::as_str),
        Some("[{\"code\":\"Z999\"}]"),
        "解析应当拿到手动指定的值"
    );
}

#[tokio::test]
async fn a_resolve_with_a_broken_source_reports_the_reason() {
    let state = test_state(Permission::Full);
    // 数据源是一份**不是 JSON** 的内联请求：取数器解析它时失败，故报 `source_error`，
    // 且不必真的发网络请求。
    dispatch(
        &state,
        "dynamic_var_create",
        json!({
            "project_id": "p1",
            "name": "sns",
            "source_inline_json": "not json"
        }),
    )
    .await
    .expect("创建");

    let resolved = dispatch(&state, "dynamic_var_resolve", json!({ "names": ["sns"] }))
        .await
        .expect("解析");
    let text = text_of(resolved);
    assert!(text.contains("source_error"), "{text}");
}

#[tokio::test]
async fn a_refresh_really_fetches_the_value() {
    // 刷新用**定义自己的**取数上下文：调用方不传项目，故它不可能取错地方。
    let state = test_state(Permission::Full);
    dispatch(
        &state,
        "dynamic_var_create",
        json!({
            "project_id": "p1",
            "name": "sns",
            "source_inline_json": "not json"
        }),
    )
    .await
    .expect("创建");
    let listed = dispatch(&state, "dynamic_var_list", json!({}))
        .await
        .expect("列出");
    let id = serde_json::from_str::<serde_json::Value>(&text_of(listed)).expect("json")[0]["id"]
        .as_str()
        .expect("id")
        .to_string();

    let status = crate::dynamic::ops::refresh(&state.pool, &id, None)
        .await
        .expect("刷新");
    assert_eq!(status.name, "sns");
    assert!(
        status.error.is_some(),
        "应当真的取过一次数（内联数据源不是合法 JSON，故有错）"
    );
}

#[tokio::test]
async fn pointing_a_definition_at_another_projects_endpoint_checks_that_project_too() {
    // 只查改之前的数据源项目，等于给「把数据源搬到别的项目」留了一条不经门的路：
    // 改完之后取数会用到新项目的 base URL 与凭据，故新项目也得查。
    let state = test_state_pair(Permission::Full, Permission::Read);
    let created = dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_inline_json": INLINE_SOURCE }),
    )
    .await
    .expect("创建");
    let id = serde_json::from_str::<serde_json::Value>(&text_of(created)).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let err = dispatch(
        &state,
        "dynamic_var_update",
        json!({ "definition_id": id, "patch": { "sourceEndpointId": "e2" } }),
    )
    .await
    .expect_err("只读项目不该能成为数据源");
    assert!(err.to_string().contains("permission denied"), "{err}");
}

#[tokio::test]
async fn a_definition_whose_source_endpoint_was_deleted_can_still_be_renamed() {
    // 「两个来源字段都空」= 数据源接口被删了，那是**既有状态**，不是一次非法写入。
    // 故改个名字不该被当成「这条定义没有数据源」而拒掉。
    let state = test_state(Permission::Full);
    let created = dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_endpoint_id": "e1" }),
    )
    .await
    .expect("创建");
    let id = serde_json::from_str::<serde_json::Value>(&text_of(created)).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 删掉数据源接口：外键的 ON DELETE SET NULL 把两个来源列一起清空。
    db::with_conn(&state.pool, |c| db::nodes::delete(c, "e1")).expect("删掉数据源接口");

    let updated = dispatch(
        &state,
        "dynamic_var_update",
        json!({ "definition_id": id, "patch": { "name": "factors" } }),
    )
    .await
    .expect("改名");
    assert!(text_of(updated).contains("factors"));
}

#[tokio::test]
async fn the_list_tool_does_not_carry_the_referencing_endpoints() {
    // 「哪些端点引用了它」这条信息整体没有了：它只在接口那侧存在，变量这一侧不维护
    // 反向索引。一个被几乎每个接口用到的通用变量会把这条列表撑爆。
    let state = test_state(Permission::Full);
    dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_inline_json": INLINE_SOURCE }),
    )
    .await
    .expect("创建");

    let listed = dispatch(&state, "dynamic_var_list", json!({}))
        .await
        .expect("列出");
    let entries = listed_of(listed);
    assert!(
        entries[0].get("referencedBy").is_none(),
        "列表不该带引用关系：{entries:?}"
    );
}

#[tokio::test]
async fn a_cross_project_resolve_of_an_ambiguous_name_reports_it() {
    // 跨项目取值时，同一个名字在多个项目里都有定义 → 不知道该用哪一条，故报「歧义」
    // 并按缺失处理，不猜。
    let state = test_state(Permission::Full);
    for project_id in ["p1", "p2"] {
        dispatch(
            &state,
            "dynamic_var_create",
            json!({
                "project_id": project_id,
                "name": "sns",
                "source_inline_json": INLINE_SOURCE,
            }),
        )
        .await
        .expect("创建");
    }

    // 不点项目：跨项目找，同名两条 → 歧义。
    let resolved = dispatch(&state, "dynamic_var_resolve", json!({ "names": ["sns"] }))
        .await
        .expect("解析");
    let text = text_of(resolved);
    assert!(text.contains("ambiguous"), "{text}");

    // 点名项目：只有那个项目里的那条，没有歧义。
    let resolved = dispatch(
        &state,
        "dynamic_var_resolve",
        json!({ "names": ["sns"], "project_id": "p1" }),
    )
    .await
    .expect("解析");
    let text = text_of(resolved);
    assert!(!text.contains("ambiguous"), "{text}");
}

#[tokio::test]
async fn a_definition_without_an_environment_inherits_the_callers() {
    // 没点名环境的定义是**继承**：调用方（这里就是这个工具的参数）此刻选的是哪个环境，
    // 就取哪一格。故同一个定义在两份调用下是两个值——缓存键里必须带着生效的环境。
    let state = test_state(Permission::Full);
    db::with_tx(&state.pool, |c| {
        db::environments::create(
            c,
            &Environment {
                id: "env2".into(),
                project_id: "p1".into(),
                name: "prod".into(),
                created_at: 0,
                module_base_urls: Default::default(),
                variables: Default::default(),
                disabled_variables: vec![],
            },
        )
        .map(|_| ())
    })
    .expect("第二个环境");

    let created = dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "sns", "source_endpoint_id": "e1" }),
    )
    .await
    .expect("创建");
    let id = serde_json::from_str::<serde_json::Value>(&text_of(created)).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 不传环境 = 调用方没有环境，回落项目默认环境（env1 建得最早）。
    let default_listed = listed_of(
        dispatch(&state, "dynamic_var_list", json!({}))
            .await
            .unwrap(),
    );
    assert_eq!(default_listed[0]["effectiveEnvironmentId"], "env1");

    // 传 env2 = 继承 env2。
    let inherited = listed_of(
        dispatch(
            &state,
            "dynamic_var_list",
            json!({ "environment_id": "env2" }),
        )
        .await
        .unwrap(),
    );
    assert_eq!(inherited[0]["effectiveEnvironmentId"], "env2");

    // 覆盖值落在 (定义 × env2) 那一格：从 env2 解析拿得到，从 env1 解析拿不到。
    crate::dynamic::ops::set_override(
        &state.pool,
        &id,
        Some("[{\"code\":\"Z999\"}]".to_string()),
        None,
        true,
        Some("env2"),
    )
    .expect("写覆盖值");

    let on_env2 = crate::dynamic::ops::resolve(
        &state.pool,
        Some("p1"),
        &["sns".to_string()],
        false,
        Some("env2"),
    )
    .await
    .expect("在继承来的环境上解析");
    assert_eq!(
        on_env2.values.get("sns").map(String::as_str),
        Some("[{\"code\":\"Z999\"}]")
    );

    let on_env1 = crate::dynamic::ops::resolve(
        &state.pool,
        Some("p1"),
        &["sns".to_string()],
        false,
        Some("env1"),
    )
    .await
    .expect("另一个环境上解析");
    assert_ne!(
        on_env1.values.get("sns").map(String::as_str),
        Some("[{\"code\":\"Z999\"}]"),
        "换个环境就该读另一格：缓存键里必须带着生效的环境"
    );
}

#[tokio::test]
async fn a_row_with_a_stale_environment_does_not_fail_the_list() {
    // 可达路径：`move_to_root` 把一个模块连同它的接口搬到另一个项目，定义的
    // `source_environment_id` 还指着原项目的环境。这条定义从此取数上下文非法——
    // 它只该让自己那一行没有值，整张列表仍要能打开。
    let state = test_state(Permission::Full);
    let created = dispatch(
        &state,
        "dynamic_var_create",
        json!({ "project_id": "p1", "name": "good", "source_inline_json": INLINE_SOURCE }),
    )
    .await
    .expect("创建好行");
    let good_id = serde_json::from_str::<serde_json::Value>(&text_of(created)).unwrap()["id"]
        .as_str()
        .expect("id")
        .to_string();

    let created = dispatch(
        &state,
        "dynamic_var_create",
        json!({
            "project_id": "p1",
            "name": "bad",
            "source_endpoint_id": "e1",
            "source_environment_id": "env1",
        }),
    )
    .await
    .expect("创建坏行");
    let bad_id = serde_json::from_str::<serde_json::Value>(&text_of(created)).unwrap()["id"]
        .as_str()
        .expect("id")
        .to_string();

    // 数据源接口跟着模块搬到 p2，点名的 env1 留在 p1：合法组合变非法。
    db::with_tx(&state.pool, |c| {
        db::nodes::move_to_root(c, "m1", "p2", None)
    })
    .expect("搬模块");

    // 好行写一个覆盖值：它有值可显示，才看得出坏行没把它拖下水。
    dispatch(
        &state,
        "dynamic_var_set_override",
        json!({ "definition_id": good_id, "value": "手写" }),
    )
    .await
    .expect("写好行的覆盖值");

    let listed = dispatch(&state, "dynamic_var_list", json!({ "project_id": "p1" }))
        .await
        .expect("一条坏行不该让整张列表失败");
    let entries = listed_of(listed);
    assert_eq!(entries.len(), 2, "{entries:?}");

    let good = entries.iter().find(|e| e["name"] == "good").expect("好行");
    assert!(good["error"].is_null(), "{good:?}");
    assert_eq!(good["value"], "手写", "{good:?}");
    assert_eq!(good["source"], "override", "{good:?}");

    let bad = entries.iter().find(|e| e["name"] == "bad").expect("坏行");
    assert!(bad["value"].is_null(), "{bad:?}");
    assert_eq!(bad["source"], "missing", "{bad:?}");
    assert!(bad["fetchedAt"].is_null(), "{bad:?}");
    assert!(bad["expiresAt"].is_null(), "{bad:?}");
    assert_eq!(bad["isOverride"], false, "{bad:?}");
    let message = bad["error"]["message"].as_str().expect("坏行带错误");
    assert!(
        message.contains("不在数据源接口所属的项目里"),
        "错误文案要与保存侧同句：{message}"
    );
    assert_eq!(bad["error"]["kind"], "source_error", "{bad:?}");

    // 详情同样降级：返回这一行，错误在行上。
    let got = dispatch(
        &state,
        "dynamic_var_get",
        json!({ "definition_id": bad_id }),
    )
    .await
    .expect("详情不该整次失败");
    let got = serde_json::from_str::<serde_json::Value>(&text_of(got)).unwrap();
    assert!(got["value"].is_null(), "{got:?}");
    assert_eq!(got["source"], "missing", "{got:?}");
    assert!(
        got["error"]["message"]
            .as_str()
            .expect("详情带错误")
            .contains("不在数据源接口所属的项目里"),
        "{got:?}"
    );
}

#[tokio::test]
async fn an_orphan_definition_cannot_be_renamed() {
    let state = test_state(Permission::Full);
    let created = dispatch(
        &state,
        "dynamic_var_create",
        json!({
            "project_id": "p1",
            "name": "sns",
            "source_inline_json": INLINE_SOURCE,
        }),
    )
    .await
    .expect("建定义");
    let id = serde_json::from_str::<serde_json::Value>(&text_of(created)).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    db::with_tx(&state.pool, |c| {
        c.execute(
            "UPDATE dynamic_variables SET project_id = NULL WHERE id = ?1",
            [&id],
        )?;
        Ok(())
    })
    .unwrap();

    let err = dispatch(
        &state,
        "dynamic_var_update",
        json!({ "definition_id": id, "patch": { "name": "renamed" } }),
    )
    .await
    .expect_err("未归属定义必须 fail-closed");
    assert!(
        matches!(err, simple_post_core::error::AppError::PermissionDenied(_)),
        "应当报权限拒绝，实际：{err:?}"
    );
}

#[tokio::test]
async fn a_missing_source_endpoint_fails_closed() {
    let state = test_state(Permission::Full);
    let err = dispatch(
        &state,
        "dynamic_var_create",
        json!({
            "project_id": "p1",
            "name": "sns",
            "source_endpoint_id": "does-not-exist",
        }),
    )
    .await
    .expect_err("数据源端点查不到时不能放行权限门");
    assert!(
        matches!(err, simple_post_core::error::AppError::PermissionDenied(_)),
        "应当报权限拒绝，实际：{err:?}"
    );
}

#[tokio::test]
async fn a_source_with_missing_path_params_is_refused_before_sending() {
    let state = test_state(Permission::Full);
    dispatch(
        &state,
        "dynamic_var_create",
        json!({
            "project_id": "p1",
            "name": "item",
            "source_inline_json": r#"{"method":"GET","url":"http://127.0.0.1:9/items/{id}"}"#,
            "extract_path": "$.id",
        }),
    )
    .await
    .expect("建定义");
    let resolved = dispatch(&state, "dynamic_var_resolve", json!({ "names": ["item"] }))
        .await
        .expect("resolve");
    let text = text_of(resolved);
    assert!(text.contains("source_error"), "{text}");
    assert!(text.contains("缺少路径参数值"), "{text}");
    assert!(text.contains("id"), "{text}");
}

#[tokio::test]
async fn a_source_endpoint_inherits_module_auth_before_fetching() {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use axum::{extract::State as AxumState, http::HeaderMap, routing::get, Json, Router};
    use simple_post_core::domain::{AuthType, EnvironmentPatch, ModuleBaseUrl, NodeDefaultsPatch};

    type Seen = Arc<Mutex<Option<Option<String>>>>;
    async fn capture(
        AxumState(seen): AxumState<Seen>,
        headers: HeaderMap,
    ) -> Json<serde_json::Value> {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        *seen.lock().unwrap() = Some(auth);
        Json(json!({ "ok": true }))
    }

    let seen: Seen = Arc::new(Mutex::new(None));
    let router = Router::new()
        .route("/points", get(capture))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let base_url = format!("http://{addr}");

    let state = test_state(Permission::Full);
    db::with_tx(&state.pool, |c| {
        let auth = AuthConfig {
            kind: AuthType::Bearer,
            bearer: Some("secret".into()),
            ..Default::default()
        };
        db::nodes::set_defaults(
            c,
            "m1",
            NodeDefaultsPatch {
                auth: Some(auth),
                ..Default::default()
            },
        )?;
        let mut cells = HashMap::new();
        cells.insert(
            "m1".to_string(),
            ModuleBaseUrl {
                url: base_url.clone(),
                rewrites: vec![],
            },
        );
        db::environments::update(
            c,
            "env1",
            EnvironmentPatch {
                module_base_urls: Some(cells),
                ..Default::default()
            },
        )?;
        Ok(())
    })
    .unwrap();

    dispatch(
        &state,
        "dynamic_var_create",
        json!({
            "project_id": "p1",
            "name": "sns",
            "source_endpoint_id": "e1",
            "extract_path": "$",
        }),
    )
    .await
    .expect("建定义");
    let resolved = dispatch(&state, "dynamic_var_resolve", json!({ "names": ["sns"] }))
        .await
        .expect("resolve");
    let text = text_of(resolved);
    assert!(!text.contains("source_error"), "{text}");
    assert_eq!(
        seen.lock().unwrap().clone(),
        Some(Some("Bearer secret".into())),
        "继承自模块的 Bearer 鉴权应当已发给数据源端点"
    );
}
