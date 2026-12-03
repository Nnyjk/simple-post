//! `pool.rs` 的测试：事务收尾。

use super::*;

/// COMMIT 失败（延迟外键在提交时才校验）后，`run_immediate_tx` 必须回滚，
/// 否则连接带着打开的事务回到池里，下一个借用者拿到的是一个未收尾的事务。
#[test]
fn a_failed_commit_rolls_back_and_restores_autocommit() {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE parent (id INTEGER PRIMARY KEY);
         CREATE TABLE child (parent_id INTEGER NOT NULL REFERENCES parent(id));
         INSERT INTO parent (id) VALUES (1);",
    )
    .unwrap();

    let result = run_immediate_tx(&mut conn, &|c| {
        // 延迟到 COMMIT 才校验，故写入成功、提交失败。
        c.execute_batch("PRAGMA defer_foreign_keys = ON")?;
        c.execute("INSERT INTO child (parent_id) VALUES (2)", [])?;
        Ok(())
    });

    assert!(result.is_err(), "违反外键的 COMMIT 必须报错");
    assert!(
        conn.is_autocommit(),
        "COMMIT 失败后连接必须回到自动提交，否则它带着事务回到池里"
    );
}
