-- Simple Post schema.
-- 由 `db/mod.rs::migrate` 在启动时执行一次。幂等：每个 `CREATE` 都是
-- `IF NOT EXISTS`，故在已迁移的库上重跑是无操作。外键被强制；ON DELETE CASCADE 让删
-- project / module / collection 很廉价（对根一次 DELETE 带走整棵子树）。
--
-- 迁移建表并插入**零行**。全新安装按设计是空的——测试 fixture 在 `#[cfg(test)]` 背后的
-- `fixtures.json`，不在这里。
--
-- 时间戳约定：每个 `*_at` 列都是 unix 毫秒整数（JS / TS `Date.now()` 的返回值），
-- 比 RFC-3339 字符串更易比较、排序与经 serde_json 传输。

CREATE TABLE IF NOT EXISTS projects (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT,
  color TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

-- 曾经住在这里的 `modules` / `collections` / `endpoints` 三张表已 gone，由下面的 `nodes` +
-- `endpoint_details` 取代。为什么要拆成两张表而不是一张，见那里的小节头。

CREATE TABLE IF NOT EXISTS environments (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  -- 创建时刻（unix 毫秒）。「默认环境」按它认定：一个项目里最早创建的那个环境是它的
  -- 默认环境，谁发请求时没点名环境就用它。
  --
  -- 这里曾有 `is_active` 一列，意思是「这个项目当前激活的环境」。它已被清除：当前环境
  -- 是每个客户端自己的实时状态（桌面窗口、网页标签各一份），落库会让 web 端多个人互相
  -- 踩——一个人切了环境，另一个人发请求就换了地址。
  created_at INTEGER NOT NULL DEFAULT 0,
  -- module_id -> { "url": "...", "rewrites": [ { "from": "...", "to": "..." } ] }。
  -- **base URL 唯一所在的一层。**
  --
  -- `url` 是模块地址；`rewrites` 是**有序的**路径前缀改写规则列表——按顺序匹配把端点
  -- **自己 URL** 的路径前缀从 `from` 换成 `to`，命中首条即停止，主机与查询串一概不动。
  -- `rewrites` 缺省或为空 = 没有改写。旧行的单个 `rewrite` 字段由反序列化提升成单元素列表。
  --
  -- 每个格子独立：某模块没有条目即它没有地址，且不会继承别的模块的。
  module_base_urls_json TEXT NOT NULL DEFAULT '{}',
  variables_json TEXT NOT NULL DEFAULT '{}',
  -- 被停用的变量名。停用的变量照样存、照样显示，但不参与替换。
  -- 独立一列而不是并进 variables_json：后者会改掉那一列的既有格式，
  -- 旧行读不回来，就成了要数据迁移的地带。
  disabled_variables_json TEXT NOT NULL DEFAULT '[]'
);
CREATE INDEX IF NOT EXISTS idx_envs_project ON environments(project_id);

CREATE TABLE IF NOT EXISTS agent_permissions (
  project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
  permission TEXT NOT NULL CHECK(permission IN ('read','read_call','full'))
);

-- 设置旋钮（超时 / 跟随重定向 / 响应体积上限）的现役容器是下面这张 `preferences` 表里的
-- `request_settings` **行**，见 `db::preferences::keys::REQUEST_SETTINGS`。
--
-- 这里曾有过一张同名的 `request_settings` **表**（单例行，`CHECK id=1`，三列即上述旋钮）。
-- 它从建立起就没有任何读者——界面与 MCP 侧读写的一直是 `preferences` 里的那一行，故那张表
-- 只是一处残留。它已被清除：`schema.sql` 里不再有它的 `CREATE`，`db::schema::migrate` 在
-- `SCHEMA_SQL` 之后无条件丢掉既有文件里的它。

-- 自由键值对袋子，用于渲染层的上次打开项目、UI 偏好、最近环境等。值经 JSON 编码，故
-- schema 不必预先知道具体有哪些键。
CREATE TABLE IF NOT EXISTS preferences (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

-- ===========================================================================
-- 资源树——modules / collections / endpoints 的合并体。
--
-- 每个树节点一行，由 `type` 区分。`parent_id` 是唯一的层级连接；`root_id` 把所属项目
-- 反范式化到每个节点上，故整棵树是一次走索引的读，而不是逐节点沿父链上溯。
--
-- 项目刻意**不**是节点。项目是隐式的根上下文——UI 恰好绑定一个激活项目——故 `root_id`
-- 保持单值，模块的父以 NULL 表达。
--
-- 纯增量，故 SCHEMA_VERSION 不需要 bump——见它在 db/mod.rs 里的文档注释。
-- ===========================================================================

CREATE TABLE IF NOT EXISTS nodes (
  id          TEXT PRIMARY KEY,
  -- 所属项目。级联，故删项目仍在单条 DELETE 里带走整棵树。
  root_id     TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  -- 模块为 NULL：其父是项目，而项目不是节点。自引用的 CASCADE 提供了旧三级外键链
  -- 给过的子树拆除。
  parent_id   TEXT REFERENCES nodes(id) ON DELETE CASCADE,
  type        TEXT NOT NULL CHECK(type IN ('module','collection','endpoint')),
  name        TEXT NOT NULL,
  description TEXT,
  -- 按父而非 (父, type) 划定作用域。同一个父下的子节点反正都是同一类型，故任何按显示序
  -- 读的东西行为都不变。
  sort_order  INTEGER NOT NULL,
  -- 模块与 collection 此前没有时间戳；放在这里不花代价，还让每条 CRUD 路径省掉一次
  -- 按类型分支。
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL,
  -- 这一层的默认 Header 与鉴权，以及它关掉的上级条目。继承链从这里读。
  --
  -- 前两列只对 module / collection 有意义：接口自己的那两份住在 `endpoint_details`
  -- （`headers_json` / `auth_json`），接口行的这两列恒为默认值。
  -- 后两列三种节点都用：`disabled_headers_json` 是它不应用的上级 Header id 列表，
  -- `auth_inherit_disabled` 为 1 表示它不应用继承来的鉴权。
  headers_json           TEXT NOT NULL DEFAULT '[]',
  auth_json              TEXT NOT NULL DEFAULT '{"kind":"none"}',
  disabled_headers_json  TEXT NOT NULL DEFAULT '[]',
  auth_inherit_disabled  INTEGER NOT NULL DEFAULT 0
);
-- 树的两个读取：「这个项目的整棵树」与「这个节点的子节点，按序」。
CREATE INDEX IF NOT EXISTS idx_nodes_root   ON nodes(root_id, sort_order);
CREATE INDEX IF NOT EXISTS idx_nodes_parent ON nodes(parent_id, sort_order);
CREATE INDEX IF NOT EXISTS idx_nodes_type   ON nodes(type, name);

-- endpoint 的配置，拆出来是因为这里没有一列对模块或 collection 有意义。折叠进 `nodes`
-- 会让每个模块和 collection 行带上一组永远为空的列，也会让搜索里的 `method = ?`
-- 过滤无物可分。
--
-- `node_id` 既是主键也是连接键。这里没有 name、sort_order 或时间戳：那些在 `nodes` 上
-- 只住一份。
CREATE TABLE IF NOT EXISTS endpoint_details (
  node_id                TEXT PRIMARY KEY REFERENCES nodes(id) ON DELETE CASCADE,
  method                 TEXT NOT NULL,
  -- 只有路径。host 在发送时取自环境的 moduleBaseUrls，故一个 endpoint 可改指向而无需重写。
  url                    TEXT NOT NULL,
  base_url_override      TEXT,
  params_json            TEXT NOT NULL DEFAULT '[]',
  -- URL 路径里的占位符（`/users/{id}` 的 `id`）与它们各自的值。与 `params_json` 分开：
  -- 查询参数进查询串，路径参数要替换进路径本身。
  -- 纯增量：`db::ADDED_COLUMNS` 会给既有库补上这一列，故不 bump `SCHEMA_VERSION`。
  path_params_json       TEXT NOT NULL DEFAULT '[]',
  headers_json           TEXT NOT NULL DEFAULT '[]',
  body_json              TEXT NOT NULL DEFAULT '{}',
  auth_json              TEXT NOT NULL DEFAULT '{}',
  docs                   TEXT,
  notes                  TEXT,
  tags_json              TEXT NOT NULL DEFAULT '[]',
  -- 请求脚本。端点的两段脚本住在这一行（与 body / headers 同级），collection 的住在
  -- `node_scripts` 表。放这里而不是 `nodes`：脚本对模块没有意义，而 `nodes` 同时装
  -- module / collection / endpoint。
  --
  -- NULL = 没有脚本。空串在链装配时同样视作「没有」。
  --
  -- 纯增量：`db::ADDED_COLUMNS` 会给既有库补上这两列，故不 bump `SCHEMA_VERSION`。
  pre_request_script     TEXT,
  test_script            TEXT,
  -- 该端点自己的 HTTPS 出站设置（客户端证书、自定义 CA、跳过校验）。存的是 JSON 编码的
  -- `domain::TlsSettings`。
  --
  -- NULL = 继承全局默认（`preferences` 的 `request_settings` 行里的 `tls`）。端点给了设置
  -- 就整体取代全局那份，故这一列非空即端点自带一整套 HTTPS 设置。
  --
  -- 纯增量：`db::ADDED_COLUMNS` 会给既有库补上这一列，故不 bump `SCHEMA_VERSION`。
  tls_json               TEXT,
  -- 端点会回什么：`domain::ResponseDefinition` 的 JSON 数组。这只是文档定义，不上线——
  -- 发送请求不读这一列，响应历史也不写这一列。
  --
  -- 空数组 = 这个接口没有响应定义，导出 OpenAPI 时才退回一个 `200: OK`。
  --
  -- 纯增量：`db::ADDED_COLUMNS` 会给既有库补上这一列，故不 bump `SCHEMA_VERSION`；
  -- 重建表会连带丢掉用户的项目与整棵树，而这一列有完全等价的默认值。
  responses_json         TEXT NOT NULL DEFAULT '[]',
  -- 这个端点用哪种传输发出去：`http` / `graphql` / `sse` / `websocket`。只有 `graphql`
  -- 会改请求组装（强制 POST + 由 query/variables 拼 JSON）；`http` 是其余一切的老路径。
  --
  -- 纯增量：`db::ADDED_COLUMNS` 会给既有库补上这一列，故不 bump `SCHEMA_VERSION`。
  protocol               TEXT NOT NULL DEFAULT 'http',
  -- `domain::GraphQlRequest` 的 JSON 编码（query / variables / operationName）。
  --
  -- NULL = 没有配置。与 `{}` 区分：`{}` 读回来是「有配置但三项都空」，校验会据此报
  -- 「query 为空」，而 NULL 只表示用户还没填过。
  --
  -- 纯增量：`db::ADDED_COLUMNS` 会给既有库补上这一列，故不 bump `SCHEMA_VERSION`。
  graphql_json           TEXT
);

-- collection 节点上的两段脚本。
--
-- 端点的脚本在 `endpoint_details` 里（那里只对 endpoint 存在一行），collection 塞不进去，
-- 故另起一张表。`node_id` 既是主键也是回到 `nodes` 的连接键，级联删除：删掉一个
-- collection，它的脚本随之消失。
--
-- 纯增量新表：`CREATE TABLE IF NOT EXISTS` 已覆盖既有库，不需要 `ADDED_COLUMNS` 条目，
-- 也不 bump `SCHEMA_VERSION`。
CREATE TABLE IF NOT EXISTS node_scripts (
  node_id            TEXT PRIMARY KEY REFERENCES nodes(id) ON DELETE CASCADE,
  pre_request_script TEXT,
  test_script        TEXT
);

-- 只有 collection 能带脚本。
--
-- `db::node_scripts::set` 已经查过一次节点类型，这是第二道防线：MCP 工具与将来的调用者
-- 都可能绕过应用层，故把规则也放进库里。
--
-- 刻意**不**在此覆盖的：脚本内容本身。空串与 NULL 都表示「没有脚本」，由应用层归一。
DROP TRIGGER IF EXISTS trg_node_scripts_collection_only;

CREATE TRIGGER trg_node_scripts_collection_only
BEFORE INSERT ON node_scripts
WHEN (SELECT type FROM nodes WHERE id = NEW.node_id) IS NOT 'collection'
BEGIN
  SELECT RAISE(ABORT, 'node_scripts: only collections carry scripts');
END;

-- 一条已持久化的 HTTP 响应，按 endpoint 保留，好让响应历史条带挺过重启。
--
-- `endpoint_id` 级联，而 `nodes.parent_id` / `nodes.root_id` 又依次级联，故删掉一个
-- endpoint——或一路向上的任一祖先，直到项目——会在同一条 DELETE 里带走它的历史。
-- 刻意没有应用层的清理逻辑需要去记：外键就是契约。
--
-- 列表视图渲染的一切（`status`、`created_at`、`method`、`url`、`duration_ms`）都是真实
-- 列而非 JSON blob 里的字段，因为条带正是按它们排序与过滤的。`body` 在写入时被裁到
-- `domain::RESPONSE_HISTORY_MAX_BODY_BYTES`，`body_truncated` 记录发生过这件事，好让阅读器
-- 能说出来，而不是把半个文档当整个静默显示。
CREATE TABLE IF NOT EXISTS response_history (
  id              TEXT PRIMARY KEY,
  endpoint_id     TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
  status          INTEGER NOT NULL,
  status_text     TEXT NOT NULL DEFAULT '',
  duration_ms     INTEGER NOT NULL DEFAULT 0,
  size_bytes      INTEGER NOT NULL DEFAULT 0,
  content_type    TEXT NOT NULL DEFAULT '',
  -- 是 key → value 而非有序对：响应到达此处时早已在 `src/lib/http.ts` 里过了
  -- `tuplesToRecord`，故渲染层持有的是 map，而 map 才是无需凭空发明一个 SQLite 无法还原
  -- 的顺序就能往返的东西。
  headers_json    TEXT NOT NULL DEFAULT '{}',
  body            TEXT NOT NULL DEFAULT '',
  -- 响应体的二进制形态：原始字节的 base64。响应字节不是合法 UTF-8 时才有它（图片、
  -- 压缩包、PDF…），此时 `body` 是空串。分列两栏：宽松解码过的文本对二进制没有价值，
  -- 存下来只是浪费空间（每个非法字节会展开成三个字节的 U+FFFD）。
  --
  -- 纯增量：`db::ADDED_COLUMNS` 会给既有库补上这一列，故不 bump `SCHEMA_VERSION`。
  body_base64    TEXT,
  body_json       TEXT,
  error           TEXT,
  method          TEXT,
  url             TEXT,
  body_truncated  INTEGER NOT NULL DEFAULT 0,
  created_at      INTEGER NOT NULL,
  -- 用户收藏了这一行。收藏的行不参与保留条数的裁剪（见 `db::response_history` 的
  -- `trim_to_cap`），故它由用户自己决定留多久。
  --
  -- 纯增量：`db::ADDED_COLUMNS` 会给既有库补上这一列，故不 bump `SCHEMA_VERSION`。
  is_favorite     INTEGER NOT NULL DEFAULT 0,
  -- 那次发送出去的请求（URL / header / body），JSON 编码。写这一列之前就有的行没有它，
  -- 故可以为 NULL。存的是**解析之后**的那一份：线上真正发出去的地址与头。
  request_json    TEXT
);
-- 这张表唯一的读取：历史条带问的是**一个** endpoint 的行，而这也是渲染层唯一发出的查询。
--
-- `rowid` 刻意**不**进索引，尽管 ORDER BY 用它决胜——SQLite 在索引定义里拒绝 `rowid`
--（"no such column: rowid"），绕开它也没有收益。它留下的排序每 endpoint 最多跑十行，
-- 因为让这张表保持那么小的是 `db::response_history::append`。
CREATE INDEX IF NOT EXISTS idx_response_history_endpoint
  ON response_history(endpoint_id, created_at DESC);

-- 刻意 DROP 而非留着。`CREATE INDEX IF NOT EXISTS` 无法移除任何东西，否则由曾经持有这个
-- 项目范围索引的构建写下的库会永远留着它。删索引不是 schema 版本事件：没有行被碰到，
-- `user_version` 不动，`ensure_current_schema` 也不参与。
DROP INDEX IF EXISTS idx_response_history_root;

-- ---------------------------------------------------------------------------
-- oauth2_tokens —— 换来的 access token 落在这里，让「按需刷新」跨进程成立
-- ---------------------------------------------------------------------------
--
-- 主键刻意是配置的哈希（`oauth2::auth_key`）而不是 `endpoint_id`：token 属于**这份
-- OAuth2 配置**，不属于某个端点。两个端点填同一份配置共用一个 token；改了
-- token URL / scope / client secret 则哈希变、拿不到旧 token，于是不会把一个 scope
-- 不同的旧 token 发给新的服务端——按 endpoint_id 存就会踩这个坑。
--
-- 表里**只有** token 本身。取 token 所需的凭据在 `endpoint_details.auth_json` 里，
-- 这里不复制一份，故也不存在两处凭据漂移的可能。
--
-- 纯增量新表：不 bump `SCHEMA_VERSION`（理由同上面 `response_history` 一段），
-- 既有库在下次 `db::migrate` 白得它。
CREATE TABLE IF NOT EXISTS oauth2_tokens (
  auth_key       TEXT PRIMARY KEY,
  access_token   TEXT NOT NULL,
  refresh_token  TEXT,
  -- RFC 6749 §7.1 的 `token_type`，多数 IdP 回 `Bearer`，少数回 `MAC`。写进表里
  -- 是因为刷新响应**可能**不重复它，届时仍要用旧值拼 `Authorization`。
  token_type     TEXT NOT NULL DEFAULT 'Bearer',
  scope          TEXT,
  -- Unix 秒。NULL = 不知道何时过期（IdP 没给 `expires_in`），此时一直视为有效，
  -- 只能由 UI 的「重新获取」替换。
  expires_at     INTEGER,
  obtained_at    INTEGER NOT NULL
);

-- ---------------------------------------------------------------------------
-- dynamic_variables —— 一条动态变量的定义
-- ---------------------------------------------------------------------------
--
-- 一条声明：变量名 → 数据源 → 抽取规则 → 缓存时长。消费端点的请求体里写 `{{sns}}`，
-- 发送时程序按本表取数、抽取并替换。
--
-- 作用域是**项目**：一条定义挂在一个项目里，变量名在**项目内**唯一（下面那条唯一索引）。
-- 不同项目可以有同名变量而互不覆盖——基线项目与各个客户分发项目各自取自己的那份数据，
-- 正因为它们的名字一样、取值不同。
--
-- `project_id` 可空：迁移遗留的定义在归位之前是「未归属」，等用户认领后才落定。空值
-- 不参与项目内的名字唯一性之外的那一层（见下面那条 `IS NULL` 的部分索引）。
--
-- 数据源二选一：`source_endpoint_id` 引用树里的一个端点（复用那个端点自己的 base URL、
-- 鉴权与前置脚本），`source_inline_json` 是一份内联请求。两个都为空即「没有数据源」，
-- 解析时报 `source_error`。
--
-- `source_endpoint_id` 用 `ON DELETE SET NULL` 而不是 `CASCADE`：数据源端点被删掉时，
-- 定义本身要留下来并标成「数据源已删除」，而不是跟着消失——用户删错一个端点不该连带
-- 丢掉一份定义。
--
-- 取数用的环境有两种形态：`source_environment_id` 有名就是**指定**的那个环境；为空就是
-- **继承**——用调用方此刻选中的环境（它不属于数据源接口所属项目时，回落到那个项目的默认
-- 环境）。故消费方换了环境，同一个 `{{name}}` 取到的值可以不同。
CREATE TABLE IF NOT EXISTS dynamic_variables (
  id                 TEXT PRIMARY KEY,
  -- 归属项目。定义挂在项目里，故不同项目可以有同名变量而互不覆盖。
  -- 可空 = 未归属：迁移遗留的定义在归位之前没有项目。
  project_id         TEXT REFERENCES projects(id) ON DELETE CASCADE,
  name               TEXT NOT NULL,
  description        TEXT,
  -- 数据源：引用树里的一个端点，或内联一份请求。两者二选一。
  source_endpoint_id TEXT REFERENCES nodes(id) ON DELETE SET NULL,
  source_inline_json TEXT,
  -- 取数用的环境。为空 = 继承调用方此刻选中的环境。
  source_environment_id TEXT REFERENCES environments(id) ON DELETE SET NULL,
  -- JSONPath 表达式。`$` 表示整段响应。
  extract_path       TEXT NOT NULL DEFAULT '$',
  -- 处理脚本。抽取之后跑，用来做 JSONPath 表达不了的加工（取值、拼接、算账）。
  -- 为空 = 不跑脚本，抽取结果就是最终值。
  transform_script   TEXT,
  -- 值的序列化形态：`auto` / `json` / `text`。
  value_mode         TEXT NOT NULL DEFAULT 'auto',
  -- 缓存有效期（秒）。
  ttl_seconds        INTEGER NOT NULL DEFAULT 60,
  -- 取数失败时是否允许用已过期的缓存值。默认不用。
  stale_fallback     INTEGER NOT NULL DEFAULT 0,
  enabled            INTEGER NOT NULL DEFAULT 1,
  sort_order         INTEGER NOT NULL DEFAULT 0,
  created_at         INTEGER NOT NULL,
  updated_at         INTEGER NOT NULL
);
-- 变量名在**项目内**唯一：冲突要在写入处报错，而不是静默覆盖另一条定义。
--
-- 两条索引分别管两种行：有项目归属的按 (项目, 名字) 唯一，未归属的按名字唯一。
-- `project_id` 可空，故 SQLite 的多列唯一索引认不出 NULL——它把多行 NULL 视为互不相同，
-- 未归属的行得另有一条索引管着。
CREATE UNIQUE INDEX IF NOT EXISTS idx_dynamic_vars_project_name
  ON dynamic_variables(project_id, name) WHERE project_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_dynamic_vars_orphan_name
  ON dynamic_variables(name) WHERE project_id IS NULL;

-- ---------------------------------------------------------------------------
-- dynamic_variable_cache —— 动态变量的当前值
-- ---------------------------------------------------------------------------
--
-- 一行 = 一个（定义 × 取数环境）。`environment_id` 为空串表示「没有环境」。
--
-- 取数环境按（定义 × **实际生效**的环境）分开：指定模式的那个环境，或继承模式下调用方
-- 此刻选中的那个（含回落后的默认环境）。定义点名了环境时，调用方换环境不改这个键；两个
-- 调用方各自选中的环境回落到同一个默认环境时，也是同一个键。继承模式切环境一定换一个键，
-- 不会读到上一个环境的值；而定义改了环境之后，旧环境上取到的那份值留在原处，用户改回去
-- 时那份值还在。
--
-- 存放位置是 SQLite 而不是进程内存：桌面端、`serve-web`、MCP 守护进程是三个独立进程，
-- 各自的内存缓存互不可见；持久化之后三者读写同一份缓存。
--
-- 表里不记 `value_mode`：值的序列化形态由定义决定，与缓存无关，故改 `value_mode`
-- 不必让缓存失效。
--
-- `is_override = 1` 表示这个值是用户手动改的，不是自动取回来的。覆盖值带自己的过期
-- 时间；`override_expires_at` 为 NULL 表示「一直有效，直到手动清除」。
CREATE TABLE IF NOT EXISTS dynamic_variable_cache (
  definition_id       TEXT NOT NULL REFERENCES dynamic_variables(id) ON DELETE CASCADE,
  environment_id      TEXT NOT NULL DEFAULT '',
  value_json          TEXT,
  fetched_at          INTEGER NOT NULL,
  expires_at          INTEGER NOT NULL,
  is_override         INTEGER NOT NULL DEFAULT 0,
  override_expires_at INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_dynamic_cache_key
  ON dynamic_variable_cache(definition_id, environment_id);

-- 父子矩阵的第二道防线。
--
-- `db::nodes` 用 `ResourceNodeType::may_under` 检查每一次写入，但 MCP 工具是本项目主要的
-- 外部写路径，绕过 `db::nodes` 的将来调用者否则可以自由搭出一棵没有读者走得动的树。
-- 三表布局是从外键拿到整个矩阵的——`endpoints.collection_id REFERENCES collections(id)`
-- 是其中之一——而单一多态 `parent_id` 表达不了：SQLite 的 CHECK 约束读不到别的行，
-- 自引用的外键也说不清哪些类型能坐在哪些类型之下。
--
-- 这两个触发器在每次 `migrate` 时 DROP 再建，而不是 `IF NOT EXISTS`。触发器体是契约的
-- 一部分，而 `IF NOT EXISTS` 会把第一个碰到某个 `store.db` 的构建写下的东西永久冻结：
-- 为让 endpoint 能坐在模块下而放宽矩阵，会让每个既有库继续执行应用层已不再认同的旧规则。
-- 改为 bump `SCHEMA_VERSION` 则会把那些库直接删掉，而为了放宽一个谓词丢掉用户的树
-- 不是值得做的交易。
--
-- 刻意**不**在此覆盖的：`root_id` 与父的一致性。`move_many` 会为整棵子树重新推导它，
-- 而子树是一次改写一行的——故父子在事务中途短暂不一致是合法的，约束恰好在最需要它的
-- 时刻必须被撤下。创建时由 `db::nodes::validate_placement` 检查，此后归 `move_many` 管。
DROP TRIGGER IF EXISTS trg_nodes_parent_matrix_insert;
DROP TRIGGER IF EXISTS trg_nodes_parent_matrix_update;

CREATE TRIGGER trg_nodes_parent_matrix_insert
BEFORE INSERT ON nodes
BEGIN
  -- 模块的父是项目，而项目不是节点。
  SELECT RAISE(ABORT, 'nodes: a module has no node parent')
  WHERE NEW.type = 'module' AND NEW.parent_id IS NOT NULL;

  SELECT RAISE(ABORT, 'nodes: parent type does not accept this child type')
  WHERE NEW.parent_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM nodes p
    WHERE p.id = NEW.parent_id
      AND (
        (NEW.type = 'collection' AND p.type IN ('module', 'collection'))
        OR (NEW.type = 'endpoint'   AND p.type IN ('module', 'collection'))
      )
  );
END;

CREATE TRIGGER trg_nodes_parent_matrix_update
BEFORE UPDATE OF parent_id ON nodes
-- NULL 表示「提升到项目顶层」，那只对模块合法——由第一条子句处理。其余类型都需要一个父，
-- 而下面的 NOT EXISTS 也把隐式外键的「父不存在」情形变成了中止。
WHEN NEW.parent_id IS NOT NULL
BEGIN
  SELECT RAISE(ABORT, 'nodes: parent type does not accept this child type')
  WHERE NOT EXISTS (
    SELECT 1 FROM nodes p
    WHERE p.id = NEW.parent_id
      AND (
        (NEW.type = 'collection' AND p.type IN ('module', 'collection'))
        OR (NEW.type = 'endpoint'   AND p.type IN ('module', 'collection'))
      )
  );
END;

-- schema 版本标记，在发出任何连接之前由 `db::ensure_current_schema` 读回。须与
-- `db::SCHEMA_VERSION` 保持同步——那里的不一致由 `schema_version_matches_the_constant`
-- 抓住。
--
-- 版本历史：
--   0  版本号之前（原 modules/collections/endpoints 三表布局）。当前构建没有到它的迁移
--      路径，会被拒绝打开（原文件保留）。
--   2  `nodes` / `endpoint_details` 以增量方式加入，故更旧的 v2 文件在下次
--      `CREATE TABLE IF NOT EXISTS` 时白得它们，不需要自己的版本。
--   3  当前。没有任何一列改动——改动的是 `endpoint_details.auth_json` **装的东西**。它存
--      序列化的 `domain::AuthConfig`，而撤掉 `type` → `kind` 的 serde rename（以及
--      `in` → `inLocation`）意味着 v2 的行不再反序列化得出：`kind` 是必填字段，故连 `'{}'`
--      默认值都失败。是不可读而非陈旧，故 bump 版本而不是在读者侧加兼容层。
--
-- `response_history` 加入后**仍是**版本 3：新表是最纯粹的增量改动——上面每个 `CREATE`
-- 都是 `IF NOT EXISTS`，故既有库在下次 `db::migrate` 白得它，既不需要 `ADDED_COLUMNS`
-- 条目（那份列表是给「给已存在的表加列」用的）也不需要 bump 版本。
--
-- `oauth2_tokens` 同理：新表，无新列，故仍是版本 3。
--
-- `environments.disabled_variables_json` 同理：新列，经 `db::ADDED_COLUMNS` 到达，
-- 旧行读回来是空集合（= 全部启用），故仍是版本 3。
--
-- 请求脚本加入后**仍是**版本 3：`endpoint_details` 的两列是可空新列（经
-- `db::ADDED_COLUMNS` 到达），`node_scripts` 是新表（`IF NOT EXISTS` 已覆盖）。
-- 升版要为每个用户备份并执行一步迁移，而脚本功能不值得这个代价。
--
-- `dynamic_variables` 与 `dynamic_variable_cache` 同理：两张都是新表，故仍是版本 3。
--
-- 动态变量的作用域是项目：`dynamic_variables` 带 `project_id` 一列，取数用的环境由
-- `source_environment_id` 一列点名。数据源端点的地址不住在这两张表里——它住在
-- `environments.module_base_urls_json` 的 (环境 × 模块) 那一格里，那一格有两个字段：
-- 后端 api 地址与实际访问地址。
--
-- 残留的 `request_settings` **表**被清掉后**仍是**版本 3。那张表（单例行，`CHECK id=1`，
-- 三列即超时 / 跟随重定向 / 响应体积上限）从建立起就没有任何读者：设置旋钮的现役容器是
-- `preferences` 表里的 `request_settings` **行**（`db::preferences::keys::REQUEST_SETTINGS`），
-- 界面与 MCP 侧读写的都是那一行。删掉一张没有读者的表不改变任何一行的可读性，故不需要
-- 版本事件；而升版要为每个用户多留一份备份——为清一张空表不值得。既有文件里的它由
-- `db::schema::migrate` 在 `SCHEMA_SQL` 之后丢掉。
-- 版本 4：地址层是「环境 → 模块 → (url, proxy)」——每一格一个模块，格里两个字段是
-- 后端 api 地址与实际访问地址。`environments.module_base_urls_json` 的形状是
-- `模块 id → { url, proxy }`。
--
-- 版本 5：「当前环境」不再是落库的状态。`environments.is_active` 与
-- `endpoint_details.environment_id` 两列被清除——当前环境是每个客户端自己的实时状态
-- （桌面窗口、网页标签各一份），落库会让 web 端多个人互相踩。取而代之的是
-- `environments.created_at`：一个项目里**最早创建**的那个环境是它的默认环境，谁发请求
-- 时没点名环境就用它。
--
-- 格子里的第二个字段从 `proxy` 换成 `rewrite`、再换成有序的 `rewrites` 列表，都是**列内
-- JSON 的字段名**更换，故版本号不动；旧行的单个 `rewrite` 由 `ModuleBaseUrl` 的反序列化
-- 提升成单元素 `rewrites`，不删库。
-- 旧行里的 `proxy` 值读不出来：serde 忽略不认识的键，而 `proxy` 表达的是「整段地址换成
-- 网关地址」，它无法映射成路径前缀改写，故这一版不再支持代理地址。
--
-- `nodes` 的四列（这一层的默认 Header / 鉴权，以及它关掉的上级条目）同样是纯增量：
-- 四项都带默认值，经 `db::ADDED_COLUMNS` 到达，旧行读回来是「没有任何默认值、也没停用任何
-- 上级条目」，故仍是版本 5。
--
-- 升版流程：改 `db::SCHEMA_VERSION` 与这里的 `PRAGMA user_version`，同时在
-- `db::migrations::MIGRATIONS` 追加一步（`version` 等于新版本号，`up` 完成形状改动）。
-- `db::migrations::ensure_current_schema` 先用 `VACUUM INTO` 把库备份到
-- `<data_dir>/backups/`（只留最近 3 份），再按版本号顺序在 `BEGIN IMMEDIATE` 里执行缺的
-- 步骤；任何一版没有对应步骤就拒绝打开，原文件不动。
PRAGMA user_version = 5;