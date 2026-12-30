# simple-post-mcp

Simple Post 的 MCP（Model Context Protocol）服务库与 Streamable HTTP 守护进程模块：向客户端只常驻 `api_search` / `api_call` 两个网关工具，按需发现与调用 48 个底层工具（接口管理、变量解析与 HTTP 请求调用等）。本 crate 只产出库（lib），不产出独立二进制。

## 负责什么、不负责什么

### 负责什么
- **MCP 协议实现与工具派发（`mcp`）**：定义 JSON-RPC 通信协议、`tools/list` 网关描述符与底层工具描述符（`tool_table()`），以及底层工具的派发（`dispatch`）。
- **三级能力安全门禁（`mcp::permissions`、`REQUIRED_CAPABILITY`）**：实现 `read_only` / `safe_write` / `full_access` 三级能力校验（Gate A）与逐项目权限（Gate B），全局策略存于 `preferences.mcp.policy`。
- **变量插值与端点解析（`variable_fill`）**：解析端点覆盖参数、合并环境变量与基础地址（`resolve_endpoint`）、处理认证信息并拼接查询参数。
- **响应解析与比对（`response_parse`）**：解析 HTTP 响应载荷、执行 JSONPath 提取及响应差异比对。
- **Streamable HTTP 服务端（`daemon_http.rs`）**：提供无状态 Streamable HTTP axum 路由与 JSON-RPC 分发（`/mcp` 与 `/mcp/` 双路径）。

### 不负责什么
- 不负责后台守护进程的启动、保活、健康探测或重启（由 `simple-post-server::daemon_supervisor` 负责；守护进程端口发现与指纹协商机制详见 [crates/simple-post-server/README.md](../simple-post-server/README.md)）。
- 不直接管理底层 SQLite 数据库连接或执行表结构迁移（由 `simple-post-core::db` 负责）。
- 不提供 Web 管理界面或 SPA 静态资源托管（由 `simple-post-server::web_api` 负责）。

## 目录与关键类型

```
crates/simple-post-mcp/
├── Cargo.toml
├── README.md
└── src/
    ├── lib.rs                 # 导出 mcp / daemon_http / dynamic / spec / variable_fill 等模块
    ├── daemon_http.rs         # 无状态 Streamable HTTP axum router 与 JSON-RPC 分发
    ├── dynamic/               # 动态变量共享操作
    │   ├── mod.rs             #   模块入口
    │   ├── ops.rs             #   三方消费端共用的动态变量操作
    │   ├── preview.rs         #   临时表达式求值预览
    │   └── source.rs          #   SourceFetcher 接口实现
    ├── spec/                  # OpenAPI 规范导入工具
    │   ├── mod.rs
    │   └── ops.rs
    ├── variable_fill.rs       # variable_fill/ 变量插值规则的门面
    ├── variable_fill/         # 变量插值规则，按关注点拆分
    │   ├── auth.rs            #   bearer / basic / apikey 字段插值（oauth2 字段由 core 处理）
    │   ├── base_url.rs        #   模块基础 URL 解析与路径拼接
    │   ├── request.rs         #   请求头排序与查询参数拼接
    │   ├── resolve.rs         #   端点最终解析入口 resolve_endpoint
    │   ├── template.rs        #   {{name}} 变量替换（转发至 core）
    │   └── types.rs           #   EndpointOverrides 与 ResolvedEndpoint 类型定义
    ├── response_parse.rs      # 响应体解析、响应差异比对与 JSONPath 提取
    └── mcp/                   # JSON-RPC 请求分发器与具体工具实现
        ├── mod.rs             # 门面：AppState、dispatch、tool_descriptors、REQUIRED_CAPABILITY 表与 tool_fn! 宏
        ├── protocol.rs        #   JSON-RPC 协议类型定义
        ├── registry.rs        #   tool_table()（48 底层 + 2 网关）与 REQUIRED_CAPABILITY 静态注册表
        ├── meta.rs            #   网关工具 api_search（按需查目录/schema）与 api_call（转发执行）
        ├── dispatch.rs        #   JSON-RPC 方法分发与全局能力门禁
        ├── permissions.rs     #   能力层级权限判断
        ├── args.rs            #   JSON-RPC 入参解析辅助
        ├── state.rs           #   AppState 定义与 serve_http 入口
        ├── http_ops/          # HTTP 发送与变量解析工具
        │   ├── mod.rs         #   模块入口
        │   ├── args.rs        #   工具入参类型定义
        │   ├── batch.rs       #   api_run_collection 工具实现
        │   ├── call_endpoint.rs # api_call_endpoint 工具实现
        │   ├── run_request.rs #   api_run_request 工具实现
        │   ├── dynamic.rs     #   动态变量提取
        │   ├── envelope.rs    #   响应包装结构 Envelope
        │   ├── input.rs       #   入参扁平化与校验
        │   ├── project.rs     #   临时请求所属项目补齐
        │   ├── send.rs        #   请求发送路径与脚本执行环境快照
        │   └── table.rs       #   分发映射表与三种工具 schema
        ├── project_ops/       # 项目、集合、模块、端点与规范工具
        │   ├── endpoint.rs    #   endpoint/ 门面
        │   ├── endpoint/      #   端点相关工具实现
        │   │   ├── args.rs    #     入参类型定义
        │   │   ├── history.rs #     endpoint_history：端点历史调用记录
        │   │   ├── input.rs   #     入参类型转换
        │   │   ├── missing.rs #     必填字段缺失判断规则
        │   │   ├── patch.rs   #     端点局部更新数据转换
        │   │   ├── read.rs    #     端点读取工具
        │   │   ├── registry.rs #    端点 JSON Schema 定义
        │   │   ├── resource.rs #    节点与端点详情复合读取
        │   │   └── write.rs   #     端点写入工具
        │   ├── collection.rs  #   集合管理工具（增删改查、移动）
        │   ├── module.rs      #   模块管理工具（增删改查、移动）
        │   ├── project.rs     #   项目管理工具（增删改查）
        │   └── spec.rs        #   spec_upsert 接口规范写入工具
        ├── env_ops.rs         # 环境增删改查工具
        ├── dynamic_ops.rs     # 动态变量管理工具
        ├── response_parse.rs  # JSONPath 响应解析与差异比对工具
        ├── resources.rs       # MCP Resource 跨工具接入指引
        ├── key_value.rs       # 键值对共享解析辅助
        └── variable_fill.rs   # 变量插值工具
```

### 工具分类与能力档位
`tools/list` 只返回 `api_search` 与 `api_call` 两个网关工具（合计约 1.3 KB 紧凑 JSON）：
- `api_search`：参数 `{ query?, names?, include_schema? }`，返回 `{ tools, missing }`，只列当前全局策略放行的底层工具；`names` 或 `include_schema: true` 返回完整描述符（含 `inputSchema`），默认只返回 `{ name, description }` 索引。
- `api_call`：参数 `{ name, arguments }`，转入同一个 `dispatch` 按底层工具名再查一次全局能力门（Gate A），底层 handler 内部的逐项目权限门（Gate B）不变；拒绝调用网关工具自身以防递归。直接 `tools/call` 调底层工具名也仍然可用。

`tools/list` 恒只返回这两个网关工具，不提供全量视图。客户端经 Streamable HTTP 直连守护进程，工具过滤完全由守护进程内的全局能力门（Gate A）统一裁决，不存在桥进程与守护进程之间的版本漂移问题。

底层 48 个工具仍注册在 `tool_table()`（加上 2 个网关工具共 50 条），分 6 个大类：
- `env_ops`（7 个）：`env_list`、`env_get_default`、`env_create`、`env_update`、`env_delete`、`env_set_var`、`env_set_baseurl`
- `project_ops`（25 个）：
  - project（5 个）：`project_list`、`project_get`、`project_create`、`project_update`、`project_delete`
  - module（5 个）：`module_list`、`module_create`、`module_update`、`module_delete`、`module_move`
  - collection（5 个）：`collection_list`、`collection_create`、`collection_update`、`collection_delete`、`collection_move`
  - endpoint（9 个）：`endpoint_list`、`endpoint_get`、`endpoint_search`、`endpoint_history`、`endpoint_create`、`endpoint_update`、`endpoint_delete`、`endpoint_duplicate`、`endpoint_move`
  - spec（1 个）：`spec_upsert`
- `http_ops`（3 个）：`api_run_request`、`api_call_endpoint`、`api_run_collection`
- `variable_fill`（3 个）：`api_resolve_template`、`api_resolve_endpoint`、`api_validate_endpoint`
- `response_parse`（3 个）：`api_parse_response`、`api_diff_responses`、`api_extract_jsonpath`
- `dynamic_ops`（7 个）：`dynamic_var_list`、`dynamic_var_get`、`dynamic_var_create`、`dynamic_var_update`、`dynamic_var_delete`、`dynamic_var_resolve`、`dynamic_var_set_override`

`REQUIRED_CAPABILITY` 逐工具声明它需要的能力 `Capability`（`Read` / `Create` / `Update` / `Delete` / `Send`）；未登记的工具按未分类处理，直接拒绝。用户在设置里选的档位 `read_only` / `safe_write` / `full_access`（存在 `preferences.mcp.policy`）决定 `api_search` 能发现、`api_call` 与直调能执行哪些底层工具，`Send` 只有 `full_access` 才覆盖。

## 怎么跑

本 crate 不产出可执行文件，只提供 `simple_post_mcp` 库。Streamable HTTP 守护进程由 server / 桌面二进制的 `mcp` 子命令启动（也可由设置页「MCP 进程」卡片监管拉起）：

```bash
cargo run -- mcp                 # 桌面主程序：默认 127.0.0.1:4174
cargo run -p simple-post-server -- mcp --port=4174
```

`mcp` 子命令没有 `--transport` 参数；默认监听 `127.0.0.1:4174`，挂载路径 `/mcp`（同时响应 `/mcp/`）。持久化配置 `mcp.http_config` 决定端口、绑定地址、挂载路径与白名单（设置页「连接 → HTTP 服务配置」修改并重启生效）；把端口设为 `0` 才会让操作系统分配临时端口。进程存活探测与配置指纹由 `mcp.port` 记录辅助监管（见 [crates/simple-post-server/README.md](../simple-post-server/README.md)）。

AI 客户端通过 Streamable HTTP 直连守护进程，不安装任何本地桥二进制：

```json
{
  "mcpServers": {
    "simple-post": {
      "type": "http",
      "url": "http://127.0.0.1:4174/mcp"
    }
  }
}
```

主端口 `4173` 只服务 REST API 与 SPA，不提供 `/mcp`。回环且未开远程访问时默认免口令（有 Host/Origin 守卫）；开放远程访问时必须配 Bearer 口令，客户端在 `headers.Authorization: "Bearer <口令>"` 中携带。

### 运行单元测试
```bash
cargo test -p simple-post-mcp
```