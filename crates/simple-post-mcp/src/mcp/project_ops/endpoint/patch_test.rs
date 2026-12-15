//! 畸形 patch 必须是响亮的错误，而不是静默的无操作。
//!
//! 与「接口参数」那一组共用同一套 fixture，见 `test_support.rs`。

use super::test_support::{detail_of, fixture};
use super::write::{tool_endpoint_create, tool_endpoint_update};
use simple_post_core::domain::{OAuth2ClientAuth, OAuth2GrantType, OAuth2TokenLocation};
use simple_post_core::error::AppError;
// =========================================================================
// 1. 畸形 patch 必须是响亮的错误，而不是静默的无操作
// =========================================================================

/// `{"k":"a","v":"1"}` 是 agent 最先写出的形状。`params` 解析失败时若把错误
/// `.ok()` 掉，得到的就是 `None`，patch 序列化成空对象，调用返回**成功**而一个
/// 字段都没写。本用例要求这种载荷拿到 `Validation`。
#[tokio::test]
async fn endpoint_update_rejects_malformed_params_instead_of_ignoring_it() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "params": [{ "k": "a", "v": "1" }] }
        }),
    )
    .await;

    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    // 消息必须点名字段，否则 agent 分不清十五个 patch 字段里错的是哪一个。
    assert!(
        msg.contains("'params'"),
        "error must name the offending field, got: {msg}"
    );
    // ……并且说清期望形状，这样不必去读工具的 Rust 源码就能重试。
    assert!(
        msg.contains("key") && msg.contains("value"),
        "error must state the expected item shape, got: {msg}"
    );
}

/// 类型写错的字段（该给数组的地方给了字符串）走同一条路：`serde` 报错，
/// `tool_endpoint_update` 把它转成 `Validation`，两种形状都不许被吞成空 patch。
#[tokio::test]
async fn endpoint_update_rejects_wrong_typed_params() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "params": "a=1" }
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(msg.contains("'params'"), "got: {msg}");
}

/// `method` 走 `parse_http_method`，非法动词必须报错：`.and_then(|m| …ok())`
/// 会把解析失败变成 `None`，同一个 patch 对象上就有了第二处静默吞掉。
#[tokio::test]
async fn endpoint_update_rejects_a_non_verb_method() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "method": "GET POST" }
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(msg.contains("'method'"), "got: {msg}");
}

/// 未知的 `body.mode` 与未知的 `auth.kind` 都必须报错：两者都过 `serde`，
/// 报错文本里带出合法变体表，agent 据此改载荷。
///
/// 载荷故意用从未存在的名字（不是 `xml`）：`xml` 是本版本支持的取值，
/// 拿它当反例，这条断言就验不到任何东西。
#[tokio::test]
async fn endpoint_update_rejects_an_unknown_body_mode() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "body": { "mode": "yaml", "content": "a: 1" } }
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(msg.contains("'body'"), "got: {msg}");
}

/// 未知的 `auth.kind` 同样必须报错：它过 `serde`，报错文本里带出合法取值。
///
/// 载荷用从未存在的名字（不是 `oauth2`）：`oauth2` 是支持的取值，拿它当反例，
/// 这条断言就验不到任何东西。
#[tokio::test]
async fn endpoint_update_rejects_an_unknown_auth_kind() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "auth": { "kind": "bearerish" } }
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(msg.contains("'auth'"), "got: {msg}");
}

/// `oauth2` 载荷里有一个字段写坏，**整份** patch 都要被拒：`grantType` 过
/// `serde`，编造的流程必须当场报出来，而不是悄悄取 `authorization_code`
/// 然后等到真实 IdP 那一步才失败。
#[tokio::test]
async fn endpoint_update_rejects_a_malformed_oauth2_payload() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": {
                "auth": {
                    "kind": "oauth2",
                    "oauth2": { "grantType": "teleport", "tokenUrl": "https://idp.example.com/token" }
                }
            }
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(msg.contains("teleport"), "got: {msg}");
    assert_eq!(
        detail_of(&st, &id).auth.kind,
        simple_post_core::domain::AuthType::None,
        "a rejected auth must leave the stored one untouched"
    );
}

/// 整条验收路径：agent 写一份完整的 oauth2 配置，它落进**存储行**，
/// 不只是回显里那一份。
#[tokio::test]
async fn an_agent_can_store_a_complete_oauth2_config() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": {
                "auth": {
                    "kind": "oauth2",
                    "oauth2": {
                        "grantType": "client_credentials",
                        "tokenUrl": "https://idp.example.com/oauth/token",
                        "clientId": "cid",
                        "clientSecret": "csecret",
                        "clientAuth": "body",
                        "scope": "read write",
                        "extraParams": [
                            { "id": "kv1", "key": "audience", "value": "https://api.example.com", "enabled": true }
                        ],
                        "tokenLocation": "query",
                        "tokenParam": "jwt"
                    }
                }
            }
        }),
    )
    .await;
    assert!(res.is_ok(), "{res:?}");

    let stored = detail_of(&st, &id).auth;
    assert_eq!(stored.kind, simple_post_core::domain::AuthType::Oauth2);
    let o = stored.oauth2.expect("oauth2 payload");
    assert_eq!(o.grant_type, OAuth2GrantType::ClientCredentials);
    assert_eq!(o.token_url, "https://idp.example.com/oauth/token");
    assert_eq!(o.client_id, "cid");
    assert_eq!(o.client_secret, "csecret");
    assert_eq!(o.client_auth, OAuth2ClientAuth::Body);
    assert_eq!(o.scope, "read write");
    assert_eq!(o.token_location, OAuth2TokenLocation::Query);
    assert_eq!(o.token_param, "jwt");
    assert_eq!(o.extra_params.len(), 1);
    assert_eq!(o.extra_params[0].key, "audience");
}

/// `endpoint_create` 的 `auth_type` 也得认识 oauth2 —— 它走的是另一条解析路径
/// (`build_auth` 的字符串匹配)，漏掉它会让 create 与 update 对同一个鉴权方案
/// 给出不同的答案。
#[tokio::test]
async fn endpoint_create_accepts_the_oauth2_auth_type() {
    let (st, _existing) = fixture();
    let res = tool_endpoint_create(
        &st,
        serde_json::json!({
            "module_id": "m_ep_fix",
            "collection_id": "c_ep_fix",
            "name": "oauth ep",
            "url": "/x",
            "method": "GET",
            "auth_type": "oauth2",
            "auth_config": {
                "oauth2": {
                    "grantType": "client_credentials",
                    "tokenUrl": "https://idp.example.com/oauth/token",
                    "clientId": "cid"
                }
            }
        }),
    )
    .await;
    let created = res.expect("create 应成功");
    // `CallToolResult` 的载荷包在 text content 里，故从序列化后的形状取回 id。
    let envelope = serde_json::to_value(&created).unwrap();
    let text = envelope["content"][0]["text"]
        .as_str()
        .expect("text content");
    let body: serde_json::Value = serde_json::from_str(text).expect("content 是 JSON");
    let id = body["id"].as_str().expect("create 回显里带 id").to_string();
    assert_eq!(
        detail_of(&st, &id).auth.kind,
        simple_post_core::domain::AuthType::Oauth2,
        "auth_type=oauth2 必须真的落到存储行，不能只出现在回显里"
    );
}

/// 一个 `auth_type` 未知的请求，错误信息要列出全部合法取值 —— agent 据此自我纠正，
/// 而不是去猜大小写或拼写。
#[tokio::test]
async fn endpoint_create_rejects_an_unknown_auth_type_and_lists_the_known_ones() {
    let (st, _existing) = fixture();
    let res = tool_endpoint_create(
        &st,
        serde_json::json!({
            "module_id": "m_ep_fix",
            "collection_id": "c_ep_fix",
            "name": "bad ep",
            "url": "/x",
            "method": "GET",
            "auth_type": "oauth-2"
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(msg.contains("oauth2"), "got: {msg}");
}

/// 一个字段写坏就**整份** patch 都不落库，连同旁边那些写对的字段：
/// 否则 agent 拿到成功，合法那半写进去了、非法那半被静默丢掉。
#[tokio::test]
async fn a_malformed_field_aborts_the_whole_patch() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": {
                "url": "/should-not-be-written",
                "params": [{ "k": "a", "v": "1" }]
            }
        }),
    )
    .await;
    assert!(res.is_err(), "a malformed field must fail the call");
    let detail = detail_of(&st, &id);
    assert_eq!(
        detail.url, "/x",
        "the well-formed `url` in the same patch must not have been \
         written — a partial patch is exactly the silent failure this \
         fix removes"
    );
}

/// 路径参数的 patch 是域类型里的 `double_option` 字段：缺席 = 不动，`null` = 清空。
///
/// 同一个字段在 REST / Tauri 与 MCP 两条路上必须是同一个意思，故 MCP 侧也接受
/// `null` 清空 —— 否则调用方会一边清得掉、一边拿到 Validation 错误。
#[tokio::test]
async fn endpoint_update_clears_the_path_parameters_with_null() {
    let (st, id) = fixture();

    // 先写进去一条。
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "path_params": [{ "key": "id", "value": "42" }] }
        }),
    )
    .await;
    assert!(res.is_ok(), "{res:?}");
    assert_eq!(
        detail_of(&st, &id).path_params.len(),
        1,
        "路径参数应当真的落库了"
    );

    // 再用 null 清空。
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({ "endpoint_id": id, "patch": { "path_params": null } }),
    )
    .await;
    assert!(res.is_ok(), "{res:?}");
    assert!(
        detail_of(&st, &id).path_params.is_empty(),
        "`path_params: null` 应当清空这一列"
    );
}

/// 缺席 = 不动：没点名 `path_params` 的 patch 不该动那一列。
#[tokio::test]
async fn endpoint_update_leaves_the_path_parameters_alone_when_the_field_is_absent() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "path_params": [{ "key": "id", "value": "42" }] }
        }),
    )
    .await;
    assert!(res.is_ok(), "{res:?}");

    let res = tool_endpoint_update(
        &st,
        serde_json::json!({ "endpoint_id": id, "patch": { "url": "/y" } }),
    )
    .await;
    assert!(res.is_ok(), "{res:?}");
    assert_eq!(
        detail_of(&st, &id).path_params.len(),
        1,
        "没点名 `path_params` 的 patch 不该动那一列"
    );
}

/// 空 patch 不许变成一次静默成功：它什么都不写、返回没变的端点，读起来像「改好了」。
#[tokio::test]
async fn endpoint_update_rejects_an_empty_patch() {
    let (st, id) = fixture();
    let res =
        tool_endpoint_update(&st, serde_json::json!({ "endpoint_id": id, "patch": {} })).await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(
        msg.contains("empty patch"),
        "the error should say the patch was empty, got: {msg}"
    );
}

/// 端点自己的 HTTPS 出站设置要能写进存储行。
///
/// 键名是 camelCase（`skipVerify` / `caCertificatePath`），与 `TlsSettings` 自己的
/// serde 键名一致 —— 故这份载荷直接反序列化成那个类型。
#[tokio::test]
async fn endpoint_update_stores_the_tls_settings() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": {
                "tls": {
                    "skipVerify": true,
                    "caCertificatePath": "/etc/ca.pem",
                    "clientCertificatePath": "/etc/client.pem",
                    "clientKeyPath": "/etc/client.key"
                }
            }
        }),
    )
    .await;
    assert!(res.is_ok(), "{res:?}");

    let stored = detail_of(&st, &id)
        .tls
        .expect("端点自带的 HTTPS 设置应当落库");
    assert!(stored.skip_verify);
    assert_eq!(stored.ca_certificate_path.as_deref(), Some("/etc/ca.pem"));
    assert_eq!(
        stored.client_certificate_path.as_deref(),
        Some("/etc/client.pem")
    );
    assert_eq!(stored.client_key_path.as_deref(), Some("/etc/client.key"));
}

/// 显式 `null` 清掉端点自带的 HTTPS 设置，于是它回到继承全局默认。
///
/// 这是域类型上的 `double_option` 字段（缺席 = 不动，`null` = 清空），故与
/// `path_params` 的三档语义是同一套。
#[tokio::test]
async fn endpoint_update_clears_the_endpoints_own_tls_settings_with_null() {
    let (st, id) = fixture();

    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "tls": { "caCertificatePath": "/etc/ca.pem" } }
        }),
    )
    .await;
    assert!(res.is_ok(), "{res:?}");
    assert!(
        detail_of(&st, &id).tls.is_some(),
        "端点自带的 HTTPS 设置应当先写进去"
    );

    let res = tool_endpoint_update(
        &st,
        serde_json::json!({ "endpoint_id": id, "patch": { "tls": null } }),
    )
    .await;
    assert!(res.is_ok(), "{res:?}");
    assert!(
        detail_of(&st, &id).tls.is_none(),
        "`tls: null` 应当清掉端点自带的那份，回到继承全局默认"
    );
}

/// 缺席 = 不动：没点名 `tls` 的 patch 不该动那一列。
#[tokio::test]
async fn endpoint_update_leaves_the_tls_settings_alone_when_the_field_is_absent() {
    let (st, id) = fixture();

    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "tls": { "skipVerify": true } }
        }),
    )
    .await;
    assert!(res.is_ok(), "{res:?}");

    let res = tool_endpoint_update(
        &st,
        serde_json::json!({ "endpoint_id": id, "patch": { "url": "/y" } }),
    )
    .await;
    assert!(res.is_ok(), "{res:?}");
    let stored = detail_of(&st, &id)
        .tls
        .expect("没点名 `tls` 就不该动那一列");
    assert!(stored.skip_verify);
}

/// 形状不对的 `tls` 载荷必须报错并点名那个键，不能被静默丢掉 ——
/// 丢掉的话，调用方会以为「跳过校验」已经生效，而请求仍然被服务端证书挡下。
#[tokio::test]
async fn endpoint_update_rejects_a_malformed_tls_payload() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "tls": { "skipVerify": "yes" } }
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(msg.contains("'tls'"), "got: {msg}");
    assert!(
        detail_of(&st, &id).tls.is_none(),
        "被拒的 patch 不该写进任何东西"
    );
}

/// **键名拼错**也要报错，不能被静默丢掉。
///
/// 丢掉的后果比丢掉一个普通字段更重：`skip_verify` 被当成不认识而丢掉时，整份设置
/// 反序列化成一份「什么都没设」的值 —— 而端点自带的那份**整体**取代全局默认，于是
/// 全局的「跳过校验」与 CA 路径在这个端点上全部失效。调用方却以为跳过校验已经打开，
/// 请求却报「certificate signed by unknown authority」。
#[tokio::test]
async fn endpoint_update_rejects_a_misspelled_tls_key() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            // `skip_verify` 是**发送工具**那个对象里的键名；写工具这一侧用 camelCase。
            "patch": { "tls": { "skip_verify": true } }
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(
        msg.contains("skip_verify"),
        "报错要点名那个不认识的键，got: {msg}"
    );
    assert!(
        detail_of(&st, &id).tls.is_none(),
        "被拒的 patch 不该写进任何东西"
    );
}

/// patch 里不认识的键必须像 JSON Schema 的 `additionalProperties: false` 那样被拒，
/// 不能被手工读取器静默丢掉。
#[tokio::test]
async fn endpoint_update_rejects_unknown_patch_fields() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "bogusField": true, "url": "/should-not-write" }
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(msg.contains("bogusField"), "got: {msg}");
    assert_eq!(
        detail_of(&st, &id).url,
        "/x",
        "a rejected patch must not write any field"
    );
}

/// 多词字段的 camelCase 别名与 snake_case 规范名指向同一列。
#[tokio::test]
async fn endpoint_update_accepts_camel_case_patch_aliases() {
    let (st, id) = fixture();
    tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": {
                "sortOrder": 7,
                "baseUrlOverride": "https://alias.example",
                "pathParams": [{ "key": "id", "value": "42" }],
                "preRequestScript": "// pre",
                "testScript": "// test"
            }
        }),
    )
    .await
    .expect("camelCase aliases must be accepted");

    let stored =
        simple_post_core::db::with_conn(&st.pool, |c| simple_post_core::db::nodes::get(c, &id))
            .expect("node");
    assert_eq!(stored.sort_order, 7);
    let d = detail_of(&st, &id);
    assert_eq!(
        d.base_url_override.as_deref(),
        Some("https://alias.example")
    );
    assert_eq!(d.path_params.len(), 1);
    assert_eq!(d.path_params[0].value, "42");
    assert_eq!(d.pre_request_script.as_deref(), Some("// pre"));
    assert_eq!(d.test_script.as_deref(), Some("// test"));
}

/// 认证载荷缺凭据时必须在写入边界拒绝，不能把一份「发不出去」的配置落库。
#[tokio::test]
async fn endpoint_update_rejects_incomplete_auth_payload() {
    let (st, id) = fixture();
    let res = tool_endpoint_update(
        &st,
        serde_json::json!({
            "endpoint_id": id,
            "patch": { "auth": { "kind": "bearer" } }
        }),
    )
    .await;
    let Err(AppError::Validation(msg)) = res else {
        panic!("expected a Validation error, got {res:?}");
    };
    assert!(msg.contains("bearer token"), "got: {msg}");
    assert_eq!(
        detail_of(&st, &id).auth.kind,
        simple_post_core::domain::AuthType::None,
        "a rejected auth patch must leave the stored auth untouched"
    );
}

/// 节点型工具拿错 kind 的 id 时，必须在写/删之前拒绝，不能作用到另一类资源或整棵子树。
#[tokio::test]
async fn node_tools_reject_ids_of_the_wrong_kind() {
    let (st, id) = fixture();

    let res = tool_endpoint_update(
        &st,
        serde_json::json!({ "endpoint_id": "c_ep_fix", "patch": { "name": "renamed" } }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::Validation(_))),
        "endpoint_update on a collection must be rejected, got {res:?}"
    );
    let res =
        super::write::tool_endpoint_delete(&st, serde_json::json!({ "endpoint_id": "c_ep_fix" }))
            .await;
    assert!(
        matches!(res, Err(AppError::Validation(_))),
        "endpoint_delete on a collection must be rejected, got {res:?}"
    );
    assert!(
        simple_post_core::db::with_conn(&st.pool, |c| {
            simple_post_core::db::nodes::get(c, "c_ep_fix")
        })
        .is_ok(),
        "the collection and its endpoint must survive a rejected delete"
    );
    assert!(simple_post_core::db::with_conn(&st.pool, |c| {
        simple_post_core::db::nodes::get(c, &id)
    })
    .is_ok());

    let res = crate::mcp::project_ops::collection::tool_collection_update(
        &st,
        serde_json::json!({ "collection_id": id, "patch": { "name": "renamed" } }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::Validation(_))),
        "collection_update on an endpoint must be rejected, got {res:?}"
    );
    let res = crate::mcp::project_ops::collection::tool_collection_delete(
        &st,
        serde_json::json!({ "collection_id": id }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::Validation(_))),
        "collection_delete on an endpoint must be rejected, got {res:?}"
    );
    assert!(
        simple_post_core::db::with_conn(&st.pool, |c| { simple_post_core::db::nodes::get(c, &id) })
            .is_ok(),
        "an endpoint must survive a rejected collection_delete"
    );

    let res = crate::mcp::project_ops::module::tool_module_update(
        &st,
        serde_json::json!({ "module_id": "c_ep_fix", "name": "renamed" }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::Validation(_))),
        "module_update on a collection must be rejected, got {res:?}"
    );
    let res = crate::mcp::project_ops::module::tool_module_delete(
        &st,
        serde_json::json!({ "module_id": "c_ep_fix" }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::Validation(_))),
        "module_delete on a collection must be rejected, got {res:?}"
    );
    assert!(
        simple_post_core::db::with_conn(&st.pool, |c| {
            simple_post_core::db::nodes::get(c, "c_ep_fix")
        })
        .is_ok(),
        "a collection must survive rejected module tools"
    );

    let res = tool_endpoint_create(
        &st,
        serde_json::json!({
            "collection_id": "m_ep_fix",
            "name": "bad anchor",
            "method": "GET",
            "url": "/bad-anchor"
        }),
    )
    .await;
    assert!(
        matches!(res, Err(AppError::Validation(_))),
        "endpoint_create must verify the anchor kind, got {res:?}"
    );
}
