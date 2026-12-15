//! `api_run_request` —— 不挂端点的一次性请求。
//!
//! 临时请求先被拼成一份内存里的 `EndpointDetail`，再交给
//! `variable_fill::resolve_endpoint` 解析，故「变量替换 / base URL 拼接 / 鉴权派生 /
//! header 排序 / body 判空」这些规则与存着的端点只有一份实现。

use serde_json::Value;

use crate::mcp::{AppState, CallToolResult};
use simple_post_core::domain::{EndpointDetail, RequestBody};
use simple_post_core::error::AppError;

use super::args::RunRequestArgs;
use super::dynamic::resolve_dynamic_values;
use super::input::{
    extract_settings, flatten_key_values, parse_auth, parse_body_mode, resolve_tls_override,
};
use super::project::project_for;
use super::send::{resolve_settings_async, send_resolved};

pub(super) async fn tool_api_run_request(
    state: &AppState,
    args: Value,
) -> Result<CallToolResult, AppError> {
    let mut a: RunRequestArgs = serde_json::from_value(args)
        .map_err(|e| AppError::Validation(format!("api_run_request args: {e}")))?;
    if a.url.trim().is_empty() {
        return Err(AppError::Validation("url must not be empty".into()));
    }
    let protocol = simple_post_core::spec::input::parse_protocol(a.protocol.as_deref())?;
    if matches!(
        protocol,
        simple_post_core::domain::RequestProtocol::Sse
            | simple_post_core::domain::RequestProtocol::WebSocket
    ) {
        return Err(AppError::Validation(format!(
            "SSE / WebSocket 端点需要在应用内打开连接，MCP 只能发送 HTTP 与 GraphQL（该端点协议是 {}）",
            protocol.as_str()
        )));
    }
    let graphql = simple_post_core::spec::input::coerce_graphql(a.graphql.take())?;
    if graphql.is_some() && protocol != simple_post_core::domain::RequestProtocol::GraphQl {
        return Err(AppError::Validation(
            "graphql 只能与 protocol=\"graphql\" 一起使用".into(),
        ));
    }

    let method = simple_post_core::domain::parse_http_method(&a.method)?;
    let headers = flatten_key_values(a.headers.as_ref(), "headers")?;
    let params = flatten_key_values(a.params.as_ref(), "params")?;
    let path_params = flatten_key_values(a.path_params.as_ref(), "path_params")?;
    let auth = parse_auth(a.auth.as_ref())?;
    let content = a.body.clone().unwrap_or_default();
    let body_mode = parse_body_mode(a.body_mode.as_deref(), !content.is_empty())?;

    // `project_id` 的来源：环境属于项目，故给了环境 id 就知道项目。没给环境就没有
    // 项目归属，base URL 那一格也无从读。
    //
    // 点名的环境已被删掉时按「没有项目归属」处理，与下面 `resolve_env` 的降级一致；
    // 其余查询失败照原样传播——把它吞成 `None` 会让下面那道按项目的门整道跳过。
    let project_id: Option<String> = match a.env_id.as_deref() {
        Some(env_id) => {
            let env_id = env_id.to_string();
            match crate::mcp::http_ops::db_async(&state.pool, move |c| {
                simple_post_core::db::environments::lookup_project_id(c, &env_id)
            })
            .await
            {
                Ok(pid) => Some(pid),
                Err(AppError::NotFound(_)) => None,
                Err(e) => return Err(e),
            }
        }
        None => None,
    };

    // 按项目的权限门。环境里可能有密钥，故项目被授予 `read` 时这一次请求不许发到外网；
    // 同族的 `api_call_endpoint`、`api_run_collection` 也在这里过门。要求的档位由
    // `simple_post_core::permissions::required_permission` 给出（`api_run_request` 是
    // `ReadCall`）。
    if let Some(pid) = project_id.as_deref() {
        crate::mcp::check_permission(&state.pool, pid, "api_run_request").await?;
    }
    // 没有 `env_id` 的临时请求没有项目归属，只有 `dispatch` 里的全局档位在管。

    // 环境：给了 id 就用它。**没给就没有环境**，与 `api_call_endpoint` 不同 ——
    // 后者的项目归属来自端点所属的项目，故省略环境名时还能回落到那个项目的默认
    // 环境；这里的项目归属只能由环境 id 反查（见上面那段），没有环境 id 就连
    // 项目都没有，于是没有默认环境可回落。那次请求没有 base URL、变量也不替换。
    //
    // 点名的环境已被删掉时同样当作没有环境，不让整次调用失败。
    let env = crate::mcp::http_ops::resolve_env_async(
        &state.pool,
        a.env_id.as_deref(),
        project_id.as_deref().unwrap_or(""),
    )
    .await?;

    let project = project_for(&state.pool, project_id.as_deref()).await;

    // 拼出的 `detail` 没有 `nodes` 行，故 `node_id` 是占位值 —— 解析器不用它。
    let detail = EndpointDetail {
        node_id: String::new(),
        method: method.clone(),
        url: a.url.clone(),
        base_url_override: None,
        params,
        path_params,
        headers,
        body: RequestBody {
            mode: body_mode,
            content,
            schema: None,
        },
        auth,
        docs: None,
        notes: None,
        tags: vec![],
        pre_request_script: None,
        test_script: None,
        // 临时请求没有端点，故它没有「端点自带的那份」HTTPS 设置。
        tls: None,
        responses: vec![],
        protocol,
        graphql,
    };

    let overrides = crate::variable_fill::EndpointOverrides {
        module_id: a.module_id.clone(),
        ..Default::default()
    };
    // 动态变量的值必须在替换之前取到：取到的值并进变量池，同名时压过环境变量。
    let dynamic =
        resolve_dynamic_values(state, env.as_ref(), &project, &detail, &overrides).await?;
    let resolved = crate::variable_fill::resolve_endpoint_with(
        &detail,
        env.as_ref(),
        Some(&overrides),
        &dynamic,
    )?;

    let settings = resolve_settings_async(
        &state.pool,
        extract_settings(&a.settings_override, &a),
        a.settings_override.clone(),
    )
    .await;

    // HTTPS 出站设置：临时请求没有端点，故只有本次调用的临时覆盖这一档；它缺席时
    // 继承全局默认。
    let tls_override = resolve_tls_override(a.settings_override.as_ref(), None)?;

    send_resolved(state, resolved, env.as_ref(), None, settings, tls_override).await
}
