//! `GET /api/settings/backup` 的线上形状。
//!
//! 一次性的 SQLite 库 + 空 SPA 目录，router 绑在 loopback 的临时端口上。

use std::net::SocketAddr;
use std::path::PathBuf;

use crate::web_api::{build_router, WebState};

/// 建一个已写好一格偏好的临时库，并把 router 挂到临时端口上。
async fn serve_test_router() -> (SocketAddr, PathBuf) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);

    let dir = std::env::temp_dir().join(format!(
        "simple-post-web-backup-{}-{id}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");

    let spa_dir = dir.join("spa");
    std::fs::create_dir_all(&spa_dir).expect("spa dir");

    let pool = crate::db::init(&dir).expect("db init");
    crate::db::with_tx(&pool, |c| {
        crate::db::preferences::set(c, "mcp.policy", &"read_only")
    })
    .expect("写偏好");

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

/// 响应体是 camelCase 的 `fileName` / `content`，`content` 能解析且 `preferences` 是对象。
#[tokio::test]
async fn the_backup_route_returns_camel_case_fields_and_parseable_json() {
    let (addr, dir) = serve_test_router().await;
    let client = reqwest::Client::new();

    let response = client
        .get(format!("http://{addr}/api/settings/backup"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = response.json().await.expect("json body");

    let file_name = body["fileName"].as_str().expect("fileName is a string");
    assert!(
        file_name.starts_with("settings-backup-"),
        "got: {file_name}"
    );
    assert!(file_name.ends_with(".json"), "got: {file_name}");

    let content = body["content"].as_str().expect("content is a string");
    let doc: serde_json::Value = serde_json::from_str(content).expect("content is JSON");
    assert!(
        doc["preferences"].is_object(),
        "preferences 该是对象: {}",
        doc["preferences"]
    );
    assert_eq!(doc["preferences"]["mcp.policy"], "read_only");

    let _ = std::fs::remove_dir_all(&dir);
}
