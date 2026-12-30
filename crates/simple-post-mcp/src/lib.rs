//! Simple Post 的 MCP 服务端模块。
//!
//! JSON-RPC tool dispatcher + Streamable HTTP daemon（`daemon_http`），由 `mcp` 子命令的
//! 守护进程内嵌运行；拆成独立 crate 是为了让 daemon 宿主不必依赖 `simple-post-interchange`
//! （YAML 解析器）与 Tauri shell。
//!
//! `daemon_http` 直接引用 `mcp::AppState` / `mcp::dispatch`，必须与 dispatcher 同
//! crate，否则形成 `simple-post` → `simple-post-mcp` → `simple-post` 环。
//! `simple-post-server` 经 `simple_post_mcp::daemon_http` 接入。
//!
//! 全局策略存 `preferences.mcp.policy`，单个项目的权限由 `permissions` 表把守。

pub mod daemon_http;
pub mod dynamic;
pub mod mcp;
pub mod response_parse;
/// 一份接口规格的落库 —— MCP 工具与 REST 路由共用的那一层。
pub mod spec;
pub mod variable_fill;
