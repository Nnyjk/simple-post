//! 应用目录：`store.db`、`mcp.port`、`logs/` 都直接放在这里。
//!
//! `SIMPLE_POST_DATA_DIR` 非空时它的值就是应用目录；否则应用目录是
//! `<dirs::data_dir()>/simple-post`。桌面端、`serve-web`、MCP 守护进程与
//! `simple-post-mcp` 桥接二进制都经这里解析——任何一处另写一遍，两端就会指向不同的
//! 库或端口文件。
//!
//! [`data_dir`] 在返回前创建应用目录并把旧布局搬进来；其余路径函数都是纯函数。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::error::AppError;

/// 默认布局下追加在平台基准数据目录后的应用段。
pub const APP_DIR_NAME: &str = "simple-post";
/// 应用目录覆盖环境变量。非空值原样作为应用目录。
pub const DATA_DIR_ENV: &str = "SIMPLE_POST_DATA_DIR";
/// SQLite 库文件名。
pub const DB_FILE_NAME: &str = "store.db";
/// 端口记录文件名。
pub const PORT_FILE_NAME: &str = "mcp.port";
/// 日志目录名。
pub const LOGS_DIR_NAME: &str = "logs";
/// 备份目录名。
pub const BACKUPS_DIR_NAME: &str = "backups";

/// 旧默认布局把 SQLite 三件套直接放在平台基准目录下，而不是应用目录里。
const LEGACY_DB_FILES: [&str; 3] = [DB_FILE_NAME, "store.db-wal", "store.db-shm"];

/// 解析应用目录：`env` 非空时原样返回它的值，否则在 `platform_base` 下追加
/// [`APP_DIR_NAME`]。纯函数，不碰磁盘。
///
/// `platform_base` 为 `None`（`dirs::data_dir()` 拿不到平台目录）时报
/// [`AppError::Io`]，而不是回落到当前工作目录——回落会让两个进程把库建在不同位置。
pub fn resolve_data_dir(
    env: Option<&OsStr>,
    platform_base: Option<&Path>,
) -> Result<PathBuf, AppError> {
    if let Some(dir) = env.filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let base = platform_base.ok_or_else(|| {
        AppError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "platform data_dir is unavailable",
        ))
    })?;
    Ok(base.join(APP_DIR_NAME))
}

/// 解析应用目录但不创建目录。桥接二进制只读 `mcp.port`，读路径不该在用户的磁盘上留下
/// 应用目录。
pub fn data_dir_readonly() -> Result<PathBuf, AppError> {
    let env = std::env::var_os(DATA_DIR_ENV);
    resolve_data_dir(env.as_deref(), dirs::data_dir().as_deref())
}

/// 解析应用目录、创建它，再把旧布局的文件搬进来，最后返回它。
///
/// 设了 `SIMPLE_POST_DATA_DIR` 时跳过默认布局的 SQLite 搬家——那种布局的库不在平台
/// 基准目录下。旧布局的 `mcp.port` / `logs/` 两种布局都搬。
pub fn data_dir() -> Result<PathBuf, AppError> {
    let env = std::env::var_os(DATA_DIR_ENV);
    let env = env.as_deref().filter(|value| !value.is_empty());
    let platform = dirs::data_dir();
    let dir = resolve_data_dir(env, platform.as_deref())?;
    std::fs::create_dir_all(&dir).map_err(AppError::Io)?;
    let default_base = if env.is_some() {
        None
    } else {
        platform.as_deref()
    };
    migrate_legacy_layout(&dir, default_base)?;
    Ok(dir)
}

/// `store.db` 在应用目录里的路径。纯函数，不建目录。
pub fn store_db_path(dir: &Path) -> PathBuf {
    dir.join(DB_FILE_NAME)
}

/// `mcp.port` 在应用目录里的路径。纯函数，不建目录。
pub fn port_file_path(dir: &Path) -> PathBuf {
    dir.join(PORT_FILE_NAME)
}

/// 端口文件的候选路径，按优先级排列：应用目录下的新路径，然后是旧 env 布局的
/// `<app_dir>/simple-post/mcp.port`。纯函数，不建目录。
pub fn port_file_candidates(dir: &Path) -> [PathBuf; 2] {
    [
        port_file_path(dir),
        dir.join(APP_DIR_NAME).join(PORT_FILE_NAME),
    ]
}

/// `logs/` 在应用目录里的路径。纯函数，不建目录。
pub fn logs_dir(dir: &Path) -> PathBuf {
    dir.join(LOGS_DIR_NAME)
}

/// `backups/` 在应用目录里的路径。纯函数，不建目录。
pub fn backups_dir(dir: &Path) -> PathBuf {
    dir.join(BACKUPS_DIR_NAME)
}

/// 把旧布局的文件搬进 `app_dir`。幂等：源缺失或目标已存在都只跳过，不删源文件。
///
/// `default_base` 给定时（即未设 `SIMPLE_POST_DATA_DIR`），把 `<default_base>` 下的
/// SQLite 三件套搬到 `<app_dir>`。两种布局都处理 `<app_dir>/simple-post/` 里残留的
/// `mcp.port` 与 `logs/`（旧版设了 `SIMPLE_POST_DATA_DIR` 时它们落在这一层）。
///
/// 两个进程同时迁移时，后到的 rename 会因目标已存在而失败；目标出现即视为另一个进程
/// 已完成，按跳过处理。其余错误原样上抛，消息带源与目标路径。
pub fn migrate_legacy_layout(app_dir: &Path, default_base: Option<&Path>) -> Result<(), AppError> {
    if let Some(base) = default_base {
        for name in LEGACY_DB_FILES {
            rename_if_absent(&base.join(name), &app_dir.join(name))?;
        }
    }

    let legacy = app_dir.join(APP_DIR_NAME);
    if !legacy.is_dir() {
        return Ok(());
    }
    rename_if_absent(&legacy.join(PORT_FILE_NAME), &app_dir.join(PORT_FILE_NAME))?;
    rename_if_absent(&legacy.join(LOGS_DIR_NAME), &app_dir.join(LOGS_DIR_NAME))?;

    let mut entries = match std::fs::read_dir(&legacy) {
        Ok(entries) => entries,
        // 另一个进程刚把空目录删掉了。
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(AppError::Io(std::io::Error::new(
                e.kind(),
                format!("read_dir {}: {e}", legacy.display()),
            )))
        }
    };
    if entries.next().is_none() {
        match std::fs::remove_dir(&legacy) {
            Ok(()) => {
                tracing::info!(target: "paths", "removed empty legacy dir {}", legacy.display())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(AppError::Io(std::io::Error::new(
                    e.kind(),
                    format!("remove_dir {}: {e}", legacy.display()),
                )))
            }
        }
    }
    Ok(())
}

/// 源存在且目标不存在时 rename 过去；其余情况跳过并记一行。
fn rename_if_absent(source: &Path, target: &Path) -> Result<(), AppError> {
    if !source.exists() {
        return Ok(());
    }
    if target.exists() {
        tracing::debug!(
            target: "paths",
            "legacy file {} skipped: {} already exists",
            source.display(),
            target.display()
        );
        return Ok(());
    }
    match std::fs::rename(source, target) {
        Ok(()) => {
            tracing::info!(
                target: "paths",
                "migrated {} -> {}",
                source.display(),
                target.display()
            );
            Ok(())
        }
        Err(e) if target.exists() => {
            tracing::debug!(
                target: "paths",
                "another process migrated {} first: {e}",
                source.display()
            );
            Ok(())
        }
        Err(e) => Err(AppError::Io(std::io::Error::new(
            e.kind(),
            format!("rename {} -> {}: {e}", source.display(), target.display()),
        ))),
    }
}

// -------------------------------------------------------------------------
// 测试
// -------------------------------------------------------------------------

#[cfg(test)]
#[path = "paths_test.rs"]
mod tests;
