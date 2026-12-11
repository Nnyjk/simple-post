// schema 版本。

use std::path::Path;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use super::test_helpers::{fresh_empty_pool, fresh_pool, temp_dir};
use super::*;
use crate::error::AppError;

/// 种一个形状像版本号之前布局的 `store.db`——三表树、给定的 `user_version`，再加一行，
/// 使「拒绝打开、原文件不动」可以从外部观察。
/// `legacy_marker` 是当前 `schema.sql` 绝不会创建的表：拒绝迁移后它必须仍在、原样可读。
fn plant_legacy_store(dir: &Path, version: i64) {
    std::fs::create_dir_all(dir).unwrap();
    let conn = Connection::open(dir.join("store.db")).unwrap();
    conn.execute_batch(
        "CREATE TABLE projects (id TEXT PRIMARY KEY, name TEXT NOT NULL, \
             color TEXT, created_at INTEGER, updated_at INTEGER);
         CREATE TABLE modules (id TEXT PRIMARY KEY, project_id TEXT NOT NULL, \
             name TEXT NOT NULL, description TEXT, sort_order INTEGER NOT NULL);
         CREATE TABLE legacy_marker (note TEXT);
         INSERT INTO projects VALUES ('p_legacy', 'Legacy', '#000', 1, 1);
         INSERT INTO modules VALUES ('m_legacy', 'p_legacy', 'Legacy Module', NULL, 0);
         INSERT INTO legacy_marker VALUES ('this build must never write a table like this');",
    )
    .unwrap();
    conn.pragma_update(None, "user_version", version).unwrap();
    // 句柄随函数返回释放：Windows 上未关闭的句柄会让 `init` 之后的快照拿不到一致状态。
}

#[test]
fn schema_version_matches_the_constant() {
    let (pool, _dir) = fresh_empty_pool();
    let v: i64 = with_conn(&pool, |c| {
        Ok(c.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    })
    .unwrap();
    assert_eq!(
        v, SCHEMA_VERSION,
        "the PRAGMA at the bottom of schema.sql must agree with SCHEMA_VERSION; \
         bump the constant when the layout changes shape"
    );
}

#[test]
fn a_legacy_store_without_a_migration_path_is_refused_and_left_intact() {
    let dir = temp_dir("legacy");
    plant_legacy_store(&dir, 0);

    let err = init(&dir).expect_err("v0 has no migration path to the current version");
    match &err {
        AppError::Validation(message) => {
            assert!(
                message.contains("store.db"),
                "the file must be named: {message}"
            );
            assert!(
                message.contains("v0") && message.contains(&format!("v{SCHEMA_VERSION}")),
                "both ends of the missing path must be named: {message}"
            );
        }
        other => panic!("expected Validation, got {other:?}"),
    }

    let db_path = dir.join("store.db");
    assert!(
        db_path.exists(),
        "a refused upgrade must not delete the file"
    );
    let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let marker: String = conn
        .query_row("SELECT note FROM legacy_marker", [], |r| r.get(0))
        .unwrap();
    assert!(
        !marker.is_empty(),
        "the legacy rows must still be readable after the refusal"
    );
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 0, "a refused migration must not stamp a version");
}

#[test]
fn init_keeps_a_current_store_intact() {
    let (pool, dir) = fresh_pool();
    assert_eq!(
        with_conn(&pool, |c| Ok(c.query_row(
            "SELECT COUNT(*) FROM projects",
            [],
            |r| r.get::<_, i64>(0)
        )?))
        .unwrap(),
        3
    );
    drop(pool);

    // 重新打开一个本构建已经写过的库，必须不碰它。
    let pool = init(&dir).expect("second init");
    let projects: i64 = with_conn(&pool, |c| {
        Ok(c.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?)
    })
    .unwrap();
    assert_eq!(projects, 3, "a current store survives re-init intact");
}

#[test]
fn init_refuses_a_database_from_a_newer_build() {
    let dir = temp_dir("newer");
    plant_legacy_store(&dir, SCHEMA_VERSION + 1);

    let err = init(&dir).expect_err("a newer schema must not be clobbered");
    assert!(
        matches!(err, AppError::Validation(_)),
        "expected Validation, got {err:?}"
    );
    assert!(
        dir.join("store.db").exists(),
        "a downgrade must never delete data it does not understand"
    );
}

/// 种一个**旧预览形状**的动态变量表：定义属于项目，故表里有 `project_id` 列，
/// 且**没有** `source_environment_id`（取数环境是后来才加的）。
///
/// 这个形状与当前形状同名同表，`CREATE TABLE IF NOT EXISTS` 对它是空操作——故 `migrate`
/// 必须自己认出它并丢掉重建。认出的判据是「有 `project_id` 且没有 `source_environment_id`」：
/// 当前形状同样带 `project_id`，只看那一列会把现役的表也丢掉。
fn plant_project_scoped_dynamic_variables(pool: &DbPool) {
    with_tx(pool, |c| {
        c.execute_batch(
            "DROP TABLE dynamic_variable_cache;
             DROP TABLE dynamic_variables;
             CREATE TABLE dynamic_variables (
                 id TEXT PRIMARY KEY,
                 project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
                 name TEXT NOT NULL,
                 description TEXT,
                 source_endpoint_id TEXT REFERENCES nodes(id) ON DELETE SET NULL,
                 source_inline_json TEXT,
                 extract_path TEXT NOT NULL DEFAULT '$',
                 value_mode TEXT NOT NULL DEFAULT 'auto',
                 ttl_seconds INTEGER NOT NULL DEFAULT 60,
                 stale_fallback INTEGER NOT NULL DEFAULT 0,
                 enabled INTEGER NOT NULL DEFAULT 1,
                 sort_order INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE UNIQUE INDEX idx_dynamic_vars_name ON dynamic_variables(project_id, name);
             INSERT INTO dynamic_variables
                 (id, project_id, name, extract_path, value_mode, ttl_seconds,
                  stale_fallback, enabled, sort_order, created_at, updated_at)
             VALUES ('d_old', 'p_demo', 'sns', '$', 'auto', 60, 0, 1, 0, 1, 1);",
        )
        .map_err(AppError::Sqlite)
    })
    .expect("plant the old shape");
}

/// 一张表里有没有某一列。
fn column_count(pool: &DbPool, table: &str, column: &str) -> i64 {
    with_conn(pool, |c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
            params![table, column],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

/// 种一个**发布形状**的动态变量表：作用域是全局，表里没有 `project_id`，
/// 也没有 `transform_script`，但有后加的 `source_environment_id`。
///
/// 这是 v1 发布过的形状。它与当前形状同名同表，`CREATE TABLE IF NOT EXISTS` 对它是空操作
/// —— 故 `add_missing_columns` 要给既有行补上归属项目与处理脚本两列，
/// `backfill_dynamic_variable_projects` 再给这些行定下归属项目。
fn plant_shipped_dynamic_variables(pool: &DbPool) {
    with_tx(pool, |c| {
        c.execute_batch(
            "DROP TABLE dynamic_variable_cache;
             DROP TABLE dynamic_variables;
             CREATE TABLE dynamic_variables (
                 id                 TEXT PRIMARY KEY,
                 name               TEXT NOT NULL,
                 description        TEXT,
                 source_endpoint_id TEXT REFERENCES nodes(id) ON DELETE SET NULL,
                 source_inline_json TEXT,
                 source_environment_id TEXT REFERENCES environments(id) ON DELETE SET NULL,
                 extract_path       TEXT NOT NULL DEFAULT '$',
                 value_mode         TEXT NOT NULL DEFAULT 'auto',
                 ttl_seconds        INTEGER NOT NULL DEFAULT 60,
                 stale_fallback     INTEGER NOT NULL DEFAULT 0,
                 enabled            INTEGER NOT NULL DEFAULT 1,
                 sort_order         INTEGER NOT NULL DEFAULT 0,
                 created_at         INTEGER NOT NULL,
                 updated_at         INTEGER NOT NULL
             );
             CREATE UNIQUE INDEX idx_dynamic_vars_name ON dynamic_variables(name);
             -- 数据源是接口：归位时应当落到那个接口所属的项目。
             INSERT INTO dynamic_variables
                 (id, name, source_endpoint_id, extract_path, value_mode, ttl_seconds,
                  stale_fallback, enabled, sort_order, created_at, updated_at)
             VALUES ('d_ep', 'site_list', 'e_title_list', '$', 'auto', 60, 0, 1, 0, 1, 1);
             -- 数据源是内联请求：没有接口可依，归到工作区里最早建的那个项目。
             INSERT INTO dynamic_variables
                 (id, name, source_inline_json, extract_path, value_mode, ttl_seconds,
                  stale_fallback, enabled, sort_order, created_at, updated_at)
             VALUES ('d_inline', 'site_inline', '{\"a\":1}', '$', 'auto', 60, 0, 1, 1, 1, 1);",
        )
        .map_err(AppError::Sqlite)
    })
    .expect("plant the shipped shape");
}

/// 某一条索引存在吗？
fn index_exists(pool: &DbPool, name: &str) -> bool {
    with_conn(pool, |c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
            params![name],
            |r| r.get::<_, i64>(0),
        )? > 0)
    })
    .unwrap()
}

/// 一条动态变量归属哪个项目？
fn owner_project_of(pool: &DbPool, id: &str) -> Option<String> {
    with_conn(pool, |c| {
        Ok(c.query_row(
            "SELECT project_id FROM dynamic_variables WHERE id = ?1",
            params![id],
            |r| r.get::<_, Option<String>>(0),
        )?)
    })
    .unwrap()
}

#[test]
fn the_obsolete_preview_dynamic_variable_tables_are_replaced_by_the_current_ones() {
    let (pool, dir) = fresh_pool();
    let projects_before: i64 = with_conn(&pool, |c| {
        Ok(c.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?)
    })
    .unwrap();
    plant_project_scoped_dynamic_variables(&pool);
    drop(pool);

    // 重新打开同一个库。`SCHEMA_VERSION` 没变，故 `ensure_current_schema` 报 `Current`、不动它；
    // `migrate` 认出旧预览形状并把两张动态变量表丢掉重建。
    let pool = init(&dir).expect("second init");

    let old_rows: i64 = with_conn(&pool, |c| {
        Ok(c.query_row("SELECT COUNT(*) FROM dynamic_variables", [], |r| r.get(0))?)
    })
    .unwrap();
    assert_eq!(old_rows, 0, "旧形状的定义应当被丢掉");

    assert_eq!(
        column_count(&pool, "dynamic_variables", "project_id"),
        1,
        "重建后的表应当有归属项目那一列"
    );
    assert_eq!(
        column_count(&pool, "dynamic_variables", "source_environment_id"),
        1,
        "重建后的表应当有取数环境那一列"
    );
    assert_eq!(
        column_count(&pool, "dynamic_variables", "transform_script"),
        1,
        "重建后的表应当有处理脚本那一列"
    );

    // 其余数据不动：丢的只是那两张表。
    let projects_after: i64 = with_conn(&pool, |c| {
        Ok(c.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?)
    })
    .unwrap();
    assert_eq!(projects_after, projects_before, "项目不该被这次迁移牵连");
}

#[test]
fn the_shipped_dynamic_variables_are_assigned_an_owning_project() {
    let (pool, dir) = fresh_pool();
    plant_shipped_dynamic_variables(&pool);
    drop(pool);

    let pool = init(&dir).expect("second init");

    // 数据源是接口 → 落到那个接口所属的项目（`e_title_list` 属于发票服务项目）。
    assert_eq!(
        owner_project_of(&pool, "d_ep").as_deref(),
        Some("p_invoice"),
        "数据源接口所属的项目就是这条定义的归属项目"
    );
    // 数据源是内联请求 → 没有接口可依，归到工作区里最早建的项目。
    assert_eq!(
        owner_project_of(&pool, "d_inline").as_deref(),
        Some("p_demo"),
        "内联数据源归到最早建的项目"
    );

    // 旧形状的「名字全局唯一」那条索引必须消失：留着它，新项目里的同名变量存不进去。
    assert!(
        !index_exists(&pool, "idx_dynamic_vars_name"),
        "旧形状的名字全局唯一索引应当被丢掉"
    );
    assert!(
        index_exists(&pool, "idx_dynamic_vars_project_name"),
        "新形状的项目内唯一索引应当在"
    );
    assert!(
        index_exists(&pool, "idx_dynamic_vars_orphan_name"),
        "未归属那些行的名字唯一索引应当在"
    );
}

/// 种一张建了却没人用过的 `request_settings` 表，并放一行进去。
///
/// 它是单例行（`CHECK id=1`），三列是超时 / 跟随重定向 / 响应体积上限。请求旋钮的现役
/// 容器是 `preferences` 表里的同名**行**（`db::preferences::keys::REQUEST_SETTINGS`），
/// 故这张表从建立起就没有读者，也从来没有一行被写进去过。
fn plant_obsolete_request_settings_table(pool: &DbPool) {
    with_tx(pool, |c| {
        c.execute_batch(
            "CREATE TABLE request_settings (
                 id INTEGER PRIMARY KEY CHECK(id=1),
                 timeout_ms INTEGER NOT NULL DEFAULT 30000,
                 follow_redirects INTEGER NOT NULL DEFAULT 1,
                 max_response_size_kb INTEGER NOT NULL DEFAULT 5120
             );
             INSERT INTO request_settings VALUES (1, 12345, 0, 999);",
        )
        .map_err(AppError::Sqlite)
    })
    .expect("plant the obsolete table");
}

/// 库里有几张叫这个名字的表。
fn table_count(pool: &DbPool, name: &str) -> i64 {
    with_conn(pool, |c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
            params![name],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

/// `preferences` 表里某个键的原始值。键不在时是 `None`。
fn preference_value(pool: &DbPool, key: &str) -> Option<String> {
    with_conn(pool, |c| {
        Ok(c.query_row(
            "SELECT value FROM preferences WHERE key = ?1",
            params![key],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
    })
    .unwrap()
}

#[test]
fn a_fresh_store_has_no_request_settings_table() {
    let (pool, _dir) = fresh_empty_pool();

    assert_eq!(
        table_count(&pool, "request_settings"),
        0,
        "新库不该再建这张没有人读的表"
    );
    // 现役容器得在：`preferences` 表是设置旋钮住的地方。
    assert_eq!(
        table_count(&pool, "preferences"),
        1,
        "`preferences` 表是设置旋钮的现役容器，不该被牵连"
    );
}

#[test]
fn the_obsolete_request_settings_table_is_dropped_on_open() {
    let (pool, dir) = fresh_pool();
    let projects_before: i64 = with_conn(&pool, |c| {
        Ok(c.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?)
    })
    .unwrap();
    plant_obsolete_request_settings_table(&pool);
    drop(pool);

    // 重新打开同一个库。`SCHEMA_VERSION` 没变，故 `ensure_current_schema` 报 `Current`、不动它；
    // `migrate` 把那张没有人读的表丢掉。
    let pool = init(&dir).expect("second init");

    assert_eq!(
        table_count(&pool, "request_settings"),
        0,
        "残留表应当被清除"
    );

    // 其余数据不动：丢的只是那一张表。
    let projects_after: i64 = with_conn(&pool, |c| {
        Ok(c.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?)
    })
    .unwrap();
    assert_eq!(projects_after, projects_before, "项目不该被这次清理牵连");
}

#[test]
fn the_request_settings_preference_row_survives_the_cleanup() {
    let (pool, dir) = fresh_empty_pool();
    let written = crate::domain::RequestSettings {
        timeout_ms: 5_000,
        follow_redirects: false,
        max_response_size_kb: 2_048,
        tls: crate::domain::TlsSettings::default(),
    };
    with_tx(&pool, |c| {
        crate::db::preferences::set_request_settings(c, &written)
    })
    .expect("write the preference row");
    plant_obsolete_request_settings_table(&pool);
    drop(pool);

    let pool = init(&dir).expect("second init");

    // 表名与行名同名，故这条断言是必要的：清理那张**表**不能连**行**一起清掉。
    let read_back = with_conn(&pool, crate::db::preferences::request_settings).unwrap();
    assert_eq!(
        read_back.timeout_ms, 5_000,
        "设置旋钮的行不该被这次清理牵连"
    );
    assert!(
        !read_back.follow_redirects,
        "设置旋钮的行不该被这次清理牵连"
    );
    assert_eq!(
        read_back.max_response_size_kb, 2_048,
        "设置旋钮的行不该被这次清理牵连"
    );
}

#[test]
fn the_other_preference_keys_survive_the_cleanup() {
    let (pool, dir) = fresh_empty_pool();
    let seeded = [
        ("mcp.auto_start", "true"),
        ("mcp.policy", "\"full_access\""),
        ("mcp.http_config", "{\"host\":\"127.0.0.1\",\"port\":4173}"),
    ];
    with_tx(&pool, |c| {
        for (key, value) in seeded {
            c.execute(
                "INSERT INTO preferences (key, value) VALUES (?1, ?2)",
                params![key, value],
            )
            .map_err(AppError::Sqlite)?;
        }
        Ok(())
    })
    .expect("seed the preference rows");
    plant_obsolete_request_settings_table(&pool);
    drop(pool);

    let pool = init(&dir).expect("second init");

    // 丢的是一张**表**，不是 `preferences` 表本身——那几个键一个字都不该变。
    for (key, value) in seeded {
        assert_eq!(
            preference_value(&pool, key).as_deref(),
            Some(value),
            "`{key}` 不该被这次清理牵连"
        );
    }
}

#[test]
fn the_cleanup_is_a_no_op_when_the_table_is_already_gone() {
    // 另一个进程可能已经删掉了它：GUI、守护进程与 `serve-web` 各自打开同一个
    // `store.db`，第二个打开者看到的就是一张已经没有那张表的库。那一步清理必须是
    // 空操作，不能让 `migrate` 失败——`db::init` 失败会让 GUI 与守护进程直接退出。
    let dir = temp_dir("already-gone");
    let pool = init(&dir).expect("init");
    plant_obsolete_request_settings_table(&pool);
    with_tx(&pool, |c| {
        c.execute_batch("DROP TABLE request_settings;")
            .map_err(AppError::Sqlite)
    })
    .expect("another opener dropped it");
    drop(pool);

    let pool = init(&dir).expect("second init");

    assert_eq!(
        table_count(&pool, "request_settings"),
        0,
        "表已经不在，清理必须是空操作"
    );
}

#[test]
fn a_second_opener_sees_a_store_it_can_still_migrate() {
    let dir = temp_dir("second-opener");
    let pool = init(&dir).expect("first init");
    plant_obsolete_request_settings_table(&pool);
    drop(pool);

    // 第一个打开者清掉它。
    let pool = init(&dir).expect("second init");
    assert_eq!(
        table_count(&pool, "request_settings"),
        0,
        "残留表应当被清除"
    );
    drop(pool);

    // 第二个打开者看到的是一张已经没有那张表的库，同样不该失败。
    let pool = init(&dir).expect("third init");
    assert_eq!(
        table_count(&pool, "request_settings"),
        0,
        "残留表应当被清除"
    );
}

#[test]
fn a_startup_that_loses_the_add_column_race_still_migrates() {
    // GUI、守护进程与 `serve-web` 可能同时打开同一个库。两者都判定「缺这一列」时，
    // 判定与 ALTER 之间没有事务，后到的那条会报 `duplicate column name` 并让启动失败。
    // 这里把那个交错固定下来：另一个连接先拿写锁，补上列后才提交；本进程的补列事务
    // 必须排在它后面、重查时看见那一列。
    let dir = temp_dir("add-column-race");
    let pool = init(&dir).expect("init");
    with_tx(&pool, |c| {
        c.execute_batch("ALTER TABLE nodes DROP COLUMN auth_inherit_disabled")
            .map_err(AppError::Sqlite)
    })
    .expect("drop the column so this startup has work to do");
    drop(pool);

    let db_path = dir.join("store.db");
    let other = Connection::open(&db_path).expect("open the other startup");
    other
        .busy_timeout(std::time::Duration::from_secs(3))
        .expect("busy timeout");
    other.execute_batch("BEGIN IMMEDIATE").expect("begin");

    let startup_path = db_path.clone();
    let startup = std::thread::spawn(move || {
        let mut conn = Connection::open(&startup_path).expect("open");
        conn.busy_timeout(std::time::Duration::from_secs(3))
            .expect("busy timeout");
        migrate(&mut conn)
    });
    // 让本进程走到判定之后：此刻列还缺着，写锁在另一个连接手里。
    std::thread::sleep(std::time::Duration::from_millis(200));
    other
        .execute_batch(
            "ALTER TABLE nodes ADD COLUMN auth_inherit_disabled INTEGER NOT NULL DEFAULT 0",
        )
        .expect("the other startup adds it first");
    other.execute_batch("COMMIT").expect("commit");

    startup
        .join()
        .expect("join")
        .expect("the late startup must not fail on a column someone else added");

    assert_eq!(
        column_count(
            &init(&dir).expect("reopen"),
            "nodes",
            "auth_inherit_disabled"
        ),
        1
    );
}
