//! auth 只读选中方案的那一份载荷；位置表达不了时整段丢弃并出声。

use serde_json::json;
use simple_post_core::domain::{ApiKeyLocation, AuthType};

use crate::diagnostics::Severity;

use super::support::{endpoints_in_order, parse_ok};

#[test]
fn auth_payloads_are_only_read_for_the_selected_scheme() {
    let parsed = parse_ok(&json!({
        "info": { "name": "n" },
        "item": [
            {
                "name": "basic",
                "request": {
                    "method": "GET",
                    "auth": {
                        "type": "basic",
                        "basic": [
                            { "key": "username", "value": "u" },
                            { "key": "password", "value": "p" }
                        ]
                    },
                    "url": "https://api.example.com/a"
                }
            },
            {
                "name": "apikey query",
                "request": {
                    "method": "GET",
                    "auth": {
                        "type": "apikey",
                        "apikey": [
                            { "key": "key", "value": "X-Key" },
                            { "key": "value", "value": "k-1" },
                            { "key": "in", "value": "query" }
                        ]
                    },
                    "url": "https://api.example.com/b"
                }
            },
            {
                "name": "apikey cookie",
                "request": {
                    "method": "GET",
                    "auth": {
                        "type": "apikey",
                        "apikey": [{ "key": "in", "value": "cookie" }]
                    },
                    "url": "https://api.example.com/c"
                }
            },
            {
                "name": "noauth",
                "request": {
                    "method": "GET",
                    "auth": { "type": "noauth" },
                    "url": "https://api.example.com/d"
                }
            }
        ]
    }));

    let ex = &parsed.exchange;
    let eps = endpoints_in_order(ex);
    assert_eq!(eps.len(), 4);
    let basic = &eps[0].auth;
    assert_eq!(basic.kind, AuthType::Basic);
    assert_eq!(basic.basic.as_ref().unwrap().username, "u");
    assert_eq!(basic.basic.as_ref().unwrap().password, "p");

    let apikey = &eps[1].auth;
    assert_eq!(apikey.kind, AuthType::Apikey);
    let ak = apikey.apikey.as_ref().unwrap();
    assert_eq!(ak.key, "X-Key");
    assert_eq!(ak.value, "k-1");
    assert_eq!(ak.in_location, ApiKeyLocation::Query);

    // cookie 位置表达不了：整段丢弃 + 出声，不猜成 header。
    assert_eq!(eps[2].auth.kind, AuthType::None);
    assert_eq!(ex.diagnostics.len(), 1);
    assert_eq!(ex.diagnostics[0].severity, Severity::Warn);
    assert_eq!(
        ex.diagnostics[0].dropped.as_deref(),
        Some("apikey auth（in: cookie）")
    );

    assert_eq!(eps[3].auth.kind, AuthType::None);
}

#[test]
fn collection_and_folder_auth_are_inherited_and_request_auth_wins() {
    let parsed = parse_ok(&json!({
        "info": { "name": "n" },
        "auth": {
            "type": "bearer",
            "bearer": [{ "key": "token", "value": "root-tok" }]
        },
        "item": [
            {
                "name": "继承集合",
                "request": { "method": "GET", "url": "https://api.example.com/a" }
            },
            {
                "name": "文件夹",
                "auth": {
                    "type": "basic",
                    "basic": [
                        { "key": "username", "value": "folder-u" },
                        { "key": "password", "value": "folder-p" }
                    ]
                },
                "item": [
                    {
                        "name": "继承文件夹",
                        "request": { "method": "GET", "url": "https://api.example.com/b" }
                    },
                    {
                        "name": "自带 auth",
                        "request": {
                            "method": "GET",
                            "auth": {
                                "type": "bearer",
                                "bearer": [{ "key": "token", "value": "own-tok" }]
                            },
                            "url": "https://api.example.com/c"
                        }
                    },
                    {
                        "name": "显式 noauth",
                        "request": {
                            "method": "GET",
                            "auth": { "type": "noauth" },
                            "url": "https://api.example.com/d"
                        }
                    },
                    {
                        "name": "子文件夹",
                        "auth": {
                            "type": "apikey",
                            "apikey": [
                                { "key": "key", "value": "X-Key" },
                                { "key": "value", "value": "child-k" },
                                { "key": "in", "value": "query" }
                            ]
                        },
                        "item": [
                            {
                                "name": "继承子文件夹",
                                "request": { "method": "GET", "url": "https://api.example.com/e" }
                            },
                            {
                                "name": "子级 noauth",
                                "request": {
                                    "method": "GET",
                                    "auth": { "type": "noauth" },
                                    "url": "https://api.example.com/f"
                                }
                            }
                        ]
                    }
                ]
            }
        ]
    }));

    let ex = &parsed.exchange;
    assert!(ex.diagnostics.is_empty(), "{:?}", ex.diagnostics);
    let eps = endpoints_in_order(ex);
    let auth_of = |name: &str| {
        eps.iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("没有找到端点 {name}"))
            .auth
            .clone()
    };

    let root = auth_of("继承集合");
    assert_eq!(root.kind, AuthType::Bearer);
    assert_eq!(root.bearer.as_deref(), Some("root-tok"));

    let folder = auth_of("继承文件夹");
    assert_eq!(folder.kind, AuthType::Basic);
    assert_eq!(folder.basic.as_ref().unwrap().username, "folder-u");
    assert_eq!(folder.basic.as_ref().unwrap().password, "folder-p");

    let own = auth_of("自带 auth");
    assert_eq!(own.kind, AuthType::Bearer);
    assert_eq!(own.bearer.as_deref(), Some("own-tok"));

    assert_eq!(auth_of("显式 noauth").kind, AuthType::None);

    let nested = auth_of("继承子文件夹");
    assert_eq!(nested.kind, AuthType::Apikey);
    let ak = nested.apikey.as_ref().unwrap();
    assert_eq!(ak.key, "X-Key");
    assert_eq!(ak.value, "child-k");
    assert_eq!(ak.in_location, ApiKeyLocation::Query);

    assert_eq!(auth_of("子级 noauth").kind, AuthType::None);
}
