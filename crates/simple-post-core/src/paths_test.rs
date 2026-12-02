//! [`super`] 的纯函数与迁移用例。全部在系统临时目录里跑，不读也不写真实用户目录，
//! 也不改 `SIMPLE_POST_DATA_DIR`。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "simple-post-paths-test-{tag}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

#[test]
fn env_override_wins_and_is_used_verbatim() {
    assert_eq!(
        resolve_data_dir(Some(OsStr::new("custom-dir")), Some(Path::new("base"))).unwrap(),
        PathBuf::from("custom-dir")
    );
    // 空值等于没设：仍按平台基准追加应用段。
    assert_eq!(
        resolve_data_dir(Some(OsStr::new("")), Some(Path::new("base"))).unwrap(),
        Path::new("base").join(APP_DIR_NAME)
    );
}

#[test]
fn platform_base_gets_the_app_segment() {
    assert_eq!(
        resolve_data_dir(None, Some(Path::new("base"))).unwrap(),
        Path::new("base").join(APP_DIR_NAME)
    );
}

#[test]
fn missing_platform_base_is_an_io_error() {
    match resolve_data_dir(None, None) {
        Err(AppError::Io(e)) => {
            assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
            assert!(e.to_string().contains("platform data_dir is unavailable"));
        }
        other => panic!("expected Io error, got {other:?}"),
    }
}

#[test]
fn path_helpers_are_pure_joins() {
    let app = Path::new("app");
    assert_eq!(store_db_path(app), app.join(DB_FILE_NAME));
    assert_eq!(port_file_path(app), app.join(PORT_FILE_NAME));
    assert_eq!(logs_dir(app), app.join(LOGS_DIR_NAME));
    assert_eq!(backups_dir(app), app.join(BACKUPS_DIR_NAME));
    assert_eq!(
        port_file_candidates(app),
        [
            app.join(PORT_FILE_NAME),
            app.join(APP_DIR_NAME).join(PORT_FILE_NAME)
        ]
    );
}

#[test]
fn default_layout_moves_the_sqlite_family() {
    let root = scratch("default-move");
    let base = root.join("platform");
    let app = base.join(APP_DIR_NAME);
    std::fs::create_dir_all(&base).unwrap();
    for (name, body) in [
        ("store.db", "db"),
        ("store.db-wal", "wal"),
        ("store.db-shm", "shm"),
    ] {
        std::fs::write(base.join(name), body).unwrap();
    }
    std::fs::create_dir_all(&app).unwrap();

    migrate_legacy_layout(&app, Some(&base)).expect("migration");

    for (name, body) in [
        ("store.db", "db"),
        ("store.db-wal", "wal"),
        ("store.db-shm", "shm"),
    ] {
        assert_eq!(std::fs::read_to_string(app.join(name)).unwrap(), body);
        assert!(!base.join(name).exists(), "{name} 搬走后源文件该消失");
    }
}

#[test]
fn an_existing_target_keeps_the_legacy_source() {
    let root = scratch("target-exists");
    let base = root.join("platform");
    let app = base.join(APP_DIR_NAME);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join(DB_FILE_NAME), "legacy").unwrap();
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join(DB_FILE_NAME), "current").unwrap();

    migrate_legacy_layout(&app, Some(&base)).expect("migration");

    assert_eq!(
        std::fs::read_to_string(app.join(DB_FILE_NAME)).unwrap(),
        "current"
    );
    assert_eq!(
        std::fs::read_to_string(base.join(DB_FILE_NAME)).unwrap(),
        "legacy",
        "目标已存在时不得删除源文件"
    );
}

#[test]
fn a_second_migration_is_a_noop() {
    let root = scratch("idempotent");
    let base = root.join("platform");
    let app = base.join(APP_DIR_NAME);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join(DB_FILE_NAME), "db").unwrap();
    std::fs::create_dir_all(&app).unwrap();

    migrate_legacy_layout(&app, Some(&base)).expect("first migration");
    migrate_legacy_layout(&app, Some(&base)).expect("second migration");

    assert_eq!(
        std::fs::read_to_string(app.join(DB_FILE_NAME)).unwrap(),
        "db"
    );
    assert!(!base.join(DB_FILE_NAME).exists());
}

#[test]
fn env_layout_moves_the_port_file_and_logs_and_drops_the_empty_legacy_dir() {
    let root = scratch("env-move");
    let app = root.join("app");
    let legacy = app.join(APP_DIR_NAME);
    std::fs::create_dir_all(legacy.join(LOGS_DIR_NAME)).unwrap();
    std::fs::write(legacy.join(PORT_FILE_NAME), r#"{"port":1}"#).unwrap();
    std::fs::write(legacy.join(LOGS_DIR_NAME).join("run.log"), "line").unwrap();

    migrate_legacy_layout(&app, None).expect("migration");

    assert_eq!(
        std::fs::read_to_string(app.join(PORT_FILE_NAME)).unwrap(),
        r#"{"port":1}"#
    );
    assert_eq!(
        std::fs::read_to_string(app.join(LOGS_DIR_NAME).join("run.log")).unwrap(),
        "line"
    );
    assert!(!legacy.exists(), "搬空后的旧目录该被删掉");
}

#[test]
fn migration_errors_are_not_swallowed() {
    let root = scratch("error");
    let base = root.join("platform");
    let app = root.join("app");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join(DB_FILE_NAME), "db").unwrap();
    // 应用目录是个普通文件，rename 进它下面必然失败。
    std::fs::write(&app, "not a dir").unwrap();

    match migrate_legacy_layout(&app, Some(&base)) {
        Err(AppError::Io(e)) => {
            let message = e.to_string();
            assert!(
                message.contains("store.db"),
                "错误消息要带源或目标路径: {message}"
            );
        }
        other => panic!("expected Io error, got {other:?}"),
    }
    assert!(base.join(DB_FILE_NAME).exists(), "失败的源文件必须保留");
}
