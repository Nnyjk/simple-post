//! `securitySchemes` → `AuthConfig`：能映射的落 auth，映射不了的出声。

use super::support::{ir_of, warns};

#[test]
fn mappable_security_schemes_become_auth_and_the_rest_are_reported() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "components": {
            "securitySchemes": {
              "bearerAuth": { "type": "http", "scheme": "bearer" },
              "cookieKey": { "type": "apiKey", "name": "sid", "in": "cookie" },
              "oidc": { "type": "openIdConnect", "openIdConnectUrl": "https://example.com/.well-known" }
            }
          },
          "paths": {
            "/a": { "get": { "security": [ { "cookieKey": [] } ], "responses": { "200": {} } } },
            "/b": { "get": { "security": [ { "bearerAuth": [] } ], "responses": { "200": {} } } },
            "/c": { "get": { "security": [ { "oidc": [] } ], "responses": { "200": {} } } }
          }
        }"#,
    );
    let by_path = |p: &str| -> &crate::ir::IrEndpoint {
        ex.modules
            .iter()
            .flat_map(|m| m.endpoints.iter())
            .find(|e| e.path == p)
            .unwrap_or_else(|| panic!("没有 {p}"))
    };
    assert_eq!(
        by_path("/a").auth.kind,
        simple_post_core::domain::AuthType::None,
        "cookie apiKey 映射不了，端点上就没有 auth"
    );
    assert_eq!(
        by_path("/b").auth.kind,
        simple_post_core::domain::AuthType::Bearer
    );
    assert_eq!(
        by_path("/c").auth.kind,
        simple_post_core::domain::AuthType::None
    );
    assert_eq!(warns(&ex).len(), 2, "cookie 与 openIdConnect 各一条");
}

#[test]
fn a_security_requirement_with_a_missing_scheme_is_reported() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "paths": {
            "/a": { "get": { "security": [ { "missingAuth": [] } ], "responses": { "200": {} } } }
          }
        }"#,
    );
    let ep = &ex.modules[0].endpoints[0];
    assert_eq!(ep.auth.kind, simple_post_core::domain::AuthType::None);
    assert!(
        warns(&ex)
            .iter()
            .any(|d| d.dropped.as_deref() == Some("missingAuth")),
        "引用了不存在的 securityScheme 不能静默跳过：{:?}",
        ex.diagnostics
    );
}

#[test]
fn security_or_alternatives_pick_another_requirement_when_the_first_cannot_map() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "components": {
            "securitySchemes": {
              "cookieKey": { "type": "apiKey", "name": "sid", "in": "cookie" },
              "bearerAuth": { "type": "http", "scheme": "bearer" }
            }
          },
          "paths": {
            "/a": {
              "get": {
                "security": [ { "cookieKey": [] }, { "bearerAuth": [] } ],
                "responses": { "200": {} }
              }
            }
          }
        }"#,
    );
    let ep = &ex.modules[0].endpoints[0];
    assert_eq!(ep.auth.kind, simple_post_core::domain::AuthType::Bearer);
    let all = warns(&ex);
    assert!(
        all.iter()
            .any(|d| d.dropped.as_deref() == Some("cookieKey")),
        "不能映射的备选要点名：{:?}",
        ex.diagnostics
    );
    assert!(
        all.iter()
            .any(|d| d.message.contains("可选方案") || d.message.contains("OR")),
        "OR 备选被舍去要说明：{:?}",
        ex.diagnostics
    );
}

#[test]
fn a_security_requirement_with_multiple_schemes_is_diagnosed() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "components": {
            "securitySchemes": {
              "bearerAuth": { "type": "http", "scheme": "bearer" },
              "apiKeyAuth": { "type": "apiKey", "name": "X-Key", "in": "header" }
            }
          },
          "paths": {
            "/a": { "get": {
              "security": [ { "bearerAuth": [], "apiKeyAuth": [] } ],
              "responses": { "200": {} }
            } }
          }
        }"#,
    );
    let ep = &ex.modules[0].endpoints[0];
    assert_ne!(ep.auth.kind, simple_post_core::domain::AuthType::None);
    assert!(
        warns(&ex).iter().any(|d| d.message.contains("AND")),
        "同一要求里的多个 scheme 是 AND，只导入一个必须出声：{:?}",
        ex.diagnostics
    );
}

#[test]
fn a_non_array_security_value_is_reported_and_imports_without_auth() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "paths": {
            "/a": { "get": { "security": "bearerAuth", "responses": { "200": {} } } }
          }
        }"#,
    );
    let ep = &ex.modules[0].endpoints[0];
    assert_eq!(ep.auth.kind, simple_post_core::domain::AuthType::None);
    assert!(
        warns(&ex).iter().any(|d| d.message.contains("不是数组")),
        "畸形 security 不能静默当成无鉴权：{:?}",
        ex.diagnostics
    );
}

#[test]
fn an_explicit_empty_security_array_overrides_the_document_security() {
    let ex = ir_of(
        r#"{
          "openapi": "3.0.3",
          "info": { "title": "demo" },
          "components": {
            "securitySchemes": { "bearerAuth": { "type": "http", "scheme": "bearer" } }
          },
          "security": [ { "bearerAuth": [] } ],
          "paths": {
            "/a": { "get": { "security": [], "responses": { "200": {} } } }
          }
        }"#,
    );
    let ep = &ex.modules[0].endpoints[0];
    assert_eq!(ep.auth.kind, simple_post_core::domain::AuthType::None);
    assert!(
        warns(&ex).is_empty(),
        "显式空数组不是诊断：{:?}",
        ex.diagnostics
    );
}
