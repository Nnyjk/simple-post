use super::*;
use serde_json::{json, Value};
use simple_post_core::error::AppError;
use simple_post_core::permissions::{CapabilityPolicy, Permission};

fn state() -> std::sync::Arc<AppState> {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "simple-post-mcp-meta-{}-{}-{id}",
        std::process::id(),
        simple_post_core::domain::now_ms()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::sync::Arc::new(AppState {
        pool: simple_post_core::db::init(&dir).unwrap(),
        started_at: std::time::Instant::now(),
    })
}

fn set_policy(st: &AppState, policy: CapabilityPolicy) {
    simple_post_core::db::with_conn(&st.pool, |c| {
        simple_post_core::db::preferences::set_mcp_policy(c, policy)
    })
    .unwrap();
}

fn body_json(res: CallToolResult) -> Value {
    assert!(!res.is_error);
    let CallToolContent::Text { text } = &res.content[0];
    serde_json::from_str(text).unwrap()
}

#[tokio::test]
async fn tools_list_always_exposes_only_gateway_tools() {
    let st = state();
    for (policy, expected_ops) in [
        (CapabilityPolicy::ReadOnly, 18),
        (CapabilityPolicy::SafeWrite, 38),
        (CapabilityPolicy::FullAccess, 48),
    ] {
        set_policy(&st, policy);
        let listed = tool_descriptors(&st).await;
        let names: Vec<&str> = listed.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["api_search", "api_call"], "policy={policy:?}");
        let wire = serde_json::to_value(&listed[0]).unwrap();
        assert!(wire.get("inputSchema").is_some());
        assert!(wire.get("input_schema").is_none());

        let ops = allowed_operation_names(&st).await;
        assert_eq!(ops.len(), expected_ops, "policy={policy:?}");
        assert!(ops.iter().all(|n| !n.starts_with("mcp_")));
    }
}

#[tokio::test]
async fn api_search_filters_by_policy_and_supports_on_demand_schemas() {
    let st = state();

    // 默认 read_only：紧凑索引只出 18 个只读底层工具，不带 inputSchema。
    let index = body_json(dispatch(&st, "api_search", json!({})).await.unwrap());
    let tools = index["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 18);
    assert!(tools.iter().any(|t| t["name"] == "env_list"));
    assert!(tools.iter().all(|t| t.get("inputSchema").is_none()));
    assert!(tools.iter().all(|t| t["name"] != "env_create"));

    // 多关键词匹配与批量 names 取 schema；names 路径去重并把策略外/不存在的名字放进 missing。
    let batch = body_json(
        dispatch(
            &st,
            "api_search",
            json!({ "names": ["env_list", "env_create", "not_a_tool", "env_list"] }),
        )
        .await
        .unwrap(),
    );
    assert_eq!(batch["tools"].as_array().unwrap().len(), 1);
    assert_eq!(batch["tools"][0]["name"], "env_list");
    assert!(batch["tools"][0].get("inputSchema").is_some());
    assert_eq!(
        batch["missing"],
        json!(["env_create", "not_a_tool"]),
        "read_only 下不可发现的工具进 missing"
    );

    let by_query = body_json(
        dispatch(
            &st,
            "api_search",
            json!({ "query": "search endpoints", "include_schema": true }),
        )
        .await
        .unwrap(),
    );
    let matched: Vec<&str> = by_query["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(matched.contains(&"endpoint_search"), "matched={matched:?}");
    assert!(!matched.contains(&"endpoint_delete"));
    assert!(by_query["tools"][0].get("inputSchema").is_some());

    // full_access 放开写工具目录。
    set_policy(&st, CapabilityPolicy::FullAccess);
    let write = body_json(
        dispatch(
            &st,
            "api_search",
            json!({ "names": ["env_create", "api_call_endpoint"] }),
        )
        .await
        .unwrap(),
    );
    assert_eq!(write["tools"].as_array().unwrap().len(), 2);
    assert_eq!(write["missing"], json!([]));

    // 未知参数按 schema 的 additionalProperties:false 拒绝。
    let bad = dispatch(&st, "api_search", json!({ "bogus": 1 })).await;
    assert!(matches!(bad, Err(AppError::Validation(_))));
}

#[tokio::test]
async fn api_call_reuses_inner_capability_and_project_gates_and_blocks_recursion() {
    let st = state();

    // read_only 下读工具可经 api_call 调用，写工具被内层 Gate A 拒绝。
    let listed = dispatch(
        &st,
        "api_call",
        json!({ "name": "env_list", "arguments": { "project_id": "p_any" } }),
    )
    .await
    .unwrap();
    assert_eq!(body_json(listed), json!([]));

    let denied = dispatch(
        &st,
        "api_call",
        json!({ "name": "env_create", "arguments": { "project_id": "p_any", "name": "dev" } }),
    )
    .await;
    assert!(matches!(denied, Err(AppError::PermissionDenied(_))));

    // 禁止调用网关自身，杜绝 api_call -> api_call 递归。
    for target in ["api_call", "api_search"] {
        let recursive = dispatch(&st, "api_call", json!({ "name": target })).await;
        assert!(matches!(recursive, Err(AppError::Validation(_))));
    }

    // full_access 下放行 project_create（Gate A Create）后，新项目默认 ReadCall 权限
    // 仍会被内层 Gate B 拒绝 env_create；授予该项目 Full 后才写入成功。
    set_policy(&st, CapabilityPolicy::FullAccess);
    let project = body_json(
        dispatch(
            &st,
            "api_call",
            json!({ "name": "project_create", "arguments": { "name": "Gateway Project" } }),
        )
        .await
        .unwrap(),
    );
    let project_id = project["id"].as_str().unwrap().to_string();

    let gate_b_denied = dispatch(
        &st,
        "api_call",
        json!({ "name": "env_create", "arguments": { "project_id": project_id, "name": "dev" } }),
    )
    .await;
    assert!(matches!(gate_b_denied, Err(AppError::PermissionDenied(_))));

    simple_post_core::db::with_tx(&st.pool, |c| {
        simple_post_core::db::permissions::set(c, &project_id, Permission::Full)
    })
    .unwrap();
    let created = dispatch(
        &st,
        "api_call",
        json!({ "name": "env_create", "arguments": { "project_id": project_id, "name": "dev" } }),
    )
    .await;
    assert!(created.is_ok(), "授予 Full 后 env_create 成功: {created:?}");

    // 旧客户端按底层名直调 tools/call 的路径保持可用。
    let direct = dispatch(&st, "env_list", json!({ "project_id": project_id }))
        .await
        .unwrap();
    assert_eq!(body_json(direct).as_array().unwrap().len(), 1);
}
