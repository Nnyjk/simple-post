// `simple-post-server` —— 无头入口。
//
// 这个二进制就是 Docker 镜像跑的东西。它与桌面 `simple-post` 二进制的
// `serve-web` / `mcp` 子命令是同一种 CLI 形态，但构建时不带 Tauri，故在 Linux 上
// 不携带 GTK/WebKit，在 Windows 上不带 GUI runtime。
//
// `serve-web` 是容器命令：
//
//     simple-post-server serve-web --bind 0.0.0.0 --port 4173
//
// 刻意没有「无子命令」这一支：启动桌面 GUI 不是这个二进制能做的事，而默认落到一个
// 空帮助屏比 panic 友好。

use clap::{Parser, Subcommand};

/// Simple Post 的无头服务端 host。
///
/// 这是项目的无 Tauri 那一半：面向浏览器的 REST + SPA 服务器（`serve-web`），以及
/// 内嵌的 MCP daemon（`mcp`）。桌面应用在 `simple-post` 二进制里。
#[derive(Parser, Debug)]
#[command(
    name = "simple-post-server",
    version,
    about = "Headless server host for Simple Post (REST + SPA + MCP)"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Run the browser-facing web server (REST + SPA).
    #[command(name = "serve-web")]
    ServeWeb {
        /// Bind address. `127.0.0.1` keeps the server local-only;
        /// `0.0.0.0` exposes the SPA + REST API on the LAN. Containers
        /// need `0.0.0.0` — the default would publish a port nothing
        /// can reach.
        #[arg(long, default_value = "127.0.0.1")]
        bind: String,

        /// Port to listen on.
        #[arg(long, default_value_t = 4173)]
        port: u16,

        /// Path to the built SPA bundle. Defaults to `<project_root>/dist`.
        #[arg(long)]
        spa_dir: Option<String>,

        /// Data directory. Defaults to `<platform data dir>/simple-post` (or
        /// the value of `SIMPLE_POST_DATA_DIR` when set). Mount this on a
        /// volume in a container: the SQLite database (`store.db`), the
        /// `mcp.port` record, and `logs/` all live directly in it.
        #[arg(long)]
        data_dir: Option<String>,

        /// Override the persisted `mcp.auto_start` preference. The flag takes a
        /// value: `--mcp-auto-start=false` disables automatic startup (a daemon
        /// that is already running keeps running — stop it with
        /// `POST /api/mcp/stop`), `--mcp-auto-start=true` starts it. Either value
        /// is written back to `mcp.auto_start`, so later launches without the
        /// flag see it too. There is no `--no-mcp-auto-start` spelling; the
        /// value form is the only one.
        #[arg(long)]
        mcp_auto_start: Option<bool>,

        /// Bearer password for `/api/*` + `/mcp` requests. When omitted
        /// (or empty) the route tree stays open, which is the
        /// backwards-compatible default — and, on a `0.0.0.0` bind,
        /// publishes the whole API to the network. Set it.
        /// Also accepted from `SIMPLE_POST_WEB_PASSWORD`; the flag
        /// wins when both are set.
        #[arg(long, env = "SIMPLE_POST_WEB_PASSWORD")]
        web_password: Option<String>,

        /// Reverse-proxy base path. When set, the entire
        /// router is `nest`ed under this prefix so the SPA + REST +
        /// `/mcp` can live behind e.g. nginx at
        /// `https://host/sp/`. Must start with `/`. Also accepted
        /// from `SIMPLE_POST_PUBLIC_BASE_PATH`; the flag wins.
        #[arg(long, env = "SIMPLE_POST_PUBLIC_BASE_PATH")]
        public_base_path: Option<String>,
    },

    /// Run as MCP daemon (HTTP transport by default).
    #[command(name = "mcp")]
    Mcp {
        /// Only `http` is accepted: this daemon serves HTTP only. The
        /// flag stays because both supervisors spawn `mcp` with it
        /// spelled out; a real stdio mode is the separate
        /// `simple-post-mcp` binary. Any other value exits 2.
        #[arg(long, default_value = "http")]
        transport: String,

        /// Port for HTTP transport. `0` means OS-assigned.
        #[arg(long, default_value_t = 0)]
        port: u16,

        /// Bind address. Use `0.0.0.0` to expose on the LAN.
        #[arg(long, default_value = "127.0.0.1")]
        bind: String,

        /// Mount path for the JSON-RPC endpoint. Must start with `/`.
        /// The canonical `/mcp` stays reachable as an alias, so AI
        /// clients already configured for it keep working.
        #[arg(long, default_value = "/mcp")]
        path: String,

        /// Answer requests whose `Host` is not loopback. Off by default:
        /// with it off, a non-loopback `Host` gets 403. Turning it on
        /// without adding anything to `--allowed-hosts` therefore denies
        /// every remote host — "no allowlist" means "nothing extra",
        /// never "everything".
        #[arg(long)]
        allow_remote: bool,

        /// Comma-separated `Host` values accepted once `--allow-remote`
        /// is on. `*` matches anything. Empty (the default) accepts no
        /// remote host.
        #[arg(long)]
        allowed_hosts: Option<String>,

        /// Comma-separated `Origin` values accepted. A request with no
        /// `Origin` (curl, Claude Code, Claude Desktop) is always
        /// allowed; one that sends it must match here. `*` matches
        /// anything.
        #[arg(long)]
        allowed_origins: Option<String>,
    },
}

fn main() {
    simple_post_server::init_tracing();

    match Cli::parse().cmd {
        Cmd::ServeWeb {
            bind,
            port,
            spa_dir,
            data_dir,
            mcp_auto_start,
            web_password,
            public_base_path,
        } => simple_post_server::cli::serve_web(simple_post_server::cli::ServeWebOptions {
            bind,
            port,
            spa_dir,
            data_dir,
            mcp_auto_start,
            web_password,
            public_base_path,
        }),

        Cmd::Mcp {
            transport,
            port,
            bind,
            path,
            allow_remote,
            allowed_hosts,
            allowed_origins,
        } => simple_post_server::cli::run_mcp(simple_post_server::cli::McpOptions {
            transport,
            port,
            bind,
            path,
            allow_remote,
            allowed_hosts,
            allowed_origins,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // 测试直接断言白名单的规范化结果。
    use simple_post_server::cli::split_allow_list;

    fn parse(argv: &[&str]) -> Cli {
        Cli::try_parse_from(argv).expect("must parse")
    }

    #[test]
    fn an_omitted_allowlist_flag_equals_an_empty_one() {
        match parse(&["simple-post-server", "mcp"]).cmd {
            Cmd::Mcp {
                bind,
                port,
                path,
                allow_remote,
                allowed_hosts,
                allowed_origins,
                ..
            } => {
                assert!(allowed_hosts.is_none());
                assert!(allowed_origins.is_none());
                assert_eq!(bind, "127.0.0.1");
                assert_eq!(port, 0);
                assert_eq!(path, "/mcp");
                assert!(!allow_remote);
                // 以及 dispatch 分支施加的规范化。
                assert!(split_allow_list(allowed_hosts).is_empty());
                assert!(split_allow_list(allowed_origins).is_empty());
            }
            other => panic!("expected the mcp subcommand, got {other:?}"),
        }
    }

    /// supervisor 对空列表会发 `--allowed-hosts=`（值为空）。clap 会把它交给
    /// `Some("")`，必须规范化成空列表而不是单元素 `[""]`——空字符串永远匹配不上任何
    /// `Host`。
    #[test]
    fn a_supervisor_style_empty_allowlist_stays_empty() {
        let empty = Some(String::new());
        assert!(split_allow_list(empty).is_empty());
    }

    #[test]
    fn a_comma_separated_list_becomes_one_entry_per_item() {
        let hosts = split_allow_list(Some("studio.local, 10.0.0.5 ,".to_string()));
        assert_eq!(hosts, vec!["studio.local", "10.0.0.5"]);
        let origins = split_allow_list(Some("https://claude.ai".to_string()));
        assert_eq!(origins, vec!["https://claude.ai"]);
    }

    /// 容器默认值。Dockerfile 会显式传 `--bind 0.0.0.0`；若*默认值*哪天改成 LAN
    /// 绑定，那个 flag 就失去「刻意选择」的意味，「不带 bind flag 即仅 loopback」的
    /// 保证也随之消失。
    #[test]
    fn serve_web_defaults_are_the_documented_ones() {
        match parse(&["simple-post-server", "serve-web"]).cmd {
            Cmd::ServeWeb {
                bind,
                port,
                web_password,
                public_base_path,
                ..
            } => {
                assert_eq!(bind, "127.0.0.1");
                assert_eq!(port, 4173);
                assert!(web_password.is_none());
                assert!(public_base_path.is_none());
            }
            other => panic!("expected the serve-web subcommand, got {other:?}"),
        }
    }

    /// 专用 MCP 端口**没有命令行开关**：它由持久化的 `mcp.http_config.port`
    /// 决定（设置面板「连接 → HTTP 服务配置」里的那一栏）。另设一个 flag 就会
    /// 有两个地方能写这个端口，而它们迟早会对不上——所以这里刻意只有一条路。
    #[test]
    fn the_mcp_port_is_not_a_command_line_flag() {
        assert!(
            Cli::try_parse_from(["simple-post-server", "serve-web", "--mcp-port=4174"]).is_err(),
            "专用 MCP 端口应当只能由 mcp.http_config 决定"
        );
    }

    /// 容器每个 flag 都是显式传的。clap 的名字一旦漂移，镜像就会静默按默认值启动——最
    /// 危险的是仅 loopback，那等于发布了一个谁都连不上的端口。
    #[test]
    fn the_container_flags_parse_back_to_themselves() {
        match parse(&[
            "simple-post-server",
            "serve-web",
            "--bind=0.0.0.0",
            "--port=4173",
            "--spa-dir=/app/dist",
            "--data-dir=/data",
            "--web-password=s3cret",
            "--public-base-path=/sp",
        ])
        .cmd
        {
            Cmd::ServeWeb {
                bind,
                port,
                spa_dir,
                data_dir,
                web_password,
                public_base_path,
                ..
            } => {
                assert_eq!(bind, "0.0.0.0");
                assert_eq!(port, 4173);
                assert_eq!(spa_dir.as_deref(), Some("/app/dist"));
                assert_eq!(data_dir.as_deref(), Some("/data"));
                assert_eq!(web_password.as_deref(), Some("s3cret"));
                assert_eq!(public_base_path.as_deref(), Some("/sp"));
            }
            other => panic!("expected the serve-web subcommand, got {other:?}"),
        }
    }

    /// 这里没有 GUI，故裸调用必须是解析错误而不是静默 no-op。
    #[test]
    fn a_bare_invocation_is_rejected() {
        assert!(Cli::try_parse_from(["simple-post-server"]).is_err());
    }
}
