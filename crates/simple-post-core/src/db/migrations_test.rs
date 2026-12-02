//! `db::migrations` 的步骤链、备份与事务边界。

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rusqlite::Connection;

use super::{
    ensure_current_schema_with, prune_backups, run_migration_step, Migration, SchemaStatus,
    MIGRATIONS,
};
use crate::db::test_helpers::temp_dir;
use crate::db::{init, with_conn, with_tx, SCHEMA_VERSION};
use crate::error::AppError;

/// 建一个 v5 库、放一行项目，返回数据目录与 `store.db`。池在返回前关掉，迁移动的是同一个文件。
fn v5_store(tag: &str) -> (PathBuf, PathBuf) {
    let dir = temp_dir(tag);
    let pool = init(&dir).expect("init");
    with_tx(&pool, |conn| {
        conn.execute(
            "INSERT INTO projects (id, name, color, created_at, updated_at) \
             VALUES ('p_keep', 'Keep', '#fff', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("insert a project");
    drop(pool);
    let db_path = dir.join("store.db");
    (dir, db_path)
}

fn user_version(conn: &Connection) -> i64 {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap()
}

fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
            rusqlite::params![table, column],
            |row| row.get(0),
        )
        .unwrap();
    count > 0
}

fn add_note_column(conn: &mut Connection) -> Result<(), AppError> {
    conn.execute_batch("ALTER TABLE projects ADD COLUMN note TEXT")?;
    conn.execute("UPDATE projects SET note = 'kept'", [])?;
    Ok(())
}

fn add_boom_column_then_fail(conn: &mut Connection) -> Result<(), AppError> {
    conn.execute_batch("ALTER TABLE projects ADD COLUMN boom TEXT")?;
    Err(AppError::Validation(
        "migration step failed on purpose".into(),
    ))
}

static COUNTING_STEP_RUNS: AtomicUsize = AtomicUsize::new(0);

fn counting_step(conn: &mut Connection) -> Result<(), AppError> {
    COUNTING_STEP_RUNS.fetch_add(1, Ordering::SeqCst);
    conn.execute_batch("ALTER TABLE projects ADD COLUMN counted TEXT DEFAULT ''")?;
    Ok(())
}

#[test]
fn migrations_are_strictly_ordered_and_end_at_the_current_version() {
    let mut previous = 0;
    for step in MIGRATIONS {
        assert!(
            step.version > previous,
            "migration v{} must follow v{previous}",
            step.version
        );
        previous = step.version;
    }
    if let Some(last) = MIGRATIONS.last() {
        assert_eq!(
            last.version, SCHEMA_VERSION,
            "the last migration must land on SCHEMA_VERSION; a bump without a step leaves \
             older stores without a migration path"
        );
    }
}

#[test]
fn a_zero_byte_store_is_created_in_place() {
    // 进程在「SQLite 已建文件、schema 尚未写入」之间崩溃就会留下这个形状。守住它：
    // 若把它当成 v0 库要求一条迁移步骤，用户从此打不开应用（旧代码靠删库自愈）。
    let dir = temp_dir("zero-byte");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::File::create(dir.join("store.db")).unwrap();

    let pool = init(&dir).expect("an empty store file must be filled in, not refused");

    let version: i64 = with_conn(&pool, |c| {
        Ok(c.query_row("PRAGMA user_version", [], |row| row.get(0))?)
    })
    .unwrap();
    assert_eq!(version, SCHEMA_VERSION, "the file must be stamped current");

    with_tx(&pool, |c| {
        c.execute(
            "INSERT INTO projects (id, name, color, created_at, updated_at) \
             VALUES ('p_zero', 'Zero', '#fff', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("the filled-in store must accept writes");
    let name: String = with_conn(&pool, |c| {
        Ok(
            c.query_row("SELECT name FROM projects WHERE id = 'p_zero'", [], |row| {
                row.get(0)
            })?,
        )
    })
    .unwrap();
    assert_eq!(name, "Zero");
}

#[test]
fn a_pending_migration_runs_in_place_and_keeps_rows() {
    let (dir, db_path) = v5_store("pending");
    let steps = [Migration {
        version: 6,
        name: "add project note",
        up: add_note_column,
    }];

    let status = ensure_current_schema_with(&db_path, &steps, 6).expect("migrate v5 to v6");
    match status {
        SchemaStatus::Migrated { from, to, backup } => {
            assert_eq!((from, to), (5, 6));
            assert!(
                backup.exists(),
                "the backup must exist: {}",
                backup.display()
            );
            assert!(backup.starts_with(dir.join("backups")));
        }
        other => panic!("expected Migrated, got {other:?}"),
    }

    let conn = Connection::open(&db_path).unwrap();
    assert_eq!(user_version(&conn), 6);
    let (id, note): (String, Option<String>) = conn
        .query_row("SELECT id, note FROM projects", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(id, "p_keep", "the existing row must survive the migration");
    assert_eq!(
        note.as_deref(),
        Some("kept"),
        "the step's backfill must land"
    );

    let backups: Vec<PathBuf> = std::fs::read_dir(dir.join("backups"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(backups.len(), 1, "one migration run leaves one backup");

    let backup_conn = Connection::open(&backups[0]).unwrap();
    assert_eq!(
        user_version(&backup_conn),
        5,
        "the backup predates the step"
    );
    assert!(
        !has_column(&backup_conn, "projects", "note"),
        "the backup is the pre-migration snapshot, not a copy taken afterwards"
    );
}

#[test]
fn a_failing_migration_step_rolls_back_and_keeps_the_old_version() {
    let (_dir, db_path) = v5_store("failing");
    let steps = [Migration {
        version: 6,
        name: "fail after altering",
        up: add_boom_column_then_fail,
    }];

    let err = ensure_current_schema_with(&db_path, &steps, 6).expect_err("the step must fail");
    assert!(
        matches!(err, AppError::Validation(_)),
        "expected Validation, got {err:?}"
    );

    let conn = Connection::open(&db_path).unwrap();
    assert_eq!(
        user_version(&conn),
        5,
        "a failed step must not stamp a version"
    );
    assert!(
        !has_column(&conn, "projects", "boom"),
        "the ALTER TABLE inside the failed step must be rolled back"
    );
}

#[test]
fn a_second_run_skips_completed_steps() {
    COUNTING_STEP_RUNS.store(0, Ordering::SeqCst);
    let (_dir, db_path) = v5_store("skip");
    let steps = [Migration {
        version: 6,
        name: "counted",
        up: counting_step,
    }];

    let first = ensure_current_schema_with(&db_path, &steps, 6).expect("first run");
    assert!(matches!(first, SchemaStatus::Migrated { .. }));
    let second = ensure_current_schema_with(&db_path, &steps, 6).expect("second run");
    assert!(matches!(second, SchemaStatus::Current));
    assert_eq!(
        COUNTING_STEP_RUNS.load(Ordering::SeqCst),
        1,
        "a completed step must run exactly once"
    );

    // 另一进程已经提交这一步时，本次在事务内重读版本后直接跳过；没有这道检查，
    // 第二次 ALTER TABLE 会撞上重复列。
    let mut conn = Connection::open(&db_path).unwrap();
    run_migration_step(&mut conn, &steps[0]).expect("an applied step is skipped");
    assert_eq!(
        COUNTING_STEP_RUNS.load(Ordering::SeqCst),
        1,
        "the in-transaction re-read must skip an already applied step"
    );
}

#[test]
fn backup_pruning_keeps_the_three_most_recent() {
    let dir = temp_dir("prune").join("backups");
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "store.v5.100.db",
        "store.v5.300.db",
        "store.v5.200.db",
        "store.v6.100.db",
        "store.v6.200.db",
    ] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }

    prune_backups(&dir).unwrap();

    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(
        left,
        ["store.v5.200.db", "store.v5.300.db", "store.v6.200.db"],
        "pruning keeps the three newest by timestamp, version only breaks ties"
    );
}

#[test]
fn backup_pruning_prefers_a_newer_timestamp_over_a_higher_version() {
    let dir = temp_dir("prune-old-version-newer").join("backups");
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "store.v6.100.db",
        "store.v6.200.db",
        "store.v6.300.db",
        "store.v5.900.db",
    ] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }

    prune_backups(&dir).unwrap();

    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(
        left,
        ["store.v5.900.db", "store.v6.200.db", "store.v6.300.db"],
        "a newer backup of an older schema version must survive pruning"
    );
}
