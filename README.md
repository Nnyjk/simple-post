<div align="center">

<img src="public/favicon.svg" width="64" alt="Simple Post 图标" />

# Simple Post

**本地优先的桌面 API 调试工具，同时是一个 MCP Server**

Claude Desktop、Cursor、Cline 等 AI 客户端可以直接读取并改写这里的接口定义，读到的就是用户正在维护的那份数据。

[![版本](https://img.shields.io/badge/version-v0.1.48-6366f1?style=flat-square)](https://github.com/Nnyjk/simple-post/releases)
[![CI](https://github.com/Nnyjk/simple-post/actions/workflows/ci.yml/badge.svg)](https://github.com/Nnyjk/simple-post/actions/workflows/ci.yml)
[![平台](https://img.shields.io/badge/platform-Windows%2010%2F11-0078D4?style=flat-square)](#)
[![MCP 工具](https://img.shields.io/badge/MCP-tool%20gateway-8A2BE2?style=flat-square)](#mcp-server)
[![许可](https://img.shields.io/badge/license-MIT-green?style=flat-square)](LICENSE)

</div>

---

<div align="center">

<img src="docs/screenshots/workspace-request-response-dark.png" width="960" alt="工作区：左侧接口树，中间请求编辑器，下方响应视图" />

<sub>工作区：左侧是接口树，中间是请求编辑器，下方是响应区。响应区分左右两栏，左栏是这一次实际发出去的请求，右栏是收回来的响应。</sub>

</div>

## 这是什么

Simple Post 是一个 Windows 10/11 上的桌面 API 调试工具。接口树、请求构造与响应查看都在同一个应用里完成，业务数据保存在本机的 SQLite 文件中，不依赖任何 SaaS 后端。

它与其它 API 客户端的主要差别是内置了一个 MCP Server。外部 AI 客户端通过两个常驻网关工具按需调用 48 个底层工具，读取并修改接口定义、环境变量与模块地址，也可以直接发起请求；底层工具的 schema 只在用到时拉取，不挤占会话上下文。AI 读到的就是用户正在维护的那份数据。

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

内置的 MCP Server 让 AI 客户端直接读写你正在维护的接口数据，而不只是生成代码。在 Claude Desktop、Cursor、Cline 里接上之后，可以让它：

- 列项目、搜接口、查环境变量与模块地址；
- 新建或改写接口，包括参数、请求体、鉴权与响应说明；
- 直接发起请求并读回响应；只发 HTTP 与 GraphQL，SSE 与 WebSocket 端点不接受；
- 一次调用建好整条接口：给出模块、集合路径、环境与端点，缺的层级自动补齐，重复调用不会产生第二份；
- 写入后被告知缺了什么：没有值的模块地址、环境里缺失的变量都会点名。

工具清单只向客户端暴露 `api_search`（搜索底层工具、批量取参数 schema）和 `api_call`（按名称执行底层工具）两个入口，约 1.3 KB，不把 48 份接口参数表一次性塞进上下文。已有客户端若按旧习惯直接调用 `env_list`、`spec_upsert` 等底层工具名，也仍然可用。客户端统一通过 Streamable HTTP 直连 MCP 守护进程的 `/mcp` 端点，默认固定在本机 `http://127.0.0.1:4174/mcp`，无需安装或重编任何本地桥二进制，也不需要复制进程启动命令。

写操作默认关闭。AI 要写数据，得先在设置里放开全局能力（只读 / 可写 / 完全访问），再按项目授权，两道都通过才生效；发起出站请求单独受控，只有完全访问才包含。所有改动落在这台机器的 SQLite 里，与界面看到的是同一份数据。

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

MCP 不需要安装任何额外程序：桌面安装包自带 `simple-post mcp` 守护进程（也可由设置页监管自动拉起），`simple-post-mcp` 只是内部 Rust 库 crate，不产出独立二进制。客户端直接通过 Streamable HTTP 连接守护进程。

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

客户端无需安装任何东西。MCP 守护进程默认监听固定端口 `4174`（`http://127.0.0.1:4174/mcp`），跨重启地址不变；要换端口就在「连接 → HTTP 服务配置」改「端口」，保存后重启「MCP 进程」（填 `0` 才会退回由操作系统分配随机端口）。只支持 stdio 的客户端无法直接接入，需改用支持 Streamable HTTP 的客户端配置。

## 部署

| 形态 | 适用场景 | 启动方式 |
| --- | --- | --- |
| Docker Compose | 单台机器，最常见 | `docker compose --project-directory . -f docker/docker-compose.yml up -d` |
| Swarm 栈（命令行） | 多节点集群 | `docker stack deploy -c docker/docker-swarm.yml simple-post` |
| Swarm 栈（Portainer） | 图形界面管理集群 | Portainer → Stacks → Add stack，用 `docker/docker-portainer.yml` |
| 无头 Web（不用容器） | 已有 Rust 环境 | `simple-post-server serve-web --bind 0.0.0.0 --port 4173` |

命令都在仓库根执行。`--project-directory .` 不能省，否则 Compose 把 `docker/` 当项目目录，项目名与数据卷名会变成 `docker`。

镜像 `ghcr.io/nnyjk/simple-post` 只提供 linux/amd64，标签：`0.1`（跟随 0.1.x 最新构建）、`latest`（最新正式版）、与 git tag 同名的版本标签。

### Docker Compose

```bash
cp .env.example .env        # 至少把 SP_WEB_PASSWORD 改成一句长随机口令
docker compose --project-directory . -f docker/docker-compose.yml up -d
docker compose --project-directory . -f docker/docker-compose.yml logs -f simple-post
docker compose --project-directory . -f docker/docker-compose.yml down        # 加 -v 连数据卷一起删
```

配置项（`.env`）：

| `.env` 里的名字 | 程序读的名字 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `SP_WEB_PASSWORD` | `SIMPLE_POST_WEB_PASSWORD` | 空 | `/api/*` 与 MCP 端口的 Bearer 口令。不设置即完全不鉴权。 |
| `SP_WEB_BIND` | 无 | `4173` | 宿主机映射的端口，容器内固定 4173。 |
| `SP_IMAGE` | 无 | `simple-post:local` | 镜像名与标签。 |
| `SP_RUST_LOG` | `RUST_LOG` | `info` | tracing 的日志过滤级别。 |
| `SP_UPDATE_COMMAND` | `SIMPLE_POST_UPDATE_COMMAND` | 空 | 更新对话框「立即执行更新」执行的命令；要与 `SP_WEB_PASSWORD` 同时成立才生效，由容器内 bash 执行。 |
| `SP_PUBLIC_BASE_PATH` | `SIMPLE_POST_PUBLIC_BASE_PATH` | 空 | 反向代理前缀，必须以 `/` 开头。 |
| 无 | `SIMPLE_POST_BLOCK_PRIVATE_NET` | `0` | 置 `1` 后拒绝回环、私网、链路本地（含云厂商 metadata）与 CGNAT 地址出站。没有 `SP_*` 别名，要在 compose 的 `environment` 里写。 |

`SP_PUBLIC_BASE_PATH` 在两个 compose 文件里默认注释，只写 `.env` 不生效。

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

卷名是 `<项目名>_simple-post-data`，先用 `docker volume ls` 确认。

MCP 端口：应用里把「端口」填 4174、「监听地址」填 `0.0.0.0`，打开「允许远程访问」并填 Host 白名单；compose 文件里取消注释 `target: 4174` 的映射，再 `up -d`。改端口不重启 MCP 不生效。

### Swarm / Portainer

```bash
docker stack deploy -c docker/docker-swarm.yml simple-post
docker service ls
```

Portainer：Stacks → Add stack → Web editor，粘贴 `docker/docker-portainer.yml` 建栈。两个栈文件不能混用：

| | 命令行 | Portainer |
| --- | --- | --- |
| `version:` | 不写，compose-spec 会拒绝 | 写 `"3.8"`，CE 2.x 需要 |
| 端口发布 | `vip` + ingress | `dnsrr` + `mode: host` |
| 更新顺序 | `start-first` | `stop-first` |
| Placement | 节点需 `simple_post_data=true` 标签 | 默认不带 |

端口是 `54173` / `54174`，应用里的 MCP 端口要同步。升级改栈文件里的 `image` 后 Update the stack。

### 无头 Web（不用容器）

```bash
./target/release/simple-post-server serve-web --bind 0.0.0.0 --port 4173
curl http://localhost:4173/api/healthz
```

数据目录由 `SIMPLE_POST_DATA_DIR` 决定（未设置时是 `<dirs::data_dir()>/simple-post`，Windows 上即 `%APPDATA%\simple-post`）：`store.db`、`mcp.port` 与 `logs/` 都直接落在该目录下，挂到持久卷即可。

MCP 客户端连接 `http://host:<MCP 端口>/mcp`，带 `Authorization: Bearer <口令>`。监听地址写 `127.0.0.1` 时只在本机可达；开放到局域网要开「允许远程访问」并填 Host 与 Origin 白名单，空名单意味着拒绝一切非回环 Host。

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

设置前缀后健康检查移到 `/sp/healthz`。

### 安全约束

- **`SIMPLE_POST_WEB_PASSWORD` 必须设置。** 口令为空时鉴权中间件不生效，`/api/*` 与 MCP 端口对所有能连到的调用方开放；容器监听 `0.0.0.0`，这个口令是唯一的访问控制。
- **不要把口令写成空串。** 服务端判断的是变量有没有被设置，不是值是否为空：写成 `""` 会变成鉴权开启且要求空口令，所有 `/api/*` 返回 401。
- 健康检查与 `/assets/*`、单页应用外壳免认证，否则带口令的部署打不开页面。
- 出站只有 `/api/http/send`、`/api/http/stream`、`/api/ws/sessions` 三条通道，只放行 `http` / `https`；公网或共享部署请设 `SIMPLE_POST_BLOCK_PRIVATE_NET=1`。

## 技术结构

前端（React 19 + Vite 8 + Zustand 5 + Tailwind 4）通过 Tauri IPC 或 `fetch('/api/…')` 两条等价通道调用同一套 Rust 命令。Rust 侧是一个 Cargo workspace，SQLite（`rusqlite`，WAL 模式）是唯一的存储。

| 部件 | 路径 | 职责 |
| --- | --- | --- |
| Tauri 外壳与 CLI | `src-tauri/` | 桌面图形界面、`#[tauri::command]` 接口、clap 子命令分发。 |
| 服务宿主 | `crates/simple-post-server/` | `serve-web` 的 REST 与单页应用、daemon 进程管理、端口登记、Bearer 鉴权、传输层 DTO。 |
| 核心库 | `crates/simple-post-core/` | 领域模型、SQLite 数据访问、HTTP 执行器、流式连接（SSE / WebSocket）、权限，以及请求体、动态变量、OAuth2、路径参数、请求脚本、接口规格、模板、TLS 与 URL 模块。不依赖 Tauri 与 axum。 |
| MCP 服务 | `crates/simple-post-mcp/` | JSON-RPC 2.0 派发（2 个网关工具 + 48 个底层工具）、无状态 axum Streamable HTTP daemon（纯库 crate）。 |
| 导入导出 | `crates/simple-post-interchange/` | Postman 与 OpenAPI 的解析和生成。 |
| 前端 | `src/` | React、Zustand、Tailwind、CodeMirror 6。 |

依赖方向单向：`simple-post`（Tauri）→ `simple-post-server` → `simple-post-core`。`src-tauri` 无条件链接 `tauri`，会把 GTK 与 WebKit 拖进 Linux 构建，服务宿主因此单独拆成一个 crate。

## 社区

<div align="center">

<a href="https://linux.do/"><img src="docs/brand/linux-do.png" width="80" height="80" alt="LINUX DO 图标" /></a>
<br />
<a href="https://linux.do/">LINUX DO</a>

</div>

### 贡献者

<a href="https://github.com/Nnyjk/simple-post/graphs/contributors"><img src="https://contrib.rocks/image?repo=Nnyjk/simple-post" alt="贡献者" /></a>

欢迎提交 Issue 与 PR。开发规范、架构约定与高风险点（数据库迁移、MCP 两道校验、双通道实现的五处协同）写在 [`AGENTS.md`](AGENTS.md) 里，协作流程见 [`.github/CONTRIBUTING.md`](.github/CONTRIBUTING.md)。提交前跑一次 `npm run check` 即可覆盖全部本地门禁。

MIT 许可。
