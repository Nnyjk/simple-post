//! [`super`] 的纯函数与迁移用例。全部在系统临时目录里跑，不读也不写真实用户目录，
//! 也不改 `SIMPLE_POST_DATA_DIR`。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rusqlite::Connection;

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

/// 在 `dir/store.db` 建一个带单行数据的 WAL 库。
fn write_store(dir: &Path, value: i64) {
    let conn = Connection::open(dir.join(DB_FILE_NAME)).expect("open store");
    conn.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(x INTEGER);")
        .expect("create table");
    conn.execute("INSERT INTO t VALUES (?1)", [value])
        .expect("insert");
}

fn read_store(path: &Path) -> i64 {
    Connection::open(path)
        .expect("open store")
        .query_row("SELECT x FROM t", [], |row| row.get(0))
        .expect("read value")
}

#[test]
fn default_layout_copies_the_sqlite_family_and_keeps_the_source() {
    let root = scratch("default-copy");
    let base = root.join("platform");
    let app = base.join(APP_DIR_NAME);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&app).unwrap();
    write_store(&base, 42);

    migrate_legacy_layout(&app, Some(&base)).expect("migration");

    assert_eq!(read_store(&app.join(DB_FILE_NAME)), 42);
    assert!(base.join(DB_FILE_NAME).exists(), "源库必须保留");
    assert_eq!(read_store(&base.join(DB_FILE_NAME)), 42);
    for sidecar in ["store.db-wal", "store.db-shm"] {
        assert!(!app.join(sidecar).exists(), "{sidecar} 不该出现在目标旁");
    }
}

#[test]
fn an_existing_target_keeps_the_legacy_source() {
    let root = scratch("target-exists");
    let base = root.join("platform");
    let app = base.join(APP_DIR_NAME);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&app).unwrap();
    write_store(&base, 7);
    write_store(&app, 99);

    migrate_legacy_layout(&app, Some(&base)).expect("migration");

    assert_eq!(read_store(&app.join(DB_FILE_NAME)), 99);
    assert_eq!(
        read_store(&base.join(DB_FILE_NAME)),
        7,
        "目标已存在时不得删除源文件"
    );
}

#[test]
fn a_corrupt_legacy_store_leaves_no_partial_target() {
    let root = scratch("corrupt");
    let base = root.join("platform");
    let app = base.join(APP_DIR_NAME);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&app).unwrap();
    let garbage = b"not a sqlite database";
    std::fs::write(base.join(DB_FILE_NAME), garbage).unwrap();

    match migrate_legacy_layout(&app, Some(&base)) {
        Err(AppError::Db(message)) => assert!(
            message.contains("store.db"),
            "错误消息要带源与目标路径: {message}"
        ),
        other => panic!("expected Db error, got {other:?}"),
    }
    assert!(!app.join(DB_FILE_NAME).exists(), "半成品目标该被清理");
    assert_eq!(
        std::fs::read(base.join(DB_FILE_NAME)).unwrap(),
        garbage,
        "失败的源文件必须原样保留"
    );
}

#[test]
fn a_second_migration_is_a_noop() {
    let root = scratch("idempotent");
    let base = root.join("platform");
    let app = base.join(APP_DIR_NAME);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&app).unwrap();
    write_store(&base, 42);

    migrate_legacy_layout(&app, Some(&base)).expect("first migration");
    let target = app.join(DB_FILE_NAME);
    let before = std::fs::read(&target).unwrap();
    let modified = std::fs::metadata(&target).unwrap().modified().unwrap();

    migrate_legacy_layout(&app, Some(&base)).expect("second migration");

    assert_eq!(std::fs::read(&target).unwrap(), before);
    assert_eq!(
        std::fs::metadata(&target).unwrap().modified().unwrap(),
        modified,
        "第二次迁移不该再写目标文件"
    );
    assert!(base.join(DB_FILE_NAME).exists());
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
