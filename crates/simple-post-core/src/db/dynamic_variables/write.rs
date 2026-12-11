//! 写路径：新建、改、删。

use rusqlite::{params, Connection};

use crate::domain::{DynamicVariable, DynamicVariablePatch};
use crate::error::AppError;

use super::read::{get, get_by_name_in_project};
use super::validation::{
    check_source_bindings, check_source_endpoint, check_source_environment, is_unique_violation,
    is_valid_name, unique_violation_columns,
};

/// 新建一条定义。变量名非法、与同项目里的另一条定义重名、或归属项目不存在时返回
/// `Validation`。重名会撞上 `idx_dynamic_vars_project_name` 那条唯一索引，与其把数据库的
/// 约束错误泄给用户，不如在这里说清是哪个名字撞了。
pub fn create(conn: &mut Connection, def: &DynamicVariable) -> Result<(), AppError> {
    if !is_valid_name(&def.name) {
        return Err(AppError::Validation(format!(
            "变量名 '{}' 非法：只能用字母、数字与下划线",
            def.name
        )));
    }
    check_ttl(def.ttl_seconds)?;
    // 归属项目必须存在：`project_id` 是指向 `projects.id` 的外键，项目不存在时插入会以
    // 一个外键错误收场，那个错误读不出是哪个项目 id 写错了。
    if let Some(project_id) = def.project_id.as_deref() {
        check_project_exists(conn, project_id)?;
    }
    // 数据源二选一，且**必须有一个**：没有数据源的定义永远解析不出值。
    //
    // 界面上「两个来源字段都为空」只有一个成因——引用的端点被删了（外键把它置成
    // NULL）。故这条校验也顺带保证了界面能区分「没有数据源」与「数据源已删除」。
    if def.source_endpoint_id.is_none() && def.source_inline_json.is_none() {
        return Err(AppError::Validation(
            "动态变量必须有一个数据源：引用一个接口，或给一份内联请求".to_string(),
        ));
    }
    if def.source_endpoint_id.is_some() && def.source_inline_json.is_some() {
        return Err(AppError::Validation(
            "动态变量的数据源只能是其中一种：引用接口，或内联请求".to_string(),
        ));
    }
    if let Some(project_id) = def.project_id.as_deref() {
        if let Some(existing) = get_by_name_in_project(conn, project_id, &def.name)? {
            if existing.id != def.id {
                return Err(AppError::Validation(format!(
                    "项目里已有一个叫 '{}' 的动态变量",
                    def.name
                )));
            }
        }
    }
    let environment_id = check_source_bindings(
        conn,
        def.source_endpoint_id.as_deref(),
        def.source_environment_id.as_deref(),
    )?;
    let result = conn.execute(
        "INSERT INTO dynamic_variables \
           (id, project_id, name, description, source_endpoint_id, source_inline_json, \
            source_environment_id, extract_path, transform_script, \
            value_mode, ttl_seconds, stale_fallback, enabled, sort_order, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            def.id,
            def.project_id,
            def.name,
            def.description,
            def.source_endpoint_id,
            def.source_inline_json,
            environment_id,
            def.extract_path,
            def.transform_script,
            def.value_mode.as_str(),
            def.ttl_seconds,
            def.stale_fallback,
            def.enabled,
            def.sort_order,
            def.created_at,
            def.updated_at,
        ],
    );
    if let Err(e) = result {
        // 唯一索引再挡一次：并发写入时上面的检查可能刚被别人抢先。
        match unique_violation_columns(&e) {
            Some("name") => {
                return Err(AppError::Validation(format!(
                    "项目里已有一个叫 '{}' 的动态变量",
                    def.name
                )));
            }
            Some("id") => {
                return Err(AppError::Validation(format!(
                    "动态变量的 id '{}' 已被占用",
                    def.id
                )));
            }
            Some(_) => {}
            None if is_unique_violation(&e) => {
                return Err(AppError::Validation(format!(
                    "项目里已有一个叫 '{}' 的动态变量",
                    def.name
                )));
            }
            None => {}
        }
        return Err(AppError::Sqlite(e));
    }
    Ok(())
}

/// 改一条定义。改 `name` 时同样要过合法性检查与重名检查；改归属项目时，新项目里也不能有
/// 同名的定义。
pub fn update(
    conn: &mut Connection,
    id: &str,
    patch: DynamicVariablePatch,
) -> Result<DynamicVariable, AppError> {
    let current = get(conn, id)?;
    if let Some(ttl_seconds) = patch.ttl_seconds {
        check_ttl(ttl_seconds)?;
    }
    // 改完之后这条定义会落在哪个项目里。归属项目变了，重名检查就得在新项目里做。
    let next_project_id = match patch.project_id.as_deref() {
        None => current.project_id.clone(),
        Some(project_id) => {
            check_project_exists(conn, project_id)?;
            Some(project_id.to_string())
        }
    };
    if let Some(name) = patch.name.as_ref() {
        if !is_valid_name(name) {
            return Err(AppError::Validation(format!(
                "变量名 '{name}' 非法：只能用字母、数字与下划线"
            )));
        }
    }
    // 改完之后这条定义叫什么名字、落在哪个项目里。**名字或项目任一变了**，重名就得
    // 在改完之后所在的项目里查：只改归属项目时，那个项目里可能已经有同名定义了。
    // 漏掉这一查，`UPDATE` 会撞上 `idx_dynamic_vars_project_name`，把数据库的约束错误
    // 泄给用户，而不是说清是哪个名字撞了。
    let next_name = patch.name.as_deref().unwrap_or(&current.name);
    let name_changed = next_name != current.name;
    let project_changed = next_project_id != current.project_id;
    if name_changed || project_changed {
        if let Some(project_id) = next_project_id.as_deref() {
            if let Some(existing) = get_by_name_in_project(conn, project_id, next_name)? {
                if existing.id != id {
                    return Err(AppError::Validation(format!(
                        "项目里已有一个叫 '{next_name}' 的动态变量"
                    )));
                }
            }
        }
    }

    // 数据源仍须二选一，但**只在 patch 真的动了来源字段时**才校验，且「两个都为空」
    // 只在这次 patch **把最后一个来源清掉**时才算错：
    //
    // - 「两个来源字段都为空」是「数据源接口被删了」（外键把它置成 NULL），那是一种真实
    //   状态。表单在编辑态会把这一组字段原样回传，于是这份 patch 表达的正是「维持现状」；
    //   把已经成立的状态当成非法写入，会让一条记录因为一段自己修不好的历史而再也存不下
    //   去——改个名都会收到一句盖住真因的报错。故当前状态本来就没有来源时，放行。
    // - 「两个都有值」无论当前状态如何都是错的：那会让取数该去问谁变得含糊。
    let touches_source = patch.source_endpoint_id.is_some() || patch.source_inline_json.is_some();

    // patch 的三态：缺席 = 不动，`null` = 清除，有值 = 写入。
    let next_endpoint_id = match &patch.source_endpoint_id {
        None => current.source_endpoint_id.clone(),
        Some(value) => value.clone(),
    };
    let next_inline_json = match &patch.source_inline_json {
        None => current.source_inline_json.clone(),
        Some(value) => value.clone(),
    };
    if touches_source {
        let had_source =
            current.source_endpoint_id.is_some() || current.source_inline_json.is_some();
        let both_empty = next_endpoint_id.is_none() && next_inline_json.is_none();
        if (next_endpoint_id.is_some() && next_inline_json.is_some()) || (both_empty && had_source)
        {
            return Err(AppError::Validation(
                "动态变量必须有一个数据源：引用一个接口，或给一份内联请求".to_string(),
            ));
        }
    }

    let next_environment_id = match &patch.source_environment_id {
        None => current.source_environment_id.clone(),
        Some(value) => value.clone(),
    };
    // 环境跟着数据源走，但**不因为它是旧的就把整次保存挡住**：
    //
    // - patch 点名了环境 → 那是用户此刻的意图，错就报错（同一个接口配一个不属于它的
    //   项目的环境，取数会取到别处的内容，正是这道校验要挡的）。
    // - patch 没点名 → 这个 id 是**沿用**下来的旧值。它可能已经对不上这个数据源了
    //   （环境被删、或接口被搬到了别的项目）。没有任何人点名要它，故纠正成「继承」
    //   （NULL）而不是拒绝——环境只是数据源的一层细化，定义本身仍然可用；拒绝则会让
    //   一条记录因为一段自己都看不见的旧数据而再也存不下去。
    let endpoint_project = check_source_endpoint(conn, next_endpoint_id.as_deref())?;
    let environment_id = match check_source_environment(
        conn,
        next_environment_id.as_deref(),
        endpoint_project.as_deref(),
    ) {
        Ok(environment_id) => environment_id,
        // 这里接住的只有两种沿用的旧值：环境行已不存在，或环境属于别的项目。数据库错误在
        // `check_source_environment` 里已照抛，不会冒充这两种。
        Err(AppError::Validation(_)) if patch.source_environment_id.is_none() => None,
        Err(e) => return Err(e),
    };

    // 缓存里那份值是按改之前的定义算出来的：抽取规则、处理脚本、数据源任一真的变了，
    // 它就答不上「现在的定义取到什么」。故这次保存要删掉该定义 `is_override = 0` 的行；
    // 覆盖值是用户钉住的，不由定义推导，`update` 留着它。
    //
    // `source_environment_id` 与 `value_mode` 不在判据里：缓存键已含取数环境
    // （`db::dynamic_variable_cache`），而表里存的是抽取出来的原始值，序列化形态由
    // `value_mode` 在读时现算。
    //
    // `ttl_seconds` 也不在判据里：值的推导过程没变，变的只是寿命。旧行按写下的
    // `expires_at` 到期后照常重取，删行则把一份仍然成立的值白扔掉。
    let invalidates_cache = patch
        .source_endpoint_id
        .as_ref()
        .is_some_and(|next| *next != current.source_endpoint_id)
        || patch
            .source_inline_json
            .as_ref()
            .is_some_and(|next| *next != current.source_inline_json)
        || patch
            .extract_path
            .as_ref()
            .is_some_and(|next| *next != current.extract_path)
        || patch
            .transform_script
            .as_ref()
            .is_some_and(|next| *next != current.transform_script);

    let mut sets: Vec<String> = Vec::new();
    let mut binds: Vec<rusqlite::types::Value> = Vec::new();

    let push = |sets: &mut Vec<String>,
                binds: &mut Vec<rusqlite::types::Value>,
                column: &str,
                value: rusqlite::types::Value| {
        sets.push(format!("{column} = ?{}", binds.len() + 1));
        binds.push(value);
    };

    if let Some(project_id) = patch.project_id {
        push(&mut sets, &mut binds, "project_id", project_id.into());
    }
    if let Some(name) = patch.name {
        push(&mut sets, &mut binds, "name", name.into());
    }
    if let Some(description) = patch.description {
        push(
            &mut sets,
            &mut binds,
            "description",
            match description {
                Some(v) => v.into(),
                None => rusqlite::types::Value::Null,
            },
        );
    }
    if let Some(source_endpoint_id) = patch.source_endpoint_id {
        push(
            &mut sets,
            &mut binds,
            "source_endpoint_id",
            match source_endpoint_id {
                Some(v) => v.into(),
                None => rusqlite::types::Value::Null,
            },
        );
    }
    if let Some(source_inline_json) = patch.source_inline_json {
        push(
            &mut sets,
            &mut binds,
            "source_inline_json",
            match source_inline_json {
                Some(v) => v.into(),
                None => rusqlite::types::Value::Null,
            },
        );
    }
    // 环境跟着数据源走：数据源换成内联请求时它一并清空——内联请求自带完整地址，
    // 不需要 base URL。
    push(
        &mut sets,
        &mut binds,
        "source_environment_id",
        match environment_id {
            Some(v) => v.into(),
            None => rusqlite::types::Value::Null,
        },
    );
    if let Some(extract_path) = patch.extract_path {
        push(&mut sets, &mut binds, "extract_path", extract_path.into());
    }
    if let Some(transform_script) = patch.transform_script {
        push(
            &mut sets,
            &mut binds,
            "transform_script",
            match transform_script {
                Some(v) => v.into(),
                None => rusqlite::types::Value::Null,
            },
        );
    }
    if let Some(value_mode) = patch.value_mode {
        push(
            &mut sets,
            &mut binds,
            "value_mode",
            value_mode.as_str().to_string().into(),
        );
    }
    if let Some(ttl_seconds) = patch.ttl_seconds {
        push(&mut sets, &mut binds, "ttl_seconds", ttl_seconds.into());
    }
    if let Some(stale_fallback) = patch.stale_fallback {
        push(
            &mut sets,
            &mut binds,
            "stale_fallback",
            stale_fallback.into(),
        );
    }
    if let Some(enabled) = patch.enabled {
        push(&mut sets, &mut binds, "enabled", enabled.into());
    }
    if let Some(sort_order) = patch.sort_order {
        push(&mut sets, &mut binds, "sort_order", sort_order.into());
    }

    if sets.is_empty() {
        return Ok(current);
    }
    push(
        &mut sets,
        &mut binds,
        "updated_at",
        crate::domain::now_ms().into(),
    );
    let sql = format!(
        "UPDATE dynamic_variables SET {} WHERE id = ?{}",
        sets.join(", "),
        binds.len() + 1
    );
    binds.push(id.to_string().into());
    let rows = conn.execute(&sql, rusqlite::params_from_iter(binds.iter()))?;
    if rows == 0 {
        return Err(AppError::NotFound(format!("dynamic_variable {id}")));
    }
    // 与上面的 `UPDATE` 同一条连接：调用方（`with_tx`）已开事务，故两者一起生效或一起
    // 回滚，不存在「定义已改、旧值还挂着」的中间态。
    if invalidates_cache {
        conn.execute(
            "DELETE FROM dynamic_variable_cache WHERE definition_id = ?1 AND is_override = 0",
            params![id],
        )?;
    }
    get(conn, id)
}

/// 删一条定义。缓存行由外键 `ON DELETE CASCADE` 带走。
pub fn delete(conn: &mut Connection, id: &str) -> Result<(), AppError> {
    let rows = conn.execute("DELETE FROM dynamic_variables WHERE id = ?1", params![id])?;
    if rows == 0 {
        return Err(AppError::NotFound(format!("dynamic_variable {id}")));
    }
    Ok(())
}

/// 缓存有效期必须落在 `0..=365 天`。
///
/// 上界不是洁癖：解析侧用 `ttl_seconds * 1000` 算到期毫秒，没有上界时一个极大的值在那里
/// 溢出（debug 下 panic，release 下回绕成一个过去的时刻，缓存等于永不命中）。
fn check_ttl(ttl_seconds: i64) -> Result<(), AppError> {
    if !(0..=crate::domain::MAX_TTL_SECONDS).contains(&ttl_seconds) {
        return Err(AppError::Validation(format!(
            "缓存有效期必须在 0 到 {} 秒之间（365 天）",
            crate::domain::MAX_TTL_SECONDS
        )));
    }
    Ok(())
}

/// 归属项目必须存在。
fn check_project_exists(conn: &mut Connection, project_id: &str) -> Result<(), AppError> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM projects WHERE id = ?1",
        params![project_id],
        |row| row.get(0),
    )?;
    if exists == 0 {
        return Err(AppError::Validation(format!("项目 {project_id} 不存在")));
    }
    Ok(())
}

// 测试。

#[cfg(test)]
#[path = "write_test.rs"]
mod tests;
