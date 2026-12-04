<div align="center">

<img src="public/favicon.svg" width="64" alt="Simple Post 图标" />

# Simple Post

**本地优先的桌面 API 调试工具，同时是一个 MCP Server**

Claude Desktop、Cursor、Cline 等 AI 客户端可以直接读取并改写这里的接口定义，读到的就是用户正在维护的那份数据。

[![版本](https://img.shields.io/badge/version-v0.1.47-6366f1?style=flat-square)](https://github.com/Nnyjk/simple-post/releases)
[![CI](https://github.com/Nnyjk/simple-post/actions/workflows/ci.yml/badge.svg)](https://github.com/Nnyjk/simple-post/actions/workflows/ci.yml)
[![平台](https://img.shields.io/badge/platform-Windows%2010%2F11-0078D4?style=flat-square)](#)
[![MCP 工具](https://img.shields.io/badge/MCP-48%20tools-8A2BE2?style=flat-square)](#mcp-server)
[![许可](https://img.shields.io/badge/license-MIT-green?style=flat-square)](LICENSE)

</div>

---

<div align="center">

<img src="docs/screenshots/workspace-request-response-dark.png" width="960" alt="工作区：左侧接口树，中间请求编辑器，下方响应视图" />

<sub>工作区：左侧是接口树，中间是请求编辑器，下方是响应区。响应区分左右两栏，左栏是这一次实际发出去的请求，右栏是收回来的响应。</sub>

</div>

## 这是什么

Simple Post 是一个 Windows 10/11 上的桌面 API 调试工具。接口树、请求构造与响应查看都在同一个应用里完成，业务数据保存在本机的 SQLite 文件中，不依赖任何 SaaS 后端。

它与其它 API 客户端的主要差别是内置了一个 MCP Server。外部 AI 客户端通过 48 个 MCP 工具读取并修改接口定义、环境变量与模块地址，也可以直接发起请求。AI 读到的就是用户正在维护的那份数据。

## 界面

<table>
<tr>
<td width="50%"><img src="docs/screenshots/request-body-json-schema-dark.png" alt="请求体编辑器：左边载荷，右边 Schema" /><br /><sub><b>请求体</b>：左栏是这一次发出的载荷，右栏是文档里的参数定义。</sub></td>
<td width="50%"><img src="docs/screenshots/mcp-connection-settings-dark.png" alt="设置里的连接页：MCP 进程状态与接入配置" /><br /><sub><b>连接</b>：MCP 进程的运行状态、已注册工具数量与接入配置。</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/screenshots/request-body-form-data-light.png" alt="请求体编辑器：form-data 的分片表" /><br /><sub><b>请求体形态</b>：七种形态各有自己的编辑器，form-data 的分片可以在文本与文件之间切换。</sub></td>
<td width="50%"><img src="docs/screenshots/response-image-light.png" alt="响应区：图片响应给出预览与下载" /><br /><sub><b>响应</b>：JSON 走 Pretty，文本走文本，图片给预览，二进制给下载卡片。</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/screenshots/dynamic-variables-panel-dark.png" alt="动态变量面板：项目内定义、数据源与当前值" /><br /><sub><b>动态变量</b>：定义挂在项目里，变量名在项目内唯一。</sub></td>
<td width="50%"><img src="docs/screenshots/command-palette-dark.png" alt="命令面板：跨项目搜索接口" /><br /><sub><b>命令面板</b>：<code>Ctrl+K</code> 打开，跨项目、模块、集合、接口搜索。</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/screenshots/interchange-import-preview-light.png" alt="导入 OpenAPI 文档的预览对话框" /><br /><sub><b>导入</b>：先预览将要写入的树，再逐项勾选。</sub></td>
<td width="50%"><img src="docs/screenshots/request-settings-light.png" alt="设置里的请求行为" /><br /><sub><b>请求设置</b>：超时、跟随重定向、最大响应体积与 HTTPS 出站的全局默认。</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/screenshots/response-request-details-dark.png" alt="响应区左栏：这一次实际发出去的请求详情" /><br /><sub><b>请求详情</b>：左栏画的是线上真正发出去的那一份，含传输层补齐的请求头。</sub></td>
<td width="50%"><img src="docs/screenshots/workspace-request-response-light.png" alt="工作区：响应区左右两栏" /><br /><sub><b>响应区</b>：左右两栏回答同一次调用的两面：服务端收到什么、回了什么。</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/screenshots/tls-endpoint-panel-light.png" alt="端点编辑器的证书页签" /><br /><sub><b>证书</b>：端点自己那份 HTTPS 出站设置，给了自己那份就整体顶掉全局默认。</sub></td>
<td width="50%"><img src="docs/screenshots/tls-settings-outbound-dark.png" alt="设置里的 HTTPS 出站" /><br /><sub><b>HTTPS 出站</b>：跳过校验、自定义 CA、客户端证书与私钥。</sub></td>
</tr>
</table>

## MCP Server

48 个 MCP 工具，覆盖项目、模块、集合、接口、模块地址、环境变量、动态变量与请求解析：列项目、搜接口、查变量、发起调用，也能创建与改写接口定义。

- `spec_upsert` 收一份声明式规格，在一个事务里写入模块、集合路径、环境与端点；与 REST `POST /api/spec/upsert` 是同一份规格。
- `collection_create` 与 `endpoint_create` 接受 `collection_path`，路径上缺的集合逐级建出来，已有的同名集合直接复用。
- 所有 `*_create` 接受 `if_exists`（`reuse` / `error` / `duplicate`，默认 `reuse`），重复调用不会造出第二份。
- 写工具的响应带 `missing`：没有值的模块地址、环境里缺失的变量都会点名。
- 请求与响应各带一份固定参考信息：请求侧 `body.schema`，响应侧 `responses`（状态码、说明、media type、正文 JSON Schema 与示例）。响应定义不参与发送，只用于文档与 OpenAPI 导出。

写操作要同时通过两道检查，缺一即拒：

- **全局能力策略**：`read_only` / `safe_write` / `full_access` 决定可见的工具集合；`Send`（发起出站请求）只在 `full_access` 可见。
- **项目权限**：按项目在 `permissions` 表里授权，默认 `ReadCall`，没有分类的工具按最严格的一档处理。

两道检查取更严格的一项。默认策略是 `read_only`，AI 写入默认关闭。MCP 只能发 HTTP 与 GraphQL，SSE / WebSocket 端点会被拒绝。

## 导入与导出

| 方向 | 格式 | 说明 |
| --- | --- | --- |
| 导入 | Postman v2.1 集合 | 文件夹变成集合，条目变成接口，条目上的 `event[]` 落成对应接口或集合的脚本。 |
| 导入 | OpenAPI 3.0 文档 | 按 `tags[0]` 分成集合，路径变成接口；没有 tag 的接口归进以文档名命名的集合。 |
| 导出 | OpenAPI 3.0 文档 | 按勾选的集合与接口生成文档，可选 JSON 或 YAML。 |
| 导出 | 接口文档 HTML | 按勾选的接口生成自包含的只读快照：无脚本、无外链；请求参数、鉴权与环境变量的取值一律不写进文档（响应示例原样保留）。发出去之后再改工作区也不影响它。 |

导入与导出都是先预览、逐项勾选，再写入。

## 快速开始

需要 Node.js 20–22 与 Rust 1.87 及以上。

```bash
npm install
npm run dev            # Vite 开发服务器 → http://127.0.0.1:5173
npm run dev:split      # 同时启动 Vite 与 serve-web（4173），前后端联调用这个
npm run check          # Prettier → ESLint → tsc → 单测 → OpenAPI lint → cargo fmt → clippy
```

Rust 侧：`cargo build --release`（桌面应用与全部子命令）、`cargo build --release -p simple-post-server`（仅无头服务）、`cargo test --workspace`（全部测试）。提交前跑 `npm run check`，加跑 `cargo test --workspace` 覆盖 Rust 测试。

桌面应用用 `npm run tauri:dev` 开发运行，用 `npm run tauri:build` 产出 NSIS / dmg / deb 安装包。

### 安装发布包

| 平台 | 安装包 | 装到哪里 |
| --- | --- | --- |
| Windows | `simple-post_<版本>_x64-setup.exe` | `%LOCALAPPDATA%\simple-post` |
| Ubuntu | `simple-post_<版本>_amd64.deb` / `simple-post_<版本>_amd64.AppImage` | 由 dpkg 或 AppImage 自身决定 |
| macOS | `.dmg`，拖 `simple-post.app` 进 Applications | `/Applications` |

Windows 的卸载项与开始菜单快捷方式用 `simple-post`，安装路径不带空格。从旧名字装过来的机器要手动卸载一次旧版（`%LOCALAPPDATA%\Simple Post`），安装器不会代你迁移。

MCP 桥接二进制 `simple-post-mcp` 只以编译产物发布，Releases 只有桌面安装包，crates.io 上也没有：

```bash
cargo install --path crates/simple-post-mcp
```

容器：

```bash
docker pull ghcr.io/nnyjk/simple-post:0.1
docker run -d --name simple-post -p 4173:4173 \
  -e SIMPLE_POST_WEB_PASSWORD=换成一句长随机口令 \
  -v simple-post-data:/data \
  ghcr.io/nnyjk/simple-post:0.1
```

浏览器打开 `http://localhost:4173/`；设了口令时第一次用 `http://localhost:4173/?token=<口令>` 打开，页面把口令存进 localStorage，之后直接访问根路径。

MCP 的端点是守护进程自己的监听端口，主端口上不提供 MCP。设置面板「连接 → 接入配置」会生成可直接粘贴的片段：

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

客户端无需安装任何东西。要让端口固定下来，在「连接 → HTTP 服务配置」把「端口」填成具体数字（例如 4174），保存后重启「MCP 进程」。

## 部署

| 形态 | 适用场景 | 启动方式 |
| --- | --- | --- |
| Docker Compose | 单台机器，最常见 | `docker compose --project-directory . -f docker/docker-compose.yml up -d` |
| Swarm 栈（命令行） | 多节点集群 | `docker stack deploy -c docker/docker-swarm.yml simple-post` |
| Swarm 栈（Portainer） | 图形界面管理集群 | Portainer → Stacks → Add stack，用 `docker/docker-portainer.yml` |
| 无头 Web（不用容器） | 已有 Rust 环境 | `simple-post-server serve-web --bind 0.0.0.0 --port 4173` |

`--project-directory .` 不能省：compose 文件在 `docker/` 下，不带它时 Compose 把 `docker/` 当成项目目录，项目名从 `simple-post` 变成 `docker`，数据卷跟着改名。

镜像 `ghcr.io/nnyjk/simple-post` 只提供 linux/amd64，每个 `v*` 标签发布一次。标签：`0.1`（跟随 0.1.x 最新构建）、`latest`（最新正式版）、与 git tag 同名的版本标签。镜像里只有 `simple-post-server`、单页应用（`/app/spa`）与数据目录（`/data`）。

### Docker Compose

```bash
cp .env.example .env        # 至少把 SP_WEB_PASSWORD 改成一句长随机口令
docker compose --project-directory . -f docker/docker-compose.yml up -d
docker compose --project-directory . -f docker/docker-compose.yml ps        # STATUS 应为 running / healthy
curl http://localhost:4173/api/healthz
```

镜像来源二选一：`.env` 里写 `SP_IMAGE=ghcr.io/nnyjk/simple-post:0.1`；或本地构建 `docker build -f docker/Dockerfile -t simple-post:local .`，`SP_IMAGE` 留空。

配置项：

| `.env` 里的名字 | 程序读的名字 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `SP_WEB_PASSWORD` | `SIMPLE_POST_WEB_PASSWORD` | 空 | `/api/*` 与 MCP 端口的 Bearer 口令。不设置即完全不鉴权。 |
| `SP_WEB_BIND` | 无 | `4173` | 宿主机映射的端口，容器内固定 4173。 |
| `SP_IMAGE` | 无 | `simple-post:local` | 镜像名与标签。 |
| `SP_RUST_LOG` | `RUST_LOG` | `info` | tracing 的日志过滤级别。 |
| `SP_UPDATE_COMMAND` | `SIMPLE_POST_UPDATE_COMMAND` | 空 | 更新对话框「立即执行更新」执行的命令；要与 `SP_WEB_PASSWORD` 同时成立才生效。由容器内 bash 执行，只能用 bash 与 coreutils 的能力。 |
| `SP_PUBLIC_BASE_PATH` | `SIMPLE_POST_PUBLIC_BASE_PATH` | 空 | 反向代理前缀，必须以 `/` 开头。 |
| 无 | `SIMPLE_POST_BLOCK_PRIVATE_NET` | `0` | 置 `1` 后 `/api/http/send`、`/api/http/stream`、`/api/ws/sessions` 拒绝回环、私网、链路本地（含云厂商 metadata）与 CGNAT 地址。没有 `SP_*` 别名，要在 compose 的 `environment` 里直接写。 |

`SP_PUBLIC_BASE_PATH` 在两个 compose 文件里默认注释，只写进 `.env` 不生效，要自己打开那两行。

日常运维：

| 动作 | 命令 |
| --- | --- |
| 看日志 | `docker compose --project-directory . -f docker/docker-compose.yml logs -f simple-post` |
| 重启服务 | `docker compose --project-directory . -f docker/docker-compose.yml restart simple-post` |
| 停止并保留数据卷 | `docker compose --project-directory . -f docker/docker-compose.yml down` |
| 停止并删除数据卷 | `docker compose --project-directory . -f docker/docker-compose.yml down -v`（数据一并删除） |
| 升级 | 改 `.env` 里的 `SP_IMAGE` 版本号，再 `docker compose --project-directory . -f docker/docker-compose.yml pull && … up -d`。数据在卷里。 |

备份与恢复（WAL 模式，先停服再打包卷）：

```bash
docker compose --project-directory . -f docker/docker-compose.yml stop
docker run --rm -v simple-post_simple-post-data:/data -v "$PWD":/backup alpine \
  tar czf /backup/simple-post-data-$(date +%F).tar.gz -C /data .
docker compose --project-directory . -f docker/docker-compose.yml start
```

```bash
docker compose --project-directory . -f docker/docker-compose.yml down
docker run --rm -v simple-post_simple-post-data:/data -v "$PWD":/backup alpine \
  sh -c "rm -rf /data/* && tar xzf /backup/simple-post-data-YYYY-MM-DD.tar.gz -C /data && chown -R 10001:10001 /data"
docker compose --project-directory . -f docker/docker-compose.yml up -d
```

卷的实际名字是 `<项目名>_simple-post-data`（Swarm 栈是 `<栈名>_simple-post-data`），先用 `docker volume ls` 确认。压缩包里是 `store.db`（含 `-wal` / `-shm`）、`mcp.port` 与 `logs/`。

发布 MCP 端口：应用里把「端口」填 4174、「监听地址」填 `0.0.0.0`，按需打开「允许远程访问」并填 Host 白名单；在 `docker/docker-compose.yml` 取消注释 `target: 4174` 的端口映射；再 `up -d` 重建容器。端口、监听地址与白名单不重启不生效。

### Portainer / Swarm 栈

Portainer 用 `docker/docker-portainer.yml`，命令行用 `docker/docker-swarm.yml`：

| 差别 | 命令行 | Portainer |
| --- | --- | --- |
| `version:` 键 | 不写，`docker stack deploy` 用 compose-spec，会拒绝 | 写 `"3.8"`，CE 2.x 的 v1 加载器没有它按 1.0 处理并报错 |
| 端口发布 | `vip` + 默认 ingress | `dnsrr` + `mode: host`，没有 ingress 路由器时 vip 端口在宿主上没有 DNAT |
| 更新顺序 | `start-first` | `stop-first`，host 模式下新旧任务不能同时占同一个宿主端口 |

`docker-swarm.yml` 默认带 `placement.constraints`（节点需 `simple_post_data=true` 标签），单节点集群没有标签会直接 "no suitable node"；多节点集群必须先打标签再启用约束，否则任务重新调度会落到别的节点、用空卷：

```bash
docker node update --label-add simple_post_data=true <node-id>
docker stack deploy -c docker/docker-swarm.yml simple-post
docker service ls
curl http://<宿主地址>:54173/api/healthz
```

栈里发布了 `54173 → 54173` 与 `54174 → 54174`；应用里的 MCP 端口要同步成 54174。升级改栈文件里的 `image` 版本号后 Update the stack；`rollback_config.failure_action: pause` 让失败的更新停在旧版本。Portainer 建栈：Stacks → Add stack → Web editor → 粘贴 `docker-portainer.yml` → Deploy。

故障排查：

| 现象 | 原因 | 处理 |
| --- | --- | --- |
| 栈部署报 "unsupported Compose file version: 1.0" | 文件里没有 `version:` 键 | 加上 `version: "3.8"` |
| 服务 1/1 running，宿主直连端口 connection refused | 本机 ingress 网络没有路由器容器 | 把 `endpoint_mode` 改成 `dnsrr`，端口加 `mode: host` |
| 端口映射少了一条 | 两个发布端口指向同一个容器端口 | 两个 `target` 必须不同 |
| 更新后新容器少了端口映射 | `start-first` 与 host 模式冲突 | `update_config.order` 改成 `stop-first` |
| 所有 `/api/*` 返回 401 | `SIMPLE_POST_WEB_PASSWORD` 写成了空串 | 删掉这一行，或填一句非空口令 |
| MCP 那个端口没有监听 | 应用里的 MCP 端口是 0，或栈里没有发布那个端口 | 应用里写具体端口，栈里发布同一个 `target`，再重启 MCP 进程 |
| 部署起来是空数据 | 任务落在没有该卷的节点 | 给数据节点打标签并启用 placement 约束 |

### 无头 Web（不用容器）

```bash
./target/release/simple-post-server serve-web --bind 0.0.0.0 --port 4173
curl http://localhost:4173/api/healthz
```

数据目录由 `SIMPLE_POST_DATA_DIR` 决定（未设置时是 `<dirs::data_dir()>/simple-post`，Windows 上即 `%APPDATA%\simple-post`）：`store.db`、`mcp.port` 与 `logs/` 都直接落在该目录下，挂到持久卷即可。

MCP 客户端连接 `http://host:<MCP 端口>/mcp`，带 `Authorization: Bearer <口令>`。那个端口由设置面板「连接 → HTTP 服务配置」的「端口」决定，与主端口（4173）是两个端口；它只提供 `/mcp`、`/mcp/healthz` 与 `/mcp/tools`。监听地址写 `127.0.0.1` 时只在本机可达；开放到局域网要开「允许远程访问」并填 Host 与 Origin 白名单，空名单意味着拒绝一切非回环 Host。

同一套 REST 接口也开放给脚本：`POST /api/spec/upsert` 一次调用落一份完整规格（模块、集合路径、环境与端点），与 MCP 工具 `spec_upsert` 落的是同一份东西。

### 反向代理

要让服务挂在 `https://host/sp/` 下，用 `--public-base-path /sp`（或 `SIMPLE_POST_PUBLIC_BASE_PATH=/sp`）启动，并原样转发、不要剥离前缀——前缀由服务端自己处理。

nginx：

```nginx
location /sp/ {
    # 结尾不带 URI 部分 = 原样转发；写成 /sp/ 或用 rewrite strip 都会把前缀剥掉
    proxy_pass http://127.0.0.1:4173;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
}
```

Caddy：

```
sp.example.com {
    reverse_proxy 127.0.0.1:4173   # 保留原始路径；不要用 handle_path（它会剥掉前缀）
}
```

前缀只由服务端处理：整棵路由树（`/api/*`、`/healthz`、`/api/healthz`）一起放进 `/sp` 下，单页应用外壳的资源引用也按实际前缀改写。设置前缀后健康检查移到 `/sp/healthz`。

### 安全约束

- **`SIMPLE_POST_WEB_PASSWORD` 必须设置。** 口令为空时鉴权中间件不生效，`/api/*` 与 MCP 端口对所有能连到的调用方开放；容器监听 `0.0.0.0`，这个口令是唯一的访问控制。
- **不要把口令写成空串。** 服务端判断的是变量有没有被设置，不是值是否为空：写成 `""` 会变成鉴权开启且要求空口令，所有 `/api/*` 返回 401。
- 健康检查 `/healthz`、`/api/healthz`（主端口）与 `/mcp/healthz`（MCP 端口）始终免认证；`/assets/*` 与单页应用外壳同样免认证，否则带口令的部署打不开页面。
- **出站通道只有三条，同受 `core::http_executor::OutboundPolicy` 管辖**：`POST /api/http/send`、`POST /api/http/stream`（SSE）、`POST /api/ws/sessions`（WebSocket）。只放行 `http` / `https`；`ws://` / `wss://` 先映射成 `http://` / `https://` 再走同一个检查。默认不拦私网地址，公网或共享部署请设 `SIMPLE_POST_BLOCK_PRIVATE_NET=1`。

## 技术结构

前端（React 19 + Vite 8 + Zustand 5 + Tailwind 4）通过 Tauri IPC 或 `fetch('/api/…')` 两条等价通道调用同一套 Rust 命令。Rust 侧是一个 Cargo workspace，SQLite（`rusqlite`，WAL 模式）是唯一的存储。

| 部件 | 路径 | 职责 |
| --- | --- | --- |
| Tauri 外壳与 CLI | `src-tauri/` | 桌面图形界面、`#[tauri::command]` 接口、clap 子命令分发。 |
| 服务宿主 | `crates/simple-post-server/` | `serve-web` 的 REST 与单页应用、daemon 进程管理、端口登记、Bearer 鉴权、传输层 DTO。 |
| 核心库 | `crates/simple-post-core/` | 领域模型、SQLite 数据访问、HTTP 执行器、流式连接（SSE / WebSocket）、权限，以及请求体、动态变量、OAuth2、路径参数、请求脚本、接口规格、模板、TLS 与 URL 模块。不依赖 Tauri 与 axum。 |
| MCP 服务 | `crates/simple-post-mcp/` | JSON-RPC 2.0 派发（48 个工具）、axum HTTP daemon、标准输入输出桥接。 |
| 导入导出 | `crates/simple-post-interchange/` | Postman 与 OpenAPI 的解析和生成。 |
| 前端 | `src/` | React、Zustand、Tailwind、CodeMirror 6。 |

依赖方向单向：`simple-post`（Tauri）→ `simple-post-server` → `simple-post-core`。`src-tauri` 无条件链接 `tauri`，会把 GTK 与 WebKit 拖进 Linux 构建，服务宿主因此单独拆成一个 crate。

## 贡献

开发规范、架构约定与高风险点（数据库迁移、MCP 两道校验、双通道实现的五处协同）写在 [`AGENTS.md`](AGENTS.md) 里。协作流程见 [`.github/CONTRIBUTING.md`](.github/CONTRIBUTING.md)。提交前跑一次 `npm run check` 即可覆盖全部本地门禁。

MIT 许可。

## 友链

<div align="center">

<a href="https://linux.do/"><img src="docs/brand/linux-do.png" width="80" height="80" alt="LINUX DO 图标" /></a>
<br />
<a href="https://linux.do/">LINUX DO</a>

</div>
