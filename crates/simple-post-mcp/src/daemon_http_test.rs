//! Host / Origin 守卫 + router 路径挂载的测试。
//!
//! 刻意是对那些纯判定函数做**单元**测试而不是 HTTP 往返：这里每条规则都只是两个头
//! 与一份配置的函数，挂上 socket 只会平白增加抖动而观察不到任何新东西。中间件本身只是
//! `HeaderMap` 与 [`super::check_access`] 之间的适配层。

use super::*;
use simple_post_core::domain::McpHttpConfig;

/// 出厂配置：仅回环。
fn local_only() -> McpHttpConfig {
    McpHttpConfig::default()
}

/// `allow_remote: true` 且带显式 host 白名单。
fn remote_with(hosts: &[&str]) -> McpHttpConfig {
    McpHttpConfig {
        allow_remote: true,
        allowed_hosts: hosts.iter().map(|s| s.to_string()).collect(),
        ..McpHttpConfig::default()
    }
}

// -------------------------------------------------------------------------
// Host 头解析
// -------------------------------------------------------------------------

#[test]
fn host_name_strips_a_numeric_port() {
    assert_eq!(host_name("127.0.0.1:43123"), "127.0.0.1");
    assert_eq!(host_name("studio.local:4173"), "studio.local");
}

#[test]
fn host_name_keeps_a_bracketed_ipv6_literal_intact() {
    assert_eq!(host_name("[::1]:4173"), "::1");
    assert_eq!(host_name("[::1]"), "::1");
    // 括号不闭合的 host 不是我们能推理的东西，所以原样放过，而不是悄悄截断成某个
    // 可能命中白名单的值。
    assert_eq!(host_name("[::1"), "[::1");
}

#[test]
fn host_name_keeps_a_bare_host_untouched() {
    assert_eq!(host_name("localhost"), "localhost");
    assert_eq!(host_name("  10.0.0.5  "), "10.0.0.5");
}

// -------------------------------------------------------------------------
// 规则 1 —— allow_remote == false：只允许回环
// -------------------------------------------------------------------------

#[test]
fn local_host_is_allowed_by_default() {
    let cfg = local_only();
    for host in [
        "127.0.0.1:43123",
        "localhost:4173",
        "[::1]:4173",
        "127.0.0.1",
    ] {
        assert!(
            host_permitted(&cfg, Some(host)),
            "loopback must be accepted under the default config: {host}"
        );
    }
}

#[test]
fn remote_host_is_denied_by_default() {
    let cfg = local_only();
    for host in ["10.0.0.5:4173", "studio.local", "evil.example.com:4173"] {
        assert!(
            !host_permitted(&cfg, Some(host)),
            "a non-loopback Host must be 403 under the default config: {host}"
        );
    }
}

#[test]
fn a_missing_host_header_is_denied() {
    // fail closed：连宿主都无法归属的请求，不该去猜。
    assert!(!host_permitted(&local_only(), None));
}

#[test]
fn the_configured_bind_host_is_always_acceptable() {
    let cfg = McpHttpConfig {
        host: "127.0.0.1".into(),
        ..McpHttpConfig::default()
    };
    assert!(host_permitted(&cfg, Some("127.0.0.1:9999")));
}

// -------------------------------------------------------------------------
// 规则 2 —— allow_remote == true：白名单，空列表一律拒绝
// -------------------------------------------------------------------------

#[test]
fn allow_remote_with_a_matching_host_is_allowed() {
    let cfg = remote_with(&["studio.local", "10.0.0.5"]);
    assert!(host_permitted(&cfg, Some("studio.local:4173")));
    assert!(host_permitted(&cfg, Some("10.0.0.5:4173")));
    // 主机名大小写不敏感。
    assert!(host_permitted(&cfg, Some("STUDIO.local:4173")));
}

#[test]
fn allow_remote_with_a_non_matching_host_is_denied() {
    let cfg = remote_with(&["studio.local"]);
    assert!(!host_permitted(&cfg, Some("10.0.0.9:4173")));
}

#[test]
fn allow_remote_with_an_empty_allowlist_denies_every_remote_host() {
    // 这里是最要安全的一种情形。「没配白名单」必须读成「什么都不额外允许」，而不是
    // 「全都允许」—— 后者等于让这个远程开关本身成为漏洞。
    let cfg = remote_with(&[]);
    assert!(!host_permitted(&cfg, Some("10.0.0.5:4173")));
    assert!(!host_permitted(&cfg, Some("studio.local")));
    // 回环仍要能通，`port_registry::healthz` 正靠这一点在只含内网地址的白名单下继续
    // 报绿。
    assert!(host_permitted(&cfg, Some("127.0.0.1:4173")));
}

#[test]
fn allow_remote_still_denies_when_the_switch_is_off() {
    // 光有一份非空白名单自己不起作用 —— 没有开关时，绑定内网本身是个矛盾，`validate`
    // 会拒绝。
    let cfg = McpHttpConfig {
        allow_remote: false,
        allowed_hosts: vec!["studio.local".into()],
        ..McpHttpConfig::default()
    };
    assert!(!host_permitted(&cfg, Some("studio.local")));
}

#[test]
fn a_star_entry_matches_any_host() {
    let cfg = remote_with(&["*"]);
    assert!(host_permitted(&cfg, Some("studio.local:4173")));
    assert!(host_permitted(&cfg, Some("10.0.0.5:4173")));
    assert!(host_permitted(&cfg, Some("anything.example.com")));
    assert!(
        !host_permitted(&cfg, None),
        "wildcard is not a licence to skip the header"
    );
}

// -------------------------------------------------------------------------
// 规则 3 —— Origin
// -------------------------------------------------------------------------

#[test]
fn a_request_without_an_origin_is_allowed() {
    // curl / Claude Code / Claude Desktop 根本不发这个头；强制要求会把所有真实 AI
    // 客户端挡在门外。
    let cfg = McpHttpConfig::default();
    assert!(origin_permitted(&cfg, None));
    assert!(check_access(&cfg, Some("127.0.0.1:4173"), None).is_ok());
}

#[test]
fn an_origin_outside_the_allowlist_is_denied() {
    let cfg = McpHttpConfig {
        allowed_origins: vec!["https://claude.ai".into()],
        ..McpHttpConfig::default()
    };
    assert!(origin_permitted(&cfg, Some("https://claude.ai")));
    assert!(!origin_permitted(&cfg, Some("https://evil.example")));
    // 空白名单遇到浏览器形状的请求要拒绝 —— 默认配置并不是给浏览器用的端点。
    assert!(!origin_permitted(
        &McpHttpConfig::default(),
        Some("https://evil.example")
    ));
}

#[test]
fn a_star_origin_entry_matches_any_origin() {
    let cfg = McpHttpConfig {
        allowed_origins: vec!["*".into()],
        ..McpHttpConfig::default()
    };
    assert!(origin_permitted(&cfg, Some("https://anything.example")));
}

#[test]
fn origin_check_runs_after_the_host_check() {
    // 两项都失败的请求必须报出 host，好让消息指向用户最可能弄错的那一处。
    let cfg = McpHttpConfig::default();
    let err = check_access(&cfg, Some("10.0.0.5:4173"), Some("https://evil.example"))
        .expect_err("must deny");
    assert!(err.contains("host"), "got: {err}");
}

// -------------------------------------------------------------------------
// router 挂载
// -------------------------------------------------------------------------

#[test]
fn a_custom_path_is_also_served_on_the_canonical_mcp_route() {
    // `port_registry::healthz` 探的是写死的 `/mcp/healthz`，每个已配置好的 AI 客户端也都
    // 指着 `/mcp`。没有这个别名，一次改名就会悄悄打断 supervisor 的存活探测。
    let cfg = McpHttpConfig {
        path: "/ai/mcp".into(),
        ..McpHttpConfig::default()
    };
    assert_eq!(mounted_prefixes(&cfg), vec!["/ai/mcp", "/mcp"]);
    let (json_rpc, healthz, tools) = route_paths("/ai/mcp");
    assert_eq!(json_rpc, "/ai/mcp");
    assert_eq!(healthz, "/ai/mcp/healthz");
    assert_eq!(tools, "/ai/mcp/tools");
}

#[test]
fn the_default_path_is_not_mounted_twice() {
    // 把 `/mcp` 与自身合并会让 axum panic，所以配置路径本身就是 `/mcp` 时必须跳过
    // 这个别名。
    assert_eq!(mounted_prefixes(&McpHttpConfig::default()), vec!["/mcp"]);
}

#[test]
fn a_trailing_slash_still_yields_a_single_mcp_mount() {
    let cfg = McpHttpConfig {
        path: "/mcp/".into(),
        ..McpHttpConfig::default()
    };
    assert_eq!(mounted_prefixes(&cfg), vec!["/mcp"]);
}

// -------------------------------------------------------------------------
// 路径归一
// -------------------------------------------------------------------------

#[test]
fn paths_normalise_to_leading_slash_without_trailing_slash() {
    let cases = [
        ("/mcp", "/mcp"),
        ("mcp", "/mcp"),
        ("/mcp/", "/mcp"),
        ("/ai/mcp/", "/ai/mcp"),
        ("  /ai/mcp  ", "/ai/mcp"),
        ("/", "/mcp"),
        ("", "/mcp"),
    ];
    for (input, expected) in cases {
        let cfg = McpHttpConfig {
            path: input.to_string(),
            ..McpHttpConfig::default()
        };
        assert_eq!(cfg.normalized_path(), expected, "input: {input:?}");
    }
}

// -------------------------------------------------------------------------
// 校验 —— 自相矛盾的组合
// -------------------------------------------------------------------------

#[test]
fn a_non_loopback_bind_without_allow_remote_is_rejected() {
    let cfg = McpHttpConfig {
        host: "0.0.0.0".into(),
        allow_remote: false,
        ..McpHttpConfig::default()
    };
    let err = cfg
        .validate()
        .expect_err("must refuse LAN bind with the guard closed");
    assert!(err.to_string().contains("allowRemote"), "got: {err}");
}

#[test]
fn a_non_loopback_bind_with_allow_remote_is_accepted() {
    let cfg = McpHttpConfig {
        host: "0.0.0.0".into(),
        allow_remote: true,
        ..McpHttpConfig::default()
    };
    assert!(cfg.validate().is_ok());
}

#[test]
fn loopback_binds_validate_without_allow_remote() {
    for host in ["127.0.0.1", "localhost", "::1"] {
        let cfg = McpHttpConfig {
            host: host.to_string(),
            ..McpHttpConfig::default()
        };
        assert!(cfg.validate().is_ok(), "host {host} must validate");
    }
}

#[test]
fn an_empty_host_is_rejected() {
    let cfg = McpHttpConfig {
        host: "  ".into(),
        ..McpHttpConfig::default()
    };
    assert!(cfg.validate().is_err());
}

// -------------------------------------------------------------------------
// 辅助函数
// -------------------------------------------------------------------------

#[test]
fn the_router_builds_for_every_mount_shape() {
    // 走真实的 `build_router_with_config` 合并 + 中间件接线，而不只测那个纯前缀辅助
    // 函数。重复合并（axum 会 panic）或状态类型声明错误，都会在此暴露而不是在 daemon
    // 启动时。
    for path in ["/mcp", "/mcp/", "mcp", "/ai/mcp", "/", ""] {
        let cfg = McpHttpConfig {
            path: path.to_string(),
            ..McpHttpConfig::default()
        };
        let _router = build_router_with_config(Arc::new(test_state()), &cfg);
    }
}

/// `resources/list` 要把指南列出来，且 `resources/read` 能把它读回来。
///
/// 这两个方法是 MCP 协议里的标准方法，客户端按 uri 拉资源时走的就是它们。
#[test]
fn the_resources_methods_serve_the_authoring_guide() {
    let listed = handle_resources_read(
        None,
        Some(serde_json::json!({ "uri": crate::mcp::resources::SPEC_AUTHORING_URI })),
    );
    let payload = listed.result.expect("resources/read must succeed");
    let contents = payload
        .get("contents")
        .and_then(|c| c.as_array())
        .expect("contents array");
    assert_eq!(contents.len(), 1);
    let text = contents[0]["text"].as_str().expect("text");
    let guide: serde_json::Value = serde_json::from_str(text).expect("the guide is JSON");
    assert!(
        guide["calls"].as_array().is_some_and(|c| !c.is_empty()),
        "指南要给出调用顺序：{guide}"
    );
}

/// 不认识的 uri 必须回「参数不合法」，而不是回一份空内容。
#[test]
fn reading_an_unknown_resource_uri_is_refused() {
    let res = handle_resources_read(
        None,
        Some(serde_json::json!({ "uri": "simple-post://nope" })),
    );
    let err = res.error.expect("an unknown uri must be an error");
    assert_eq!(err.code, -32602);
    assert!(
        err.message.contains("simple-post://nope"),
        "错误信息要点名那个 uri：{}",
        err.message
    );
}

/// `initialize` 必须声明 resources 能力，否则客户端不会去调 `resources/list`。
#[test]
fn initialize_declares_the_resources_capability() {
    let res = handle_initialize(None, None);
    let caps = res
        .result
        .expect("initialize must succeed")
        .get("capabilities")
        .cloned()
        .expect("capabilities");
    assert!(
        caps.get("resources").is_some(),
        "capabilities 里必须有 resources：{caps}"
    );
}

/// `AppState`，它的池被 router 构建与 `tools/list` 测试借用；`tools/list` 只读静态注册表，
/// 不会查询这份未建表的内存数据库。
fn test_state() -> AppState {
    AppState {
        pool: r2d2::Pool::builder()
            .max_size(1)
            .build(r2d2_sqlite::SqliteConnectionManager::memory())
            .expect("in-memory pool"),
        started_at: std::time::Instant::now(),
    }
}

#[tokio::test]
async fn tools_list_handler_always_returns_only_gateway_tools() {
    let body =
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }).to_string();
    let response = handle_mcp_post(State(Arc::new(test_state())), HeaderMap::new(), body).await;
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    let names: Vec<&str> = parsed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["api_search", "api_call"]);
}

// -------------------------------------------------------------------------
// 通配绑定不是「配置的绑定 host」
// -------------------------------------------------------------------------

/// 绑 `0.0.0.0` 时，`Host: 0.0.0.0` 不能借「等于绑定 host」这条捷径通过。
#[test]
fn a_wildcard_bind_does_not_whitelist_the_wildcard_host_header() {
    let cfg = McpHttpConfig {
        host: "0.0.0.0".into(),
        allow_remote: true,
        ..McpHttpConfig::default()
    };
    assert!(
        !host_permitted(&cfg, Some("0.0.0.0")),
        "Host: 0.0.0.0 撞上了通配绑定，必须被拒"
    );
    assert!(
        host_permitted(&cfg, Some("127.0.0.1:4333")),
        "回环 Host 不受影响"
    );
}

/// 通配绑定下，显式白名单命中的 Host 仍然通过。
#[test]
fn a_wildcard_bind_still_accepts_an_allowlisted_host() {
    let cfg = McpHttpConfig {
        host: "0.0.0.0".into(),
        ..remote_with(&["studio.local"])
    };
    assert!(host_permitted(&cfg, Some("studio.local:4173")));
}

// -------------------------------------------------------------------------
// JSON-RPC notification 语义
// -------------------------------------------------------------------------

async fn dispatch_envelope(body: serde_json::Value) -> (axum::http::StatusCode, Vec<u8>) {
    dispatch_raw(&HeaderMap::new(), &body.to_string()).await
}

async fn dispatch_raw(headers: &HeaderMap, body: &str) -> (axum::http::StatusCode, Vec<u8>) {
    let response = dispatch_mcp_request(Arc::new(test_state()), headers, body).await;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("read body");
    (status, bytes.to_vec())
}

#[tokio::test]
async fn a_notification_without_id_returns_202_with_no_body() {
    for body in [
        serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/cancelled" }),
        serde_json::json!({ "jsonrpc": "2.0", "method": "ping" }),
        serde_json::json!({ "jsonrpc": "2.0", "method": "no/such" }),
    ] {
        let (status, bytes) = dispatch_envelope(body.clone()).await;
        assert_eq!(status, axum::http::StatusCode::ACCEPTED, "{body}");
        assert!(bytes.is_empty(), "notification 不得回响应体：{body}");
    }
}

#[tokio::test]
async fn malformed_json_batches_and_bad_versions_return_http_400() {
    let (status, bytes) = dispatch_raw(&HeaderMap::new(), "{not json").await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["error"]["code"], -32700);

    for batch in [
        "[]".to_string(),
        r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#.to_string(),
        "123".to_string(),
    ] {
        let (status, bytes) = dispatch_raw(&HeaderMap::new(), &batch).await;
        assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{batch}");
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["error"]["code"], -32600, "{batch}");
    }

    let (status, _) = dispatch_raw(
        &HeaderMap::new(),
        r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);

    let mut headers = HeaderMap::new();
    headers.insert("mcp-protocol-version", "1999-01-01".parse().unwrap());
    let (status, bytes) =
        dispatch_raw(&headers, r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#).await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["error"]["code"], -32600);

    for supported in SUPPORTED_PROTOCOL_VERSIONS {
        headers.insert("mcp-protocol-version", supported.parse().unwrap());
        let (status, _) =
            dispatch_raw(&headers, r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#).await;
        assert_eq!(status, axum::http::StatusCode::OK, "{supported}");
    }
}

#[tokio::test]
async fn initialize_negotiates_protocol_version() {
    for supported in SUPPORTED_PROTOCOL_VERSIONS {
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": supported }
        });
        let (status, bytes) = dispatch_envelope(body).await;
        assert_eq!(status, axum::http::StatusCode::OK);
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["result"]["protocolVersion"], supported);
    }

    for params in [
        serde_json::json!({ "protocolVersion": "1999-01-01" }),
        serde_json::json!({}),
    ] {
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": params
        });
        let (_, bytes) = dispatch_envelope(body).await;
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value["result"]["protocolVersion"],
            SUPPORTED_PROTOCOL_VERSIONS[0]
        );
    }
}

#[tokio::test]
async fn a_notification_method_with_id_is_answered_as_a_request() {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "notifications/initialized"
    });
    let (status, bytes) = dispatch_envelope(body).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let response: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON-RPC response");
    assert_eq!(response["jsonrpc"], "2.0");
    assert_eq!(response["id"], 7);
    assert!(
        response.get("result").is_some(),
        "带 id 必须回结构化响应：{response}"
    );
    assert!(response.get("error").is_none(), "{response}");
}

#[tokio::test]
async fn an_explicit_null_id_is_a_request_not_a_notification() {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": null,
        "method": "ping"
    });
    let (status, bytes) = dispatch_envelope(body).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let response: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON-RPC response");
    assert_eq!(response["id"], serde_json::Value::Null);
    assert!(response.get("result").is_some(), "{response}");
}

/// 走真实 socket 的 Streamable HTTP 往返：验证 `/mcp` 与 `/mcp/` 双挂载、GET 405、
/// 通知 202 与协议头协商在同一路由器上同时成立。
#[tokio::test]
async fn streamable_http_serves_both_slash_variants_and_405_for_get() {
    let router = build_router_with_config(Arc::new(test_state()), &McpHttpConfig::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let client = reqwest::Client::new();
    let base = format!("http://{addr}");
    let result = async {
        for path in ["/mcp", "/mcp/"] {
            let response = client
                .post(format!("{base}{path}"))
                .header("Content-Type", "application/json")
                .body(
                    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#,
                )
                .send()
                .await
                .expect("initialize request");
            assert_eq!(response.status(), reqwest::StatusCode::OK, "{path}");
            assert!(response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("application/json")));
            let body: Value = response.json().await.expect("json body");
            assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
        }

        let list = client
            .post(format!("{base}/mcp/"))
            .header("Content-Type", "application/json")
            .header("MCP-Protocol-Version", "2025-06-18")
            .body(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#)
            .send()
            .await
            .expect("tools/list request");
        assert_eq!(list.status(), reqwest::StatusCode::OK);
        let listed: Value = list.json().await.expect("tools json");
        assert_eq!(listed["result"]["tools"].as_array().map(Vec::len), Some(2));

        let notification = client
            .post(format!("{base}/mcp"))
            .header("Content-Type", "application/json")
            .header("MCP-Protocol-Version", "2025-06-18")
            .body(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .send()
            .await
            .expect("notification request");
        assert_eq!(notification.status(), reqwest::StatusCode::ACCEPTED);
        assert!(notification.bytes().await.expect("bytes").is_empty());

        let get_sse = client
            .get(format!("{base}/mcp"))
            .send()
            .await
            .expect("GET request");
        assert_eq!(get_sse.status(), reqwest::StatusCode::METHOD_NOT_ALLOWED);
    }
    .await;

    server.abort();
    result
}
