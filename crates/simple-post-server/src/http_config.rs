// =========================================================================
// MCP HTTP 监听配置
// =========================================================================
//
// daemon 的绑定地址、端口、挂载路径与 Host/Origin 白名单以 JSON blob 形式持久化在
// `preferences` 的 `mcp.http_config` 下。daemon 是*子进程*：这一行的内容就是
// `daemon_supervisor::daemon_cli_args` 在下次 spawn 时放进命令行的东西，故保存不会重配
// 正在运行的 daemon，响应里因此带 `requires_restart`，让 UI 能把这件事说出来。
//
// MCP 的监听器**就是**守护进程：这一行的绑定地址、监听端口、挂载路径、远程开关与两张
// 白名单，全都在 daemon 启动时读进命令行（见 `daemon_supervisor::daemon_cli_args`），
// 故保存不会重配正在运行的 daemon，响应里因此带 `requires_restart`，让 UI 把这件事说出来。
//
// 两条 transport 都走下面这两个普通函数（`src-tauri/src/commands/mcp_http_config.rs` 的
// Tauri 命令与 `web_api/routes/mcp.rs` 的 REST 路由都是薄包装），故桌面端与 web 端在
// 校验上、在「是否需要重启」这个判断上都不会漂移。

use serde::Serialize;

use crate::db::DbPool;
use crate::domain::McpHttpConfig;
use crate::error::AppError;
use crate::port_registry::{self, PortEntry};

/// 一次写入的响应信封：存下的配置，加上「守护进程要不要重启才生效」。
///
/// 只有一条判断，因为 MCP 的监听器**就是**守护进程：绑定地址、监听端口、挂载路径、远程
/// 开关与两张白名单全都在它启动时读进命令行，改任何一项都要重启它。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpHttpConfigDto {
    pub config: McpHttpConfig,
    /// 守护进程必须重启才生效。
    pub requires_restart: bool,
    /// 守护进程 bearer 闸接受的令牌；`None` 表示它不鉴权。设置页的「接入配置」片段要把它
    /// 写进 `Authorization` 头。
    pub bearer: Option<String>,
}

/// `GET` 的响应：持久化配置加客户端要用的 bearer。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpHttpConfigView {
    pub config: McpHttpConfig,
    /// 守护进程 bearer 闸接受的令牌；`None` 表示它不鉴权。
    pub bearer: Option<String>,
}

/// 守护进程这道闸由谁提供。它进配置指纹：监听配置相同、鉴权来源不同的 daemon 不是
/// 「同一个东西」，收养它会让设置页给出一个它不认的口令（桌面端与 `serve-web` 共用数据目录
/// 时就会这样）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BearerSource {
    /// 不回环之外的客户端，闸关闭。
    None,
    /// `serve-web --password` 给的口令。
    Password,
    /// `allowRemote` 打开后生成并持久化的令牌。
    RemoteToken,
}

impl BearerSource {
    /// 与 [`daemon_bearer`] 同一套优先级：给出口令就是口令，否则 `allowRemote` 打开就是
    /// 持久化令牌。
    pub fn of(config: &McpHttpConfig, password: Option<&str>) -> Self {
        if trimmed_password(password).is_some() {
            Self::Password
        } else if config.allow_remote {
            Self::RemoteToken
        } else {
            Self::None
        }
    }
}

/// 非空口令；空白串按「没有」处理，与守护进程解析环境变量时一致。
fn trimmed_password(password: Option<&str>) -> Option<String> {
    password
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
}

/// 守护进程实际使用的口令：Web 形态用 `--password`，否则只要 `allowRemote` 打开就用
/// 持久化的远程令牌（首次调用时生成）。
pub fn daemon_bearer(pool: &DbPool, password: Option<&str>) -> Result<Option<String>, AppError> {
    let config = read_http_config(pool)?;
    bearer_for_config(pool, &config, password)
}

/// 按**给定配置**（而非当前持久化的旧行）算守护进程要用的 bearer。写配置时新行还没落库，
/// 但「新配置是否要远程令牌」必须按新值判断，否则首次打开 allowRemote 时算出的 bearer 是
/// `None`，指纹与真正 spawn 出来的 daemon 对不上。
fn bearer_for_config(
    pool: &DbPool,
    config: &McpHttpConfig,
    password: Option<&str>,
) -> Result<Option<String>, AppError> {
    if let Some(p) = trimmed_password(password) {
        return Ok(Some(p));
    }
    if config.allow_remote {
        return Ok(Some(ensure_mcp_remote_token(pool)?));
    }
    Ok(None)
}

/// 读持久化配置，连同守护进程实际使用的 bearer。
pub fn read_http_config_view(
    pool: &DbPool,
    password: Option<&str>,
) -> Result<McpHttpConfigView, AppError> {
    let config = read_http_config(pool)?;
    let bearer = daemon_bearer(pool, password)?;
    Ok(McpHttpConfigView { config, bearer })
}

/// 读那枚远程令牌，没有就生成一枚并持久化。
///
/// 远程访问必须有口令，而桌面形态没有用户输入的口令；这一枚由 SQLite 的 CSPRNG 生成，
/// 故不需要新的随机数依赖。生成后不再轮换：换掉它会让已配置的客户端全部 401，而用户没有
/// 「重新生成」的入口。
pub fn ensure_mcp_remote_token(pool: &DbPool) -> Result<String, AppError> {
    crate::db::with_tx(pool, |c| {
        if let Some(token) = crate::db::preferences::get::<String>(
            c,
            crate::db::preferences::keys::MCP_REMOTE_TOKEN,
        )? {
            let token = token.trim().to_string();
            if !token.is_empty() {
                return Ok(token);
            }
        }
        let token: String = c.query_row("SELECT lower(hex(randomblob(24)))", [], |r| r.get(0))?;
        crate::db::preferences::set(c, crate::db::preferences::keys::MCP_REMOTE_TOKEN, &token)?;
        Ok(token)
    })
}

/// 读持久化配置。行缺失返回 [`McpHttpConfig::default`]；无法解析则报数据库偏好项错误（参见 `db::preferences::mcp_http_config`）。
pub fn read_http_config(pool: &DbPool) -> Result<McpHttpConfig, AppError> {
    crate::db::with_conn(pool, crate::db::preferences::mcp_http_config)
}

/// 校验、持久化，并报告是否需要重启与本进程给守护进程的口令。
pub fn write_http_config(
    pool: &DbPool,
    config: McpHttpConfig,
    password: Option<&str>,
) -> Result<McpHttpConfigDto, AppError> {
    config.validate()?;
    let previous = read_http_config(pool)?;
    let auth = BearerSource::of(&config, password);
    let bearer = bearer_for_config(pool, &config, password)?;
    let requires_restart = requires_restart(
        &config,
        &previous,
        port_registry::read_entry(),
        auth,
        bearer.as_deref(),
    );
    crate::db::with_tx(pool, |c| {
        crate::db::preferences::set_mcp_http_config(c, &config)
    })?;
    Ok(McpHttpConfigDto {
        config,
        requires_restart,
        bearer,
    })
}

/// 新配置与 daemon 现在服务的东西是否不同？
///
/// 这个判断的**对象是守护进程**：MCP 的监听器就是它，故绑定地址、监听端口、挂载路径、
/// 远程开关与两张白名单改了都要重启它。
///
/// 真值来源有四个：
///
///   * **记录里的配置指纹** —— 运行中的 daemon 实际在服务的那份配置的指纹，故它说的就是
///     「这个 daemon 现在服务什么」；指纹与新配置的指纹不同就是有差异。端口参与指纹，
///     故改端口会被判成「要重启」而不是「收养旧的那个」。
///   * **host** —— 运行中 daemon 自己的 `--bind` 发布在 `mcp.port` 记录里。
///   * **path / allow_remote / 白名单** —— 旧记录里既没有这些也没有指纹，故只能拿*先前持久化的*
///     那一行当参照。对本应用 spawn 出来的每个 daemon 这都是准确的；对手工拉起的 daemon 会
///     偏向「要重启」，而对一个用户无从自行核验的 flag 来说这正是安全的方向。
///   * **port** —— 配置里写死了端口时，那个端口必须是 daemon 实际在听的那个：写死的端口就是
///     对外暴露的地址，端口对不上就是「它服务的东西变了」。端口写 `0` 时由操作系统分配，
///     与记录里的那个数无关，故不比。
///
/// `record: None` 是「判断不了」的情形，回答 `true`。记录的 PID 已消失则回答 `false`：没有东西
/// 在服务，下一次 start 自然会取到新行，中间不需要重启步骤。旧记录读不出指纹也是「判断不了」，
/// 故它落到先前持久化的那一行上。
fn requires_restart(
    new: &McpHttpConfig,
    previous: &McpHttpConfig,
    record: Option<PortEntry>,
    auth: BearerSource,
    bearer: Option<&str>,
) -> bool {
    let Some(record) = record else {
        return true;
    };
    if !port_registry::is_pid_alive(record.record.pid) {
        return false;
    }
    // 记录里有指纹时，它说的就是这个 daemon 实际在服务什么：直接比指纹。
    if let Some(recorded) = record.config_fingerprint.as_deref() {
        return config_fingerprint(new, auth, bearer) != recorded;
    }
    // 旧记录没有指纹，无从判断旧 daemon 认的是哪个凭据；只要这次带凭据就宁可重启，
    // 否则口令/token 轮换后旧 daemon 仍会继续认旧凭据。
    if auth != BearerSource::None {
        return true;
    }
    new.host != record.record.bind
        || new.path != previous.path
        || new.allow_remote != previous.allow_remote
        // 两张名单是成员判定，顺序不改变行为，故比较前先排序。
        || sorted_copy(&new.allowed_hosts) != sorted_copy(&previous.allowed_hosts)
        || sorted_copy(&new.allowed_origins) != sorted_copy(&previous.allowed_origins)
        // 配置里写死了端口时，那个端口必须就是 daemon 实际在听的那个。
        || (new.port > 0 && new.port != record.record.port)
}

/// 一份 MCP HTTP 监听配置的指纹：两份配置服务的内容完全相同时，指纹相同。
/// 参与计算的有七项：绑定地址、监听端口、挂载路径、远程开关、允许的 `Host` 名单、允许的
/// `Origin` 名单，以及**实际凭据的摘要**。
///
/// **端口参与计算**：daemon 监听的就是配置里写的那个端口，故端口变了就是「它现在服务的东西
/// 变了」，监管者必须换掉它而不是收养它。端口为 `0` 时由操作系统分配，那种情况下两次读取
/// 之间端口多半不同，指纹也跟着不同——但那时本来也没有稳定端口可言。
/// 两张名单先排序再拼，故「同一组名单、顺序不同」得到同一个指纹：那两张名单是成员判定，
/// 顺序不改变行为。
///
/// **凭据摘要参与计算**：只记 [`BearerSource`] 枚举不够——同为 `Password` 但口令被轮换时，
/// 旧 daemon 仍认旧口令、不认新口令，必须重启/替换而不是收养。只放摘要不放明文：指纹写进
/// 端口文件，明文口令不该出现在那里。
/// 指纹是规范化后的 JSON 文本，不是摘要：这个 crate 里没有可用的哈希依赖，而这个形态写在
/// 端口文件里还能直接读懂。比较它即比较两份配置。
pub fn config_fingerprint(
    config: &McpHttpConfig,
    auth: BearerSource,
    bearer: Option<&str>,
) -> String {
    let canonical = serde_json::json!({
        // v4：实际凭据摘要进指纹。v3 只含 BearerSource 枚举，口令/token 轮换后旧 daemon
        // 仍会被当成「同一份配置」收养。
        "v": 4,
        "host": config.host.trim(),
        "port": config.port,
        "path": config.normalized_path(),
        "allow_remote": config.allow_remote,
        "auth": auth,
        "auth_digest": bearer_digest(bearer),
        "allowed_hosts": sorted_copy(&config.allowed_hosts),
        "allowed_origins": sorted_copy(&config.allowed_origins),
    });
    canonical.to_string()
}

/// 凭据的稳定摘要：FNV-1a 128 位，十六进制。空/空白凭据按「没有凭据」返回 `None`。
///
/// 与 `simple-post-interchange` 的指纹用同一套稳定算法（不依赖跨版本不保证稳定的
/// `DefaultHasher`）。这里只需要检测「凭据变了没有」，且绝不能把明文写进端口文件。
fn bearer_digest(bearer: Option<&str>) -> Option<String> {
    let token = bearer.map(str::trim).filter(|t| !t.is_empty())?;
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    let mut hash = OFFSET;
    // 加固定域前缀，避免与其它同算法指纹在语义上混淆。
    for b in b"simple-post-mcp-bearer\0".iter().chain(token.as_bytes()) {
        hash ^= *b as u128;
        hash = hash.wrapping_mul(PRIME);
    }
    Some(format!("{hash:032x}"))
}

/// 拷贝一份名单并按字典序排好。
fn sorted_copy(items: &[String]) -> Vec<String> {
    let mut copy = items.to_vec();
    copy.sort();
    copy
}

// -------------------------------------------------------------------------
// 测试
// -------------------------------------------------------------------------

#[cfg(test)]
#[path = "http_config_test.rs"]
mod tests;
