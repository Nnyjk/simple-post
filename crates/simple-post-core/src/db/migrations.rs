//! 版本化迁移：升版在 `MIGRATIONS` 追加一步，`ensure_current_schema` 先备份再逐步执行。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};

use crate::error::AppError;

use super::SCHEMA_VERSION;

/// 一次版本升级。`version` 既是链上的序号，也是这一步提交时写入 `PRAGMA user_version` 的值。
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub up: fn(&mut Connection) -> Result<(), AppError>,
}

/// 本构建携带的升级步骤，按 `version` 严格递增，最后一项（非空时）等于 [`SCHEMA_VERSION`]。
///
/// 升版流程：`SCHEMA_VERSION` 与 `schema.sql` 末尾的 `PRAGMA user_version` 一起改，
/// 然后在这里追加一步。
pub(super) const MIGRATIONS: &[Migration] = &[];

/// [`ensure_current_schema`] 对磁盘文件做了什么。
#[derive(Debug)]
pub(super) enum SchemaStatus {
    /// 文件已在本构建的版本上，未做任何事。
    Current,
    /// 文件不存在，由随后的 `migrate` 创建。
    Created,
    /// 已就地执行 `from+1 ..= to` 的步骤，升级前的快照留在 `backup`。
    Migrated { from: i64, to: i64, backup: PathBuf },
}

/// 把磁盘上的库升到 [`SCHEMA_VERSION`]，**不删任何文件**。
///
/// - 文件不存在 → [`SchemaStatus::Created`]。
/// - `user_version == SCHEMA_VERSION` → [`SchemaStatus::Current`]。
/// - `user_version > SCHEMA_VERSION` → `AppError::Validation`，文件原样保留。
/// - 更旧的版本 → 先 `VACUUM INTO` 备份到 `<db 父目录>/backups/`，再按版本顺序逐步升级；
///   缺任何一步 → `AppError::Validation`，文件原样保留。
pub(super) fn ensure_current_schema(db_path: &Path) -> Result<SchemaStatus, AppError> {
    ensure_current_schema_with(db_path, MIGRATIONS, SCHEMA_VERSION)
}

/// [`ensure_current_schema`] 的实体：步骤链与目标版本由调用方给，测试用它注入假迁移。
fn ensure_current_schema_with(
    db_path: &Path,
    migrations: &[Migration],
    target: i64,
) -> Result<SchemaStatus, AppError> {
    if !db_path.exists() {
        return Ok(SchemaStatus::Created);
    }
    // 进程在「SQLite 已建文件、schema 尚未写入」之间崩溃会留下 0 字节的库：里面没有任何
    // 数据可丢，随后的 `migrate` 会就地建好，不必要求一条 v0 迁移步骤。
    if std::fs::metadata(db_path)?.len() == 0 {
        return Ok(SchemaStatus::Created);
    }
    let found = read_user_version(db_path)?;
    if found == target {
        return Ok(SchemaStatus::Current);
    }
    if found > target {
        // 文件来自**更新**的构建。降级会毁掉本构建无权理解的数据。
        return Err(AppError::Validation(format!(
            "database at {} is schema v{found}, but this build only understands \
             v{target}. Update Simple Post, or point \
             SIMPLE_POST_DATA_DIR somewhere else to start a separate workspace.",
            db_path.display()
        )));
    }
    let min_supported = migrations.first().map_or(target, |step| step.version - 1);
    let mut chain = Vec::with_capacity((target - found) as usize);
    for version in found + 1..=target {
        let Some(step) = migrations.iter().find(|step| step.version == version) else {
            return Err(AppError::Validation(format!(
                "cannot migrate store.db at {} from v{found} to v{target}: this build has no \
                 migration step for v{version} (the oldest version it can migrate is \
                 v{min_supported}). The file is left untouched.",
                db_path.display()
            )));
        };
        chain.push(step);
    }

    let backup = backup_before_migration(db_path, found)?;
    let mut conn = Connection::open(db_path)?;
    // 多进程（GUI / 守护进程 / serve-web）会同时走到这里，`BEGIN IMMEDIATE` 要等别人提交。
    conn.busy_timeout(std::time::Duration::from_secs(3))?;
    for step in chain {
        run_migration_step(&mut conn, step)?;
    }
    Ok(SchemaStatus::Migrated {
        from: found,
        to: target,
        backup,
    })
}

/// 不取写锁地读 `PRAGMA user_version`。
/// 刻意只读打开：`init` 在池存在之前调用，读写句柄会创建刚刚判定不存在的文件。
fn read_user_version(db_path: &Path) -> Result<i64, AppError> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// 把当前库快照到 `<db 父目录>/backups/store.v{from}.{unix_ms}.db`，返回快照路径。
///
/// `VACUUM INTO` 在一条读事务里产出与源库一致的副本，故备份不会抄到写了一半的状态。
/// 备份失败直接上抛：调用方据此放弃全部步骤，库停原版本。
fn backup_before_migration(db_path: &Path, from: i64) -> Result<PathBuf, AppError> {
    let parent = db_path.parent().ok_or_else(|| {
        AppError::Validation(format!(
            "cannot back up {}: it has no parent directory",
            db_path.display()
        ))
    })?;
    let dir = crate::paths::backups_dir(parent);
    std::fs::create_dir_all(&dir)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0);
    let target = dir.join(format!("store.v{from}.{stamp}.db"));
    // 单引号是 `VACUUM INTO` 唯一的字面量边界，路径里的单引号要成对写。
    let escaped = target.to_string_lossy().replace('\'', "''");
    let conn = Connection::open(db_path)?;
    conn.execute_batch(&format!("VACUUM INTO '{escaped}';"))?;
    tracing::info!(
        "schema: backed up the v{from} store at {} to {}",
        db_path.display(),
        target.display()
    );
    prune_backups(&dir)?;
    Ok(target)
}

/// 备份目录里只留最近的 [`BACKUPS_TO_KEEP`] 份：先按 epoch 毫秒从新到旧，时间相同时
/// 再按版本从新到旧。版本不能优先——从旧库恢复后，较低版本的备份可能才是最新的。
fn prune_backups(dir: &Path) -> Result<(), AppError> {
    let mut backups: Vec<(i64, u128, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(rest) = name
            .strip_prefix("store.v")
            .and_then(|rest| rest.strip_suffix(".db"))
        else {
            continue;
        };
        let Some((version, stamp)) = rest.split_once('.') else {
            continue;
        };
        let (Ok(version), Ok(stamp)) = (version.parse::<i64>(), stamp.parse::<u128>()) else {
            continue;
        };
        backups.push((version, stamp, path));
    }
    backups.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.cmp(&a.0)));
    for (_, _, path) in backups.into_iter().skip(BACKUPS_TO_KEEP) {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

/// 备份目录最多留几份。
const BACKUPS_TO_KEEP: usize = 3;

/// 在 `BEGIN IMMEDIATE` 里执行一步：先重读版本，已被别的进程升过就跳过，否则 `up` 后写版本。
///
/// 任何失败都回滚，库停在上一个已完成的版本。
fn run_migration_step(conn: &mut Connection, step: &Migration) -> Result<(), AppError> {
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    match apply_step(conn, step) {
        Ok(true) => {
            conn.execute_batch("COMMIT;")?;
            tracing::info!(
                "schema: applied migration v{} `{}`",
                step.version,
                step.name
            );
        }
        Ok(false) => {
            conn.execute_batch("ROLLBACK;")?;
            tracing::debug!("schema: migration v{} is already applied", step.version);
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            return Err(err);
        }
    }
    Ok(())
}

/// [`run_migration_step`] 的事务体。返回 `false` 表示事务内重读发现这一步已完成。
fn apply_step(conn: &mut Connection, step: &Migration) -> Result<bool, AppError> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if current >= step.version {
        return Ok(false);
    }
    (step.up)(conn)?;
    conn.pragma_update(None, "user_version", step.version)?;
    Ok(true)
}

#[cfg(test)]
#[path = "migrations_test.rs"]
mod tests;
