/**
 * 设置备份的两种返回体。
 *
 * - `SettingsBackup` 对应 `settings_backup`（浏览器形态取回内容自行下载）。
 * - `SettingsBackupFile` 对应 `settings_backup_file`（桌面壳已写入 `backups/` 并打开文件管理器）。
 * 字段与 Rust 侧的结构（camelCase）逐字一致。
 */
export interface SettingsBackup {
  /** 建议的文件名。 */
  fileName: string;
  /** 设置 JSON 全文。 */
  content: string;
}

export interface SettingsBackupFile {
  /** 与 `SettingsBackup.fileName` 同一条规则。 */
  fileName: string;
  /** 已落盘文件的完整路径。 */
  path: string;
}
