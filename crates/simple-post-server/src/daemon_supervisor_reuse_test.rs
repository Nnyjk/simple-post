//! 「配置一致就复用、不一致才重启」这条判断的回归网。
//!
//! `daemon_supervisor.rs` 的同级 `#[path]` 模块（以 `mod reuse_tests` 挂载）。
//! 断言的对象是纯函数与源码形状：不 spawn 进程、不绑端口、不碰 `mcp.port`。

use super::*;

/// 从 `src` 里截出 `marker` 之后的那一段，直到 `stop` 之前。
fn text_after<'a>(src: &'a str, marker: &str, stop: &str) -> &'a str {
    let start = src
        .find(marker)
        .unwrap_or_else(|| panic!("marker {marker:?} must exist in daemon_supervisor.rs"))
        + marker.len();
    let rest = &src[start..];
    let end = rest
        .find(stop)
        .unwrap_or_else(|| panic!("stop marker {stop:?} must exist in daemon_supervisor.rs"));
    &rest[..end]
}

#[test]
fn matching_fingerprints_adopt_the_running_daemon() {
    // 指纹一致：那个 daemon 正在服务我要的这份配置，收养它。
    assert_eq!(reuse_decision(Some("fp-1"), "fp-1"), ReuseDecision::Adopt);
}

#[test]
fn different_fingerprints_restart_the_running_daemon() {
    // 指纹不同：那个 daemon 服务的不是我要的这份配置，重启。
    assert_eq!(reuse_decision(Some("fp-1"), "fp-2"), ReuseDecision::Restart);
}

#[test]
fn a_record_without_a_fingerprint_cannot_be_judged_and_therefore_restarts() {
    // 旧端口文件里没有指纹这一项：判断不了，而判断不了的方向是重启。
    assert_eq!(reuse_decision(None, "fp-1"), ReuseDecision::Restart);
}

#[test]
fn no_adopt_branch_tears_the_running_daemon_down() {
    // 收养的意思就是不 kill、不重拉：收养那一支里不许出现 teardown。
    // 这一条是本任务的核心回归点——启动时无条件 teardown 会杀掉桌面应用起的
    // daemon，桌面侧的 MCP 客户端随之全部掉线。
    let src = include_str!("daemon_supervisor.rs");
    let mut rest = src;
    let mut checked = 0usize;
    while let Some(pos) = rest.find("ReuseDecision::Adopt =>") {
        let arm = &rest[pos + "ReuseDecision::Adopt =>".len()..];
        let end = arm
            .find("ReuseDecision::")
            .expect("an adopt branch must end at the next match branch");
        let arm = &arm[..end];
        assert!(
            !arm.contains("teardown"),
            "an adopt branch tears the running daemon down:\n{arm}"
        );
        checked += 1;
        rest = &rest[pos + "ReuseDecision::Adopt =>".len()..];
    }
    assert!(
        checked >= 2,
        "both reuse checks must have an adopt branch, got {checked}"
    );
}

#[test]
fn the_restart_branch_tears_the_old_daemon_down() {
    // 重启的那一支必须真的杀掉那个 daemon：只是不收养它却不杀，旧 daemon 会带着
    // 它的端口继续服务，而端口文件已经指向了新 PID。
    let src = include_str!("daemon_supervisor.rs");
    let arm = text_after(src, "ReuseDecision::Restart =>", "ReuseDecision::");
    assert!(
        arm.contains("teardown"),
        "the restart branch must tear the old daemon down:\n{arm}"
    );
}

#[test]
fn the_supervisor_fingerprints_the_actual_bearer_not_only_its_source() {
    // 凭据轮换回归：指纹必须带上实际口令/token 的摘要（由 http_config 计算），且 bearer
    // 要在算指纹之前解析好；否则口令/token 轮换后旧 daemon 仍被收养。
    let src = include_str!("daemon_supervisor.rs");
    let body = text_after(src, "async fn ensure_started_with", "async fn adopt");
    let bearer_at = body
        .find("let bearer: Option<String>")
        .expect("bearer must be resolved in ensure_started_with");
    let fp_at = body
        .find("config_fingerprint(&http_config, auth, bearer.as_deref())")
        .expect("fingerprint must include the resolved bearer");
    assert!(
        bearer_at < fp_at,
        "bearer must be resolved before the fingerprint is computed"
    );
}

#[test]
fn the_startup_path_holds_the_lock_before_probing_or_spawning() {
    // 并发 start 回归：探测端口记录、挑端口、spawn、写 mcp.port 必须全在同一把
    // 启动锁下，否则两个并发 start 会各起一个 daemon 并互相覆盖端口记录。
    let src = include_str!("daemon_supervisor.rs");
    let body = text_after(src, "async fn ensure_started_with", "async fn adopt");
    let lock_at = body
        .find("self.start_lock.lock().await")
        .expect("ensure_started_with must acquire the startup lock");
    let probe_at = body
        .find("port_registry::read_entry()")
        .expect("ensure_started_with must probe the port registry");
    let spawn_at = body
        .find(".spawn()")
        .expect("ensure_started_with must spawn");
    let write_at = body
        .find("port_registry::write_with_fingerprint")
        .expect("ensure_started_with must write the port record");
    assert!(
        lock_at < probe_at && probe_at < spawn_at && spawn_at < write_at,
        "startup lock must cover probe, spawn and port registration \
         (lock={lock_at}, probe={probe_at}, spawn={spawn_at}, write={write_at})"
    );
}

#[test]
fn the_spawn_path_writes_the_configuration_fingerprint_into_the_port_record() {
    // 端口记录里没有指纹，下一个监管者就判断不了这个 daemon 服务的是哪份配置，
    // 于是每次启动都会把它重启一遍。
    let src = include_str!("daemon_supervisor.rs");
    assert!(
        src.contains("write_with_fingerprint"),
        "the spawn path must write the configuration fingerprint into the port record"
    );
}
