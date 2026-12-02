//! 设置备份的编排层。
//!
//! Tauri 命令与 REST 路由都只调这里，故两条 transport 拿到同一份 JSON —— 见 AGENTS.md
//! 的 dual-transport invariant。
//!
//! 备份内容是偏好表的全量键值。`GET /api/settings/backup` 只回文本，由浏览器自己下载；
//! 桌面端另有 [`backup_to_disk`]，文本落进应用目录下的 `backups/`，再由桌面壳打开文件夹。

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

use simple_post_core::db::{self, DbPool};
use simple_post_core::error::AppError;
use simple_post_core::logbuf;
use simple_post_core::paths;
use simple_post_core::update;

/// 「备份设置」的响应体。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsBackup {
    /// 建议的文件名：`settings-backup-<YYYYMMDD-HHMMSS>.json`。
    pub file_name: String,
    /// 缩进过的 JSON 文本。
    pub content: String,
}

/// 桌面端落盘的结果：文件名与完整路径。字段名与前端 `SettingsBackupFile` 逐字一致。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsBackupFile {
    pub file_name: String,
    pub path: String,
}

/// 写进备份文件的 JSON 文档。`preferences` 用 `BTreeMap`，故同一份偏好表每次导出得到
/// 逐字节相同的键序。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupDocument {
    schema_version: i64,
    app_version: &'static str,
    exported_at: String,
    preferences: BTreeMap<String, Value>,
}

/// 取一份设置备份。该函数只读偏好表，不写磁盘。
pub fn backup(pool: &DbPool) -> Result<SettingsBackup, AppError> {
    let pairs = db::with_conn(pool, db::preferences::list_all)?;
    let mut preferences = BTreeMap::new();
    for (key, value) in pairs {
        // 偏好值按 JSON 存储；解析失败的值原样作为字符串保留，与 `preferences_get`
        // 的处理一致，故浏览器看到的是带类型的值。
        let parsed: Value = serde_json::from_str(&value).unwrap_or(Value::String(value));
        preferences.insert(key, parsed);
    }
    let doc = BackupDocument {
        schema_version: db::SCHEMA_VERSION,
        app_version: update::current_version(),
        exported_at: logbuf::rfc3339_millis(now_ms()),
        preferences,
    };
    Ok(SettingsBackup {
        file_name: format!("settings-backup-{}.json", logbuf::now_stamp()),
        content: serde_json::to_string_pretty(&doc)?,
    })
}

/// 把一份备份写进 `dir`，返回真正落地的文件名与路径。该函数创建 `dir` 并在文件已存在时
/// 追加 `-2`、`-3`，故同一秒里的第二次备份不会盖掉第一次。
pub fn backup_to_disk_in(pool: &DbPool, dir: &Path) -> Result<SettingsBackupFile, AppError> {
    let doc = backup(pool)?;
    std::fs::create_dir_all(dir)?;
    let (file_name, path) = crate::fs_util::write_unique_text(dir, &doc.file_name, &doc.content)?;
    Ok(SettingsBackupFile {
        file_name,
        path: path.to_string_lossy().into_owned(),
    })
}

/// 把一份备份写进应用目录下的 `backups/`。该函数先解析应用目录，再委托
/// [`backup_to_disk_in`] 落盘。
pub fn backup_to_disk(pool: &DbPool) -> Result<SettingsBackupFile, AppError> {
    let dir = paths::backups_dir(&paths::data_dir()?);
    backup_to_disk_in(pool, &dir)
}

/// 当前 unix 毫秒。系统时钟早于 epoch 时取 0。
fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "settings_api_test.rs"]
mod tests;
