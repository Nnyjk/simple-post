//! 配置指纹与「要不要重启」的回归网。
//!
//! `http_config.rs` 的同级 `#[path]` 模块（以 `mod tests` 挂载）。全部是对纯
//! 函数的断言：不碰数据库、不写文件。

use super::*;
use crate::domain::McpHttpConfig;

/// 一次性目录里的真实连接池——令牌生成与持久化要碰数据库。
fn temp_pool(tag: &str) -> DbPool {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "simple-post-http-config-{tag}-{}-{id}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    crate::db::init(&dir).expect("db init")
}

#[test]
fn remote_access_generates_and_reuses_a_bearer() {
    // `allowRemote` 打开时守护进程必须有闸；桌面形态没有用户口令，故令牌在这里生成。
    let pool = temp_pool("remote-token");
    let cfg = McpHttpConfig {
        allow_remote: true,
        ..McpHttpConfig::default()
    };
    crate::db::with_tx(&pool, |c| {
        crate::db::preferences::set_mcp_http_config(c, &cfg)
    })
    .expect("save config");

    let token = read_http_config_view(&pool, None)
        .expect("view")
        .bearer
        .expect("remote access must carry a bearer");
    assert_eq!(token.len(), 48, "24 字节随机数的十六进制形态");
    assert_eq!(
        read_http_config_view(&pool, None).expect("view").bearer,
        Some(token),
        "同一份配置不能每次读出不同的令牌"
    );
}

#[test]
fn loopback_without_a_password_has_no_bearer() {
    let pool = temp_pool("loopback-token");
    assert_eq!(
        read_http_config_view(&pool, None).expect("view").bearer,
        None
    );
    assert_eq!(
        read_http_config_view(&pool, Some("  "))
            .expect("view")
            .bearer,
        None,
        "空白口令按没有处理"
    );
}

#[test]
fn a_web_password_is_the_bearer_even_on_loopback() {
    // `serve-web --password` 的口令就是守护进程的闸，客户端片段要用同一个值。
    let pool = temp_pool("password-token");
    assert_eq!(
        read_http_config_view(&pool, Some(" s3cret "))
            .expect("view")
            .bearer
            .as_deref(),
        Some("s3cret")
    );
}

#[test]
fn the_fingerprint_bumps_with_the_remote_bearer_contract() {
    // v1 的 daemon 可能在没有口令的情况下监听 LAN；版本进位保证升级后它被重启而不是被收养。
    assert!(config_fingerprint(&McpHttpConfig::default(), BearerSource::None).contains("\"v\":3"));
}

#[test]
fn the_bearer_source_is_part_of_the_fingerprint() {
    // 同一份监听配置、不同来源的口令不是同一个 daemon：收养它就会把「它不认的 bearer」
    // 写进接入片段（桌面端与 serve-web 共用数据目录时的真实场景）。
    let cfg = McpHttpConfig::default();
    assert_ne!(
        config_fingerprint(&cfg, BearerSource::None),
        config_fingerprint(&cfg, BearerSource::Password)
    );
    assert_ne!(
        config_fingerprint(&cfg, BearerSource::Password),
        config_fingerprint(&cfg, BearerSource::RemoteToken)
    );
}

#[test]
fn a_daemon_started_with_another_password_is_restarted_not_adopted() {
    let cfg = McpHttpConfig::default();
    let entry = live_entry(
        33143,
        Some(config_fingerprint(&cfg, BearerSource::Password)),
    );
    assert!(requires_restart(
        &cfg,
        &cfg,
        Some(entry),
        BearerSource::RemoteToken
    ));
}

#[test]
fn the_same_configuration_always_produces_the_same_fingerprint() {
    let cfg = McpHttpConfig::default();
    assert_eq!(
        config_fingerprint(&cfg, BearerSource::None),
        config_fingerprint(&cfg, BearerSource::None)
    );
}

#[test]
fn a_different_mount_path_produces_a_different_fingerprint() {
    let base = McpHttpConfig::default();
    let other = McpHttpConfig {
        path: "/ai/mcp".into(),
        ..McpHttpConfig::default()
    };
    assert_ne!(
        config_fingerprint(&base, BearerSource::None),
        config_fingerprint(&other, BearerSource::None)
    );
}

#[test]
fn a_different_allowlist_produces_a_different_fingerprint() {
    let base = McpHttpConfig::default();

    let other_hosts = McpHttpConfig {
        allowed_hosts: vec!["studio.local".into()],
        ..McpHttpConfig::default()
    };
    assert_ne!(
        config_fingerprint(&base, BearerSource::None),
        config_fingerprint(&other_hosts, BearerSource::None)
    );

    let other_origins = McpHttpConfig {
        allowed_origins: vec!["https://claude.ai".into()],
        ..McpHttpConfig::default()
    };
    assert_ne!(
        config_fingerprint(&base, BearerSource::None),
        config_fingerprint(&other_origins, BearerSource::None)
    );
}

#[test]
fn the_order_of_the_allowlists_does_not_change_the_fingerprint() {
    // 那两张名单是成员判定，顺序不改变行为，故顺序不同不该触发重启。
    let a = McpHttpConfig {
        allowed_hosts: vec!["a.local".into(), "b.local".into()],
        ..McpHttpConfig::default()
    };
    let b = McpHttpConfig {
        allowed_hosts: vec!["b.local".into(), "a.local".into()],
        ..McpHttpConfig::default()
    };
    assert_eq!(
        config_fingerprint(&a, BearerSource::None),
        config_fingerprint(&b, BearerSource::None)
    );
}

/// 端口参与指纹。
///
/// 这条断言是「MCP 没按配置的端口启动」那个缺陷的防线：端口不参与指纹时，监管者会
/// 「收养」那个还在旧端口上服务的 daemon，于是改了端口也不生效。
#[test]
fn the_listener_port_takes_part_in_the_fingerprint() {
    let a = McpHttpConfig::default();
    let b = McpHttpConfig {
        port: 8765,
        ..McpHttpConfig::default()
    };
    assert_ne!(
        config_fingerprint(&a, BearerSource::None),
        config_fingerprint(&b, BearerSource::None)
    );
}

#[test]
fn the_bind_address_takes_part_in_the_fingerprint() {
    let a = McpHttpConfig::default();
    let b = McpHttpConfig {
        host: "0.0.0.0".into(),
        ..McpHttpConfig::default()
    };
    assert_ne!(
        config_fingerprint(&a, BearerSource::None),
        config_fingerprint(&b, BearerSource::None)
    );
}

// -------------------------------------------------------------------------
// 「要不要重启」
//
// MCP 的监听器**就是**守护进程，故只有一条判断：改任何一项都要重启它。
// -------------------------------------------------------------------------

/// 一条「还活着的 daemon」记录。PID 取当前进程，故 `is_pid_alive` 一定为真。
fn live_entry(port: u16, fingerprint: Option<String>) -> crate::port_registry::PortEntry {
    crate::port_registry::PortEntry {
        record: crate::port_registry::PortRecord {
            pid: std::process::id(),
            port,
            bind: "127.0.0.1".into(),
            started_at: 0,
            data_dir: "C:/tmp".into(),
            version: "test".into(),
        },
        config_fingerprint: fingerprint,
    }
}

#[test]
fn no_record_at_all_asks_for_a_restart() {
    // 判断不了的方向是重启。
    let cfg = McpHttpConfig::default();
    assert!(requires_restart(&cfg, &cfg, None, BearerSource::None));
}

#[test]
fn a_dead_record_asks_for_no_restart() {
    // 没有东西在服务，下一次 start 自然会取到新行，中间不需要重启步骤。
    let cfg = McpHttpConfig::default();
    let entry = crate::port_registry::PortEntry {
        record: crate::port_registry::PortRecord {
            pid: 0,
            port: 33143,
            bind: "127.0.0.1".into(),
            started_at: 0,
            data_dir: "C:/tmp".into(),
            version: "test".into(),
        },
        config_fingerprint: Some(config_fingerprint(&cfg, BearerSource::None)),
    };
    assert!(!requires_restart(
        &cfg,
        &cfg,
        Some(entry),
        BearerSource::None
    ));
}

#[test]
fn a_matching_fingerprint_asks_for_no_restart() {
    let cfg = McpHttpConfig::default();
    let entry = live_entry(33143, Some(config_fingerprint(&cfg, BearerSource::None)));
    assert!(!requires_restart(
        &cfg,
        &cfg,
        Some(entry),
        BearerSource::None
    ));
}

/// 改端口要重启：端口就是对外暴露的地址，端口变了 daemon 就不是在服务同一份配置。
#[test]
fn a_port_change_asks_for_a_restart() {
    let previous = McpHttpConfig::default();
    let new = McpHttpConfig {
        port: 54174,
        ..McpHttpConfig::default()
    };
    let entry = live_entry(
        33143,
        Some(config_fingerprint(&previous, BearerSource::None)),
    );
    assert!(requires_restart(
        &new,
        &previous,
        Some(entry),
        BearerSource::None
    ));
}

/// 旧记录里没有指纹时，配置里写死的端口必须与 daemon 实际在听的那个一致。
#[test]
fn a_configured_port_must_match_the_port_the_daemon_listens_on() {
    let previous = McpHttpConfig::default();
    let new = McpHttpConfig {
        port: 54174,
        ..McpHttpConfig::default()
    };
    assert!(requires_restart(
        &new,
        &previous,
        Some(live_entry(33143, None)),
        BearerSource::None
    ));
    assert!(!requires_restart(
        &new,
        &previous,
        Some(live_entry(54174, None)),
        BearerSource::None
    ));
}

/// 端口写 `0` 时由操作系统分配，与记录里的那个数无关，故两者不该被比较。
#[test]
fn an_os_assigned_port_is_never_compared_with_the_recorded_one() {
    let previous = McpHttpConfig::default();
    let new = McpHttpConfig::default();
    assert!(!requires_restart(
        &new,
        &previous,
        Some(live_entry(33143, None)),
        BearerSource::None
    ));
}

#[test]
fn the_bind_address_change_asks_for_a_restart() {
    let previous = McpHttpConfig::default();
    let new = McpHttpConfig {
        host: "0.0.0.0".into(),
        ..McpHttpConfig::default()
    };
    let entry = live_entry(
        33143,
        Some(config_fingerprint(&previous, BearerSource::None)),
    );
    assert!(requires_restart(
        &new,
        &previous,
        Some(entry),
        BearerSource::None
    ));
}

#[test]
fn a_remote_access_change_asks_for_a_restart() {
    let previous = McpHttpConfig::default();
    let new = McpHttpConfig {
        allow_remote: true,
        allowed_hosts: vec!["*".into()],
        allowed_origins: vec!["*".into()],
        ..McpHttpConfig::default()
    };
    let entry = live_entry(
        33143,
        Some(config_fingerprint(&previous, BearerSource::None)),
    );
    assert!(requires_restart(
        &new,
        &previous,
        Some(entry),
        BearerSource::None
    ));
}

#[test]
fn a_mount_path_change_asks_for_a_restart() {
    let previous = McpHttpConfig::default();
    let new = McpHttpConfig {
        path: "/ai/mcp".into(),
        ..McpHttpConfig::default()
    };
    let entry = live_entry(
        33143,
        Some(config_fingerprint(&previous, BearerSource::None)),
    );
    assert!(requires_restart(
        &new,
        &previous,
        Some(entry),
        BearerSource::None
    ));
}

#[test]
fn the_order_of_the_allowlists_does_not_ask_for_a_restart() {
    // 两张名单是成员判定，顺序不改变行为，故换个顺序不该要求重启。
    let previous = McpHttpConfig {
        allowed_hosts: vec!["a.local".into(), "b.local".into()],
        allowed_origins: vec!["https://claude.ai".into()],
        ..McpHttpConfig::default()
    };
    let new = McpHttpConfig {
        allowed_hosts: vec!["b.local".into(), "a.local".into()],
        allowed_origins: vec!["https://claude.ai".into()],
        ..McpHttpConfig::default()
    };
    assert!(!requires_restart(
        &new,
        &previous,
        Some(live_entry(33143, None)),
        BearerSource::None
    ));
}
