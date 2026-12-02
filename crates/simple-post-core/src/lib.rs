//! Simple Post 的共享底层。
//!
//! 托管主 Tauri crate 与独立的 `simple-post-mcp` crate 双方都依赖的模块。把它们拆出来，
//! 打破了「若 `simple-post-mcp` 与 `db::` / `domain::` / `error::` 并列住在主 crate 里」
//! 本会产生的依赖环。

pub mod body;
pub mod db;
pub mod domain;
pub mod dynamic;
pub mod error;
pub mod http_executor;
/// Header 与鉴权的继承链（模块 → 集合 → 接口）。
pub mod inherit;
/// 本次运行期间的日志环形缓冲。tracing 层、panic hook 与前端上报都写它，「导出日志」
/// 从这里读。
pub mod logbuf;
/// `multipart/form-data` 的装配：boundary、分片头与按路径现读的文件字节。
pub mod multipart;
pub mod oauth2;
pub mod path_params;
/// 应用目录的唯一真源：`store.db`、`mcp.port`、`logs/` 的路径与旧布局迁移。
pub mod paths;
pub mod permissions;
/// `mcp.port` 端口文件：路径解析与记录形状。写它的一方与读它的一方分属两个 crate，
/// 故它住在两者共用的这一层。
pub mod port_file;
pub mod script;
pub mod spec;
/// SSE 流式执行与 WebSocket 会话。
pub mod stream;
pub mod template;
pub mod tls;
/// 「有没有新版本」的判定与更新执行。只有无头 `serve-web` 用它——桌面端走
/// tauri updater 插件。
pub mod update;
pub mod url;
pub mod ws;
