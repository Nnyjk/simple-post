//! `api_call_endpoint` —— 按端点 id 解析并发出。
//!
//! 端点行读出来之后交给 `variable_fill::resolve_endpoint` 解析，故「变量替换 /
//! base URL 拼接 / 鉴权派生 / header 排序 / body 判空」这些规则与临时请求共用
//! 同一份实现。

use serde_json::Value;

use crate::mcp::{AppState, CallToolResult};
use simple_post_core::domain::{EndpointDetail, Project};
use simple_post_core::error::AppError;

use super::args::CallEndpointArgs;
use super::dynamic::resolve_dynamic_values;
use super::input::{extract_endpoint_settings, resolve_tls_override};
use super::send::{resolve_settings_async, send_resolved};
use super::unsupported_protocol;
use super::EMPTY_PROJECT;

pub(super) async fn tool_api_call_endpoint(
    state: &AppState,
    args: Value,
) -> Result<CallToolResult, AppError> {
    let a: CallEndpointArgs = serde_json::from_value(args)
        .map_err(|e| AppError::Validation(format!("api_call_endpoint args: {e}")))?;
    let endpoint_id = a.endpoint_id.clone();

    // 继承来的 Header 与鉴权在解析之前并进 detail：发送路径与预览路径读的是同一份合并结果。
    let lookup_id = endpoint_id.clone();
    let endpoint: EndpointDetail = crate::mcp::http_ops::db_async(&state.pool, move |c| {
        let mut detail = simple_post_core::db::endpoint_details::get(c, &lookup_id)?;
        simple_post_core::inherit::apply(c, &mut detail)?;
        Ok(detail)
    })
    .await?;
    let node_id = endpoint.node_id.clone();
    let project_id = crate::mcp::http_ops::db_async(&state.pool, move |c| {
        simple_post_core::db::nodes::root_id_of(c, &node_id)
    })
    .await?;
    crate::mcp::check_permission(&state.pool, &project_id, "api_call_endpoint").await?;

    // SSE / WebSocket 是长连接会话，MCP 的调用没有「连接活着」这个概念，也无处收帧。
    // GraphQL 只是 HTTP 之上的组装规则，照常发。
    //
    // 这条检查放在权限之后：无权限者连「这个端点是什么协议」都不该探测到——错误文案
    // 本身就是端点信息。
    if let Some(protocol) = unsupported_protocol(&endpoint) {
        return Err(AppError::Validation(format!(
            "SSE / WebSocket 端点需要在应用内打开连接，MCP 只能发送 HTTP 与 GraphQL（该端点协议是 {protocol}）"
        )));
    }

    // 环境：这次调用点名的那个优先；没点名就取项目的默认环境（最早创建的那个）。
    // 端点行不绑定环境，故每一次调用都可以自己选一个。
    let env = crate::mcp::http_ops::resolve_env_async(
        &state.pool,
        a.environment_id.as_deref(),
        &project_id,
    )
    .await?;

    let project = if !project_id.is_empty() {
        let project_lookup = project_id.clone();
        crate::mcp::http_ops::db_async(&state.pool, move |c| {
            simple_post_core::db::projects::get(c, &project_lookup)
        })
        .await
        .ok()
    } else {
        None
    };

    // `overrides` 反序列化失败是**错误**，不是「当作没传」：用 `.ok()` 会把一整份
    // 覆盖值悄悄换成空值，调用方看到的是「按端点自己那份发出去的请求」，而不是
    // 「你传的 overrides 格式不对」。
    let overrides: crate::variable_fill::EndpointOverrides = match a.overrides.as_ref() {
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| AppError::Validation(format!("api_call_endpoint overrides: {e}")))?,
        None => Default::default(),
    };

    // `overrides.module_id` 缺省时要查 `nodes` 补齐：端点属于哪个模块只在树里，
    // detail 行上没有。调用方自己指定了就不覆盖 —— `resolve_endpoint` 是纯函数，
    // 别让它被一次查库改写。不补的结果是模块格子读不到，请求裸奔没有 base URL。
    let mut overrides = overrides;
    if overrides.module_id.is_none() {
        let node_id = endpoint.node_id.clone();
        overrides.module_id = crate::mcp::http_ops::db_async(&state.pool, move |c| {
            simple_post_core::db::nodes::module_id_of(c, &node_id)
        })
        .await
        .ok()
        .flatten();
    }

    let project_ref: &Project = project.as_ref().unwrap_or(&EMPTY_PROJECT);
    // 动态变量的值必须在替换之前取到：取到的值并进变量池，同名时压过环境变量。
    let dynamic =
        resolve_dynamic_values(state, env.as_ref(), project_ref, &endpoint, &overrides).await?;
    let resolved = crate::variable_fill::resolve_endpoint_with(
        &endpoint,
        env.as_ref(),
        Some(&overrides),
        &dynamic,
    )?;

    let settings = resolve_settings_async(
        &state.pool,
        extract_endpoint_settings(&a.settings_override),
        a.settings_override.clone(),
    )
    .await;

    // HTTPS 出站设置：本次调用的临时覆盖压过端点自带的那一份，两档都缺席时继承
    // 全局默认。合成规则只有 `input::resolve_tls_override` 那一处。
    let tls_override = resolve_tls_override(a.settings_override.as_ref(), endpoint.tls.clone())?;

    send_resolved(
        state,
        resolved,
        env.as_ref(),
        Some(endpoint.node_id.clone()),
        settings,
        tls_override,
    )
    .await
}
