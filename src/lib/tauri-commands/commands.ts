/**
 * 渲染层调用的每个 Tauri 命令名的唯一来源。`src/` 里每个 `invoke(...)` 都必须走
 * `COMMANDS` 表，绝不用裸字符串：这样两侧（Rust 侧 `src-tauri/src/lib.rs` 的
 * `invoke_handler!` 注册，或渲染层）改名会被编译器或一次全局替换抓到，而不是运行时静默失效。
 *
 * 命名约定：
 *   - 字符串值必须等于 `src-tauri/src/commands/` 里的函数名（`http_request` 例外，
 *     它是 `src-tauri/src/lib.rs` 里的 `#[tauri::command]`）。
 *   - 对象上的键为 camelCase 以便 TS 侧使用：`mcp_status` ⇒ `mcpStatus`。
 *   - 每个分区内按字母序排列，扫一眼表就能发现缺失的命令。
 */

export const COMMANDS = {
  // ----- projects -----
  projectsList: 'projects_list',
  projectsCreate: 'projects_create',
  projectsUpdate: 'projects_update',
  projectsDelete: 'projects_delete',

  // ----- resource tree -----
  // 节点是三种类型之一，由 `type` 区分；树形靠 `parentId`，归属靠 `rootId`。
  // 接口的请求配置另有一对命令：`method` / `url` 对模块无意义。
  nodesList: 'nodes_list',
  /** 一个节点的直接子节点。懒加载层级树的一节：展开时才取。 */
  nodesChildren: 'nodes_children',
  /** 跨全部项目搜接口，带它所在的路径（项目 / 模块 / 集合…）。 */
  nodesSearchPaths: 'nodes_search_paths',
  nodesCreate: 'nodes_create',
  nodesUpdate: 'nodes_update',
  nodesDelete: 'nodes_delete',
  nodesMove: 'nodes_move',
  nodesDuplicate: 'nodes_duplicate',
  endpointDetailsList: 'endpoint_details_list',
  endpointDetailUpdate: 'endpoint_detail_update',
  // collection 上的两段脚本。端点的脚本随 `endpointDetailUpdate` 一起改（它们住在
  // 同一行配置里），这一对只管 collection。
  nodeScriptsGet: 'node_scripts_get',
  nodeScriptsUpdate: 'node_scripts_update',
  /** 模块与集合上的默认 Header / 鉴权，以及它们关掉的上级条目。 */
  nodeDefaultsList: 'node_defaults_list',
  nodeDefaultsUpdate: 'node_defaults_update',

  // ----- environments -----
  environmentsList: 'environments_list',
  environmentsCreate: 'environments_create',
  environmentsUpdate: 'environments_update',
  environmentsDelete: 'environments_delete',
  environmentsSetVar: 'environments_set_var',
  environmentsSetVarDisabled: 'environments_set_var_disabled',
  environmentsRenameVar: 'environments_rename_var',
  environmentsSetModuleBaseurl: 'environments_set_module_baseurl',

  // ----- interchange (import / export) -----
  // 两条边各两步：**先预览后落定**。预览只读，它回答「这份文件里有哪些条目、有哪些
  // 已经在项目里了、有哪些构造会丢」；用户勾完才提交。导出侧对称：先看候选清单，
  // 再产文档。中间态**不**存在服务端——落库那一步重新解析同一份原文，故不需要
  // 临时表、TTL 与清理路径，而解析是纯函数，两次结果必然一致。
  interchangeImportPreview: 'interchange_import_preview',
  interchangeImportCommit: 'interchange_import_commit',
  interchangeExportPreview: 'interchange_export_preview',
  interchangeExportDocument: 'interchange_export_document',

  // ----- dynamic variables -----
  // 一条声明：变量名 → 数据源 → 抽取规则 → 缓存时长。消费端点的请求体里写 `{{sns}}`，
  // 发送时程序取数、抽取、缓存并替换。
  //
  // `dynamicVariablesList` 只读缓存行，**不取数**；`dynamicVariablesResolve` 才会真的
  // 发出站请求（去数据源取数）。
  dynamicVariablesList: 'dynamic_variables_list',
  dynamicVariablesCreate: 'dynamic_variables_create',
  dynamicVariablesUpdate: 'dynamic_variables_update',
  dynamicVariablesDelete: 'dynamic_variables_delete',
  dynamicVariablesResolve: 'dynamic_variables_resolve',
  dynamicVariablesSetOverride: 'dynamic_variables_set_override',
  dynamicVariablesRefresh: 'dynamic_variables_refresh',
  // 用表单里当前这份草稿真取一次数，把响应交给用户点选抽取路径。它**不碰持久状态**
  // （不读不写缓存、不写覆盖值、不写历史），故与 `dynamicVariablesRefresh` 不是一回事：
  // 后者刷新的是一条已存的定义。
  dynamicVariablesPreview: 'dynamic_variables_preview',

  // ----- request settings -----
  requestSettingsGet: 'request_settings_get',
  requestSettingsUpdate: 'request_settings_update',

  // ----- response history -----
  // 按接口持久化的发送历史，一个资源三个动词。每个动词都点名一个接口：
  // `list` 读用户刚打开的那个接口的行（由 `setActiveTab` 触发而非切项目时 ——
  // 按项目读会去取没人正在看的接口的行），`append` 存刚发出来的结果，
  // `clear` 是显式的"忘掉这个接口的历史"入口 —— 删接口本身是外键的职责，
  // 不是这一对的。
  responseHistoryAppend: 'response_history_append',
  responseHistoryClear: 'response_history_clear',
  responseHistoryList: 'response_history_list',
  // 收藏/取消收藏一行。收藏的行不参与保留条数的裁剪。
  responseHistorySetFavorite: 'response_history_set_favorite',
  // 保留条数（每个接口保留多少条未收藏历史）。全局设置，不属于任何接口。
  responseHistoryKeepGet: 'response_history_keep_get',
  responseHistoryKeepSet: 'response_history_keep_set',

  // ----- agent permissions -----
  permissionsGet: 'permissions_get',
  permissionsSet: 'permissions_set',

  // ----- MCP daemon -----
  mcpStatus: 'mcp_status',
  /** daemon 最近若干行日志。有界的（最近 500 行），故永远不长。 */
  mcpDaemonLogTail: 'mcp_daemon_log_tail',
  /**
   * 幂等启动。已有 daemon 在跑时直接返回其 `{ok, pid, port}` 而不杀进程重启 ——
   * 与 restart 同一个信封，渲染层只需处理一种形状。
   */
  mcpDaemonStart: 'mcp_daemon_start',
  /** 手动运行时开关。返回 `{ok, pid: null, port: null}`。 */
  mcpDaemonStop: 'mcp_daemon_stop',
  /**
   * restart 必须终止端口记录指向的那个 daemon，而不只是 supervisor 恰好持有的
   * `Child` 句柄：supervisor 接管一个已在运行的 daemon 时没有句柄，只按句柄杀
   * 会留下旧进程，"重启"又收养了同一个进程。
   */
  mcpDaemonRestart: 'mcp_daemon_restart',
  /** 持久化的 `mcp.auto_start` 偏好。默认 `true`（行缺失时后端读出 true）；Tauri 与 `serve-web` 两种形态都认这一行。 */
  mcpAutoStartGet: 'mcp_auto_start_get',
  mcpAutoStartSet: 'mcp_auto_start_set',

  // ----- MCP capability policy -----
  // 限制 AI 客户端可调用的底层工具的三级全局能力（`tools/list` 只列网关工具）。默认 `read_only` —— 用户在设置里
  // 选档之前该键不存在，而键不存在即解析为只读档。
  mcpCapabilityGet: 'mcp_capability_get',
  mcpCapabilitySet: 'mcp_capability_set',
  mcpCapabilityListTools: 'mcp_capability_list_tools',

  // ----- 流式 HTTP 监听器配置 -----
  // MCP 端点的 host / port / path，加上远程访问开关与 Host/Origin 白名单。读返回
  // 已持久化的配置；写返回 `{ config, requiresRestart }` ——
  // 监听器无法就地重绑，所以由调用方给出重启提示，而不是假装改动已生效。两条判断分属
  // 两个对象：守护进程与 MCP 专用监听器。
  mcpHttpConfigGet: 'mcp_http_config_get',
  mcpHttpConfigSet: 'mcp_http_config_set',

  // ----- OAuth 2.0 -----
  // 取一份可注入请求的 token。判断与取 token 全在 Rust 的
  // `simple_post_core::oauth2`，MCP 的 `api_call_endpoint` 与 UI 走同一段逻辑。
  // `force` 供 UI 的「获取 Token」按钮绕过后端缓存；发请求时不传，走按需刷新。
  oauth2Token: 'oauth2_token',

  // ----- logs -----
  // 导出本次运行期间的日志，以及渲染进程的上报口。逻辑在 server crate 的 `log_api`，
  // REST 侧同名路由调的是同一批函数。
  // `logExportFile` 只落在桌面壳：日志写进本机日志目录并打开文件管理器。浏览器形态
  // 没有对应路由（`WEB_ROUTES` 里刻意没有条目），它走 `logExport` + 浏览器下载。
  logClientEvent: 'log_client_event',
  logExport: 'log_export',
  logExportFile: 'log_export_file',

  // ----- 设置备份 -----
  // 两条都不收参数。
  // `settingsBackup` 两条传输都有：返回 `SettingsBackup { fileName, content }`，浏览器形态
  // 拿回内容自己下载。
  // `settingsBackupFile` 只落桌面壳：返回 `SettingsBackupFile { fileName, path }`，文件已写进
  // 应用数据目录 `backups/` 并打开文件管理器，没有内容字段；`WEB_ROUTES` 里刻意没有条目。
  settingsBackup: 'settings_backup',
  settingsBackupFile: 'settings_backup_file',

  // ----- 宿主交互（桌面壳） -----
  // `openExternalUrl` 只落在桌面壳：webview 不处理 `<a target="_blank">`（wry 没有
  // 新窗口处理器时一律拒绝），故桌面端的 GitHub 入口改由 Rust 交给系统默认浏览器。
  // 浏览器形态本身就是一条链接，`WEB_ROUTES` 里因此刻意没有条目。
  openExternalUrl: 'open_external_url',

  // ----- updates -----
  // `updateCheck` 两条传输都有：桌面的 `update_check` 命令调 server crate 的同一个函数，
  // 拿到的是线上实时 release body；`serve-web` 走 `/api/update/check`。
  // `updateDeployment` / `updateApply` **只有** web 形态：它们回答「这台机器怎么更新」，
  // 桌面由 updater 插件装安装包，故桌面形态下 `invokeCmd` 会因为没 handler 报错——
  // 界面侧在桌面分支不调这两条。
  updateCheck: 'update_check',
  updateDeployment: 'update_deployment',
  updateApply: 'update_apply',

  // ----- 底层 HTTP 执行器（Tauri 端） -----
  httpRequest: 'http_request',
  // 与 `httpRequest` 同一份参数，多的是一条进度 Channel。带文件分片的 form-data 用它。
  httpRequestProgress: 'http_request_progress',
  // 一次性 HTTP 流（SSE）：建连、取消。事件经 `tauri::ipc::Channel` 逐条推回渲染层。
  streamRequest: 'stream_request',
  streamCancel: 'stream_cancel',
  // WebSocket 会话：与 HTTP 的请求/响应无关，故自成一族。
  wsConnect: 'ws_connect',
  wsSend: 'ws_send',
  wsClose: 'ws_close',
} as const;

export type TauriCommand = (typeof COMMANDS)[keyof typeof COMMANDS];
