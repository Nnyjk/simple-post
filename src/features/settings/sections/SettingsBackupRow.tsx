/**
 * 设置页「关于」里的「备份设置」一行。
 *
 * 备份按宿主分流：桌面形态由后端写进应用数据目录的 `backups/` 并在文件管理器里选中那个
 * 文件，浏览器形态取回内容后自己弹下载。两条命令都不收参数。
 */
import { useState } from 'react';
import { Download, Loader2 } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { SettingRow } from '@/features/settings/SettingsCategory';
import { errorText } from '@/lib/error-text';
import { COMMANDS, IS_TAURI_SHELL, invokeCmd } from '@/lib/tauri-commands';
import { saveGeneratedDocument } from '@/lib/transfer-file-save';
import type { SettingsBackup, SettingsBackupFile } from '@/types/settings-backup';

export function SettingsBackupRow() {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<string | null>(null);

  async function run() {
    setBusy(true);
    try {
      if (IS_TAURI_SHELL) {
        // 只回显路径：提示「已打开文件夹」会变成没发生过的事。
        const file = await invokeCmd<SettingsBackupFile>(COMMANDS.settingsBackupFile);
        setResult(`已保存到 ${file.path}`);
        return;
      }
      const doc = await invokeCmd<SettingsBackup>(COMMANDS.settingsBackup);
      const saved = await saveGeneratedDocument({
        fileName: doc.fileName,
        mediaType: 'application/json',
        content: doc.content,
        diagnostics: [],
      });
      // 用户取消不是错误：不动上一次的结果文案，只把按钮放开。
      if (saved.status === 'cancelled') return;
      setResult(`已保存 ${saved.fileName ?? doc.fileName}`);
    } catch (e) {
      setResult(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <SettingRow
      label="备份设置"
      description={
        IS_TAURI_SHELL
          ? '把当前设置（偏好表全量）导出成 JSON，存进应用数据目录的 backups/'
          : '把当前设置（偏好表全量）导出成 JSON 文件并下载'
      }
      // 控件只有一行，而标签带第二行描述：顶端对齐会让按钮看起来压在标签上。
      align="center"
      hint={result ?? undefined}
      control={
        <Button
          size="xs"
          variant="ghost"
          onClick={() => void run()}
          disabled={busy}
          className="gap-1 text-muted-foreground"
        >
          {busy ? <Loader2 className="h-3 w-3 animate-spin" /> : <Download className="h-3 w-3" />}
          备份
        </Button>
      }
    />
  );
}
