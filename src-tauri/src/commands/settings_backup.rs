//! 设置备份的 Tauri 入口。
//!
//! 两个命令都是薄壳，逻辑在 [`crate::settings_api`]（server crate）；REST 侧的
//! `GET /api/settings/backup` 调的是同一个 `backup`，故两条 transport 拿到同一份 JSON。
//!
//! **没有口令判据**：`serve-web` 的 bearer 闸在路由层，桌面壳是本机 IPC 调用，没有 bearer。

use std::path::Path;

use tauri::State;

use crate::db::DbPool;
use crate::error::AppError;
use crate::settings_api::{SettingsBackup, SettingsBackupFile};

use super::fs_reveal::reveal;

/// 取一份当前设置配置的备份文本。该命令不写磁盘，由前端决定往哪存。
#[tauri::command]
pub fn settings_backup(state: State<'_, DbPool>) -> Result<SettingsBackup, AppError> {
    crate::settings_api::backup(&state)
}

/// 写进应用目录下的 `backups/`，并在文件管理器里选中那个文件。
///
/// 定位失败不算备份失败：文件已经写好了，打开文件夹只省用户一次手点 —— 故返回值里没有
/// 「有没有打开成功」。
#[tauri::command]
pub fn settings_backup_file(state: State<'_, DbPool>) -> Result<SettingsBackupFile, AppError> {
    let file = crate::settings_api::backup_to_disk(&state)?;
    if let Err(e) = reveal(Path::new(&file.path)) {
        // 本 crate 的诊断一律走 stderr：这是桌面壳，手上没有 `tracing` 订阅者。
        eprintln!("[settings_backup_file] 打开备份所在目录失败: {e:?}");
    }
    Ok(file)
}
