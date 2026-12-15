//! URL 三段落法：path / params / 一台 server，以及拆不出 host 时的降级。

use serde_json::json;

use crate::diagnostics::Severity;

use super::support::{collection_fixture, endpoints_in_order, parse_ok};

#[test]
fn url_splits_into_path_params_and_the_module_cell() {
    let parsed = parse_ok(&collection_fixture());
    let ep = &parsed.exchange.modules[0].collections[0].collections[0].endpoints[0];
    // raw 里的 `?` 之后归 params，host 归模块那一格，path 里两者都不该剩。
    assert_eq!(ep.path, "/orders/{{order_id}}");
    assert!(!ep.path.contains("?"));
    assert!(!ep.path.contains("api.example.com"));
    assert_eq!(ep.params.len(), 1);
    assert_eq!(ep.params[0].value, "true");
    assert_eq!(
        parsed.exchange.modules[0]
            .base_url
            .as_ref()
            .expect("模块那一格")
            .url,
        "https://api.example.com"
    );

    // 没有 raw 时由 protocol/host/path 拼回，同样要拆出 host。
    let no_raw = json!({
        "info": { "name": "n" },
        "item": [{
            "name": "x",
            "request": {
                "method": "GET",
                "url": {
                    "protocol": "http",
                    "host": ["localhost", "8080"],
                    "path": ["ping"],
                    "query": [{ "key": "a", "value": "1" }, { "key": "b", "value": "2", "disabled": true }]
                }
            }
        }]
    });
    let parsed = parse_ok(&no_raw);
    let ep = &parsed.exchange.modules[0].endpoints[0];
    assert_eq!(ep.path, "/ping");
    // 端口留在地址里。
    assert_eq!(
        parsed.exchange.modules[0]
            .base_url
            .as_ref()
            .expect("模块那一格")
            .url,
        "http://localhost:8080"
    );
    assert_eq!(ep.params.len(), 2);
    assert!(ep.params[0].enabled);
    assert!(!ep.params[1].enabled);

    // 整体占位 host 拆成端点自己的地址，不留在 path 里，也不进模块那一格。
    let placeholder = json!({
        "info": { "name": "n" },
        "item": [{
            "name": "x",
            "request": { "method": "GET", "url": "{{baseUrl}}/users" }
        }]
    });
    let parsed = parse_ok(&placeholder);
    let ex = &parsed.exchange;
    let ep = &ex.modules[0].endpoints[0];
    assert_eq!(ep.path, "/users");
    assert_eq!(ep.base_url_override.as_deref(), Some("{{baseUrl}}"));
    assert!(ex.modules[0].base_url.is_none());
    assert!(ex.diagnostics.is_empty(), "{:?}", ex.diagnostics);

    // 带 scheme 的占位符 host 同样拆开。
    let scheme_placeholder = json!({
        "info": { "name": "n" },
        "item": [{
            "name": "x",
            "request": { "method": "GET", "url": "https://{{host}}/users" }
        }]
    });
    let parsed = parse_ok(&scheme_placeholder);
    let ex = &parsed.exchange;
    let ep = &ex.modules[0].endpoints[0];
    assert_eq!(ep.path, "/users");
    assert_eq!(ep.base_url_override.as_deref(), Some("https://{{host}}"));
    assert!(ex.modules[0].base_url.is_none());
    assert!(ex.diagnostics.is_empty(), "{:?}", ex.diagnostics);
}

#[test]
fn a_placeholder_host_does_not_become_the_module_base_url() {
    let parsed = parse_ok(&json!({
        "info": { "name": "n" },
        "item": [
            {
                "name": "variable host first",
                "request": { "method": "GET", "url": "{{baseUrl}}/users" }
            },
            {
                "name": "real host second",
                "request": { "method": "GET", "url": "https://api.example.com/health" }
            }
        ]
    }));
    let ex = &parsed.exchange;
    assert_eq!(
        ex.modules[0]
            .base_url
            .as_ref()
            .expect("真实 host 仍应成为模块地址")
            .url,
        "https://api.example.com"
    );
    let eps = endpoints_in_order(ex);
    assert_eq!(eps.len(), 2);
    assert_eq!(eps[0].path, "/users");
    assert_eq!(eps[0].base_url_override.as_deref(), Some("{{baseUrl}}"));
}

#[test]
fn urls_keep_ports_and_ipv4_octets_are_not_ports() {
    // 完整地址里的非默认端口原样留在端点自己的地址里。
    let with_port = parse_ok(&json!({
        "info": { "name": "n" },
        "item": [{
            "name": "x",
            "request": { "method": "GET", "url": "https://api.example.com:8443/users" }
        }]
    }));
    let ep = &with_port.exchange.modules[0].endpoints[0];
    assert_eq!(ep.path, "/users");
    assert_eq!(
        ep.base_url_override.as_deref(),
        Some("https://api.example.com:8443")
    );
    assert!(with_port.exchange.diagnostics.is_empty());

    // 没有 raw 时由对象重建：数字 IPv4 段不能当端口，独立的 `port` 要保留。
    let ipv4 = parse_ok(&json!({
        "info": { "name": "n" },
        "item": [{
            "name": "x",
            "request": {
                "method": "GET",
                "url": {
                    "protocol": "http",
                    "host": ["127", "0", "0", "1"],
                    "port": "8080",
                    "path": ["v1", "ping"]
                }
            }
        }]
    }));
    let ep = &ipv4.exchange.modules[0].endpoints[0];
    assert_eq!(ep.path, "/v1/ping");
    assert_eq!(
        ep.base_url_override.as_deref(),
        Some("http://127.0.0.1:8080")
    );
    assert_eq!(
        ipv4.exchange.modules[0]
            .base_url
            .as_ref()
            .expect("真实地址进模块那一格")
            .url,
        "http://127.0.0.1:8080"
    );
    assert!(ipv4.exchange.diagnostics.is_empty());

    // 四段纯数字没有 port 字段时是 IPv4，不是 `127.0.0:1`。
    let ipv4_only = parse_ok(&json!({
        "info": { "name": "n" },
        "item": [{
            "name": "x",
            "request": {
                "method": "GET",
                "url": {
                    "protocol": "https",
                    "host": ["127", "0", "0", "1"],
                    "path": ["status"]
                }
            }
        }]
    }));
    let ep = &ipv4_only.exchange.modules[0].endpoints[0];
    assert_eq!(ep.base_url_override.as_deref(), Some("https://127.0.0.1"));
    assert_eq!(ep.path, "/status");
}

/// 一份只有一条请求、响应用例由调用方给的集合。
fn collection_with_responses(responses: serde_json::Value) -> serde_json::Value {
    json!({
        "info": {
            "name": "演示",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
        },
        "item": [{
            "name": "ping",
            "request": {
                "method": "GET",
                "url": { "raw": "https://api.example.com/ping", "path": ["ping"] }
            },
            "response": responses
        }]
    })
}

#[test]
fn saved_examples_become_response_definitions() {
    let parsed = parse_ok(&collection_with_responses(json!([{
        "name": "OK",
        "code": 200,
        "status": "OK",
        "header": [{ "key": "Content-Type", "value": "application/json; charset=utf-8" }],
        "body": "{\"id\":1}"
    }])));
    let ep = &parsed.exchange.modules[0].endpoints[0];
    assert_eq!(ep.responses.len(), 1);
    assert_eq!(ep.responses[0].status, "200");
    assert_eq!(ep.responses[0].description, "OK");
    // 参数属于这份报文，不属于「这个响应是什么类型」。
    assert_eq!(ep.responses[0].content_type, "application/json");
    assert_eq!(ep.responses[0].example.as_deref(), Some("{\"id\":1}"));
    // Postman 没有响应 schema 这个构造，从正文反推就是猜。
    assert!(ep.responses[0].schema.is_none());
}

#[test]
fn a_repeated_code_keeps_one_definition_and_names_the_rest() {
    let parsed = parse_ok(&collection_with_responses(json!([
        { "name": "第一次", "code": 200, "status": "OK" },
        { "name": "第二次", "code": 200, "status": "OK" }
    ])));
    let ep = &parsed.exchange.modules[0].endpoints[0];
    // 状态码重复会让落库校验拒绝整次导入，故导入时就收成一条。
    assert_eq!(ep.responses.len(), 1);
    assert!(
        parsed
            .exchange
            .diagnostics
            .iter()
            .any(|d| { d.severity == Severity::Warn && d.dropped.as_deref() == Some("200") }),
        "丢掉的重复状态码要点名：{:?}",
        parsed.exchange.diagnostics
    );
}

#[test]
fn a_content_type_that_is_not_a_media_type_is_dropped_and_diagnosed() {
    let parsed = parse_ok(&collection_with_responses(json!([{
        "code": 200,
        "status": "OK",
        "header": [{ "key": "Content-Type", "value": "invalid" }]
    }])));
    let ep = &parsed.exchange.modules[0].endpoints[0];
    assert_eq!(ep.responses[0].content_type, "");
    assert!(
        parsed
            .exchange
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Warn
                && d.dropped.as_deref() == Some("Content-Type: invalid")),
        "丢掉的值要点名：{:?}",
        parsed.exchange.diagnostics
    );
}
