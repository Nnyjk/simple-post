//! `http_ops` 的单元断言：dispatch 表、入参压平与鉴权 / body 模式的解析。

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::mcp::{arg_bool_opt, arg_str, arg_str_opt, arg_u64_opt};
use simple_post_core::domain::{BodyMode, Environment, HttpMethod, ModuleBaseUrl};

use super::envelope::{build_result_envelope, header_pairs_to_tuples};
use super::input::{extract_settings, flatten_key_values, parse_auth, parse_body_mode};
use super::{flatten_string_map, RunRequestArgs};

#[test]
fn flatten_object_to_pairs() {
    let v = json!({ "X-Foo": "bar", "X-Num": 42 });
    let pairs = flatten_string_map(Some(&v), "h").unwrap();
    assert_eq!(
        pairs,
        vec![
            ("X-Foo".into(), "bar".into()),
            ("X-Num".into(), "42".into())
        ]
    );
}

#[test]
fn flatten_array_of_pairs() {
    let v = json!([["X-A", "1"], ["X-B", "2"]]);
    let pairs = flatten_string_map(Some(&v), "h").unwrap();
    assert_eq!(pairs.len(), 2);
    // 键不能带引号：`Value::String("X-A").to_string()` 会得到 `"X-A"`，
    // 那个头名到了服务端就是一个不存在的头。
    assert_eq!(pairs[0], ("X-A".into(), "1".into()));
}

#[test]
fn flatten_rejects_bad_shape() {
    let v = json!("not a map");
    assert!(flatten_string_map(Some(&v), "h").is_err());
}

/// 缺席与 `null` 都得到空列表，不报错。
#[test]
fn flatten_absent_or_null_is_empty() {
    assert!(flatten_string_map(None, "h").unwrap().is_empty());
    assert!(flatten_string_map(Some(&Value::Null), "h")
        .unwrap()
        .is_empty());
}

/// 三种键值对形状（对象映射 / 键值对数组 / 端点那套对象）都要收下。
#[test]
fn key_values_accept_the_three_shapes() {
    // 对象映射。
    let from_object = flatten_key_values(Some(&json!({ "a": "1" })), "params").unwrap();
    assert_eq!(from_object.len(), 1);
    assert_eq!(from_object[0].key, "a");
    assert_eq!(from_object[0].value, "1");
    assert!(from_object[0].enabled, "没写 enabled 时启用");

    // 键值对数组。
    let from_pairs = flatten_key_values(Some(&json!([["a", "1"]])), "params").unwrap();
    assert_eq!(from_pairs[0].key, "a");
    assert_eq!(from_pairs[0].value, "1");

    // 端点那套形状，`enabled: false` 要被尊重。
    let from_objects = flatten_key_values(
        Some(&json!([{ "key": "a", "value": "1", "enabled": false }])),
        "params",
    )
    .unwrap();
    assert_eq!(from_objects[0].key, "a");
    assert!(!from_objects[0].enabled, "enabled: false 必须被尊重");
}

/// 既不是对象也不是数组的形状要报错，不能凭空造一个空列表。
#[test]
fn key_values_reject_a_shape_that_is_neither() {
    assert!(flatten_key_values(Some(&json!("nope")), "params").is_err());
    assert!(flatten_key_values(Some(&json!([1, 2])), "params").is_err());
}

/// 鉴权载荷用端点那套形状；方案选错要报错，载荷缺了则按端点同一套宽松度处理。
#[test]
fn auth_uses_the_endpoint_shape() {
    let bearer = parse_auth(Some(&json!({ "kind": "bearer", "bearer": "tok" }))).unwrap();
    assert_eq!(bearer.kind, simple_post_core::domain::AuthType::Bearer);
    assert_eq!(bearer.bearer.as_deref(), Some("tok"));

    // 缺席 = 不用鉴权。
    assert_eq!(
        parse_auth(None).unwrap().kind,
        simple_post_core::domain::AuthType::None
    );

    // 形状不对就报错：静默当成「不用鉴权」会发出一个缺了凭据的请求。
    assert!(parse_auth(Some(&json!({ "kind": "不是一种方案" }))).is_err());

    // 方案选了却没给载荷时**不**报错，与端点存的那份同一套宽松度
    // （`AuthConfig` 的载荷字段都是 `Option`）：bearer 没有 token 就是不发
    // `Authorization`，与界面那侧一致。
    let bare = parse_auth(Some(&json!({ "kind": "bearer" }))).unwrap();
    assert_eq!(bare.kind, simple_post_core::domain::AuthType::Bearer);
    assert_eq!(bare.bearer, None);
}

/// 有 body 而没给模式时算 `raw`，没给 body 时算 `none`。
#[test]
fn body_mode_defaults_to_raw_when_a_body_is_given() {
    assert_eq!(parse_body_mode(None, true).unwrap(), BodyMode::Raw);
    assert_eq!(parse_body_mode(None, false).unwrap(), BodyMode::None);
    assert_eq!(parse_body_mode(Some("json"), true).unwrap(), BodyMode::Json);
    assert_eq!(
        parse_body_mode(Some("multipart"), true).unwrap(),
        BodyMode::Multipart
    );
    assert!(parse_body_mode(Some("yaml"), true).is_err());
}

/// `api_call_endpoint` 的 `overrides` 引用的 `#/$defs/keyValue` 必须有定义。
///
/// 少了定义，跟着 `$ref` 走的 agent 就落到一个空处，只能自己猜这一行长什么样 ——
/// 于是它多半猜成带 `id` 的域类型形状，而解析器要的是「只要 `key` 与 `value`」。
#[test]
fn the_call_endpoint_schema_defines_the_key_value_it_refers_to() {
    let descriptor = crate::mcp::tool_table()
        .iter()
        .find(|e| e.name == "api_call_endpoint")
        .map(|e| e.schema.clone())
        .expect("api_call_endpoint must be registered");
    let overrides = &descriptor["properties"]["overrides"]["properties"];

    for field in ["headers", "params", "pathParams"] {
        let r = overrides[field]["items"]["$ref"]
            .as_str()
            .expect("条目按 $ref 引用");
        assert_eq!(r, "#/$defs/keyValue", "{field} 的 $ref");
    }

    let item_props = &descriptor["$defs"]["keyValue"]["properties"];
    assert_eq!(item_props["key"]["type"], "string");
    assert_eq!(item_props["value"]["type"], "string");
    assert_eq!(item_props["enabled"]["type"], "boolean");
}

/// `overrides` 里的一行只写 `key` 与 `value` 就能用。
///
/// 工具描述与 JSON Schema 文档化的就是这种形状，而域类型 `KeyValue` 要求 `id` 与
/// `enabled` 都在。按域类型直接反序列化，`{"key":"id","value":"42"}` 会因缺字段而
/// 失败 —— 那一层若把整份覆盖值换成空值，调用方看不出出了什么事。
#[test]
fn overrides_accept_a_key_value_only_row() {
    let o: crate::variable_fill::EndpointOverrides = serde_json::from_value(json!({
        "pathParams": [{ "key": "id", "value": "42" }]
    }))
    .expect("只要 key 与 value 的那一行应当被收下");

    let rows = o.path_params.expect("pathParams");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, "id");
    assert_eq!(rows[0].value, "42");
    assert!(rows[0].enabled, "没写 enabled 时默认启用");
    assert!(!rows[0].id.is_empty(), "没写 id 时另铸一个");
}

/// 形状不对的覆盖值要报错，不能被静默换成空值。
#[test]
fn overrides_reject_a_row_without_a_key() {
    let err = serde_json::from_value::<crate::variable_fill::EndpointOverrides>(json!({
        "pathParams": [{ "value": "42" }]
    }));
    assert!(err.is_err(), "缺 key 的那一行应当被拒下");
}

/// `enabled` 显式写成 `false` 仍然照办：那对应「留着但先关掉」。
#[test]
fn overrides_respect_an_explicitly_disabled_row() {
    let o: crate::variable_fill::EndpointOverrides = serde_json::from_value(json!({
        "pathParams": [{ "key": "id", "value": "42", "enabled": false }]
    }))
    .expect("形状对就该收下");
    let rows = o.path_params.expect("pathParams");
    assert!(!rows[0].enabled, "显式的 false 不会被默认的 true 盖掉");
}

#[test]
fn settings_override_extracts_values() {
    let so = json!({
        "timeout_ms": 5000u64,
        "follow_redirects": false,
        "max_response_size_kb": 1024u64,
    });
    let args = RunRequestArgs {
        method: "GET".into(),
        url: "/x".into(),
        headers: None,
        params: None,
        path_params: None,
        body: None,
        body_mode: None,
        auth: None,
        env_id: None,
        module_id: None,
        settings_override: Some(so),
        timeout_ms: None,
        follow_redirects: None,
        max_response_size_kb: None,
        protocol: None,
        graphql: None,
    };
    let (t, r, m) = extract_settings(&args.settings_override, &args);
    assert_eq!(t, Some(5000));
    assert_eq!(r, Some(false));
    assert_eq!(m, Some(1024));
}

#[test]
fn arg_helpers_cover_top_level() {
    let v = json!({ "method": "GET", "url": "/x", "n": 7 });
    assert_eq!(arg_str(&v, "method").unwrap(), "GET");
    assert_eq!(arg_str(&v, "url").unwrap(), "/x");
    assert_eq!(arg_u64_opt(&v, "n"), Some(7));
    assert!(!arg_bool_opt(&v, "missing"));
    assert_eq!(arg_str_opt(&v, "missing"), None);
}

#[test]
fn parse_method_known_and_custom() {
    assert_eq!(
        simple_post_core::domain::parse_http_method("get").unwrap(),
        HttpMethod::Get
    );
    assert_eq!(
        simple_post_core::domain::parse_http_method("POST").unwrap(),
        HttpMethod::Post
    );
    assert!(matches!(
        simple_post_core::domain::parse_http_method("FROBNICATE").unwrap(),
        HttpMethod::Custom(_)
    ));
}

#[test]
fn header_pairs_round_trip() {
    let pairs = [[String::from("a"), String::from("b")]];
    let tuples = header_pairs_to_tuples(&pairs);
    assert_eq!(tuples, vec![("a".into(), "b".into())]);
}

/// 环境行里那个 (环境 × 模块) 的格子：base URL 唯一的住址。
#[test]
fn a_module_url_lives_in_the_env_cell() {
    let mut module_base_urls = HashMap::new();
    module_base_urls.insert(
        "mod_a".into(),
        ModuleBaseUrl {
            url: "https://auth.example.com".into(),
            rewrites: Vec::new(),
        },
    );
    let env = Environment {
        id: "e1".into(),
        project_id: "p1".into(),
        name: "dev".into(),
        module_base_urls,
        variables: HashMap::new(),
        disabled_variables: Vec::new(),
        created_at: 0,
    };
    let cell = env.module_base_urls.get("mod_a");
    assert_eq!(
        cell.map(|c| c.url.as_str()),
        Some("https://auth.example.com")
    );
}

/// 长度不是 2 的「键值对」不能静默跳过：`["X"]` 丢掉的是一个调用方以为发出去的
/// 头或参数。
#[test]
fn flatten_rejects_a_pair_that_is_not_two_elements() {
    for bad in [json!([["X"]]), json!([["X", "1", "extra"]])] {
        let err = flatten_string_map(Some(&bad), "h").expect_err("长度不是 2 的数组要报错");
        let msg = err.to_string();
        assert!(
            msg.contains("h") && msg.contains("expected a [key, value] pair"),
            "错误要带标签并说明期望形状，实际是：{msg}"
        );
    }
}

/// 结果信封里的正文只有一份：JSON 给 `body_json`，非 JSON 给 `body`。
///
/// 两样都给等于把同一段字节在上下文里写两遍，长正文直接翻倍。
#[test]
fn the_envelope_sends_the_body_once() {
    use simple_post_core::http_executor::{HttpResponse, HttpResult};

    fn response(content_type: &str, body: &str) -> HttpResponse {
        HttpResponse {
            status: 200,
            status_text: "OK".into(),
            duration_ms: 1,
            size_bytes: body.len() as u64,
            headers: vec![],
            request_headers: vec![],
            body: body.into(),
            body_base64: None,
            content_type: content_type.into(),
            method: "GET".into(),
            url: "http://example.test/x".into(),
            truncated: false,
        }
    }

    fn envelope_of(content_type: &str, body: &str) -> Value {
        let result = HttpResult {
            ok: true,
            response: Some(response(content_type, body)),
            error: None,
        };
        let out = build_result_envelope("GET", "http://example.test/x", &result, None, None, None);
        let text = match &out.content[0] {
            crate::mcp::CallToolContent::Text { text } => text.as_str(),
        };
        serde_json::from_str(text).expect("信封是 JSON")
    }

    let as_json = envelope_of("application/json", r#"{"a":1}"#);
    assert_eq!(as_json["body_json"], json!({ "a": 1 }), "{as_json}");
    assert!(
        as_json.get("body").is_none(),
        "JSON 正文不再重复发原文：{as_json}"
    );

    let as_text = envelope_of("text/plain", "hello");
    assert_eq!(as_text["body"], json!("hello"), "{as_text}");
    assert!(
        as_text.get("body_json").is_none(),
        "非 JSON 正文不带 body_json：{as_text}"
    );
}

/// 二进制响应：正文走 `body_base64`，`size_bytes` 与 `truncated` 必须来自传输层响应，
/// 不能拿空 `body` 重新算成 0。
#[test]
fn the_envelope_preserves_binary_body_and_real_size() {
    use simple_post_core::http_executor::{HttpResponse, HttpResult};

    let resp = HttpResponse {
        status: 200,
        status_text: "OK".into(),
        duration_ms: 5,
        size_bytes: 3,
        headers: vec![["Content-Type".into(), "application/octet-stream".into()]],
        request_headers: vec![],
        body: String::new(),
        body_base64: Some("AAEC".into()),
        content_type: "application/octet-stream".into(),
        method: "GET".into(),
        url: "http://example.test/bin".into(),
        truncated: true,
    };
    let result = HttpResult {
        ok: true,
        response: Some(resp),
        error: None,
    };
    let out = build_result_envelope("GET", "http://example.test/bin", &result, None, None, None);
    let text = match &out.content[0] {
        crate::mcp::CallToolContent::Text { text } => text.as_str(),
    };
    let env: Value = serde_json::from_str(text).expect("信封是 JSON");
    assert_eq!(env["body_base64"], json!("AAEC"), "{env}");
    assert!(
        env.get("body").is_none() && env.get("body_json").is_none(),
        "二进制不再塞空的 body 字段：{env}"
    );
    assert_eq!(env["size_bytes"], json!(3), "{env}");
    assert_eq!(env["truncated"], json!(true), "{env}");
}
