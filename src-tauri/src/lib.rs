//! Simple Post 的 Tauri 2 后端。
//!
//! - `http_request` 让 React 经 `reqwest` 发真实请求而非浏览器 `fetch`：
//!   调用从 Rust 侧出去，webview 的 CORS 不适用。
//! - 契约对齐 `src/lib/http.ts::sendRequest`，前端换传输不必改调用点。
//! - 把 `commands/` 的 `#[tauri::command]` 接到 managed state，并以子进程
//!   拉起内嵌 MCP daemon，供 UI 展示实时状态。
//!
//! ## 无头的一半
//! 对应无头组件（`web_api`、`daemon_supervisor`、`auth`、`port_registry`、`dto`、
//! `http_config` 与 `mcp` / `serve-web` 入口）在 `simple-post-server`，
//! 下方整体 `pub use` 回来，`commands/` 里的 `crate::…` 路径因此照旧可解析。
//!
//! 原因：`tauri` 是本 crate 的无条件依赖，Linux 容器跑 `serve-web` 就得装上整套
//! GTK/WebKit。依赖方向定为「本 crate → server crate」，镜像才能无 Tauri 构建。

use tauri::Manager;

pub mod commands;

/// `http_request` 的参数面与 REST body 的一致性。源码形状的断言，故放在这里。
#[cfg(test)]
#[path = "http_request_test.rs"]
mod http_request_tests;

pub use simple_post_core::{
    db, domain, error, http_executor, oauth2, paths, permissions, script, spec,
};
pub use simple_post_mcp::{daemon_http, mcp};

// 无头宿主整体转发：用 `pub use` 而非逐个包装函数，`commands/` 才不必因拆 crate 而改。
// `interchange_api` 与 `dynamic_api` 在其中：导入 / 导出与动态变量的逻辑住在 server crate，
// 好让 Tauri 命令与 REST 路由调同一个函数。
// `project_api` 与 `environment_api` 也是 —— 项目、节点与环境的创建编排。
pub use simple_post_server::{
    auth, cli, daemon_supervisor, dto, dynamic_api, environment_api, http_config, interchange_api,
    log_api, port_registry, project_api, settings_api, update_api, web_api,
};

// CLI 入口。`serve-web` / `mcp` 与宿主无关，归 server crate；桌面二进制仍转发到它们，
// `cargo run -- serve-web`（即 `npm run dev:split`）行为不变。
pub use simple_post_server::{init_tracing, run_mcp, run_mcp_proxy, run_serve_web};

// ----- HTTP 请求命令 --------------------------------------------------------
//
// 实际 I/O 在 `crate::http_executor::execute`；这里只是转发，让 `generate_handler!`
// 能在 `lib.rs` 里找到 `http_request`。

/// 经 `reqwest` 发真实请求，绕过浏览器 CORS。Tauri 外壳内走此路，纯 Vite 下前端退回
/// `fetch`，改 UI 无需重编 Rust。
///
/// 带 `endpoint_id` 时，请求会按脚本链走一遍：前置脚本在发出之前改写它，测试脚本在
/// 响应回来之后断言并写回环境变量。整条序列由
/// `simple_post_core::script::send_with_scripts` 一处实现，故桌面端与 MCP 端不会分叉。
///
/// **必须保持非 `pub`**：`#[tauri::command]` 与 `generate_handler!` 都会生成内部的
/// `__cmd__http_request` 宏，`pub` 时在同一 crate 根文件撞名（E0255）。
/// 见 https://v2.tauri.app/develop/calling-rust/ 。
///
/// 参数多：它们**必须**逐字段对应 REST body 的字段名（dual-transport invariant），
/// 故不能塞进一个 opts 结构体——那会让桌面侧的 payload 变成 `{ opts: {...} }`，
/// 与浏览器侧发出去的扁平对象对不上，只坏一端。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn http_request(
    state: tauri::State<'_, crate::db::DbPool>,
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    // 请求体的文本形态。语义随 `body_mode` 变：`multipart` 是分片数组的 JSON 文本，
    // `binary` 是文件描述的 JSON 文本（含 `path`），其余是原文。
    body: Option<String>,
    // 请求体的模式。`multipart` / `binary` 的字节由执行层按 `path` 现读。
    body_mode: crate::domain::BodyMode,
    timeout_ms: u64,
    follow_redirects: bool,
    max_response_size_kb: u64,
    // HTTPS 出站的**全局默认**（设置面板里改的那份）。缺席 = 用缺省值。
    tls: Option<crate::domain::TlsSettings>,
    // 该端点自己的 HTTPS 出站设置。`None` = 继承全局默认。
    // 端点给了设置就**整体**取代全局那份，故它不是逐字段的覆盖。
    tls_override: Option<crate::domain::TlsSettings>,
    endpoint_id: Option<String>,
    env: Option<crate::domain::EnvSnapshot>,
    pre_request_script: Option<String>,
    test_script: Option<String>,
) -> Result<crate::dto::SendOutcomeDto, crate::error::AppError> {
    let outcome = crate::script::send_with_scripts(
        &state,
        crate::script::ScriptedSendInput {
            endpoint_id,
            request: crate::script::ScriptRequest {
                method,
                url,
                headers,
                body,
                body_mode,
            },
            env: env.unwrap_or_default(),
            settings: crate::domain::RequestSettings {
                timeout_ms,
                follow_redirects,
                max_response_size_kb,
                tls: tls.unwrap_or_default(),
            },
            // 端点自己的 HTTPS 设置。`None` = 继承全局默认，合成在
            // `script::send_with_scripts` 里做，故桌面侧与 REST 侧同一个算法。
            tls_override,
            // 端点自己那两段脚本：payload 送来的那份覆盖存的那份（缺席的字段仍用存的）。
            script_override: Some(crate::script::ScriptOverride {
                pre_request: pre_request_script,
                test: test_script,
            }),
            // 桌面形态的文件分片只有本机路径：执行层按路径读，字节不经过 IPC。
            // 浏览器选中的文件走 serve-web 的上传路由，那边把字节接力过来。
            uploads: None,
        },
    )
    .await?;
    Ok(crate::dto::SendOutcomeDto::from(outcome))
}

// ----- Tauri 入口 -----------------------------------------------------------

/// Tauri GUI 入口：把 `McpDaemonHandle` 与 DB pool 放进 managed state（供
/// `State<…>` 读取）、注册全部命令、在 `.setup()` 里异步拉起 daemon 子进程。
///
/// supervisor 走 `tokio::spawn` 而非就地 await，窗口才能先渲染，5 秒 healthz
/// 等待也不占主 run-loop。
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    use crate::daemon_supervisor::McpDaemonHandle;

    // 先于 webview 建好 GUI 自己的 DB pool，`State<DbPool>` 的命令首次 invoke 即可解析。
    // 应用目录与 daemon 经同一个 `paths::data_dir()` 解析，SQLite WAL 让两个进程共享同一文件。
    let data_dir = match crate::paths::data_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("[gui] cannot resolve data dir: {e:?}");
            std::process::exit(1);
        }
    };
    let pool = match crate::db::init(&data_dir) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[gui] db::init({}) failed: {e:?}", data_dir.display());
            std::process::exit(1);
        }
    };

    let daemon_handle = McpDaemonHandle::with_pool(pool.clone(), None);

    tauri::Builder::default()
        // 导出的「另存为」。`serve-web` 形态没有 Tauri，前端在浏览器里退回 Blob 下载，
        // 故这两个插件只在桌面壳注册，且前端侧动态导入，
        // 对应保存逻辑见前端 `src/lib/transfer-file-save.ts`。
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        // 自动更新。检查与下载由前端 `src/lib/updater.ts` 动态 import 后调用；
        // 安装完成后用 `process` 插件重启，故两者一起注册。
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(pool)
        .manage(daemon_handle)
        .invoke_handler(tauri::generate_handler![
            // 本地发请求的命令。
            http_request,
            // 同一份参数 + 一条进度 Channel。两条命令都指向 core 的同一个发送序列。
            crate::commands::http_request_progress,
            // 刻意没有「按 endpoint 发送」的命令：前端组装完整请求后交给 `http_request`。
            crate::commands::projects_list,
            crate::commands::projects_create,
            crate::commands::projects_update,
            crate::commands::projects_delete,
            crate::commands::nodes_list,
            crate::commands::nodes_children,
            crate::commands::nodes_search_paths,
            crate::commands::nodes_create,
            crate::commands::nodes_update,
            crate::commands::nodes_delete,
            crate::commands::nodes_move,
            crate::commands::nodes_duplicate,
            crate::commands::endpoint_details_list,
            crate::commands::endpoint_detail_update,
            crate::commands::node_scripts_get,
            crate::commands::node_scripts_update,
            crate::commands::node_defaults_list,
            crate::commands::node_defaults_update,
            crate::commands::environments_list,
            crate::commands::environments_create,
            crate::commands::environments_update,
            crate::commands::environments_delete,
            crate::commands::environments_set_var,
            crate::commands::environments_set_var_disabled,
            crate::commands::environments_rename_var,
            crate::commands::environments_set_module_baseurl,
            // 动态变量：定义 CRUD、解析、写覆盖值、强制重取。逻辑在 `crate::dynamic_api`，
            // REST 路由调的是同一批函数。
            crate::commands::dynamic_variables_list,
            crate::commands::dynamic_variables_create,
            crate::commands::dynamic_variables_update,
            crate::commands::dynamic_variables_delete,
            crate::commands::dynamic_variables_resolve,
            crate::commands::dynamic_variables_set_override,
            crate::commands::dynamic_variables_refresh,
            crate::commands::dynamic_variables_preview,
            crate::commands::request_settings_get,
            crate::commands::request_settings_update,
            // 响应历史：按 endpoint 的 FIFO，上限在 db 写入侧截断。
            crate::commands::response_history_list,
            crate::commands::response_history_append,
            crate::commands::response_history_clear,
            crate::commands::response_history_set_favorite,
            crate::commands::response_history_keep_get,
            crate::commands::response_history_keep_set,
            // OAuth2 取 token。取 token 是发请求**之前**的一步，故与 `http_request`
            // 是两个命令而不是它的参数：web 形态下前端据此先把 Authorization 组装好。
            crate::commands::oauth2_token,
            crate::commands::permissions_get,
            crate::commands::permissions_set,
            crate::commands::mcp_status,
            crate::commands::mcp_daemon_log_tail,
            crate::commands::mcp_daemon_start,
            crate::commands::mcp_daemon_stop,
            crate::commands::mcp_daemon_restart,
            crate::commands::mcp_auto_start_get,
            crate::commands::mcp_auto_start_set,
            crate::commands::mcp_capability_get,
            crate::commands::mcp_capability_set,
            crate::commands::mcp_capability_list_tools,
            crate::commands::mcp_http_config_get,
            crate::commands::mcp_http_config_set,
            // 导入 / 导出（Postman v2.1 ↔ OpenAPI 3.0）。四个命令全是薄壳，REST 侧同名
            // 路由调的是同一批函数。
            crate::commands::interchange_import_preview,
            crate::commands::interchange_import_commit,
            crate::commands::interchange_export_preview,
            crate::commands::interchange_export_document,
            // 线上发布说明。桌面壳只有这一条 update 命令：安装由 updater 插件负责，
            // `update_deployment` / `update_apply` 的语义（运维声明的本机更新命令）桌面没有。
            crate::commands::update_check,
            // 日志导出与渲染进程上报。三条都只调 `crate::log_api`，REST 侧同名路由调的是
            // 同一批函数；落盘那条只在桌面壳——浏览器形态走下载。
            crate::commands::log_export,
            crate::commands::log_export_file,
            crate::commands::log_client_event,
            // 设置备份。`settings_backup` 与 REST 的 `GET /api/settings/backup` 调同一个
            // `settings_api::backup`；`settings_backup_file` 只在桌面壳，写进应用目录下的
            // `backups/`。
            crate::commands::settings_backup,
            crate::commands::settings_backup_file,
            // 用系统默认浏览器打开网页：桌面 webview 不处理 `<a target="_blank">`，
            // 故设置页与欢迎页的 GitHub 入口都经过这条命令。
            crate::commands::open_external_url,
            // 流式传输：SSE 的 start/cancel 与 WebSocket 的 open/send/close。
            crate::commands::stream_request,
            crate::commands::stream_cancel,
            crate::commands::ws_connect,
            crate::commands::ws_send,
            crate::commands::ws_close,
        ])
        .setup(|app| {
            // 先读持久化的 mcp.auto_start（默认 false，需用户在设置里开启）再拉 supervisor。
            let pool: tauri::State<crate::db::DbPool> = app.state();
            let auto_start = match crate::db::with_conn(pool.inner(), |c| {
                crate::db::preferences::mcp_auto_start(c)
            }) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("[gui] failed to read mcp.auto_start, defaulting to off: {e:?}");
                    false
                }
            };

            // state() 只借用，clone（Arc 支撑，便宜）后再 move 进 spawn。
            let handle = app.state::<McpDaemonHandle>().inner().clone();
            let app_handle = app.handle().clone();
            // 必须用 `tauri::async_runtime::spawn`，不是 `tokio::spawn`：`.setup()`
            // 在 tokio runtime 之外同步执行，裸 `tokio::spawn` 会 panic
            // 并提示 "there is no reactor running"。
            tauri::async_runtime::spawn(async move {
                if !auto_start {
                    eprintln!(
                        "[gui] mcp.auto_start is off — leaving daemon stopped; \
                         toggle it in Settings → Connection to start."
                    );
                    return;
                }
                if let Err(e) = handle.ensure_started(&app_handle).await {
                    // 不因拉起失败而 panic GUI：supervisor 已置 Crashed，渲染侧经 `mcp_status`
                    // （或 `daemon://crashed` toast）呈现。
                    eprintln!("[daemon] ensure_started failed: {e:?}");
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
