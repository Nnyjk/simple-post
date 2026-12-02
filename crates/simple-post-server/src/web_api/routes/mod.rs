//! 每类 REST 资源一个 handler 模块。每个文件拥有自己那族 handler；路由注册本身留在
//! `web_api/router.rs::build_router`，好让整张路由表在一处读完。

pub(crate) mod dynamic_variables;
pub(crate) mod environments;
pub(crate) mod interchange;
pub(crate) mod logs;
pub(crate) mod mcp;
pub(crate) mod node_defaults;
pub(crate) mod node_scripts;
pub(crate) mod nodes;
pub(crate) mod oauth2;
pub(crate) mod permissions;
pub(crate) mod preferences;
pub(crate) mod projects;
pub(crate) mod request_settings;
pub(crate) mod response_history;
pub(crate) mod settings_backup;
pub(crate) mod spec;
pub(crate) mod stream;
pub(crate) mod update;
pub(crate) mod upload;
pub(crate) mod ws;

pub(crate) use dynamic_variables::{
    dynamic_variables_create, dynamic_variables_delete, dynamic_variables_list,
    dynamic_variables_preview, dynamic_variables_refresh, dynamic_variables_resolve,
    dynamic_variables_set_override, dynamic_variables_update,
};
pub(crate) use environments::{
    environments_create, environments_delete, environments_list, environments_rename_var,
    environments_set_module_baseurl, environments_set_var, environments_set_var_disabled,
    environments_update,
};
pub(crate) use interchange::{
    interchange_export_document, interchange_export_preview, interchange_import_commit,
    interchange_import_preview,
};
pub(crate) use logs::{logs_client, logs_export};
pub(crate) use mcp::{
    mcp_capability_get, mcp_capability_list_tools, mcp_capability_put, mcp_http_config_get,
    mcp_http_config_put, mcp_log_tail, mcp_restart, mcp_start, mcp_status, mcp_stop,
};
pub(crate) use node_defaults::{node_defaults_get, node_defaults_list, node_defaults_patch};
pub(crate) use node_scripts::{node_scripts_get, node_scripts_patch};
// `http_send` 从这里而非某个独立的 `endpoints` 模块再导出：它现在挂在节点之下，
// 模块归属随地址走。
pub(crate) use nodes::{
    endpoint_details_list, http_send, http_send_progress, node_duplicate, node_endpoint_detail_get,
    node_endpoint_detail_patch, nodes_children, nodes_create, nodes_delete, nodes_get, nodes_list,
    nodes_move, nodes_search_paths, nodes_update,
};
pub(crate) use oauth2::oauth2_token;
pub(crate) use permissions::{permissions_get, permissions_set};
pub(crate) use preferences::{preferences_get, preferences_put};
pub(crate) use projects::{
    projects_create, projects_delete, projects_get, projects_list, projects_update,
};
pub(crate) use request_settings::{request_settings_get, request_settings_put};
pub(crate) use response_history::{
    response_history_append, response_history_clear, response_history_keep_get,
    response_history_keep_put, response_history_list, response_history_set_favorite,
};
pub(crate) use settings_backup::settings_backup_get;
pub(crate) use spec::spec_upsert;
pub(crate) use stream::{http_stream, http_stream_cancel};
pub(crate) use update::{update_apply, update_check, update_deployment};
pub(crate) use upload::{http_send_upload, http_send_upload_progress, http_stream_upload};
pub(crate) use ws::{ws_close, ws_connect, ws_send};
