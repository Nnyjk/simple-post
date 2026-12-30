//! 与 `src/types/domain.ts` 1:1 镜像的共享领域类型。
//!
//! 这些结构体是跨 Tauri IPC 边界的线格式，字段名一律由 `#[serde(rename_all = "camelCase")]`
//! 一次导出，React 侧无需翻译。
//!
//! 持久化层（`crate::db`）把复杂嵌套字段（KeyValue[]、RequestBody、AuthConfig）序列化成
//! JSON TEXT 列，往返见 `db/endpoint_details.rs`。
//!
//! **本模块不允许出现逐字段 `#[serde(rename)]`。** Rust 字段名**就是**线名。逐字段 rename 是
//! 字段名的第二处真相，也正是两种语言开始出现分歧的地方：TypeScript 侧 `in` 是保留字，写不出来。
//! 线名确需不同于 Rust 名时，扩展 Rust 名——故用 `in_location` 而非 `in`；加下划线后缀没用，
//! `in_` camelCase 之后又变回 `in`。

// 按职责分文件；本文件只声明子模块并把公开接口重新导出，故 `domain::Project` 这类旧路径不变。
mod auth;
mod defaults;
mod dynamic;
mod http;
mod oauth2;
mod project;
mod resource;
mod response;
mod script;
mod settings;
mod util;

pub use auth::{
    ApiKeyAuth, ApiKeyLocation, AuthConfig, AuthType, BasicAuth, BodyFile, BodyMode, FormField,
    KeyValue, MultipartPart, RequestBody,
};
pub use defaults::{NodeDefaults, NodeDefaultsPatch};
pub use dynamic::{
    DynamicCacheEntry, DynamicError, DynamicErrorKind, DynamicResolution, DynamicValueSource,
    DynamicValueStatus, DynamicVariable, DynamicVariablePatch, ValueMode, MAX_TTL_SECONDS,
};
pub use http::{parse_http_method, HttpMethod};
pub use oauth2::{OAuth2Auth, OAuth2ClientAuth, OAuth2GrantType, OAuth2TokenLocation};
pub use project::{
    Environment, EnvironmentPatch, ModuleBaseUrl, Project, ProjectPatch, RewriteRule,
};
pub use resource::{
    ensure_response_ids, is_media_type, is_response_status, response_problems, EndpointDetail,
    EndpointDetailPatch, EndpointResource, GraphQlRequest, RequestProtocol, ResourceNode,
    ResourceNodePatch, ResourceNodeType, ResponseDefinition, ResponseProblem, ResponseProblemKind,
};
pub use response::{
    ApiResponse, ResponseHistoryEntry, StoredRequestSnapshot, StoredResponse,
    RESPONSE_HISTORY_KEEP_DEFAULT, RESPONSE_HISTORY_MAX_BODY_BYTES,
    RESPONSE_HISTORY_MAX_REQUEST_BODY_BYTES,
};
pub use script::{
    AssertionResult, EnvSnapshot, EnvWrite, NodeScripts, NodeScriptsPatch, ScriptError,
    ScriptErrorKind, ScriptLog, ScriptOutcome, ScriptPhase,
};
pub use settings::{
    is_loopback_host, McpHttpConfig, Permission, RequestSettings, TlsSettings, DEFAULT_MCP_HOST,
    DEFAULT_MCP_PATH, DEFAULT_MCP_PORT, MAX_RESPONSE_SIZE_KB,
};
pub use util::{
    default_project_color, double_option, json_scalar_to_text, now_ms, uid, uid_with_prefix,
};

// 测试——跨 IPC 形状的往返序列化。

#[cfg(test)]
#[path = "domain/wire_test.rs"]
mod wire_tests;

#[cfg(test)]
#[path = "domain/resource_test.rs"]
mod resource_tests;

#[cfg(test)]
#[path = "domain/patch_test.rs"]
mod patch_tests;

#[cfg(test)]
#[path = "domain/body_test.rs"]
mod body_tests;

/// 跨语言样本——与渲染进程侧 `src/lib/__tests__/placement-parity.test.ts` 读同一份文件。
#[cfg(test)]
#[path = "domain/placement_parity_test.rs"]
mod placement_parity_tests;
