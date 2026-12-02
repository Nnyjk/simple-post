//! [`super::read_port_at`] 的回落顺序用例。全部在系统临时目录里跑，不改
//! `SIMPLE_POST_DATA_DIR`。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "simple-post-port-file-test-{tag}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn write_record(path: &std::path::Path, port: u16) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let rec = PortRecord::new(0, port, "127.0.0.1", "scratch");
    std::fs::write(path, serde_json::to_vec(&rec).unwrap()).unwrap();
}

#[test]
fn new_path_wins_when_both_exist() {
    let app = scratch("both");
    write_record(&app.join(FILE_NAME), 41001);
    write_record(&app.join(crate::paths::APP_DIR_NAME).join(FILE_NAME), 41002);

    assert_eq!(read_port_at(&app), Some(41001));
    std::fs::remove_dir_all(&app).ok();
}

#[test]
fn falls_back_to_the_legacy_env_layout() {
    let app = scratch("legacy");
    write_record(&app.join(crate::paths::APP_DIR_NAME).join(FILE_NAME), 41002);

    assert_eq!(read_port_at(&app), Some(41002));
    std::fs::remove_dir_all(&app).ok();
}

#[test]
fn missing_both_paths_is_none() {
    let app = scratch("missing");
    assert_eq!(read_port_at(&app), None);
    std::fs::remove_dir_all(&app).ok();
}

#[test]
fn a_corrupt_new_path_does_not_fall_through() {
    let app = scratch("corrupt");
    std::fs::write(app.join(FILE_NAME), b"{not json").unwrap();
    write_record(&app.join(crate::paths::APP_DIR_NAME).join(FILE_NAME), 41002);

    assert_eq!(read_port_at(&app), None);
    std::fs::remove_dir_all(&app).ok();
}
