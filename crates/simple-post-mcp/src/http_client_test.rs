// 代理开关的判定：只有本机目标才关掉系统代理。
//
// 关早了，远端 `--url` 在只能走企业代理的网络里就出不去；关晚了，桥连自己起的
// 守护进程会被系统代理接走。故逐个名字钉住。

use super::is_loopback_base;

#[test]
fn the_three_loopback_names_bypass_the_proxy() {
    assert!(is_loopback_base("http://127.0.0.1:4173"));
    assert!(is_loopback_base("http://localhost:4173/"));
    assert!(is_loopback_base("http://[::1]:4173"));
    assert!(
        is_loopback_base("http://LOCALHOST:4173"),
        "host 判定与守护进程的 Host 守卫同源，大小写由那一处决定"
    );
}

#[test]
fn a_remote_target_keeps_the_environment_proxy() {
    assert!(!is_loopback_base("http://192.168.30.46:4173"));
    assert!(!is_loopback_base("https://simple-post.example.com"));
    assert!(!is_loopback_base("http://10.0.0.1:4173"));
}

#[test]
fn an_unparseable_base_url_is_treated_as_remote() {
    assert!(!is_loopback_base("127.0.0.1:4173"));
    assert!(!is_loopback_base(""));
}
