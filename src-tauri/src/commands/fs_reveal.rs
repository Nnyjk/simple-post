//! 在系统文件管理器里定位一个文件。
//!
//! 桌面壳的日志导出与设置备份都写文件，写完都调 [`reveal`] 帮用户找到它。平台分支住在
//! 这里，两个命令不必各写一份。

use std::path::Path;

/// 启动文件管理器，并在后台线程里 `wait()` 回收它。
///
/// 不回收会在 unix 上留僵尸进程；等待放在独立线程里，文件管理器的生命周期不该拖住
/// 这条命令（`explorer /select` 会一直挂到那个窗口关掉）。
fn spawn_and_reap(mut command: std::process::Command) -> std::io::Result<()> {
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Windows：`explorer /select,"<path>"`。`raw_arg` 原样传参，路径含空格也认；
/// `explorer` 即便成功也常返回非零退出码，故只看能否启动。
#[cfg(target_os = "windows")]
pub(crate) fn reveal(path: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;

    let mut command = std::process::Command::new("explorer");
    command.raw_arg(format!("/select,\"{}\"", path.display()));
    spawn_and_reap(command)
}

/// macOS：`open -R <path>` 就是在访达里选中该文件。
#[cfg(target_os = "macos")]
pub(crate) fn reveal(path: &Path) -> std::io::Result<()> {
    let mut command = std::process::Command::new("open");
    command.arg("-R").arg(path);
    spawn_and_reap(command)
}

/// 其余 unix：`xdg-open` 没有「选中文件」的通用做法，打开所在目录即可。
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn reveal(path: &Path) -> std::io::Result<()> {
    let mut command = std::process::Command::new("xdg-open");
    command.arg(path.parent().unwrap_or(path));
    spawn_and_reap(command)
}
