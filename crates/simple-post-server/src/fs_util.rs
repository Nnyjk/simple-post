//! 落盘助手。
//!
//! 日志导出与设置备份都要「独占新建一个文件，撞名时另起一个」。扩展名从建议文件名里取，
//! 调用方各自保留自己的命名规则。

use std::path::{Path, PathBuf};

use simple_post_core::error::AppError;

/// 独占创建一个文件再把内容写进去，返回真正落地的文件名与路径。
///
/// 建议文件名只精确到秒，同一秒里写两次会撞名；`create_new` 让第二次不会把第一次那份
/// 盖掉，撞名时在扩展名前追加 `-2`、`-3`。
pub(crate) fn write_unique_text(
    dir: &Path,
    file_name: &str,
    content: &str,
) -> Result<(String, PathBuf), AppError> {
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.to_string());
    let extension = path.extension().map(|e| e.to_string_lossy().into_owned());
    for n in 1..=100 {
        let name = if n == 1 {
            file_name.to_string()
        } else {
            match &extension {
                Some(ext) => format!("{stem}-{n}.{ext}"),
                None => format!("{stem}-{n}"),
            }
        };
        let path = dir.join(&name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                if let Err(e) = file.write_all(content.as_bytes()) {
                    let _ = std::fs::remove_file(&path);
                    return Err(AppError::Io(e));
                }
                return Ok((name, path));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(AppError::Io(e)),
        }
    }
    Err(AppError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("{file_name} 及其 -2..-100 变体都已被占用"),
    )))
}
