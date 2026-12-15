//! `servers[0].url` 的 host / basePath 拆分，以及多服务器降级。

use super::support::{dropped, first_endpoint, ir_of};

#[test]
fn the_server_url_splits_into_a_host_and_a_path_prefix() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "servers": [ { "url": "https://api.example.com/v2" } ],
          "paths": { "/users": { "get": { "responses": { "200": {} } } } }
        }"#,
    );
    let ep = first_endpoint(&ex);
    assert_eq!(ep.path, "/v2/users", "url 字段只存 path，host 不进去");
    let cell = ex.modules[0].base_url.as_ref().expect("模块那一格");
    assert_eq!(cell.url, "https://api.example.com");
    assert!(cell.rewrites.is_empty());
}

#[test]
fn a_second_server_entry_is_reported_because_the_model_has_one_url_per_module() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "servers": [
            { "url": "https://a.example.com" },
            { "url": "https://b.example.com" }
          ],
          "paths": { "/users": { "get": { "responses": { "200": {} } } } }
        }"#,
    );
    assert_eq!(
        ex.modules[0].base_url.as_ref().expect("模块那一格").url,
        "https://a.example.com"
    );
    assert_eq!(dropped(&ex), vec!["https://b.example.com"]);
}

#[test]
fn path_level_servers_override_the_document_servers() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "servers": [ { "url": "https://root.example.com/root" } ],
          "paths": {
            "/users": {
              "servers": [ { "url": "https://path.example.com/v1" } ],
              "get": { "responses": { "200": {} } }
            }
          }
        }"#,
    );
    let ep = first_endpoint(&ex);
    assert_eq!(
        ep.base_url_override.as_deref(),
        Some("https://path.example.com")
    );
    assert_eq!(
        ep.path, "/v1/users",
        "路径前缀取 path 级 server 的 basePath"
    );
    assert_eq!(
        ex.modules[0].base_url.as_ref().expect("模块那一格").url,
        "https://root.example.com",
        "文档级 server 仍归模块那一格"
    );
}

#[test]
fn operation_level_servers_win_over_path_and_document_servers() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "servers": [ { "url": "https://root.example.com/root" } ],
          "paths": {
            "/users": {
              "servers": [ { "url": "https://path.example.com/v1" } ],
              "get": {
                "servers": [ { "url": "https://op.example.com/v2" } ],
                "responses": { "200": {} }
              }
            }
          }
        }"#,
    );
    let ep = first_endpoint(&ex);
    assert_eq!(
        ep.base_url_override.as_deref(),
        Some("https://op.example.com")
    );
    assert_eq!(ep.path, "/v2/users");
}

#[test]
fn a_relative_endpoint_server_keeps_its_prefix_and_disables_the_module_host() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "servers": [ { "url": "https://root.example.com/root" } ],
          "paths": {
            "/users": {
              "get": {
                "servers": [ { "url": "/v1" } ],
                "responses": { "200": {} }
              }
            }
          }
        }"#,
    );
    let ep = first_endpoint(&ex);
    assert_eq!(ep.base_url_override.as_deref(), Some(""));
    assert_eq!(ep.path, "/v1/users", "不能把根 basePath 叠上");
    assert!(
        ex.diagnostics
            .iter()
            .any(|d| d.message.contains("没有 host")),
        "相对 server 地址要出声：{:?}",
        ex.diagnostics
    );
}

#[test]
fn multiple_servers_on_an_operation_take_the_first_and_report_the_rest() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "paths": {
            "/users": {
              "get": {
                "servers": [
                  { "url": "https://a.example.com" },
                  { "url": "https://b.example.com" }
                ],
                "responses": { "200": {} }
              }
            }
          }
        }"#,
    );
    let ep = first_endpoint(&ex);
    assert_eq!(
        ep.base_url_override.as_deref(),
        Some("https://a.example.com")
    );
    assert_eq!(dropped(&ex), vec!["https://b.example.com"]);
    assert!(
        ex.diagnostics
            .iter()
            .any(|d| d.pointer == "/paths/~1users/get/servers"),
        "诊断指针要指向 operation 的 servers：{:?}",
        ex.diagnostics
    );
}
