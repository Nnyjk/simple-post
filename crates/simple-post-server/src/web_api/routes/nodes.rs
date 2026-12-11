//! 合并后的资源树的 REST handler。
//!
//! 模块 / 集合 / endpoint 统一在一张 `nodes` 表里，故这些 handler 也不分资源类型。
//! 两个只属于 endpoint 的子资源（`/duplicate`、`/send`）保留，只是改挂在节点之下：
//! 它们是对单个请求的动作，不是树结构的一部分。

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderName, HeaderValue, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::db;
use crate::db_async;
use crate::domain::{RequestSettings, ResourceNodeType};
use crate::error::AppError;
use crate::script::{
    send_with_scripts, send_with_scripts_and_progress, ScriptOverride, ScriptRequest,
    ScriptedSendInput,
};

use super::super::{ensure_server_id, map_app_error, HttpErrorResponse, WebState};

use super::super::dto::{HttpSendBody, NodeCreateBody, NodeMoveBody};
use crate::dto::{HttpSendProgressEvent, SendOutcomeDto};

/// 把 REST 的扁平请求体折成脚本发送的输入。
///
/// 两条发送路由（`/send` 与 `/send-progress`）共用它：字段映射只写一遍，两个入口对同一份
/// payload 不会给出不同的请求。
pub(super) fn scripted_input(body: HttpSendBody) -> ScriptedSendInput {
    ScriptedSendInput {
        endpoint_id: body.endpoint_id,
        request: ScriptRequest {
            method: body.method,
            url: body.url,
            headers: body.headers,
            body: body.body,
            body_mode: body.body_mode,
        },
        env: body.env.unwrap_or_default(),
        settings: RequestSettings {
            timeout_ms: body.timeout_ms,
            follow_redirects: body.follow_redirects,
            max_response_size_kb: body.max_response_size_kb,
            tls: body.tls.unwrap_or_default(),
        },
        // 端点自己的 HTTPS 设置。`None` = 继承全局默认，合成在
        // `script::send_with_scripts` 里做，故 REST 与 Tauri 两侧同一个算法。
        tls_override: body.tls_override,
        // 端点自己那两段脚本：payload 送来的那份覆盖存的那份（缺席的字段仍用存的）。
        script_override: Some(ScriptOverride {
            pre_request: body.pre_request_script,
            test: body.test_script,
        }),
        // 这条路由的请求体是 JSON：文件分片只有本机路径，字节由执行层按路径读。
        // 浏览器选中的文件走 `/api/http/send-upload`，那边把字节从请求体里接力过来。
        uploads: None,
    }
}

/// `POST /api/http/send` —— 裸 URL 逃生口。
///
/// **这是本 crate 唯一对外发请求的路由**：URL 完全由 body 决定，绕过端点配置的 base URL
/// 解析，出站策略只在 `http_executor` 执行层把关。节点级的 `/send` 不注册，否则就是第二条
/// 不受管辖的出站通道。
/// body 里带 `endpointId` 时，请求按脚本链走一遍：前置脚本在发出之前改写它，测试脚本在
/// 响应回来之后断言并写回环境变量。整条序列由
/// `simple_post_core::script::send_with_scripts` 一处实现，故桌面端与 MCP 端不会分叉。
pub(crate) async fn http_send(
    State(s): State<Arc<WebState>>,
    Json(body): Json<HttpSendBody>,
) -> Result<Json<SendOutcomeDto>, HttpErrorResponse> {
    let outcome = send_with_scripts(&s.pool, scripted_input(body))
        .await
        .map_err(map_app_error)?;
    Ok(Json(SendOutcomeDto::from(outcome)))
}

/// `POST /api/http/send-progress`：与 `/api/http/send` 同一份请求体，响应改成
/// `text/event-stream`，先逐帧推传输进度，最后一条是终局。
///
/// 每帧 `data:` 都是一个 [`HttpSendProgressEvent`]：`{type:'progress',progress}` 若干帧，
/// 然后 `{type:'done',outcome}`（信封与 `/api/http/send` 相同）或 `{type:'error',message}`。
///
/// 队列**无界**：进度回调是传输层同步调用的，有界队列满一次就会在等待发送的路径上阻塞
/// 上传。流被客户端断开时 `AbortOnDrop` 中止后台任务，请求随之中断，不会有人在读一个没人
/// 要的响应体。
pub(crate) async fn http_send_progress(
    State(s): State<Arc<WebState>>,
    Json(body): Json<HttpSendBody>,
) -> Result<Response, HttpErrorResponse> {
    Ok(send_progress_response(s, scripted_input(body)))
}

/// 带进度的发送 → 事件流响应。`/send-progress` 与 `/send-upload-progress` 共用它：
/// 两条路由的差别只在请求怎么解出来，进度帧与终局信封必须是同一套。
pub(super) fn send_progress_response(s: Arc<WebState>, input: ScriptedSendInput) -> Response {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<HttpSendProgressEvent>();
    let progress_tx = tx.clone();
    let sink: simple_post_core::http_executor::ProgressSink = Box::new(move |progress| {
        // 接收端已经走了（客户端断开）时丢掉这一帧：`AbortOnDrop` 随后会中止任务。
        let _ = progress_tx.send(HttpSendProgressEvent::Progress { progress });
    });

    let pool = s.pool.clone();
    let task = tokio::spawn(async move {
        let event = match send_with_scripts_and_progress(&pool, input, Some(sink)).await {
            Ok(outcome) => HttpSendProgressEvent::Done {
                outcome: Box::new(SendOutcomeDto::from(outcome)),
            },
            Err(e) => HttpSendProgressEvent::Error {
                message: e.to_string(),
            },
        };
        let _ = tx.send(event);
    });

    let events =
        futures_util::stream::unfold((rx, AbortOnDrop(task)), |(mut rx, guard)| async move {
            let event = rx.recv().await?;
            let data = serde_json::to_string(&event)
                .expect("HttpSendProgressEvent 一定可序列化：字段都是数字与字符串");
            Some((
                Ok::<_, Infallible>(Event::default().data(data)),
                (rx, guard),
            ))
        });

    let mut response = Sse::new(events)
        .keep_alive(KeepAlive::default())
        .into_response();
    // nginx 默认 `proxy_buffering on` 会把 SSE 攒成整段再发；`X-Accel-Buffering: no` 是
    // 唯一的**逐响应**关闭开关。
    response.headers_mut().insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    response
}

/// 事件流被丢弃时中止后台任务。
///
/// `tokio::task::JoinHandle` 在 `Drop` 时**不会**中止任务（与 `abort` 是两回事），故这里显式
/// 调一次：否则客户端断开后请求仍会跑到底，只为了往一个没人读的通道里发一帧。
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
#[path = "http_send_test.rs"]
mod http_send_tests;

#[cfg(test)]
#[path = "nodes_test.rs"]
mod tests;

/// `GET /api/nodes`
///
/// `rootId` 把结果收窄到一个项目——SPA 总有且只有一个当前项目，故这一个参数就能覆盖按项目/
/// 按类型/搜索三种列表。`type` 与 `q` 是可选过滤，且**叠加**：带 `q` 时搜索同样落在
/// `rootId`/`type` 范围内。`q` 搜端点的 name、url 与 description，故它要进
/// `endpoint_details` 而不是只匹配节点。
pub(crate) async fn nodes_list(
    State(s): State<Arc<WebState>>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpErrorResponse> {
    let kind = match params.get("type") {
        Some(t) => Some(ResourceNodeType::parse(t).ok_or_else(|| {
            map_app_error(AppError::Validation(format!("unknown node type {t:?}")))
        })?),
        None => None,
    };
    let root_id = params.get("rootId").cloned();
    if kind.is_some() && root_id.is_none() {
        return Err(map_app_error(AppError::Validation(
            "type filter requires rootId".into(),
        )));
    }
    let q = params.get("q").cloned();
    let rows = match q {
        Some(q) => {
            db_async::with_conn(&s.pool, move |c| {
                db::nodes::search_scoped(c, &q, root_id.as_deref(), kind)
            })
            .await
        }
        None => match (kind, root_id) {
            (Some(k), Some(root)) => {
                db_async::with_conn(&s.pool, move |c| {
                    db::nodes::list_by_root_and_type(c, &root, k)
                })
                .await
            }
            (None, Some(root)) => {
                db_async::with_conn(&s.pool, move |c| db::nodes::list_by_root(c, &root)).await
            }
            // 首屏还没有当前项目时返回整棵树，好让 SPA 仍能渲染出点什么。
            (None, None) => db_async::with_conn(&s.pool, db::nodes::list_all).await,
            // 上面已经把这个组合拒掉了。
            (Some(_), None) => unreachable!("type filter without rootId is rejected above"),
        },
    }
    .map_err(map_app_error)?;
    Ok(Json(
        serde_json::to_value(&rows).unwrap_or_else(|_| json!([])),
    ))
}

/// `GET /api/nodes/children?parentId=&projectId=` —— 一层的子节点。
///
/// `parentId` 给一个节点就取它的孩子；`projectId` 给一个项目就取那个项目的模块（模块的父是
/// 项目，而项目不是节点，故不能按 `parentId` 找）。
pub(crate) async fn nodes_children(
    State(s): State<Arc<WebState>>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpErrorResponse> {
    let rows = match (
        params.get("parentId").cloned(),
        params.get("projectId").cloned(),
    ) {
        (Some(parent), _) => {
            db_async::with_conn(&s.pool, move |c| db::nodes::list_children(c, &parent, None)).await
        }
        (None, Some(project)) => {
            db_async::with_conn(&s.pool, move |c| {
                db::nodes::list_by_root_and_type(c, &project, ResourceNodeType::Module)
            })
            .await
        }
        (None, None) => Err(AppError::Validation(
            "parentId or projectId is required".into(),
        )),
    }
    .map_err(map_app_error)?;
    Ok(Json(
        serde_json::to_value(&rows).unwrap_or_else(|_| json!([])),
    ))
}

/// `GET /api/nodes/search?q=&limit=` —— 跨全部项目搜接口，带它所在的路径。
///
/// 路径是「项目 / 模块 / 集合…」：用户在一个很大的工作区里找一条接口时，需要知道它在谁底下。
pub(crate) async fn nodes_search_paths(
    State(s): State<Arc<WebState>>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpErrorResponse> {
    let q = params.get("q").cloned().unwrap_or_default();
    let limit = params
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(50);
    let rows = db_async::with_conn(&s.pool, move |c| db::nodes::search_paths(c, &q, limit))
        .await
        .map_err(map_app_error)?;
    Ok(Json(
        serde_json::to_value(&rows).unwrap_or_else(|_| json!([])),
    ))
}

/// 节点查询路由：`GET /api/nodes/:id`。
pub(crate) async fn nodes_get(
    State(s): State<Arc<WebState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, HttpErrorResponse> {
    let row = db_async::with_conn(&s.pool, move |c| db::nodes::get(c, &id))
        .await
        .map_err(map_app_error)?;
    Ok(Json(serde_json::to_value(&row).unwrap_or(Value::Null)))
}

/// `POST /api/nodes`
///
/// endpoint 以一次 body 带来两半：结构节点与它的 `detail`。两者在一个事务里写入，
/// `db::nodes::create` 拒绝不匹配的配对（endpoint 没有 payload、或集合带着 payload），
/// 而不是留下一棵读者打不开的树。
/// 这一侧只负责线格式：`ensure_server_id` 补 id，`kind` 由 body 直接反序列化成枚举。
pub(crate) async fn nodes_create(
    State(s): State<Arc<WebState>>,
    Json(mut body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), HttpErrorResponse> {
    ensure_server_id(&mut body);
    let parsed: NodeCreateBody = serde_json::from_value(body)
        .map_err(|e| map_app_error(AppError::Validation(e.to_string())))?;

    // 子节点的归属由父节点蕴含。故在此推导，调用方只需点名父节点，两者不可能矛盾——
    // 规则与理由都和 Tauri 命令里 root_id 为空的分支相同。
    let root_hint = parsed.node.root_id.clone();
    let parent_hint = parsed.node.parent_id.clone();
    let pool = s.pool.clone();
    let root_id = db_async::run(move || {
        crate::project_api::resolve_root_id(&pool, root_hint.as_deref(), parent_hint.as_deref())
    })
    .await
    .map_err(map_app_error)?;
    let node = parsed.node.into_node(&root_id);

    // 在此展开可选的 detail 块而不是在 DTO 里，好让半填的 endpoint（"新建请求"只发
    // 一个 url）采用与 Tauri 命令相同的默认值。
    let input = crate::project_api::NodeCreateInput {
        node,
        detail: parsed.detail,
    };
    let pool = s.pool.clone();
    let created = db_async::run(move || crate::project_api::create_node(&pool, input))
        .await
        .map_err(map_app_error)?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(&created).unwrap_or(Value::Null)),
    ))
}

/// `PATCH /api/nodes/:id` —— 只改结构列。
///
/// endpoint 配置另有路由。混在一起会让一次改名去重写根本没变的 JSON 列。
pub(crate) async fn nodes_update(
    State(s): State<Arc<WebState>>,
    Path(id): Path<String>,
    Json(patch): Json<crate::domain::ResourceNodePatch>,
) -> Result<Json<Value>, HttpErrorResponse> {
    // `with_tx` 要 `Fn`，故 patch 克隆而非移动。
    let row = db_async::with_tx(&s.pool, move |c| db::nodes::update(c, &id, patch.clone()))
        .await
        .map_err(map_app_error)?;
    Ok(Json(serde_json::to_value(&row).unwrap_or(Value::Null)))
}

/// 节点删除路由：`DELETE /api/nodes/:id`。
///
/// 连带整棵子树：`nodes.parent_id` 自引用且 `ON DELETE CASCADE`，一条语句即可拆完。
pub(crate) async fn nodes_delete(
    State(s): State<Arc<WebState>>,
    Path(id): Path<String>,
) -> Result<StatusCode, HttpErrorResponse> {
    db_async::with_tx(&s.pool, move |c| db::nodes::delete(c, &id))
        .await
        .map_err(map_app_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// 节点移动路由：`POST /api/nodes/move`。
///
/// `parentId` 为 null 表示「项目顶层」，且仅对模块合法。目的地位于哪张表由父节点的 `type`
/// 回答。
pub(crate) async fn nodes_move(
    State(s): State<Arc<WebState>>,
    Json(body): Json<NodeMoveBody>,
) -> Result<StatusCode, HttpErrorResponse> {
    db_async::with_tx(&s.pool, move |c| {
        db::nodes::move_many(c, &body.node_ids, body.parent_id.as_deref(), body.index)
    })
    .await
    .map_err(map_app_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ----- 只属于 endpoint 的子资源 ---------------------------------------

/// `GET /api/endpoint-details` —— 所有 endpoint 的配置，打平。
///
/// renderer 侧与 `nodes_list` 配对：树读结构、HTTP 测试器读配置，两者差异大到每次启动都 join
/// 会为一份树从不绘制的数据付费。客户端按 `nodeId` 建键。
pub(crate) async fn endpoint_details_list(
    State(s): State<Arc<WebState>>,
) -> Result<Json<Value>, HttpErrorResponse> {
    let pool = s.pool.clone();
    let out = db_async::run(move || crate::project_api::list_endpoint_details(&pool))
        .await
        .map_err(map_app_error)?;
    Ok(Json(
        serde_json::to_value(&out).unwrap_or_else(|_| json!([])),
    ))
}

/// 端点详情读取路由：`GET /api/nodes/:id/endpoint-detail`。
pub(crate) async fn node_endpoint_detail_get(
    State(s): State<Arc<WebState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, HttpErrorResponse> {
    let d = db_async::with_conn(&s.pool, move |c| db::endpoint_details::get(c, &id))
        .await
        .map_err(map_app_error)?;
    Ok(Json(serde_json::to_value(&d).unwrap_or(Value::Null)))
}

/// 端点详情更新路由：`PATCH /api/nodes/:id/endpoint-detail`。
pub(crate) async fn node_endpoint_detail_patch(
    State(s): State<Arc<WebState>>,
    Path(id): Path<String>,
    Json(patch): Json<crate::domain::EndpointDetailPatch>,
) -> Result<Json<Value>, HttpErrorResponse> {
    let d = db_async::with_tx(&s.pool, move |c| {
        db::endpoint_details::update(c, &id, patch.clone())
    })
    .await
    .map_err(map_app_error)?;
    Ok(Json(serde_json::to_value(&d).unwrap_or(Value::Null)))
}

/// `POST /api/nodes/:id/duplicate` 的 body。
///
/// 整块可选——这个 body 的全部意义就是那个 id，而没有本地副本需要保持一致的调用方（脚本、
/// curl）可以直接省掉，让服务端铸一个。定义在此而非 `dto.rs`，好让整条路由的契约与强制它的
/// handler 待在一起。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NodeDuplicateBody {
    /// 副本要写入的 id，原样采纳。用 `#[serde(default)]` 而非裸的 `Option<String>`，因为浏览器在
    /// 没有 id 可给时会发 `null`：「缺失」与「显式 null」都表示*在此铸一个*，SPA 发 null 不该
    /// 变成 400。
    #[serde(default)]
    pub new_id: Option<String>,
}

/// `POST /api/nodes/{id}/duplicate` —— 仅限 endpoint。
///
/// 委派给 `db::nodes::duplicate`，后者在一个事务里复制节点及其 detail，并在一开始就拒绝非
/// endpoint——而不是造出一个看着像半成品副本的空集合。
pub(crate) async fn node_duplicate(
    State(s): State<Arc<WebState>>,
    Path(id): Path<String>,
    // 用 `Option<Json<_>>` 而非 `Json<_>`：body 确实是可选的，必填 extractor 会让
    // 所有写在 SPA 开始发 id 之前的调用方都吃 400。axum 0.8 起 `Option<T>` 只吞
    // 「字段缺失」，畸形 JSON 仍会走 rejection —— 正好是这里要的分界。
    body: Option<Json<NodeDuplicateBody>>,
) -> Result<(StatusCode, Json<Value>), HttpErrorResponse> {
    let new_id = body.and_then(|Json(b)| b.new_id);
    let created = db_async::with_tx(&s.pool, move |c| {
        db::nodes::duplicate(c, &id, new_id.as_deref())
    })
    .await
    .map_err(map_app_error)?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(&created).unwrap_or(Value::Null)),
    ))
}
