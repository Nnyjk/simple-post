//! 把同步的 `db::with_conn` / `db::with_tx` 与任意阻塞闭包挪下 Tokio worker。
//!
//! 连接池上限 4，`busy_timeout` 3 秒，`with_tx` 还会在 `SQLITE_BUSY` 上重试 3 次（每次间隔
//! 50 ms）：并发的另一个写者（桌面端或 MCP 守护进程共用同一个库）能让一次调用阻塞好几秒。
//! REST 处理器直接在 Tokio worker 里等 DB 时，占满的连接会把其余路由（包括不碰库的那些）
//! 一并饿死，故这些等待改在 `spawn_blocking` 的阻塞线程池里发生。
//!
//! 包一层住在这里而不是改 `simple_post_core::db`：core 没有 tokio 依赖，必须保持无异步运行时。

use crate::db::{self, Connection, DbPool};
use crate::error::AppError;

/// 在阻塞线程上跑 `db::with_conn`。
pub async fn with_conn<R, F>(pool: &DbPool, f: F) -> Result<R, AppError>
where
    R: Send + 'static,
    F: FnOnce(&mut Connection) -> Result<R, AppError> + Send + 'static,
{
    let pool = DbPool::clone(pool);
    tokio::task::spawn_blocking(move || db::with_conn(&pool, f))
        .await
        .map_err(join_error)?
}

/// 在阻塞线程上跑 `db::with_tx`。闭包是 `Fn`：`with_tx` 在 `SQLITE_BUSY` 时会重跑它。
pub async fn with_tx<R, F>(pool: &DbPool, f: F) -> Result<R, AppError>
where
    R: Send + 'static,
    F: Fn(&mut Connection) -> Result<R, AppError> + Send + 'static,
{
    let pool = DbPool::clone(pool);
    tokio::task::spawn_blocking(move || db::with_tx(&pool, f))
        .await
        .map_err(join_error)?
}

/// 在阻塞线程上跑任意一个返回 `Result` 的阻塞闭包：整段同步编排层调用、文件读写等。
pub async fn run<R, F>(f: F) -> Result<R, AppError>
where
    R: Send + 'static,
    F: FnOnce() -> Result<R, AppError> + Send + 'static,
{
    tokio::task::spawn_blocking(f).await.map_err(join_error)?
}

/// 阻塞任务没能跑完（panic 或被取消）时上抛的错误。
fn join_error(e: tokio::task::JoinError) -> AppError {
    AppError::Db(format!("db task failed: {e}"))
}
