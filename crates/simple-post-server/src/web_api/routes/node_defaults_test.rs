//! 继承配置路由的真实请求：未配置时回全空、PATCH 后读回、接口节点带 Header 回 400。

use std::net::SocketAddr;
use std::path::PathBuf;

use crate::web_api::{build_router, WebState};

async fn serve_test_router() -> (SocketAddr, PathBuf) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);

    let dir = std::env::temp_dir().join(format!(
        "simple-post-web-node-defaults-{}-{id}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");

    let spa_dir = dir.join("spa");
    std::fs::create_dir_all(&spa_dir).expect("spa dir");

    let pool = crate::db::init(&dir).expect("db init");
    let state = WebState {
        pool,
        daemon: crate::daemon_supervisor::McpDaemonHandle::new(),
        data_dir: dir.clone(),
        password: None,
        base_path: None,
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let router = build_router(state, spa_dir);
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (addr, dir)
}

/// 初始化一个项目、一个模块、一个集合与一个接口。
fn seed(dir: &std::path::Path) {
    let pool = crate::db::init(dir).expect("db init");
    crate::db::with_tx(&pool, |c| {
        c.execute_batch(
            "INSERT INTO projects (id, name, color, created_at, updated_at) \
             VALUES ('p1', 'demo', '#000', 1, 1)",
        )?;
        c.execute_batch(
            "INSERT INTO nodes (id, root_id, type, name, sort_order, created_at, updated_at) \
             VALUES ('mod_a', 'p1', 'module', 'A', 0, 1, 1)",
        )?;
        c.execute_batch(
            "INSERT INTO nodes (id, root_id, parent_id, type, name, sort_order, \
                                created_at, updated_at) \
             VALUES ('col_a', 'p1', 'mod_a', 'collection', 'C', 0, 1, 1)",
        )?;
        c.execute_batch(
            "INSERT INTO nodes (id, root_id, parent_id, type, name, sort_order, \
                                created_at, updated_at) \
             VALUES ('ep_a', 'p1', 'col_a', 'endpoint', 'E', 0, 1, 1)",
        )?;
        c.execute_batch(
            "INSERT INTO endpoint_details (node_id, method, url) VALUES ('ep_a', 'GET', '/x')",
        )?;
        Ok(())
    })
    .expect("seed tree");
}

async fn get_json(addr: SocketAddr, path: &str) -> reqwest::Response {
    reqwest::Client::new()
        .get(format!("http://{addr}{path}"))
        .send()
        .await
        .expect("request completes")
}

async fn patch_json(addr: SocketAddr, path: &str, body: serde_json::Value) -> reqwest::Response {
    reqwest::Client::new()
        .patch(format!("http://{addr}{path}"))
        .json(&body)
        .send()
        .await
        .expect("request completes")
}

#[tokio::test]
async fn an_unconfigured_collection_answers_all_empty() {
    let (addr, dir) = serve_test_router().await;
    seed(&dir);

    let response = get_json(addr, "/api/nodes/col_a/defaults").await;
    assert_eq!(response.status(), 200);
    let body: serde_json::Value = response.json().await.expect("json body");
    assert_eq!(body["nodeId"], "col_a");
    assert_eq!(body["headers"], serde_json::json!([]));
    assert_eq!(body["disabledHeaders"], serde_json::json!([]));
    assert_eq!(body["authInheritDisabled"], false);

    let list = get_json(addr, "/api/node-defaults").await;
    let body: serde_json::Value = list.json().await.expect("json body");
    assert_eq!(body, serde_json::json!([]), "没配过的节点不进列表");
}

#[tokio::test]
async fn a_patch_is_read_back() {
    let (addr, dir) = serve_test_router().await;
    seed(&dir);

    let response = patch_json(
        addr,
        "/api/nodes/col_a/defaults",
        serde_json::json!({
            "headers": [{ "id": "h1", "key": "X-App", "value": "app", "enabled": true }],
            "authInheritDisabled": false
        }),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: serde_json::Value = response.json().await.expect("json body");
    assert_eq!(body["headers"][0]["key"], "X-App");

    let read = get_json(addr, "/api/nodes/col_a/defaults").await;
    let body: serde_json::Value = read.json().await.expect("json body");
    assert_eq!(body["headers"][0]["value"], "app");

    let list = get_json(addr, "/api/node-defaults").await;
    let body: serde_json::Value = list.json().await.expect("json body");
    assert_eq!(body[0]["nodeId"], "col_a", "配过的节点要出现在列表里");
}

#[tokio::test]
async fn an_endpoint_may_not_patch_its_own_headers() {
    let (addr, dir) = serve_test_router().await;
    seed(&dir);

    let response = patch_json(
        addr,
        "/api/nodes/ep_a/defaults",
        serde_json::json!({
            "headers": [{ "id": "h1", "key": "X-Ignored", "value": "x", "enabled": true }]
        }),
    )
    .await;
    assert_eq!(
        response.status(),
        400,
        "接口自己的 Header 住在 endpoint-detail"
    );

    // `PATCH /api/nodes/{id}/defaults` 允许接口写后两项：停用一条上级 Header。
    let ok = patch_json(
        addr,
        "/api/nodes/ep_a/defaults",
        serde_json::json!({ "disabledHeaders": ["h1"] }),
    )
    .await;
    assert_eq!(ok.status(), 200);
}
