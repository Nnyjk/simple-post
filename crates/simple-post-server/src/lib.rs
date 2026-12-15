//! Simple Post 的无头服务端 host。
//!
//! 本 crate 是桌面 shell 与容器镜像共享的一切，减去 GUI。它拥有：
//!
//!   * `web_api` —— `serve-web` 背后的 axum router：REST 面与静态 SPA host（不含 MCP：
//!     MCP 的端点是守护进程自己的监听端口）。
//!   * `daemon_supervisor` —— 与 host 无关的 MCP daemon spawn / teardown 逻辑。
//!   * `auth` —— bearer 中间件及其公开路径名单。
//!   * `port_registry` —— stdio bridge 用来发现端口的 `mcp.port` 文件。
//!   * `dto` / `http_config` —— 两条 transport 共享的线格式类型与 daemon 配置辅助函数。
//!
//! ## 为何要单独一个 crate
//!
//! `src-tauri` 无条件链接 `tauri`，而 Tauri 在 Linux 上会拖来整个 GTK/WebKit 栈，故「只跑
//! 服务端」无法容器化。拆出来后镜像就是 `debian-slim` 加一个二进制，测试二进制也不会链接它
//! 不该链接的东西。
//!
//! 依赖方向是单向的：
//!
//! 桌面 simple-post (Tauri) -> 服务端 simple-post-server -> 核心 simple-post-core
//!                                     |
//!                                     +-------------->  MCP 守护进程 simple-post-mcp
//!
//! `src-tauri` 再导出下列模块，故 Tauri 命令里既有的 `crate::daemon_supervisor::…` /
//! `crate::web_api::…` 路径仍能解析。

pub mod auth;
/// 两个二进制共用的 CLI 片段（`serve-web` / `mcp` 的解析与启动）。
pub mod cli;
pub mod daemon_supervisor;
/// 把阻塞的 `db::with_conn` / `db::with_tx` 与同步编排层调用挪下 Tokio worker：
/// 池只有 4 条连接，REST 处理器不能在工作线程上等 SQLite 锁。
pub mod db_async;
pub mod dto;
/// 动态变量的编排层。Tauri 命令与 REST 路由都只调它，故两条 transport 不必各写一遍
/// ——见 AGENTS.md 的 dual-transport invariant。
pub mod dynamic_api;
/// 环境的创建编排。Tauri 命令与 REST 路由都只调它，故两条 transport 不必各写一遍
/// ——见 AGENTS.md 的 dual-transport invariant。
pub mod environment_api;
/// 落盘助手：独占新建文件，撞名时另起一个。日志导出与设置备份共用。
mod fs_util;
pub mod http_config;
/// 导入 / 导出的编排层。Tauri 命令与 REST 路由都只调它，故两条 transport 不必
/// 各写一遍——见 AGENTS.md 的 dual-transport invariant。
pub mod interchange_api;
/// 日志导出的编排层。Tauri 命令与 REST 路由都只调它，故两条 transport 不必各写一遍
/// ——见 AGENTS.md 的 dual-transport invariant。
pub mod log_api;
/// 把 `tracing` 事件抄进 core 日志缓冲的订阅层；只有 host 需要它。
mod log_layer;
/// MCP 守护进程自己那个端口上的 router（挂载路径 + Host/Origin 守卫 + bearer 闸）。
pub mod mcp_router;
pub mod port_registry;
/// 项目与资源树节点的创建编排。Tauri 命令与 REST 路由都只调它，故两条 transport
/// 不必各写一遍——见 AGENTS.md 的 dual-transport invariant。
pub mod project_api;
/// 设置备份的编排层。Tauri 命令与 REST 路由都只调它，故两条 transport 不必各写
/// 一遍——见 AGENTS.md 的 dual-transport invariant。
pub mod settings_api;
/// 一份接口规格的编排层。REST 路由与 MCP 工具都只调它，故两个宿主不必
/// 各写一遍——见 AGENTS.md 的 dual-transport invariant。
pub mod spec_api;
/// 更新检查与更新执行的编排层。三条 `/api/update/*` 路由只调它；桌面端不走这条路
/// （桌面用 tauri updater 插件）。
pub mod update_api;
pub mod web_api;
/// Windows 上不给控制台子进程（`tasklist` / `taskkill` / `cmd` / daemon）开窗口。
pub mod win_spawn;

// 再导出共享的底层，好让调用点在 workspace 抽取与本次 crate 拆分之后继续使用
// 核心数据层 `crate::db::*` / `crate::domain::*` / `crate::error::*` 以及
// 权限与协议层 `crate::permissions::*` / `crate::http_executor::*` / `crate::mcp::*`。
// `spec` 也在其中：一份接口规格的线格式与落库编排在 core，两个宿主都认它。
pub use simple_post_core::{db, domain, error, http_executor, oauth2, permissions, script, spec};

// `mcp-proxy` 的入口住在 `cli` 模块里（与另两个子命令同处），再导出一次保持
// `simple_post_server::run_mcp_proxy` 这个调用点不变。
pub use cli::run_mcp_proxy;

// 转换层本身也再导出一次：旧的调用点写 `crate::interchange::…` 时仍能解析到
// `simple_post_interchange`。本仓库内的调用点目前都写 `simple_post_interchange::…`。
pub use simple_post_interchange as interchange;

// 再导出独立 `simple-post-mcp` crate 的 MCP 模块。之所以也再导出 `daemon_http`，
// 是因为 `mcp_router::build_mcp_router` 需要它把监听配置（挂载路径 + Host/Origin
// 白名单）交给 router，而 `mcp::serve_http` 没有这些参数。
pub use simple_post_mcp::{daemon_http, mcp};

/// daemon 的监听地址/配置是否要求口令。`bind` 或配置里的 `host` 任一不是回环，或
/// `allow_remote` 打开了，就必须有非空口令；回环且未开远程保持本地无口令体验。
fn ensure_mcp_password(
    bind: &str,
    config: &crate::domain::McpHttpConfig,
    password: Option<&str>,
) -> Result<(), String> {
    let bind_is_loopback =
        crate::auth::is_loopback_bind(bind) && crate::auth::is_loopback_bind(&config.host);
    crate::auth::ensure_password_for_exposure(bind_is_loopback, config.allow_remote, password)
}

/// CLI 子命令 `mcp` 的入口。负责数据目录解析、DB 初始化、axum serve、端口记录写入，
/// 以及 SIGINT/SIGTERM 关闭。
///
/// `http_config` 存放 router 需要的、超出 `bind` / `port` 之外的监听设置：挂载路径与
/// Host/Origin 白名单。supervisor 从 `mcp.http_config` 偏好填它（见 `daemon_cli_args`）；
/// 手工跑的 `simple-post mcp` 拿的是 clap 默认值，也就是出厂的仅 loopback 配置。
///
/// `password` 是可选的 bearer 口令。守护进程是 MCP 唯一的对外端点，故它必须和主服务器
/// 用同一道 bearer 闸；口令经环境变量 `SIMPLE_POST_WEB_PASSWORD` 传给它（见 `cli::run_mcp`），
/// 不进命令行——命令行在 Linux 上对所有用户可读。
pub fn run_mcp(
    transport: String,
    port: u16,
    bind: String,
    http_config: crate::domain::McpHttpConfig,
    password: Option<String>,
) {
    init_tracing();

    // 这个 daemon 只有 HTTP 一面：真正的 stdio 桥是独立的 `simple-post-mcp` 二进制。
    // 开关不能删 —— 两个 supervisor 每次 spawn 都显式传 `--transport=http`；但静默接受
    // `stdio` 会让人以为 stdin 上有个服务，故非 `http` 直接拒绝。
    if transport != "http" {
        eprintln!(
            "[mcp] unsupported --transport={transport}: this daemon serves HTTP only; \
             use the standalone `simple-post-mcp` binary for stdio"
        );
        std::process::exit(2);
    }

    // 手工跑的 daemon 也可能被指向矛盾的配置（`--bind=0.0.0.0` 却不带
    // `--allow-remote`）。在此失败远好过起一个监听在网络上、却被 Host 守卫一律回
    // 403 的 daemon。
    if let Err(e) = http_config.validate() {
        eprintln!("[mcp] invalid listener configuration: {e}");
        std::process::exit(2);
    }

    let password = password
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());

    // 对外暴露的 daemon 必须有 bearer 闸：`--bind 0.0.0.0 --allow-remote` 却没有口令
    // 等于把 MCP 工具裸露给整个网络。回环且未开远程的默认形态保持无口令。
    if let Err(msg) = ensure_mcp_password(&bind, &http_config, password.as_deref()) {
        eprintln!("[mcp] {msg}");
        std::process::exit(2);
    }

    // 与 GUI / serve-web 一样经 `paths::data_dir()` 解析：`store.db` 与 `mcp.port` 都
    // 直接落在同一个应用目录里，桥接二进制才找得到这里写的端口。
    let data_dir = match simple_post_core::paths::data_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("[mcp] cannot resolve data dir: {e:?}");
            std::process::exit(1);
        }
    };

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[mcp] failed to create tokio runtime: {e}");
            std::process::exit(1);
        }
    };

    let bind_for_log = bind.clone();
    let mount_path = http_config.normalized_path();
    runtime.block_on(async move {
        // 先开 SQLite 池，好让 daemon 的工具在第一个请求上就能读/写，不付首次调用的
        // 预热成本。
        let pool = match crate::db::init(&data_dir) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("[mcp] db::init({}) failed: {e:?}", data_dir.display());
                std::process::exit(1);
            }
        };

        // 这里直接 bind + spawn 而不走 `mcp::serve_http`：后者的签名早于监听配置，
        // 没法把挂载路径 / 白名单传进 `daemon_http::serve`。下面的 block 是同样的
        // bind → 解析端口 → spawn 序列，只是把 `serve` 换成 `serve_with_config`。
        let listener = match tokio::net::TcpListener::bind((bind_for_log.as_str(), port)).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[mcp] bind {bind_for_log}:{port} failed: {e}");
                std::process::exit(1);
            }
        };
        let actual_port = match listener.local_addr() {
            Ok(a) => a.port(),
            Err(e) => {
                eprintln!("[mcp] local_addr failed: {e}");
                std::process::exit(1);
            }
        };

        let state = std::sync::Arc::new(crate::mcp::AppState {
            pool,
            started_at: std::time::Instant::now(),
        });

        // MCP 的 router 由本 crate 组装（`mcp_router::build_mcp_router`）：挂载路径与
        // Host/Origin 守卫来自 `daemon_http`，bearer 闸住在本 crate —— `simple-post-mcp`
        // 不能依赖 server crate，依赖方向是单向的。
        let router = crate::mcp_router::build_mcp_router(state, &http_config, password.as_deref());
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, router).await {
                tracing::error!(error = %e, "MCP daemon exited with error");
            }
        });

        eprintln!(
            "[mcp] daemon listening on http://{bind_for_log}:{actual_port}{mount_path} \
             (data dir: {})",
            data_dir.display()
        );

        // 发布实时端口，好让 `simple-post-mcp` 及任何 AI 客户端能找到我们。CLI 模式是
        // 测试与无头自动化运行 daemon 的正统方式；不写这一条，proxy 会拒绝启动
        // （"daemon not running"）。
        let port_record = crate::port_registry::PortRecord {
            pid: std::process::id(),
            port: actual_port,
            bind: bind_for_log.clone(),
            started_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            data_dir: data_dir.display().to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        };
        if let Err(e) = crate::port_registry::write(&port_record) {
            let path_label = crate::port_registry::port_file_path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "<unresolved>".to_string());
            eprintln!("[mcp] WARN: failed to write {path_label}: {e:?}");
        }

        // 阻塞到 SIGINT/SIGTERM。`tokio::signal` 既返回 Ctrl-C/SIGINT 的 future，也返回
        // 非 Windows 上的独立 SIGTERM 处理器；Windows 上只有 Ctrl-C 会被有效投递。
        let shutdown = async {
            let ctrl_c = tokio::signal::ctrl_c();
            #[cfg(unix)]
            {
                let mut sigterm =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                        .expect("install SIGTERM handler");
                tokio::select! {
                    _ = ctrl_c => {},
                    _ = sigterm.recv() => {},
                }
            }
            #[cfg(not(unix))]
            {
                let _ = ctrl_c.await;
            }
        };
        shutdown.await;
        eprintln!("[mcp] shutdown signal received, exiting");
        // 尽力删掉端口文件，免得下一次 `simple-post.exe mcp`（或 GUI supervisor）看到
        // 陈旧记录。
        let _ = crate::port_registry::release();
    });
}

/// CLI 子命令 `serve-web` 的入口。拉起一个 axum HTTP 服务器，它：
///
///   * 从 `<project>/dist/` 提供打包好的 SPA；
///   * 暴露 `/api/*` REST 路由供浏览器 CRUD + HTTP 发送 + prefs。
///
/// MCP 的端点不在这一层：它是守护进程自己的监听端口（`mcp.http_config` 里写的地址与
/// 端口）。浏览器从不 spawn daemon——它直连 `127.0.0.1:<port>`。daemon 子进程（若
/// `mcp.auto_start == true`）跑在本机 `simple-post` 进程树下，只能经 REST 桥接触达。
///
pub async fn run_serve_web(
    bind_addr: std::net::SocketAddr,
    spa_dir: std::path::PathBuf,
    data_dir: std::path::PathBuf,
    auto_start_daemon: Option<bool>,
    password: Option<String>,
    base_path: Option<String>,
) {
    init_tracing();
    if let Err(e) = web_api::serve(
        bind_addr,
        data_dir,
        spa_dir,
        auto_start_daemon,
        password,
        base_path,
    )
    .await
    {
        eprintln!("[serve-web] fatal: {e:?}");
        std::process::exit(1);
    }
}

/// 初始化全局 `tracing` subscriber，好让全 crate 的 `tracing::info!` /
/// `tracing::warn!` / `tracing::error!` 宏真正输出。
///
/// 认 `RUST_LOG`（经 `EnvFilter`），未设置时默认 `info`。用 `try_init`，重复初始化（测试 +
/// GUI + CLI）会静默 no-op 而不是 panic。
pub fn init_tracing() {
    use tracing_subscriber::prelude::*;
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // 写入端必须是 stderr：MCP 形态下 stdout 整条被 JSON-RPC 占用，混进一行日志就会
    // 让客户端解析失败。第二次调用时 `try_init` 返回 Err，这里刻意吞掉。
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .with(log_layer::LogBufferLayer)
        .try_init();
    // panic 不会自动经过 tracing，故单独挂一层 hook 把它也写进导出缓冲区。
    simple_post_core::logbuf::init_panic_hook();
}

/// 四处注册表的差集。挂在 crate 根：它同时读前端两张表、`src-tauri/src/lib.rs` 与本 crate 的
/// `web_api/router.rs`，不归任何单个模块管（`web_api/mod_test.rs` 只管 web_api 内部）。
#[cfg(test)]
#[path = "registry_parity_test.rs"]
pub(crate) mod registry_parity_tests;

#[cfg(test)]
mod mcp_bind_tests {
    use super::ensure_mcp_password;
    use crate::domain::McpHttpConfig;

    #[test]
    fn exposed_mcp_requires_a_password_while_loopback_does_not() {
        let loopback = McpHttpConfig::default();
        assert!(ensure_mcp_password("127.0.0.1", &loopback, None).is_ok());

        let remote = McpHttpConfig {
            allow_remote: true,
            ..McpHttpConfig::default()
        };
        assert!(ensure_mcp_password("127.0.0.1", &remote, None).is_err());
        assert!(ensure_mcp_password("0.0.0.0", &loopback, None).is_err());
        assert!(ensure_mcp_password("0.0.0.0", &remote, None).is_err());
        // 空白口令等同没有。
        assert!(ensure_mcp_password("0.0.0.0", &remote, Some("  ")).is_err());
        assert!(ensure_mcp_password("0.0.0.0", &remote, Some("secret")).is_ok());
    }
}
