//! 退出监视器：子进程死了就把状态翻成 `Crashed`，但绝不覆盖一次有意的 teardown。
//!
//! 两个变体只差一个 `daemon://crashed` 事件：Tauri 形态发，web 形态不发——
//! 后者靠 `/api/mcp/status` 轮询得到同一事实。

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::sleep;

#[cfg(feature = "gui")]
use tauri::{AppHandle, Emitter};

use super::state::DaemonState;
#[cfg(feature = "gui")]
use super::status::DaemonCrashedPayload;
use super::status::DaemonStatus;
use crate::port_registry;

/// 收养 daemon 的探活间隔。收养的进程可能属于另一个应用实例，探得太密只是给它加无谓
/// 的 HTTP 负载；5 秒足以让 web UI 的一次状态轮询看到崩溃。
pub(super) const ADOPTED_PROBE_INTERVAL: Duration = Duration::from_secs(5);

/// 纯函数：这个退出监视器是否仍拥有监管者状态。
///
/// 两个 `watch_exit` 变体都只在自己监视的 daemon 仍是状态所指的那个时才把共享
/// 状态翻成 `Crashed`。`teardown` 会**先**清 `pid` 再 kill，所以被 teardown 自己
/// 那次 kill 唤醒的监视器看到 `None`，保持安静，不会覆盖动词刚设的
/// `Restarting` / `Stopped`，更不会覆盖后续 start 在同一 handle 上装的新状态。
/// 保持成独立函数是为了让这个守卫可被单测——它是「有意 teardown」与「假崩溃
/// toast」之间唯一的东西。
pub(super) fn watcher_owns_state(state_pid: Option<u32>, watched_pid: u32) -> bool {
    state_pid == Some(watched_pid)
}

/// 纯函数：一次失败的探活是否该把状态翻成 `Crashed`。
///
/// 只在本监视器仍拥有这个 PID 且状态仍是 `Running` / `Unhealthy` 时成立。`stop` / `restart`
/// 会先换掉 pid 或状态，此后到达的探活结果与本次收养无关；`Unhealthy` 是本监视器自己先
/// 记下的「不应答但还没判死」，它当然还归本监视器处理。
pub(super) fn adopted_crash_applies(
    state_pid: Option<u32>,
    status: DaemonStatus,
    watched_pid: u32,
) -> bool {
    watcher_owns_state(state_pid, watched_pid)
        && matches!(status, DaemonStatus::Running | DaemonStatus::Unhealthy)
}

/// 连续多少次探活失败才判死。一次不应答不足以判崩溃：本机重启 daemon 时端口会有几秒
/// 空窗，直接判死会让界面闪一次假崩溃；连续 3 次（约 15 秒）仍不应答才算它停了。
pub(super) const ADOPTED_PROBE_FAILURES_BEFORE_CRASH: u32 = 3;

/// 低频探 `/mcp/healthz`，直到收养的 daemon 停止应答或状态不再归本监视器。
/// 返回 `Some(message)` 表示它已把状态翻成 `Crashed`，`message` 供事件文案使用。
async fn wait_for_adopted_death(
    inner: &Arc<Mutex<DaemonState>>,
    pid: u32,
    port: u16,
    bind: &str,
) -> Option<String> {
    let mut misses = 0u32;
    loop {
        sleep(ADOPTED_PROBE_INTERVAL).await;
        {
            let g = inner.lock().await;
            // pid 或状态已被 stop / restart 换掉：退出，别把新状态报成这次收养的崩溃。
            if !adopted_crash_applies(g.pid, g.status, pid) {
                return None;
            }
        }
        // 探活在锁外做：一次 HTTP 往返不该堵住 `snapshot` 与生命周期动词。
        if port_registry::healthz(port, bind).await {
            misses = 0;
            // 探活恢复：一次抖动留下的 `Unhealthy` 收回 `Running`。
            let mut g = inner.lock().await;
            if adopted_crash_applies(g.pid, g.status, pid) && g.status == DaemonStatus::Unhealthy {
                g.status = DaemonStatus::Running;
                g.last_error = None;
            }
            continue;
        }
        misses += 1;
        let mut g = inner.lock().await;
        // 探活期间状态可能已被换掉：锁内按同一判据复核。
        if !adopted_crash_applies(g.pid, g.status, pid) {
            return None;
        }
        if misses < ADOPTED_PROBE_FAILURES_BEFORE_CRASH {
            g.status = DaemonStatus::Unhealthy;
            g.last_error = Some("adopted daemon stopped answering /mcp/healthz".into());
            continue;
        }
        g.status = DaemonStatus::Crashed { exit_code: None };
        let message = "adopted daemon stopped answering /mcp/healthz".to_string();
        g.last_error = Some(message.clone());
        g.pid = None;
        g.port = None;
        g.port_record = None;
        g.monitored_pid = None;
        return Some(message);
    }
}

/// 收养的 daemon 没有子进程句柄，`watch_exit` 的 `Child::wait` 无从入手，故本函数用
/// 低频探活替代；崩溃时发与 `watch_exit` 相同的事件。
#[cfg(feature = "gui")]
pub(super) async fn watch_adopted(
    inner: Arc<Mutex<DaemonState>>,
    app_handle: AppHandle,
    pid: u32,
    port: u16,
    bind: String,
) {
    let Some(message) = wait_for_adopted_death(&inner, pid, port, &bind).await else {
        return;
    };
    let payload = DaemonCrashedPayload {
        status: "crashed".into(),
        exit_code: None,
        message,
        last_error: None,
    };
    if let Err(e) = app_handle.emit("daemon://crashed", &payload) {
        eprintln!("[daemon] emit daemon://crashed failed: {e}");
    }
}

/// [`watch_adopted`] 的 web 形态对应物：没有事件总线，`/api/mcp/status` 轮询覆盖同一片表面。
pub(super) async fn watch_adopted_no_app(
    inner: Arc<Mutex<DaemonState>>,
    pid: u32,
    port: u16,
    bind: String,
) {
    let _ = wait_for_adopted_death(&inner, pid, port, &bind).await;
}

/// 等待子进程退出；更新状态并发 Tauri 事件。持监管者 mutex 的独立 Arc 克隆，
/// 故该任务能安然度过中间的多次重启。
#[cfg(feature = "gui")]
pub(super) async fn watch_exit(inner: Arc<Mutex<DaemonState>>, app_handle: AppHandle, pid: u32) {
    // 在锁内把 Child **取出来**，然后在 await `wait()` 前丢开 guard。跨着
    // `child.wait().await` 持 `inner.lock().await` 会把 `mcp_daemon_restart` 永久
    // 死锁——`restart()` 的 `self.inner.lock().await` 会永远排在这个监视器后面，
    // 而那边明明坐着一个健康的 daemon。取出的写法让 guard 在块末即释放，`wait()`
    // 无锁，restart / shutdown / snapshot 才能继续。
    let mut child = {
        let mut g = inner.lock().await;
        match g.child.take() {
            Some(c) => c,
            None => {
                // 监管者已在我们脚下把子进程 teardown 掉（例如调了 shutdown()）；
                // 无事可做。
                return;
            }
        }
    };
    let exit_status = match child.wait().await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(target: "mcp_daemon", "wait() failed: {e}");
            return;
        }
    };

    let exit_code = exit_status.code();
    let message = if let Some(code) = exit_code {
        format!("daemon exited with code {code}")
    } else {
        "daemon terminated by signal".to_string()
    };

    let payload = DaemonCrashedPayload {
        status: "crashed".into(),
        exit_code,
        message: message.clone(),
        last_error: None,
    };

    {
        let mut g = inner.lock().await;
        // 仅当本监视器观察的子进程 PID 仍等于当前监管者 PID 时才翻状态。重启会同时换掉
        // 两者；又因为 `teardown` 先清 `pid` 再 kill，连被有意 teardown 唤醒的监视器
        // 在此也只会看到 `None` 而保持安静。
        if watcher_owns_state(g.pid, pid) {
            g.status = DaemonStatus::Crashed { exit_code };
            g.last_error = Some(message.clone());
            g.pid = None;
            g.port = None;
            g.port_record = None;
        }
    }
    // 尽力发事件——即使事件总线因故已关闭，UI 也会在下一次 mcp_status 轮询时补上。
    if let Err(e) = app_handle.emit("daemon://crashed", &payload) {
        eprintln!("[daemon] emit daemon://crashed failed: {e}");
    }
}

/// [`watch_exit`] 的 web 形态对应物。同样的「锁内取走 Child、丢开 guard、
/// 再 await `wait()`」；唯一差别是没有 `AppHandle` 事件——web 形态没有 Tauri
/// 总线，`/api/mcp/status` 轮询覆盖同一片表面。
pub(super) async fn watch_exit_no_app(inner: Arc<Mutex<DaemonState>>, pid: u32) {
    let mut child = {
        let mut g = inner.lock().await;
        match g.child.take() {
            Some(c) => c,
            None => return,
        }
    };
    let exit_status = match child.wait().await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(target: "mcp_daemon", "wait() failed: {e}");
            return;
        }
    };
    let exit_code = exit_status.code();
    let message = if let Some(code) = exit_code {
        format!("daemon exited with code {code}")
    } else {
        "daemon terminated by signal".to_string()
    };
    {
        let mut g = inner.lock().await;
        if watcher_owns_state(g.pid, pid) {
            g.status = DaemonStatus::Crashed { exit_code };
            g.last_error = Some(message);
            g.pid = None;
            g.port = None;
            g.port_record = None;
        }
    }
}
