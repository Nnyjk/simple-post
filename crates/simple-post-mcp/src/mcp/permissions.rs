//! 按项目的权限门，以及「这次请求按哪个环境解析」。

use simple_post_core::db::DbPool;
use simple_post_core::error::AppError;

/// 查项目存下来的权限档位，与 `tool_name` 需要的档位比较；不通过则返回
/// `AppError::PermissionDenied`。调用处**必须**用 `?` 传播 —— 吞掉它就等于
/// 门形同虚设。
pub async fn check_permission(
    pool: &DbPool,
    project_id: &str,
    tool_name: &str,
) -> Result<(), AppError> {
    let required = simple_post_core::permissions::required_permission(tool_name);
    simple_post_core::db::with_conn(pool, |conn| {
        simple_post_core::permissions::require(conn, project_id, required)
    })
}

/// 这次发送用哪个环境。
///
/// **逐次点名优先，没点名就用项目的默认环境**（一个项目里最早创建的那个环境，
/// `db::environments::get_default`）。当前环境不是落库的状态，故这里没有「项目当前激活的
/// 环境」可读——MCP 每次调用自己选。
/// 点名的环境必须属于这次请求所在的项目：拿别的项目的环境来替换，等于把那个项目的值读进
/// 这个项目的请求。
/// 两者都取不到时没有环境：变量不替换，base URL 的格子也无从读。
pub(crate) fn resolve_env(
    pool: &DbPool,
    env_id: Option<&str>,
    project_id: &str,
) -> Result<Option<simple_post_core::domain::Environment>, AppError> {
    if let Some(env_id) = env_id {
        // 悬空的 env id（例如环境已被删）不至于让调用失败，只是这次请求不做变量替换；
        // 只有 `NotFound` 才是「已删」，数据库故障必须照抛。
        let env = match simple_post_core::db::with_conn(pool, |c| {
            simple_post_core::db::environments::get(c, env_id)
        }) {
            Ok(env) => Some(env),
            Err(AppError::NotFound(_)) => None,
            Err(e) => return Err(e),
        };
        // `project_id` 为空表示这次请求没有项目归属（如临时的 `api_run_request`），
        // 那时无从判断，故照旧返回那个环境。
        if let Some(env) = env.as_ref() {
            if !project_id.is_empty() && env.project_id != project_id {
                return Err(AppError::Validation(format!(
                    "environment `{}` belongs to project `{}`, not `{}`",
                    env.id, env.project_id, project_id
                )));
            }
        }
        return Ok(env);
    }
    if project_id.is_empty() {
        return Ok(None);
    }
    simple_post_core::db::with_conn(pool, |c| {
        simple_post_core::db::environments::get_default(c, project_id)
    })
}
