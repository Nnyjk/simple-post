//! MCP resources —— 给 AI 客户端读的静态说明。
//!
//! 工具描述是**逐个工具**的契约；这份 resource 是**跨工具**的那份：把「创建一个接口规范」要按
//! 什么顺序做、哪些参数能省掉一轮、响应里那几个字段是什么意思，一次说清。
//!
//! 放在 resource 而不是工具描述里：这段内容对每个工具都只说得上一点点，塞进 48 条工具描述里就是
//! 48 份重复，而 tools/list 的体积是要为每一次会话付钱的。resource 是**按需读**的 —— 客户端在动手
//! 之前拉一次，agent 就拿到了完整的上下文。

use serde_json::{json, Value};

/// 这份 resource 的 uri。
pub const SPEC_AUTHORING_URI: &str = "simple-post://spec-authoring";

/// `resources/list` 的返回。
pub fn list() -> Value {
    json!({
        "resources": [
            {
                "uri": SPEC_AUTHORING_URI,
                "name": "Interface spec authoring guide",
                "description": "How to build one interface spec with as few calls as possible: \
    the one-call spec_upsert shape, the manual call order, the full endpoint_create \
    argument shape, and what the extra response fields mean.",
                "mimeType": "application/json"
            }
        ]
    })
}

/// `resources/read` 的返回。uri 不认识时返回 `None`，由调用方报「没有这个资源」。
pub fn read(uri: &str) -> Option<Value> {
    if uri != SPEC_AUTHORING_URI {
        return None;
    }
    let text =
        serde_json::to_string_pretty(&guide()).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"));
    Some(json!({
        "contents": [
            {
                "uri": SPEC_AUTHORING_URI,
                "mimeType": "application/json",
                "text": text
            }
        ]
    }))
}

/// 那份指南本身。
///
/// 里面写的每一条都必须是当前实现的事实 —— 一份过期的指南比没有指南更糟，它会让 agent 按不存在的
/// 参数去调，然后花好几轮去发现。
fn guide() -> Value {
    json!({
        "purpose": "Build one interface spec with as few tool calls as possible.",

        "invocation": {
            "gatewayTool": "api_call",
            "searchTool": "api_search",
            "note": "tools/list exposes only api_search and api_call. Fetch schemas on demand with api_search({ query } or { names }), then run any tool below with api_call({ name: <tool>, arguments: <arguments> }). Direct tools/call with the underlying name also works.",
            "example": {
                "name": "project_create",
                "arguments": { "name": "Demo", "if_exists": "reuse" }
            }
        },

        "fastPath": {
            "tool": "spec_upsert",
            "note": "One call lands the whole spec: the module, the collections on the path, the environment and the endpoint, in one transaction. Each part is found by name and created when missing, so a second call reuses them all; only if_exists=duplicate adds a second endpoint.",
            "arguments": {
                "project_id": "<项目 id；必须已经存在>",
                "module": "<模块名，不存在就建；用 module_id 指认已有模块>",
                "collection_path": "<集合路径，如 订单/明细；不写就挂在模块下>",
                "environment": {
                    "name": "<环境名，不存在就建；用 id 指认已有环境>",
                    "variables": { "<变量名>": "<值>" },
                    "baseUrl": "<这个环境 × 模块 那一格的模块地址>",
                    "baseUrlRewrites": [{ "from": "<端点自己 URL 的路径前缀>", "to": "<替换后的路径前缀>" }]
                },
                "endpoint": {
                    "name": "<接口名>",
                    "method": "GET | POST | PUT | PATCH | DELETE | HEAD | OPTIONS",
                    "url": "<路径，如 /api/orders；host 在发送时由环境里那个模块的格子决定>",
                    "params": [{ "key": "<参数名>", "value": "<值>", "enabled": true }],
                    "path_params": [{ "key": "<路径占位符名，如 id>", "value": "<值>", "enabled": true }],
                    "headers": [{ "key": "<头名>", "value": "<值>", "enabled": true }],
                    "body": {
                        "mode": "none | json | form | multipart | raw",
                        "content": "<这一次发出去的载荷；json 模式下是一份 JSON 实例>",
                        "schema": "<这个接口接受哪些参数的文档定义（JSON Schema）；永远不上线>"
                    },
                    "auth": { "kind": "none | bearer | basic | apikey | oauth2", "bearer": "<token>" },
                    "tags": ["<标签>"],
                    "pre_request_script": "<发请求之前跑的 JavaScript>",
                    "test_script": "<响应到达之后跑的 JavaScript>"
                },
                "if_exists": "reuse | error | duplicate | update"
            },
            "ifExists": {
                "reuse": "The default. An endpoint with the same name, method and url already under that parent is returned unchanged; nothing is written.",
                "error": "Refuses when such an endpoint already exists.",
                "duplicate": "Builds a second endpoint with the same identity.",
                "update": "Overwrites the fields this spec names and leaves the others alone. The name, the verb and the path are the endpoint's identity, so they never change here.",
                "scope": "if_exists governs the endpoint only. The environment section is always applied."
            }
        },

        "calls": [
            {
                "step": 1,
                "tool": "project_create",
                "arguments": { "name": "<项目名>", "if_exists": "reuse" },
                "note": "if_exists=reuse returns the existing project with that name instead of creating a second one."
            },
            {
                "step": 2,
                "tool": "module_create",
                "arguments": { "project_id": "<项目 id>", "name": "<模块名>", "if_exists": "reuse" },
                "note": "Modules can only sit at the top level of a project, so a module is addressed by project plus name."
            },
            {
                "step": 3,
                "tool": "env_create",
                "arguments": { "project_id": "<项目 id>", "name": "<环境名>", "if_exists": "reuse" },
                "note": "A new environment is not the project's default one — the default is the earliest created. Name the environment on each call instead."
            },
            {
                "step": 4,
                "tool": "env_update",
                "arguments": { "env_id": "<环境 id>", "patch": { "variables": { "<变量名>": "<值>" } } },
                "note": "patch.variables replaces the whole variable map — send every variable the environment should end up with, in one call. env_set_var changes a single one."
            },
            {
                "step": 5,
                "tool": "env_set_baseurl",
                "arguments": { "env_id": "<环境 id>", "module_id": "<模块 id>", "url": "<base url>" },
                "note": "The URL lives in the (environment x module) cell. That cell never inherits, so a cell that is not written means the request goes out without a base URL. Pass rewrites only when the endpoints of that module need their own path prefixes replaced: the list is matched in order and the first hit wins, so put the most specific prefix first; omitting it leaves the cell's rules as they are, [] clears them."
            },
            {
                "step": 6,
                "tool": "endpoint_create",
                "arguments": {
                    "module_id": "<模块 id>",
                    "collection_path": "<集合路径，如 订单/明细>",
                    "name": "<接口名>",
                    "method": "GET",
                    "url": "<路径，如 /api/orders>"
                },
                "note": "One call creates the endpoint and every collection on its path. The full argument shape is in endpointTemplate."
            }
        ],

        "callNote": "Run each step via api_call({ name: step.tool, arguments: step.arguments }). This is the manual path, for when each step has to be its own call. spec_upsert does all of it in one call — use it unless a step has to be inspected or retried on its own.",

        "endpointTemplate": {
            "module_id": "<模块 id>",
            "collection_path": "<集合路径，如 订单/明细；段之间一个斜杠>",
            "name": "<接口名>",
            "method": "GET | POST | PUT | PATCH | DELETE | HEAD | OPTIONS",
            "url": "<路径，如 /api/orders；host 在发送时由环境里那个模块的格子决定>",
            "params": [{ "key": "<参数名>", "value": "<值>", "enabled": true }],
            "headers": [{ "key": "<头名>", "value": "<值>", "enabled": true }],
            "body_mode": "none | json | form | multipart | xml | raw | binary",
            "body_content": "<这一次发出去的载荷；json 模式下是一份 JSON 实例>",
            "body_schema": "<这个接口接受哪些参数的文档定义（JSON Schema）；永远不上线>",
            "auth_type": "none | bearer | basic | apikey | oauth2",
            "auth_config": { "bearer": "<token>" },
            "base_url_override": "<端点自己的 base URL；它胜过环境里那个模块的格子>",
            "tags": ["<标签>"],
            "pre_request_script": "<发请求之前跑的 JavaScript>",
            "test_script": "<响应到达之后跑的 JavaScript>",
            "protocol": "http | graphql | sse | websocket",
            "graphql": {
                "query": "<GraphQL 文档>",
                "variables": "<JSON 对象文本；键在发送前递归排序，空白表示不带变量>",
                "operationName": "<操作名；空白表示不带这个键>"
            },
            "tls": {
                "skipVerify": false,
                "caCertificatePath": "<自定义 CA 证书的 PEM 文件路径>",
                "clientCertificatePath": "<客户端证书的 PEM 文件路径>",
                "clientKeyPath": "<客户端私钥的 PEM 文件路径>"
            },
            "responses": [
                {
                    "status": "200",
                    "description": "<这个状态码回来的是什么>",
                    "contentType": "application/json",
                    "schema": { "type": "object", "properties": {} },
                    "example": "{\"id\": 1}"
                }
            ],
            "if_exists": "reuse"
        },

        "responseFields": {
            "created": "true = this call created the endpoint; false = an endpoint with the same name, method and url already existed and was returned unchanged.",
            "created_collections": "One entry per level of collection_path, each with its own id and a created flag. A level that already existed has created=false.",
            "missing": "What is still missing before the request can go out: a base URL cell that has no value, or a {{variable}} the environment does not define. An empty list means the endpoint is ready to send.",
            "spec_upsert": "spec_upsert answers with the same three ideas: `module` and `collections` carry a `created` flag each, `environment` carries its id, and `endpoint` carries the endpoint itself plus its `created` and `updated` flags and a `missing` list."
        },

        "rules": [
            "A base URL lives in the (environment x module) cell. That cell never inherits from the project or from a sibling module.",
            "An endpoint does not bind an environment. Name the environment per call, and note that the two tools spell that argument differently and do not treat it the same. api_call_endpoint takes `environment_id`: name one to use it, omit it and the endpoint's own project falls back to that project's default environment (the earliest one created). api_run_request takes `env_id`, and there is no fallback: a temporary request has no endpoint row to read the project from, so without env_id it has no environment, no base URL and no substituted variables. Nothing about that choice is stored, so two callers in one workspace can use two different environments at the same time. A name that no longer exists does not fall back to the default environment either — that request resolves without an environment at all.",
            "body_content is the payload that goes on the wire; body_schema is the documented parameter definition. They are different things — a JSON Schema written into body_content is rejected, and the error names body_schema.",
            "responses documents what the endpoint returns: [{status, description, contentType, schema, example}]. It is documentation only — never sent, and never inferred from call history. status is 200, 2XX or default, and must be unique within the list; schema must be a JSON object; contentType is a media type such as application/json, and an empty one exports the response with only a description. example is the raw body text. An OpenAPI export uses the valid definitions and falls back to {\"200\": {\"description\": \"OK\"}} when none make it into the document — that includes the case where every definition was skipped as invalid, so the exported document stays valid.",
            "body_mode says how body_content is framed: \"none\" sends no body, \"raw\" sends the text verbatim, \"json\" sends a JSON instance, \"xml\" sends XML text, \"form\" sends x-www-form-urlencoded text, \"multipart\" sends a JSON array of parts — each {\"name\": string, \"value\": string, \"filename\"?: string, \"contentType\"?: string, \"base64\"?: string}, where contentType defaults to application/octet-stream for a part that has a filename — and \"binary\" sends a JSON object {\"name\": string, \"size\": number, \"contentType\"?: string, \"base64\": string} as raw bytes. For \"form\", body_content is a JSON array of rows [{\"key\", \"value\", \"enabled\"?, \"description\"?}].",
            "A {{var}} in the url, params, headers, body or auth is replaced from the environment's variables. A name that is not there is listed in missing.",
            "Path parameters are separate from query parameters: `params` goes into the query string, `path_params` fills the `{placeholder}` segments in the path itself, and the key of each path parameter must match a placeholder name.",
            "Dynamic variables belong to a project and their values are resolved before substitution, so a name that is one of the project's dynamic variables is not reported in missing. A request resolves only against its own project's definitions; dynamic_var_resolve is the tool that crosses projects.",
            "An endpoint without a collection is fine: give module_id only and it sits directly under the module.",
            "endpoint_update changes only the fields its patch names. Use it to change an existing endpoint; endpoint_create with if_exists=reuse never writes anything.",
            "spec_upsert merges the variables it names into the environment and leaves the other variables alone. It never creates a project and never changes a project's permission tier.",
            "An auth scheme without its credential is rejected: kind=bearer needs a bearer token, kind=basic needs a username, kind=apikey needs a key name.",
            "The OAuth2 config accepts grantType (authorization_code | client_credentials | password | implicit), tokenUrl, clientId, clientSecret, clientAuth (basic | body), scope, authorizationUrl, redirectUri, codeVerifier, authCode, username, password, extraParams, tokenLocation (header | query) and tokenParam. The token is fetched on demand and refreshed when it expires; authorization_code needs authCode pasted after the user authorises in a browser, and implicit has no token endpoint at all.",
            "protocol is http by default. graphql turns the request into a POST of {\"query\", \"variables\", \"operationName\"} with Content-Type: application/json; query is required and may contain {{var}}, variables is JSON object text (blank omits it, a non-object is rejected), operationName blank omits it, and object keys are sorted recursively before sending so the app and MCP emit the same bytes. sse and websocket are opened in the app as long-lived sessions; api_call_endpoint, api_run_request and api_run_collection refuse them, and an OpenAPI or Postman export skips them with a diagnostic."
        ]
    })
}
