// crates/simple-post-mcp/src/main.rs
//
// 独立 MCP 入口。以 stdin/stdout 上的 JSON-RPC 对接运行中的 MCP 守护进程。
//
// 用法：
//   simple-post-mcp                                       # stdio to the running daemon
//   simple-post-mcp --url=http://B:4174 --password=<tok>  # cross-machine
//   simple-post-mcp --transport=http --port=4333         # expose /mcp over HTTP
//   simple-post-mcp --capability=read_only               # belt-and-suspenders filter
//
// 每个 flag 都能用环境变量代替（SIMPLE_POST_WEB_URL /
// SIMPLE_POST_WEB_PASSWORD / SIMPLE_POST_MCP_CAPABILITY），两者同时给时 flag 优先。
//
// 不给 --url 时从 `mcp.port` 文件里发现运行中的守护进程端口。MCP 的端点不在主
// 端口上，故这里不能拿主端口的地址当默认值——那样连过去只会拿到 SPA 壳。

use std::io::IsTerminal;
use std::process::ExitCode;
use std::str::FromStr;

use clap::Parser;

use simple_post_mcp::capability::CapabilityOverride;
use simple_post_mcp::http_client::WebClient;

#[derive(Parser, Debug)]
#[command(
    name = "simple-post-mcp",
    version,
    about = "Standalone MCP bridge for Simple Post (stdio/HTTP client → simple-post-mcp daemon)"
)]
struct Cli {
    /// Base URL of the running MCP daemon.
    /// Env override: `SIMPLE_POST_WEB_URL`.
    ///
    /// 省略时从 `mcp.port` 文件里发现运行中的守护进程端口。MCP 的端点是那个
    /// 守护进程自己的监听端口，主端口不提供 MCP。
    #[arg(long, env = "SIMPLE_POST_WEB_URL")]
    url: Option<String>,

    /// Optional bearer password for password-protected web backends.
    /// Env override: `SIMPLE_POST_WEB_PASSWORD`.
    #[arg(long, env = "SIMPLE_POST_WEB_PASSWORD")]
    password: Option<String>,

    /// Transport: `stdio` (default, line-oriented JSON-RPC on
    /// stdin/stdout) or `http` (exposes `/mcp` over HTTP for
    /// curl checks and `--transport=http` style clients).
    #[arg(long, default_value = "stdio", value_parser = ["stdio", "http"])]
    transport: String,

    /// Port for `--transport=http`. Ignored on stdio.
    #[arg(long, default_value_t = 4333)]
    port: u16,

    /// Local narrowing of the tool list. The backend already filters
    /// by its persisted `mcp.policy`; this flag lets the client
    /// demand an even stricter view. Default: backend decides.
    /// Env override: `SIMPLE_POST_MCP_CAPABILITY`.
    #[arg(long, env = "SIMPLE_POST_MCP_CAPABILITY")]
    capability: Option<String>,

    /// Log verbosity for the proxy's own diagnostics on stderr.
    /// JSON-RPC traffic stays on stdout regardless.
    #[arg(long, default_value = "info", value_parser = ["info", "debug"])]
    log_level: String,
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    // 装 tracing，`--log-level=debug` 才有 stderr 输出。装不上也不致命
    // （例如已被外层测试 harness 占了全局 subscriber）。
    init_tracing(&cli.log_level);

    let cap_override = match cli.capability.as_deref() {
        // 不按档位收窄；能力表里没有的名字仍会被过滤掉（fail closed）。
        None => CapabilityOverride::FullAccess,
        Some(s) => match CapabilityOverride::from_str(s) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[simple-post-mcp] --capability: {e}");
                return ExitCode::from(2);
            }
        },
    };

    // 没给地址就从 `mcp.port` 文件里发现运行中的守护进程端口。MCP 的端点是那个
    // 守护进程自己的监听端口，主端口不提供 MCP——拿主端口的地址当默认值只会连到
    // 一个 SPA 壳上。
    let base_url = match cli.url.clone() {
        Some(u) => u,
        None => match simple_post_core::port_file::read_port() {
            Some(port) => format!("http://127.0.0.1:{port}"),
            None => {
                eprintln!(
                    "[simple-post-mcp] 找不到运行中的 MCP 守护进程：没有可读的 {}",
                    simple_post_core::port_file::FILE_NAME
                );
                eprintln!("[simple-post-mcp] 先启动 Simple Post（桌面端或 serve-web），或用 --url 指定地址。");
                return ExitCode::from(2);
            }
        },
    };

    let client = WebClient::new(base_url, cli.password.clone());
    if std::env::var_os("SIMPLE_POST_MCP_DEBUG_HANDSHAKE").is_some() {
        match client.healthz().await {
            Ok(v) => eprintln!("[simple-post-mcp] handshake ok: {v}"),
            Err(e) => eprintln!("[simple-post-mcp] handshake failed: {e:?}"),
        }
    }

    match cli.transport.as_str() {
        "stdio" => {
            if std::io::stdin().is_terminal() {
                eprintln!(
                    "[simple-post-mcp] stdin is a TTY — launching stdio mode interactively \
                     is not supported. Wire this binary into your MCP client config instead \
                     (Claude Desktop / Cursor / etc.)"
                );
                return ExitCode::from(2);
            }
            let log = std::io::stderr();
            match simple_post_mcp::stdio_loop::run(client, cap_override, log).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("[simple-post-mcp] stdio loop terminated: {e}");
                    ExitCode::from(1)
                }
            }
        }
        "http" => {
            // 起一个极小的 axum 服务，让 curl / Node 的快速验证不必拉起整套
            // `serve-web` + daemon 就能 POST /mcp。转发用的是与 stdio 模式
            // 同一个 `WebClient`。
            run_http_transport(client, cap_override, cli.port).await
        }
        other => {
            eprintln!("[simple-post-mcp] unknown --transport: {other}");
            ExitCode::from(2)
        }
    }
}

fn init_tracing(level: &str) {
    use tracing_subscriber::{fmt, prelude::*, EnvFilter};
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(match level {
            "debug" => "simple_post_mcp=debug,info",
            _ => "simple_post_mcp=info,warn",
        })
    });
    let _ = tracing_subscriber::registry()
        .with(fmt::layer().with_writer(std::io::stderr))
        .with(filter)
        .try_init();
}

async fn run_http_transport(client: WebClient, cap: CapabilityOverride, port: u16) -> ExitCode {
    use axum::{routing::get, routing::post, Json, Router};
    use serde_json::Value;

    use simple_post_mcp::capability::filter_tools_list;

    let state = (client, cap);

    async fn post_mcp(
        axum::extract::State((client, cap)): axum::extract::State<(WebClient, CapabilityOverride)>,
        Json(frame): Json<Value>,
    ) -> Json<Value> {
        match client.post_mcp(&frame).await {
            Ok(mut v) => {
                // 与 stdio 侧同一个过滤函数：`--capability` 在两种 transport 上
                // 必须给出同一份清单。
                if frame.get("method").and_then(Value::as_str) == Some("tools/list") {
                    filter_tools_list(&mut v, cap);
                }
                Json(v)
            }
            Err(e) => {
                let (code, msg) = simple_post_mcp::http_client::to_rpc_error(e);
                Json(serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": frame.get("id").cloned().unwrap_or(Value::Null),
                    "error": { "code": code, "message": msg }
                }))
            }
        }
    }

    async fn healthz(
        axum::extract::State((client, _)): axum::extract::State<(WebClient, CapabilityOverride)>,
    ) -> Json<Value> {
        match client.healthz().await {
            Ok(v) => Json(v),
            Err(e) => Json(serde_json::json!({ "status": "down", "error": e.to_string() })),
        }
    }

    async fn bridge_guard(
        headers: axum::http::HeaderMap,
        request: axum::extract::Request,
        next: axum::middleware::Next,
    ) -> axum::response::Response {
        use axum::response::IntoResponse;
        let host = headers
            .get(axum::http::header::HOST)
            .and_then(|v| v.to_str().ok());
        let origin = headers
            .get(axum::http::header::ORIGIN)
            .and_then(|v| v.to_str().ok());
        match simple_post_mcp::daemon_http::check_loopback_bridge_access(host, origin) {
            Ok(()) => next.run(request).await,
            Err(message) => (
                axum::http::StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": { "code": "forbidden", "message": message }
                })),
            )
                .into_response(),
        }
    }

    let app = Router::new()
        .route("/mcp", post(post_mcp))
        .route("/healthz", get(healthz))
        .with_state(state)
        .layer(axum::middleware::from_fn(bridge_guard));

    let addr = http_listen_addr(port);
    eprintln!("[simple-post-mcp] http transport listening on {addr}/mcp");
    match axum::serve(
        tokio::net::TcpListener::bind(addr).await.unwrap(),
        app.into_make_service(),
    )
    .await
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("[simple-post-mcp] http transport failed: {e}");
            ExitCode::from(1)
        }
    }
}

/// `--transport=http` 的监听地址。只绑回环：这一侧把 JSON-RPC 原样转给本机守护进程，
/// 绑 `0.0.0.0` 等于把本机守护进程暴露给整个局域网。
fn http_listen_addr(port: u16) -> std::net::SocketAddr {
    std::net::SocketAddr::from(([127, 0, 0, 1], port))
}

#[cfg(test)]
mod tests {
    #[test]
    fn http_transport_binds_loopback_only() {
        assert!(super::http_listen_addr(4333).ip().is_loopback());
    }
}
