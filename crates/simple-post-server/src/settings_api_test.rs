//! 设置备份的行为用例。
//!
//! 每条用例在系统临时目录里建一次性的 SQLite 库，故不碰真实应用目录。

use std::path::{Path, PathBuf};

use crate::db;
use crate::fs_util::write_unique_text;
use crate::settings_api::backup_to_disk_in;

/// 建一个只属于本条用例的空目录。
fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "simple-post-settings-backup-{tag}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// 初始化库并写两格偏好：一个字符串键与一整行 `request_settings`。
fn seeded_pool(dir: &Path) -> db::DbPool {
    let pool = db::init(dir).expect("db init");
    db::with_tx(&pool, |c| {
        db::preferences::set(c, "mcp.policy", &"read_only")
    })
    .expect("写字符串偏好");
    db::with_tx(&pool, |c| {
        db::preferences::set(
            c,
            "request_settings",
            &crate::domain::RequestSettings::default(),
        )
    })
    .expect("写 request_settings 行");
    pool
}

#[test]
fn the_backup_lands_in_the_requested_dir_as_parseable_json() {
    let dir = scratch("basic");
    let pool = seeded_pool(&dir);
    let backup_dir = dir.join("backups");

    let file = backup_to_disk_in(&pool, &backup_dir).expect("备份不该失败");
    let path = PathBuf::from(&file.path);
    assert_eq!(path.parent().expect("有父目录"), backup_dir.as_path());
    assert!(
        file.file_name.starts_with("settings-backup-"),
        "{}",
        file.file_name
    );
    assert!(file.file_name.ends_with(".json"), "{}", file.file_name);

    let text = std::fs::read_to_string(&path).expect("备份文件已落盘");
    let json: serde_json::Value = serde_json::from_str(&text).expect("备份是合法 JSON");
    assert!(json["schemaVersion"].is_number());
    assert_eq!(json["preferences"]["mcp.policy"], "read_only");
    assert!(
        json["preferences"]["request_settings"].is_object(),
        "request_settings 该是对象而不是字符串: {}",
        json["preferences"]["request_settings"]
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_second_backup_lands_beside_the_first_with_a_distinct_name() {
    let dir = scratch("dup");
    let pool = seeded_pool(&dir);
    let backup_dir = dir.join("backups");

    let first = backup_to_disk_in(&pool, &backup_dir).expect("第一次备份");
    let second = backup_to_disk_in(&pool, &backup_dir).expect("第二次备份");

    assert_ne!(first.file_name, second.file_name);
    assert!(Path::new(&first.path).exists(), "第一份备份该在磁盘上");
    assert!(Path::new(&second.path).exists(), "第二份备份该在磁盘上");

    let names: Vec<String> = std::fs::read_dir(&backup_dir)
        .expect("备份目录可读")
        .map(|entry| {
            entry
                .expect("目录项")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names.len(), 2);
    for name in &names {
        assert!(name.ends_with(".json"), "备份目录里只有 JSON: {name}");
    }
    for expected in [&first.file_name, &second.file_name] {
        assert!(names.contains(expected), "缺少 {expected}");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// 撞名语义：固定建议文件名时第二次落成 `-2`。与时钟无关。
#[test]
fn a_fixed_backup_name_collision_gets_a_sequence_suffix() {
    let dir = scratch("collision");

    let first = write_unique_text(&dir, "settings-backup-fixed.json", "{}").expect("第一次写盘");
    let second = write_unique_text(&dir, "settings-backup-fixed.json", "{}").expect("第二次写盘");

    assert_eq!(first.0, "settings-backup-fixed.json");
    assert_eq!(second.0, "settings-backup-fixed-2.json");

    let _ = std::fs::remove_dir_all(&dir);
}
