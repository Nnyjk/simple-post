//! 更新检查 / 更新执行的编排层。
//!
//! 三条 `/api/update/*` 路由的薄壳都在 `web_api/routes/update.rs`；这里放判断与执行本身。
//! 桌面壳只调 [`check`]（`update_check` 命令）——「这一版改了什么」只有它拿得到；自动
//! 安装由 tauri updater 插件负责，[`deployment`] 与 [`apply`] 只服务 `serve-web`。
//!
//! ## `apply` 的威胁模型
//!
//! 能触发更新的前提是拿到 bearer 口令。故它**必须**与口令模式绑定（[`deployment`] 的
//! `applyEnabled` 与 [`apply`] 用同一条判据），在未设口令的部署里永远回 403——否则任何
//! 一个能访问 `/api/*` 的人都能在这台机器上执行一条命令。
//!
//! 命令本身来自运维给定的环境变量 [`UPDATE_COMMAND_ENV`]，**不接受请求体传入**：接受
//! 请求体就等于把「执行任意命令」这个能力交给了调用方，而这道闸的语义是「按运维声明的
//! 那一种方式更新本机」。请求体最多是一个空 JSON 对象。

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use simple_post_core::db::{self, DbPool};
use tokio::sync::Mutex;

pub use simple_post_core::update::UpdateCheck;

/// 容器镜像的引用。**全小写**：镜像仓库按小写建，`src/__tests__/release-image-ref.test.ts`
/// 钉着这一条。
pub const DOCKER_IMAGE: &str = "ghcr.io/nnyjk/simple-post:latest";

/// 容器形态给出的一行更新命令，在仓库根执行。`--project-directory .` 与
/// `-f docker/docker-compose.yml` 都不能省：compose 文件在 `docker/` 下，缺了前者的
/// Compose 把 `docker/` 当项目目录、读不到根目录 `.env`，缺了后者则连配置文件都找不到。
/// 这两个参数与 `README.md` 的 compose 一节、`docker/README.md` 的「更新」一节逐字一致。
pub const DOCKER_COMMAND: &str = "docker compose --project-directory . -f docker/docker-compose.yml pull simple-post && docker compose --project-directory . -f docker/docker-compose.yml up -d simple-post";

/// 运维声明「这台机器上怎么更新」的环境变量。为空 = 未声明，`applyEnabled` 为 `false`。
pub const UPDATE_COMMAND_ENV: &str = "SIMPLE_POST_UPDATE_COMMAND";

/// 强制声明部署形态的环境变量，供没有 `/.dockerenv` 的容器运行时（如挂 socket 的
/// sidecar 场景）使用。
pub const DEPLOYMENT_ENV: &str = "SIMPLE_POST_DEPLOYMENT";

/// 更新命令的超时。
pub const APPLY_TIMEOUT: Duration = Duration::from_secs(120);

/// stdout / stderr 各自的上限。
pub const OUTPUT_LIMIT_BYTES: usize = 8 * 1024;

/// `GET /api/update/deployment` 的响应体。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDeployment {
    /// 正在响应的 `serve-web` 版本。界面把它钉成「当前版本」，不依赖 GitHub 可达。
    pub version: &'static str,
    /// `"docker"` 或 `"binary"`。
    pub shape: &'static str,
    /// `shape == "docker"` 时的镜像引用，否则 `None`。
    pub image: Option<&'static str>,
    /// `shape == "docker"` 时给用户看的那行命令，否则 `None`。
    pub command: Option<&'static str>,
    /// 这一台机器能不能执行更新。由 [`UPDATE_COMMAND_ENV`] 与口令模式**同时**决定。
    pub apply_enabled: bool,
    /// 库里记下的上一次「拿到结论」的检查时刻（RFC3339 UTC）；从未查过为 `None`。
    ///
    /// web 端刷新浏览器会丢掉渲染层内存里那份检查结果，故这条时刻由服务端存，
    /// 让设置页刷新后仍写得出「上次检查」。
    pub last_checked_at: Option<String>,
}

/// `POST /api/update/apply` 的响应体。不做成败判定：退出码与输出就是命令本身的结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateApplyResult {
    /// 实际执行的命令串。
    pub command: String,
    /// 进程退出码；被信号终止、启动失败或超时时为 `-1`。
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// 更新执行被拒的两种原因。两者都不带命令输出——命令根本没跑。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyError {
    /// 未声明更新命令，或部署没开口令模式。
    Disabled,
    /// 已经有一次更新在跑。
    Busy,
}

impl ApplyError {
    pub fn code(self) -> &'static str {
        match self {
            ApplyError::Disabled => "update_disabled",
            ApplyError::Busy => "update_in_progress",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            ApplyError::Disabled => {
                "update is not enabled on this deployment: set SIMPLE_POST_UPDATE_COMMAND and run with a bearer password"
            }
            ApplyError::Busy => "another update is already running",
        }
    }
}

/// 走 core 的进程内缓存查一次。`force` 由 `?force=1` 控制。
///
/// 拿到结论时把它写进 `preferences`：web 端刷新浏览器会丢掉渲染层那份结果，而
/// 「上次检查」只有库里这条时刻能跨刷新留住（`checkedAt` 命中缓存时仍是那次抓取的时间，
/// 故重复写同一个值就是它的自然结果）。
pub async fn check(pool: &DbPool, force: bool) -> UpdateCheck {
    let result = simple_post_core::update::check(force).await;
    if result.error.is_none() {
        let pool = DbPool::clone(pool);
        let checked_at = result.checked_at.clone();
        // 写偏好是阻塞的，挪下 Tokio worker；写失败只在 helper 内留一行诊断。
        if let Err(error) = crate::db_async::run(move || {
            record_last_checked_at(&pool, &checked_at);
            Ok(())
        })
        .await
        {
            eprintln!("[update_api] 保存上次检查时刻的任务失败: {error:?}");
        }
    }
    result
}

/// 记下一次「拿到结论」的时刻。
///
/// 写失败只留一行诊断：这条时刻只用于显示，它不该把一次成功的检查变成失败。
fn record_last_checked_at(pool: &DbPool, checked_at: &str) {
    let key = db::preferences::keys::UPDATE_LAST_CHECKED_AT;
    let written = db::with_conn(pool, |c| db::preferences::set(c, key, &checked_at));
    if let Err(error) = written {
        eprintln!("[update_api] 保存上次检查时刻失败: {error:?}");
    }
}

/// 库里记下的上一次检查时刻。没有这一行、或值不是字符串时当作没有记录。
fn stored_last_checked_at(pool: &DbPool) -> Option<String> {
    let key = db::preferences::keys::UPDATE_LAST_CHECKED_AT;
    db::with_conn(pool, |c| db::preferences::get::<String>(c, key))
        .ok()
        .flatten()
}

/// 运维声明的更新命令。空白串视同未声明——空命令会以 `sh -c ""` 成功返回，看起来像
/// 「更新成功」。
fn update_command() -> Option<String> {
    std::env::var(UPDATE_COMMAND_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 部署形态。`/.dockerenv` 是 Docker / Podman 容器的通用标记；没有它但运维显式声明了
/// `SIMPLE_POST_DEPLOYMENT=docker` 的，也按容器算。
fn is_docker() -> bool {
    if Path::new("/.dockerenv").exists() {
        return true;
    }
    std::env::var(DEPLOYMENT_ENV)
        .map(|v| v.trim().eq_ignore_ascii_case("docker"))
        .unwrap_or(false)
}

/// `GET /api/update/deployment` 的内容。`password_mode` 由调用方从 `WebState.password`
/// 传进来——口令模式只有那一处判定（`serve-web` 启动时从 `SIMPLE_POST_WEB_PASSWORD` /
/// `--password` 解析），这里不重读环境变量。
pub fn deployment(pool: &DbPool, password_mode: bool) -> UpdateDeployment {
    let docker = is_docker();
    UpdateDeployment {
        version: simple_post_core::update::current_version(),
        shape: if docker { "docker" } else { "binary" },
        image: if docker { Some(DOCKER_IMAGE) } else { None },
        command: if docker { Some(DOCKER_COMMAND) } else { None },
        apply_enabled: password_mode && update_command().is_some(),
        last_checked_at: stored_last_checked_at(pool),
    }
}

/// 同一时刻只准有一个更新在跑。`try_lock` 而不是 `lock`：第二个请求要立刻拿到 409，
/// 而不是排队等两分钟。
static APPLY_GATE: Mutex<()> = Mutex::const_new(());

/// 执行运维声明的那条命令并原样返回它的输出。
///
/// `password_mode` 的判据与 [`deployment`] 的 `applyEnabled` 相同——两处必须一起成立，
/// 否则界面显示「可更新」而按钮回 403（或反过来）。
pub async fn apply(password_mode: bool) -> Result<UpdateApplyResult, ApplyError> {
    let Some(command) = update_command() else {
        return Err(ApplyError::Disabled);
    };
    if !password_mode {
        return Err(ApplyError::Disabled);
    }
    let Ok(_guard) = APPLY_GATE.try_lock() else {
        return Err(ApplyError::Busy);
    };
    Ok(run(&command).await)
}

async fn run(command: &str) -> UpdateApplyResult {
    run_for(command, APPLY_TIMEOUT).await
}

/// 真正执行命令；超时时间单独传入，测试据此用短超时验证进程树终止。
async fn run_for(command: &str, timeout: Duration) -> UpdateApplyResult {
    let mut cmd = shell_command(command);
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // 调用方 future 被取消（例如 HTTP 连接断开）时，至少保证直接子进程不会留在后台；
        // 超时路径另外整组/整树终止孙进程。
        .kill_on_drop(true);
    // shell 及其派生的孙进程放进同一个新进程组：超时时向整个组发信号，而不是只杀
    // 直接子进程（`sh -c` 会留下仍在后台跑的孙进程）。
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(error) => {
            return UpdateApplyResult {
                command: command.to_string(),
                exit_code: -1,
                stdout: String::new(),
                stderr: format!("无法启动更新命令: {error}"),
            }
        }
    };
    let pid = child.id();
    let stdout_task = child
        .stdout
        .take()
        .map(|out| tokio::spawn(read_output(out)));
    let stderr_task = child
        .stderr
        .take()
        .map(|err| tokio::spawn(read_output(err)));

    let deadline = tokio::time::Instant::now() + timeout;
    match tokio::time::timeout_at(deadline, child.wait()).await {
        Ok(Ok(status)) => {
            // 命令进程退出后，后台孙进程可能还攥着 stdout/stderr 管道；等输出也必须受
            // 同一个 deadline 约束，否则原本应超时的命令会在这里无限等下去。
            let drain = async move {
                let stdout = join_output(stdout_task).await;
                let stderr = join_output(stderr_task).await;
                (stdout, stderr)
            };
            match tokio::time::timeout_at(deadline, drain).await {
                Ok((stdout, stderr)) => UpdateApplyResult {
                    command: command.to_string(),
                    exit_code: status.code().unwrap_or(-1),
                    stdout: clamp(&stdout),
                    stderr: clamp(&stderr),
                },
                Err(_) => {
                    kill_process_tree(pid, &mut child).await;
                    timeout_result(command, timeout)
                }
            }
        }
        Ok(Err(error)) => {
            kill_process_tree(pid, &mut child).await;
            if let Some(task) = &stdout_task {
                task.abort();
            }
            if let Some(task) = &stderr_task {
                task.abort();
            }
            UpdateApplyResult {
                command: command.to_string(),
                exit_code: -1,
                stdout: String::new(),
                stderr: format!("更新命令失败: {error}"),
            }
        }
        Err(_) => {
            kill_process_tree(pid, &mut child).await;
            // 回收直接子进程，避免留下僵尸；孙进程已随进程组/进程树终止。
            let _ = child.wait().await;
            // 超时不返回半截输出；管道可能被未退出的进程持有，直接取消读取任务。
            if let Some(task) = &stdout_task {
                task.abort();
            }
            if let Some(task) = &stderr_task {
                task.abort();
            }
            timeout_result(command, timeout)
        }
    }
}

fn timeout_result(command: &str, timeout: Duration) -> UpdateApplyResult {
    UpdateApplyResult {
        command: command.to_string(),
        exit_code: -1,
        stdout: String::new(),
        stderr: format!("更新命令在 {} 秒内没有结束，已终止", timeout.as_secs()),
    }
}

/// 读管道并只保留 [`OUTPUT_LIMIT_BYTES`] 字节，继续排空剩余输出以免写端阻塞。
async fn read_output<R>(mut reader: R) -> Vec<u8>
where
    R: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncReadExt;
    let mut out = Vec::new();
    let mut buf = [0u8; 8 * 1024];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                let room = OUTPUT_LIMIT_BYTES.saturating_sub(out.len());
                if room > 0 {
                    out.extend_from_slice(&buf[..n.min(room)]);
                }
            }
            Err(_) => break,
        }
    }
    out
}

async fn join_output(task: Option<tokio::task::JoinHandle<Vec<u8>>>) -> Vec<u8> {
    match task {
        Some(task) => task.await.unwrap_or_default(),
        None => Vec::new(),
    }
}

/// 终止直接子进程及其派生的孙进程。超时后先整棵树终止，再回收直接子进程。
async fn kill_process_tree(pid: Option<u32>, child: &mut tokio::process::Child) {
    #[cfg(unix)]
    {
        if let Some(pid) = pid {
            kill_process_group(pid);
        }
    }
    #[cfg(windows)]
    {
        if let Some(pid) = pid {
            let mut cmd = std::process::Command::new("taskkill");
            cmd.args(["/F", "/T", "/PID", &pid.to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            crate::win_spawn::hide_console_std(&mut cmd);
            let _ = tokio::task::spawn_blocking(move || cmd.status()).await;
        }
    }
    let _ = child.start_kill();
}

/// 向 `pid` 所在的整个进程组发送 SIGKILL。子进程 spawn 时以 `process_group(0)` 建组，
/// 故组号等于其 PID；组里包含 shell 与它派生的所有未另起组的孙进程。
#[cfg(unix)]
fn kill_process_group(pid: u32) {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGKILL: i32 = 9;
    if pid > 0 && pid <= i32::MAX as u32 {
        // SAFETY: 负 PID 是 kill(2) 的进程组寻址；这里不涉及内存访问。
        unsafe {
            kill(-(pid as i32), SIGKILL);
        }
    }
}

fn shell_command(command: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let mut cmd = tokio::process::Command::new("cmd");
        cmd.arg("/C").arg(command);
        // 无头部署里 `cmd` 不会开窗；桌面宿主调到这里时它才会。
        crate::win_spawn::hide_console_tokio(&mut cmd);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg(command);
        cmd
    }
}

/// 输出截断。按字符边界切，避免把一个多字节字符劈成两半后落进 JSON。
fn clamp(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.len() <= OUTPUT_LIMIT_BYTES {
        return text.into_owned();
    }
    let mut cut = OUTPUT_LIMIT_BYTES;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text[..cut].to_string()
}

#[cfg(test)]
#[path = "update_api_test.rs"]
mod tests;
