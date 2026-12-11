use std::sync::Arc;

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};

use crate::db_async;
use crate::error::AppError;
use crate::permissions::CapabilityPolicy;

use super::super::{map_app_error, HttpErrorResponse, WebState};

pub(crate) async fn mcp_status(State(s): State<Arc<WebState>>) -> Json<crate::dto::McpStatusDto> {
    Json(s.daemon.snapshot())
}

/// `GET /api/mcp/logs` —— daemon 最近若干行日志。
///
/// 缓冲是**有界**的，故这份东西永远不长。被复用的（外部启动的）daemon 没有 stderr
/// 管道，那种情况下 `capturing` 为假、`lines` 为空。
pub(crate) async fn mcp_log_tail(
    State(s): State<Arc<WebState>>,
) -> Json<crate::dto::McpLogTailDto> {
    Json(s.daemon.log_tail())
}

// =========================================================================
// MCP HTTP 监听配置
// =========================================================================
//
//   GET /api/mcp/http-config —— 读绑定 host / port / path 与白名单
//   PUT /api/mcp/http-config —— 校验、持久化、报告是否需要重启
//
// 两者都委派给 `http_config` 的普通函数，故 REST 路由与 Tauri 命令在校验与「是否需要重启」
// 上不会各说各话。
// 这里配置的是**daemon 子进程**，不是本服务器：MCP 的端点就是守护进程自己的监听端口，
// 主端口不提供 JSON-RPC。

/// `GET /api/mcp/http-config` —— daemon 的监听配置。`preferences` 行缺失时返回出厂的
/// 仅 loopback 默认值而非 404，好让全新安装渲染出一个表单而不是一个错误。
pub(crate) async fn mcp_http_config_get(
    State(s): State<Arc<WebState>>,
) -> Result<Json<crate::http_config::McpHttpConfigView>, HttpErrorResponse> {
    let pool = s.pool.clone();
    let password = s.password.clone();
    db_async::run(move || crate::http_config::read_http_config_view(&pool, password.as_deref()))
        .await
        .map(Json)
        .map_err(map_app_error)
}

/// `PUT` 的 body，接受这条路由合理会收到的两种形状之一：
/// * **wrapped** —— `{ "config": { … } }`。这是双 transport 的 `invokeCmd` 发的：它的
///   `WEB_ROUTES` 条目复刻了 Tauri 命令的参数列表，同一个调用点必须对两种 transport 都能用。
/// * **bare** —— `{ "host": …, "path": … }`，即文档化的 REST 形状。
///
/// 必须**先试** wrapped：`McpHttpConfig` 带 `#[serde(default)]` 且不拒绝未知字段，故它会把
/// `{ "config": { … } }` 当成每个字段都*缺失*的对象接受——一次看似成功的保存，实则把用户的
/// LAN 配置悄悄覆盖成仅 loopback 默认值。
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum McpHttpConfigBody {
    Wrapped {
        config: crate::domain::McpHttpConfig,
    },
    Bare(crate::domain::McpHttpConfig),
}

impl McpHttpConfigBody {
    fn into_config(self) -> crate::domain::McpHttpConfig {
        match self {
            Self::Wrapped { config } | Self::Bare(config) => config,
        }
    }
}

/// `PUT /api/mcp/http-config` —— 整体替换。LAN 绑定配 `allowRemote: false` 会以
/// `validation` 错误拒绝而不是被存下，因为这个组合会造出一个监听在网络上、却什么都
/// 不答的 daemon。
pub(crate) async fn mcp_http_config_put(
    State(s): State<Arc<WebState>>,
    Json(body): Json<McpHttpConfigBody>,
) -> Result<Json<crate::http_config::McpHttpConfigDto>, HttpErrorResponse> {
    let config = body.into_config();
    let pool = s.pool.clone();
    let password = s.password.clone();
    db_async::run(move || crate::http_config::write_http_config(&pool, config, password.as_deref()))
        .await
        .map(Json)
        .map_err(map_app_error)
}

// =========================================================================
// MCP 能力策略
// =========================================================================
//
// 镜像 `commands/` 中 Tauri 命令的三个 REST 端点：
//   GET  /api/mcp/capability       —— 读当前策略
//   PUT  /api/mcp/capability       —— 设置策略（body: { policy: "..." }）
//   GET  /api/mcp/capability/tools —— 列出当前策略下可见的工具

#[derive(Debug, Serialize)]
pub(crate) struct CapabilityResponse {
    policy: CapabilityPolicy,
}

/// `GET /api/mcp/capability` —— 读全局能力策略。web 模式的 renderer 每次加载页面都
/// 调它，好让 UI 徽标始终反映 sqlite 里的真值。
pub(crate) async fn mcp_capability_get(
    State(s): State<Arc<WebState>>,
) -> Result<Json<CapabilityResponse>, HttpErrorResponse> {
    let policy = db_async::with_conn(&s.pool, crate::db::preferences::mcp_policy)
        .await
        .map_err(map_app_error)?;
    Ok(Json(CapabilityResponse { policy }))
}

#[derive(Debug, Deserialize)]
pub(crate) struct CapabilitySetBody {
    policy: String,
}

/// `PUT /api/mcp/capability` —— 更新全局策略。经
/// `db::preferences::set_mcp_policy` 持久化，原样回显新策略。
pub(crate) async fn mcp_capability_put(
    State(s): State<Arc<WebState>>,
    Json(body): Json<CapabilitySetBody>,
) -> Result<Json<CapabilityResponse>, HttpErrorResponse> {
    let parsed = match CapabilityPolicy::parse(&body.policy) {
        Some(p) => p,
        None => {
            return Err(map_app_error(AppError::Validation(format!(
                "unknown mcp policy '{}' (expected read_only | safe_write | full_access)",
                body.policy
            ))))
        }
    };
    db_async::with_conn(&s.pool, move |c| {
        crate::db::preferences::set_mcp_policy(c, parsed)
    })
    .await
    .map_err(map_app_error)?;
    Ok(Json(CapabilityResponse { policy: parsed }))
}

/// `GET /api/mcp/capability/tools` —— 列出当前策略下可见的工具。复用 JSON-RPC
/// `tools/list` 路径所用的同一个 `mcp::tool_descriptors` 过滤，故输出完全一致。
pub(crate) async fn mcp_capability_list_tools(
    State(s): State<Arc<WebState>>,
) -> Result<Json<Vec<String>>, HttpErrorResponse> {
    let pool = s.pool.clone();
    let state = crate::mcp::AppState {
        pool,
        started_at: std::time::Instant::now(),
    };
    Ok(Json(
        crate::mcp::tool_descriptors(&state)
            .await
            .into_iter()
            .map(|t| t.name)
            .collect(),
    ))
}

/// `POST /api/mcp/stop` —— 手动 OFF 开关。
///
/// 响应信封与 `/api/mcp/start`、`/api/mcp/restart` 同为 `RestartResult` 形状：
/// `{ ok, pid, port }`。停止成功回 `{ ok: true, pid: null, port: null }`——之后没有任何东西在
/// 服务，故 `null` 就是答案，不是缺字段。停一个已经停了的 daemon 回 `{ ok: true }`，不是错误。
/// 终止本进程 spawn 的 daemon，以及仅从端口记录收养来的那个（见
/// `daemon_supervisor::teardown`），然后释放 `mcp.port`。
pub(crate) async fn mcp_stop(
    State(s): State<Arc<WebState>>,
) -> Result<Json<crate::dto::RestartResult>, HttpErrorResponse> {
    match s.daemon.stop().await {
        Ok(snapshot) => Ok(Json(crate::dto::RestartResult::from_status(&snapshot))),
        Err(e) => {
            eprintln!("[mcp_stop] failed: {e:?}");
            Ok(Json(crate::dto::RestartResult::failed()))
        }
    }
}

/// `POST /api/mcp/start` —— 手动 ON 开关。
///
/// 幂等，而幂等正是重点：对一个健康的 daemon 点「启动」不能杀掉重拉——那会丢掉进行中的 MCP
/// 会话并无谓折腾端口。故它走 supervisor 的幂等 `start`，原样返回既有 daemon 的身份，只在
/// 什么都没被跟踪时才 spawn。
/// 一条例外：端口记录里的配置指纹与当前这份配置不一致时，那个 daemon 服务的不是要的这份配置，
/// 故它被替换掉（判据见 `daemon_supervisor::reuse_decision`）。指纹一致时绝不杀。
/// 响应信封与 `/api/mcp/stop`、`/api/mcp/restart` 同为 `RestartResult` 形状 `{ ok, pid, port }`。
/// 底层失败（spawn 错误或探活超时）按 restart 的做法统一折叠为 `{ ok: false, pid: null, port: null }`。
pub(crate) async fn mcp_start(
    State(s): State<Arc<WebState>>,
) -> Result<Json<crate::dto::RestartResult>, HttpErrorResponse> {
    // Tauri 之外没有 `AppHandle`，故这是 supervisor 共享路径的 `serve-web` 绑定：
    // 不从 Tauri 派生任何东西，并取服务器启动时用的数据目录。
    match s.daemon.start_without_app_handle(&s.data_dir).await {
        Ok(snapshot) => Ok(Json(crate::dto::RestartResult::from_status(&snapshot))),
        Err(e) => {
            eprintln!("[mcp_start] failed: {e:?}");
            Ok(Json(crate::dto::RestartResult::failed()))
        }
    }
}

// ----- mcp daemon（其余动词）-------------------------------------

/// `POST /api/mcp/restart` —— 杀掉当前 daemon（无论 spawn 还是收养而来）再拉起一个
/// 新的。
///
/// 响应信封 `RestartResult` —— `{ ok, pid, port }` —— 与 `/api/mcp/start` 和 `/api/mcp/stop`
/// 逐字节相同。错误被吞成 `{ ok: false, pid: null, port: null }` 而非 5xx，好让三个生命周期动词
/// 对 UI 维持统一的 `{ ok: bool }` 契约。
pub(crate) async fn mcp_restart(
    State(s): State<Arc<WebState>>,
) -> Result<Json<crate::dto::RestartResult>, HttpErrorResponse> {
    // 与 Tauri 命令（`mcp_daemon_restart`）相同的吞错信封：错误以
    // `{ ok: false, pid: null, port: null }` 出现而非 5xx，故 web UI 的重启动作保留
    // 统一的 `{ ok: bool }` 契约。
    let result = match s.daemon.restart_without_app_handle(&s.data_dir).await {
        Ok(snapshot) => crate::dto::RestartResult::from_status(&snapshot),
        Err(_) => crate::dto::RestartResult::failed(),
    };
    Ok(Json(result))
}

#[cfg(test)]
#[path = "mcp_test.rs"]
mod tests;
