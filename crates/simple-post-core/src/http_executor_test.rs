use super::*;

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

// 线形状

/// `HttpResponse` 必须序列化为 camelCase。
/// 没有 `rename_all` 时 serde 发出 `duration_ms` / `size_bytes` / `content_type` /
/// `status_text`，而 `src/lib/http.ts` 读的是 `durationMs` / `sizeBytes` / `contentType` /
/// `statusText`——每个字段都读回 `undefined`，响应栏于是对每个请求都显示 `NaN s` 与
/// `0 B`。这种不匹配对状态码断言和看起来正常的页面都是隐形的。
#[test]
fn http_response_serialises_camel_case() {
    let r = HttpResponse {
        status: 200,
        status_text: "OK".into(),
        duration_ms: 42,
        size_bytes: 7,
        headers: vec![],
        request_headers: vec![],
        body: "{}".into(),
        body_base64: None,
        content_type: "application/json".into(),
        method: "GET".into(),
        url: "http://x/y".into(),
        truncated: false,
    };
    let v: serde_json::Value = serde_json::to_value(HttpResult::ok(r)).unwrap();
    let resp = &v["response"];
    for key in [
        "status",
        "statusText",
        "durationMs",
        "sizeBytes",
        "headers",
        "body",
        "contentType",
        "method",
        "url",
        "truncated",
    ] {
        assert!(
            !resp[key].is_null(),
            "`{key}` is missing — the TS side reads camelCase, not snake_case"
        );
    }
    // snake_case 的那些拼法也必须消失。
    for key in ["status_text", "duration_ms", "size_bytes", "content_type"] {
        assert!(
            resp[key].is_null(),
            "`{key}` should not be emitted; it is what the TS side never reads"
        );
    }
}

/// 0 不是「不设上限」：0 毫秒的超时会让请求立刻失败，0 KB 的上限会把整个 body 读进内存。
#[test]
fn zero_limits_fall_back_to_the_request_settings_defaults() {
    let defaults = crate::domain::RequestSettings::default();
    assert_eq!(
        effective_limits(0, 0),
        (defaults.timeout_ms, defaults.max_response_size_kb as u32)
    );
    assert_eq!(effective_limits(1_500, 7), (1_500, 7));
}

#[tokio::test]
async fn a_request_with_zero_limits_still_succeeds() {
    let (port, _raw) = spawn_raw_request_capture().await;
    let input = HttpRequestInput {
        method: "GET".into(),
        url: format!("http://127.0.0.1:{port}/health"),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 0,
        follow_redirects: true,
        max_response_size_kb: 0,
        tls: TlsSettings::default(),
    };

    let out = execute_with_policy(&input, OutboundPolicy::default()).await;
    assert!(out.ok, "0 必须按默认值执行：{:?}", out.error);
    assert!(!out.response.expect("a response").truncated);
}

// 出站 URL 策略

/// 默认策略不得破坏 API 客户端最常做的事：调一个 loopback 上的开发服务器。
#[test]
fn default_policy_allows_loopback_and_private() {
    for url in [
        "http://localhost:3000/api",
        "http://127.0.0.1:8080/healthz",
        "http://192.168.1.10:9000/orders",
        "http://10.0.0.5/internal",
    ] {
        assert_eq!(
            check_url(url, OutboundPolicy::default()),
            UrlVerdict::Allowed,
            "{url} must be allowed under the desktop default"
        );
    }
}

/// scheme 白名单在**两种**策略下都生效。`file://` 会把一个调试工具变成读本地文件的
/// 通道；没有 API 客户端需要它。
#[test]
fn non_http_schemes_are_always_refused() {
    for url in [
        "file:///C:/Windows/win.ini",
        "gopher://127.0.0.1:11211/",
        "ftp://example.com/x",
        "data:text/plain,hello",
    ] {
        assert!(
            matches!(
                check_url(url, OutboundPolicy::default()),
                UrlVerdict::Refused(_)
            ),
            "{url} must be refused even under the permissive default"
        );
        assert!(
            matches!(
                check_url(
                    url,
                    OutboundPolicy {
                        block_private_net: true
                    }
                ),
                UrlVerdict::Refused(_)
            ),
            "{url} must be refused under the strict policy"
        );
    }
}

/// Web 部署的策略恰好拒绝那些让服务端成为 SSRF 支点的网段。`169.254.169.254` 是云
/// 元数据端点。
#[test]
fn strict_policy_refuses_metadata_and_private_ranges() {
    let strict = OutboundPolicy {
        block_private_net: true,
    };
    for url in [
        "http://169.254.169.254/latest/meta-data/",
        "http://127.0.0.1:9999/admin",
        "http://10.0.0.1/",
        "http://192.168.1.1/",
        "http://0.0.0.0/",
        "http://100.64.0.1/",
        "http://[::1]/",
        "http://[fd00::1]/",
        "http://[fe80::1]/",
    ] {
        assert!(
            matches!(check_url(url, strict), UrlVerdict::Refused(_)),
            "{url} must be refused when private ranges are blocked"
        );
    }
}

#[test]
fn strict_policy_still_allows_public_addresses() {
    let strict = OutboundPolicy {
        block_private_net: true,
    };
    for url in [
        "https://api.github.com/user",
        "http://93.184.216.34/",
        "https://8.8.8.8/resolve",
    ] {
        assert_eq!(
            check_url(url, strict),
            UrlVerdict::Allowed,
            "{url} is public and must stay reachable"
        );
    }
}

/// 同步 `check_url` 只检查 IP 字面量，不解析主机名（它也是四处复用的同步入口）。
/// 发送路径必须走 `check_url_resolved` / 客户端自定义 resolver 才能挡住主机名绕过。
#[test]
fn sync_check_url_does_not_resolve_hostnames() {
    let strict = OutboundPolicy {
        block_private_net: true,
    };
    assert_eq!(
        check_url("http://intranet.example.com/api", strict),
        UrlVerdict::Allowed
    );
}

#[test]
fn ipv6_zone_literals_are_stripped_for_the_forbidden_ip_check() {
    let ip = literal_ip("[fe80::1%25eth0]").expect("IPv6 literal with zone");
    assert!(is_forbidden_ip(ip));
    assert_eq!(
        literal_ip("[93.184.216.34]"),
        Some("93.184.216.34".parse().unwrap())
    );
    let strict = OutboundPolicy {
        block_private_net: true,
    };
    assert!(matches!(
        check_url("http://[fe80::1%25eth0]/", strict),
        UrlVerdict::Refused(_)
    ));
}

#[tokio::test]
async fn resolved_hostnames_are_checked_under_strict_policy() {
    let strict = OutboundPolicy {
        block_private_net: true,
    };
    for url in ["http://localhost:3000/api", "http://localhost/"] {
        match check_url_resolved(url, strict).await {
            UrlVerdict::Refused(reason) => {
                assert!(reason.contains("SIMPLE_POST_BLOCK_PRIVATE_NET"), "{reason}");
                assert!(reason.contains(url), "reason should name the URL: {reason}");
            }
            UrlVerdict::Allowed => panic!("{url} resolves to loopback and must be refused"),
        }
    }
    assert_eq!(
        check_url_resolved("http://93.184.216.34/", strict).await,
        UrlVerdict::Allowed,
        "public IP literals do not need DNS"
    );
    assert_eq!(
        check_url_resolved("http://localhost:3000/api", OutboundPolicy::default()).await,
        UrlVerdict::Allowed,
        "the default desktop policy still allows loopback hostnames"
    );
}

#[tokio::test]
async fn unresolvable_hostnames_are_refused_under_strict_policy() {
    let strict = OutboundPolicy {
        block_private_net: true,
    };
    match check_url_resolved("http://host.invalid/api", strict).await {
        UrlVerdict::Refused(reason) => {
            assert!(reason.contains("host.invalid"), "{reason}");
            assert!(
                reason.contains("DNS") || reason.contains("resolve"),
                "{reason}"
            );
        }
        UrlVerdict::Allowed => panic!("an unresolvable hostname must fail closed"),
    }
}

#[test]
fn malformed_url_is_refused() {
    assert!(matches!(
        check_url("not a url", OutboundPolicy::default()),
        UrlVerdict::Refused(_)
    ));
}

#[tokio::test]
async fn execute_refuses_before_dialing() {
    // 绝不能尝试连接：结果是一个拒绝信封，而不是超时。
    let input = HttpRequestInput {
        method: "GET".into(),
        url: "file:///C:/Windows/win.ini".into(),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };
    let out = execute_with_policy(&input, OutboundPolicy::default()).await;
    assert!(!out.ok);
    let err = out.error.expect("refusal envelope");
    assert_eq!(err.kind, "network");
    assert!(err.message.contains("scheme"), "got: {}", err.message);
}

/// 严格策略在拨号前就拒绝解析到 loopback 的主机名。
#[tokio::test]
async fn execute_refuses_hostname_resolving_to_loopback_before_dialing() {
    let input = HttpRequestInput {
        method: "GET".into(),
        url: "http://localhost:9/health".into(),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };
    let out = execute_with_policy(
        &input,
        OutboundPolicy {
            block_private_net: true,
        },
    )
    .await;
    assert!(!out.ok);
    let err = out.error.expect("refusal envelope");
    assert_eq!(err.kind, "network");
    assert!(
        err.message.contains("SIMPLE_POST_BLOCK_PRIVATE_NET"),
        "got: {}",
        err.message
    );
}

/// 策略必须挺过一次重定向。
/// 逐跳重检不能省：只查初始 URL 时，一个回答 `302` 指向被禁地址的 URL
/// 照样能抵达它——正是这条策略存在的意义所要阻止的威胁。这里起一个真实的 loopback
/// 服务器朝元数据地址回 `302`，并断言那一跳被拒绝。
#[tokio::test]
async fn redirect_hop_is_re_checked_against_the_policy() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 302 Found\r\n\
                              Location: http://169.254.169.254/latest/meta-data/\r\n\
                              Content-Length: 0\r\n\r\n",
                    )
                    .await;
            });
        }
    });

    let input = HttpRequestInput {
        method: "GET".into(),
        // 初始 URL 用名字，经 reqwest 的显式 host override 指向本机测试服务器（不再做
        // DNS 解析），这样第一跳由客户端正常放行，测试只盯重定向目标那一跳。
        url: format!("http://bounce.test:{port}/bounce"),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };
    let policy = OutboundPolicy {
        block_private_net: true,
    };
    let client = base_client_builder(&input, policy)
        .expect("builder")
        .resolve(
            "bounce.test",
            std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        )
        .build()
        .expect("client");

    let err = client
        .get(&input.url)
        .send()
        .await
        .expect_err("redirect to a forbidden IP must be refused");
    let message = describe_reqwest_error(&err);
    // reqwest 把被拒的一跳报成 "error following redirect"；一个*被跟随*到不可达元数据
    // 地址的跳则会超时并读成 "error sending request"。这个区别正是它成为逐跳重检的
    // 真测试的原因。
    assert!(
        message.contains("error following redirect"),
        "expected the redirect to be refused rather than followed, got: {message}"
    );
}

/// 重定向到**主机名**（解析到 loopback）同样要在那一跳被拦住：重定向策略只看 URL，
/// 真正挡住它的是挂在客户端上的 `PrivateNetResolver`。
#[tokio::test]
async fn redirect_to_a_hostname_resolving_to_loopback_is_refused() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let port = port;
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                if request.contains("/inner") {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .await;
                } else {
                    let response = format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/inner\r\nContent-Length: 0\r\n\r\n"
                    );
                    let _ = sock.write_all(response.as_bytes()).await;
                }
            });
        }
    });

    let input = HttpRequestInput {
        method: "GET".into(),
        url: format!("http://bounce.test:{port}/bounce"),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };
    let policy = OutboundPolicy {
        block_private_net: true,
    };
    let client = base_client_builder(&input, policy)
        .expect("builder")
        .resolve(
            "bounce.test",
            std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        )
        .build()
        .expect("client");

    let err = client
        .get(&input.url)
        .send()
        .await
        .expect_err("redirect hostname resolving to loopback must be refused");
    let message = describe_reqwest_error(&err);
    assert!(
        message.contains("SIMPLE_POST_BLOCK_PRIVATE_NET"),
        "expected the loopback hostname on the redirect hop to be refused, got: {message}"
    );
}

// 线上那一份请求头
//
// 下面这一组把「上报的请求头」与「线路上的原始字节」逐条比对。响应详情页要展示的是
// 线上那一份，故这两者必须一致：传输层补的 `host` / `content-length` /
// `accept-encoding` 若漏报或写错，界面展示的就是一份假的请求。

/// 起一个服务器，把这次请求的**原始字节**原样交回来。
///
/// 用裸 TCP：只有原始字节能回答「线上到底发了哪些头」，任何 HTTP 框架都会把它们
/// 解析后重新组织，那样就问不到原问题了。
async fn spawn_raw_request_capture() -> (u16, oneshot::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let Ok((mut sock, _)) = listener.accept().await else {
            return;
        };
        let raw = read_raw_request(&mut sock).await;
        let _ = sock
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Type: application/json\r\n\r\n{}",
            )
            .await;
        let _ = tx.send(raw);
    });
    (port, rx)
}

/// 把请求读到完：请求头读到 `\r\n\r\n`，再按 `content-length` 补上请求体。
///
/// 请求体必须一并读完：服务端提前回响应而客户端还在写 body 时，那次请求会以
/// 连接错误收场，测的就不是请求头了。
async fn read_raw_request(sock: &mut TcpStream) -> String {
    let mut seen: Vec<u8> = Vec::new();
    let mut buf = [0u8; 4096];
    let mut head_end: Option<usize> = None;
    while head_end.is_none() {
        let Ok(n) = sock.read(&mut buf).await else {
            break;
        };
        if n == 0 {
            break;
        }
        seen.extend_from_slice(&buf[..n]);
        head_end = seen
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|p| p + 4);
    }
    let Some(head_end) = head_end else {
        return String::from_utf8_lossy(&seen).to_string();
    };
    let head = String::from_utf8_lossy(&seen[..head_end]).to_string();
    let want = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while seen.len() - head_end < want {
        let Ok(n) = sock.read(&mut buf).await else {
            break;
        };
        if n == 0 {
            break;
        }
        seen.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&seen).to_string()
}

/// 把原始请求头解析成 `(小写名字, 值)` 的列表。
fn parse_raw_headers(raw: &str) -> Vec<(String, String)> {
    raw.lines()
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.trim().to_ascii_lowercase(), v.trim().to_string()))
        })
        .collect()
}

/// 上报的请求头必须与线路上的原始字节逐条相同。
///
/// 传输层会补 `host`、`content-length` 与 `accept-encoding`，调用方看不见它们；
/// 响应详情页要展示「实际发出去的请求」，故 executor 必须把它们一并报上来。
#[tokio::test]
async fn the_reported_request_headers_are_the_ones_on_the_wire() {
    let (port, raw_rx) = spawn_raw_request_capture().await;
    let input = HttpRequestInput {
        method: "POST".into(),
        url: format!("http://127.0.0.1:{port}/api/orders?page=1"),
        headers: vec![
            ("X-Token".into(), "demo-token-001".into()),
            ("Content-Type".into(), "application/json".into()),
        ],
        body: Some("{\"orderId\":\"42\"}".into()),
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };

    let out = execute_with_policy(&input, OutboundPolicy::default()).await;
    let raw = raw_rx.await.expect("the server must capture the request");
    let wire = parse_raw_headers(&raw);
    let reported = out
        .response
        .expect("a response")
        .request_headers
        .iter()
        .map(|e| (e[0].to_ascii_lowercase(), e[1].clone()))
        .collect::<Vec<_>>();

    assert_eq!(
        reported, wire,
        "the reported request headers must be the ones on the wire.\n\
         raw request:\n{raw}"
    );
}

/// 没有请求体时线上没有 `content-length`，上报的那一份也不该有。
#[tokio::test]
async fn a_request_without_a_body_reports_no_content_length() {
    let (port, raw_rx) = spawn_raw_request_capture().await;
    let input = HttpRequestInput {
        method: "GET".into(),
        url: format!("http://127.0.0.1:{port}/health"),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };

    let out = execute_with_policy(&input, OutboundPolicy::default()).await;
    let raw = raw_rx.await.expect("the server must capture the request");
    let reported = out
        .response
        .expect("a response")
        .request_headers
        .iter()
        .map(|e| (e[0].to_ascii_lowercase(), e[1].clone()))
        .collect::<Vec<_>>();

    assert_eq!(reported, parse_raw_headers(&raw), "raw request:\n{raw}");
    assert!(
        !reported.iter().any(|(k, _)| k == "content-length"),
        "there is no body, so there is no content-length on the wire"
    );
}

/// 调用方自己写过的头不补第二条：线路上发出去的是调用方那一份。
#[tokio::test]
async fn a_caller_supplied_host_header_is_not_duplicated() {
    let (port, raw_rx) = spawn_raw_request_capture().await;
    let input = HttpRequestInput {
        method: "GET".into(),
        url: format!("http://127.0.0.1:{port}/health"),
        headers: vec![("Host".into(), "example.test".into())],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };

    let out = execute_with_policy(&input, OutboundPolicy::default()).await;
    let raw = raw_rx.await.expect("the server must capture the request");
    let reported = out
        .response
        .expect("a response")
        .request_headers
        .iter()
        .map(|e| (e[0].to_ascii_lowercase(), e[1].clone()))
        .collect::<Vec<_>>();

    assert_eq!(reported, parse_raw_headers(&raw), "raw request:\n{raw}");
    assert_eq!(
        reported.iter().filter(|(k, _)| k == "host").count(),
        1,
        "the caller's host header is the only one on the wire"
    );
}

/// 上传通道没有字节也不关闭（半开客户端）时，发包前的检查不能永久挂住。
///
/// 通道的写入方读到请求体结尾才关通道；半开连接永远读不完，故等待按 `timeoutMs` 收尾，
/// 超时按「带了没人接收的字节」拒绝。
#[tokio::test]
async fn a_half_open_upload_channel_does_not_pin_the_sender() {
    let input = HttpRequestInput {
        method: "POST".into(),
        url: "http://127.0.0.1:9/upload".into(),
        headers: vec![],
        body: Some("{\"a\":1}".into()),
        body_mode: BodyMode::Json,
        timeout_ms: 200,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };
    let (tx, rx) = tokio::sync::mpsc::channel::<crate::multipart::UploadFrame>(4);

    let out = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        execute_with_uploads(&input, OutboundPolicy::default(), None, Some(rx)),
    )
    .await
    .expect("the check must not wait forever");
    drop(tx);

    assert!(!out.ok, "a body that declares no file has nothing to send");
    let error = out.error.expect("an error, not a response");
    assert!(
        error.message.contains("the request carries uploaded files"),
        "{:?}",
        error.message
    );
}

// parse_method

#[test]
fn parse_method_known_verbs_uppercase() {
    assert_eq!(parse_method("get"), reqwest::Method::GET);
    assert_eq!(parse_method("POST"), reqwest::Method::POST);
    assert_eq!(parse_method("Put"), reqwest::Method::PUT);
    assert_eq!(parse_method("DELETE"), reqwest::Method::DELETE);
    assert_eq!(parse_method("patch"), reqwest::Method::PATCH);
    assert_eq!(parse_method("HEAD"), reqwest::Method::HEAD);
    assert_eq!(parse_method("options"), reqwest::Method::OPTIONS);
}

#[test]
fn parse_method_unparseable_falls_back_to_get() {
    // 防御性的：一个前端 bug 不该让这个 command 500。
    // `from_bytes` 对任何 token 形状的 ASCII 都满意（如 "PROPFIND" 原样通过——见下面的
    // `parse_method_custom_verb_passes_through` 测试），故真正回退到 GET 的只有确实解析
    // 不出的输入（空串，或含空白这类非法字符的 token）。
    assert_eq!(parse_method(""), reqwest::Method::GET);
    assert_eq!(parse_method("BAD METHOD"), reqwest::Method::GET);
}

#[test]
fn parse_method_custom_verb_passes_through() {
    // `from_bytes` 对任何 token 形状的 ASCII 都成功；只在真正解析不出的输入上回退到 GET。
    let m = parse_method("PROPFIND");
    assert_eq!(m, reqwest::Method::from_bytes(b"PROPFIND").unwrap());
}

// truncate_body

#[test]
fn truncate_body_under_cap_is_unchanged() {
    let (out, truncated) = truncate_body("hello".to_string(), 1024);
    assert_eq!(out, "hello");
    assert!(!truncated);
}

#[test]
fn truncate_body_zero_max_means_no_cap() {
    // 0 按文档注释即「功能关闭」；无论多长都原样返回 body。
    let big = "x".repeat(10_000);
    let (out, truncated) = truncate_body(big.clone(), 0);
    assert_eq!(out, big);
    assert!(!truncated);
}

#[test]
fn truncate_body_at_cap_adds_marker() {
    let big = "a".repeat(2000);
    let (out, truncated) = truncate_body(big, 100);
    assert!(truncated);
    assert!(out.contains("[truncated at 100 bytes"));
    // 标记追加在切片之上；切片本身恰好是 `cap` 个 rune。
    assert!(out.starts_with(&"a".repeat(100)));
}

#[test]
fn truncate_body_respects_utf8_char_boundary() {
    // 中日韩字符在 UTF-8 里各 3 字节。在 4 处切会切掉半个 rune——我们期望回退到 3。
    let body = "你好你好".to_string(); // 共 12 字节
    let (out, truncated) = truncate_body(body, 4);
    assert!(truncated);
    // 应当是一个完整的「你」加上标记，而不是半个坏 rune。
    assert!(out.starts_with("你"));
    assert!(out.contains("[truncated"));
    // 没有孤立的续字节（否则会以 U+FFFD 出现）；这里保持简单，只断言切片前缀是合法 UTF-8。
    assert!(std::str::from_utf8(out.as_bytes()).is_ok());
}

#[test]
fn truncate_body_exact_cap_is_not_truncated() {
    // 边界情形：`body.len() <= max_bytes` 是不截断那一支；标记不应出现。
    let body = "abcde".to_string(); // 5 字节
    let (out, truncated) = truncate_body(body, 5);
    assert_eq!(out, "abcde");
    assert!(!truncated);
}

// 响应的形态判据

/// `text/plain` 的响应即便字节非法 UTF-8，也仍是**文本形态**。
///
/// 读回来的字节是按体积上限裁过的，裁点落在某个多字节字符中间时，一个纯文本响应读回来
/// 也是非法 UTF-8。只看字节会把这样的文本误判成二进制，于是界面给一段正文弹出「下载
/// 文件」的卡片。故判据先问 Content-Type：它说这是文本，那就是文本。
#[test]
fn a_text_content_type_stays_text_even_when_the_bytes_are_not_utf8() {
    // 「你」的前两个字节：单独放在一起不是合法 UTF-8。
    let raw = vec![0xE4, 0xBD];
    let payload = split_response_payload(raw, 1024, "text/plain; charset=utf-8");
    assert!(
        payload.base64.is_none(),
        "Content-Type 说它是文本，就该给文本形态"
    );
}

/// `application/octet-stream` 的响应字节非法 UTF-8 时是**二进制形态**。
///
/// 这是上条的反面：Content-Type 没说它是文本，字节也不是合法 UTF-8，两个判据都说不，
/// 于是给 base64 那一份。
#[test]
fn a_binary_content_type_with_invalid_utf8_bytes_is_binary() {
    let raw = vec![0x00, 0xFF, 0xFE];
    let payload = split_response_payload(raw, 1024, "application/octet-stream");
    let base64 = payload.base64.expect("非法 UTF-8 的字节该走 base64 形态");
    assert_eq!(base64, "AP/+");
    assert!(payload.text.is_empty());
    assert_eq!(payload.bytes, 3);
}

/// `application/octet-stream` 的字节**恰好**是合法 UTF-8 时，给文本形态。
///
/// 判据的顺序是「先问 Content-Type，再问字节」：Content-Type 没说它是文本，才轮到字节
/// 说话。字节说得清，那就是文本。
#[test]
fn a_binary_content_type_with_valid_utf8_bytes_is_text() {
    let raw = b"plain ascii".to_vec();
    let payload = split_response_payload(raw, 1024, "application/octet-stream");
    assert!(payload.base64.is_none());
    assert_eq!(payload.text, "plain ascii");
}

/// 哪些 Content-Type 算文本。
///
/// `application/octet-stream`、`image/*`、`application/pdf`、`application/zip` 都不算：它们的
/// 内容是字节，宽松解码会把它们弄坏。
///
/// `image/svg+xml` **算**文本：它就是 XML，而 XML 是文本。后端因此把 SVG 放进文本形态，
/// 界面仍按 Content-Type 把它当图片渲染——那两件事互不矛盾。
#[test]
fn textual_content_types_are_the_ones_that_carry_text() {
    for ct in [
        "text/plain",
        "text/html; charset=utf-8",
        "application/json",
        "application/problem+json",
        "application/xml",
        "image/svg+xml",
        "application/javascript",
        "application/x-www-form-urlencoded",
    ] {
        assert!(is_textual_content_type(ct), "{ct} 该算文本");
    }

    for ct in [
        "application/octet-stream",
        "image/png",
        "image/jpeg",
        "application/pdf",
        "application/zip",
        "",
    ] {
        assert!(!is_textual_content_type(ct), "{ct} 不该算文本");
    }
}

/// 二进制形态按**字节**裁，文本形态按**字符边界**裁。
///
/// 二进制给的是原始字节，字符边界对它没有意义；文本那份已经被宽松解码过，按字节裁会切出
/// 半个字符。
///
/// 二进制形态的样本必须是非法 UTF-8：字节合法时后端给的是文本形态（见上一条规则），
/// 裁法也就跟着变成按字符裁了。
#[test]
fn the_binary_form_is_truncated_by_bytes_and_the_text_form_by_characters() {
    let binary_raw = vec![0xE4, 0xBD, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
    let binary = split_response_payload(binary_raw, 5, "application/octet-stream");
    assert!(binary.truncated);
    assert_eq!(binary.bytes, 5, "二进制形态按字节裁，正好 5 字节");

    let text_raw = "你好你好".as_bytes().to_vec(); // 12 字节
    let text = split_response_payload(text_raw, 5, "text/plain");
    assert!(text.truncated);
    // 3 字节一个「你」：5 字节里放得下一个完整的字，按字节裁会切出半个字。
    assert!(text.text.starts_with('你'), "got: {}", text.text);
    assert!(text.text.contains("[truncated"));
}

// HttpResult 辅助函数

#[test]
fn http_result_ok_carries_response_only() {
    let r = HttpResult::ok(HttpResponse {
        status: 200,
        status_text: "OK".into(),
        duration_ms: 12,
        size_bytes: 3,
        headers: vec![["content-type".into(), "text/plain".into()]],
        request_headers: vec![],
        body: "hi!".into(),
        body_base64: None,
        content_type: "text/plain".into(),
        method: "GET".into(),
        url: "http://x".into(),
        truncated: false,
    });
    assert!(r.ok);
    assert!(r.response.is_some());
    assert!(r.error.is_none());
}

#[test]
fn http_result_err_carries_error_only() {
    let r = HttpResult::err("network", "dns blew up");
    assert!(!r.ok);
    assert!(r.response.is_none());
    let err = r.error.unwrap();
    assert_eq!(err.kind, "network");
    assert_eq!(err.message, "dns blew up");
}

// 响应体读取——「读取时上限」
//
// 下面这几条分别钉住：裁剪结果与整读逐字节一致、上限处的 UTF-8 字符边界回退、
// 带 Content-Length 与 chunked 两条路都在上限处收手。

/// 截断标记文案。它是前后端都看得见的契约（前端响应视图会显示它），故测试直接写死一份，
/// 不从实现里引用——从实现里引用的话，实现改了文案测试也一起变，钉不住任何东西。
const TRUNCATION_MARKER_1KB: &str = "\n\n[truncated at 1024 bytes by Tauri HTTP layer]";

/// 响应头里怎么声明长度。两条路都要覆盖：声明了长度的响应服务端**知道**自己会发多少，
/// chunked 的响应完全不声明——后者只能靠边读边计数来统计长度。
#[derive(Clone, Debug)]
enum BodyFraming {
    /// `Content-Length: N`。
    ContentLength,
    /// `Transfer-Encoding: chunked`。
    Chunked,
}

/// 服务器要送的 body。
#[derive(Clone, Debug)]
enum BodyPlan {
    /// 固定的一份 body，发完就结束响应。
    Fixed { framing: BodyFraming, body: Vec<u8> },
    /// 永远发下去，服务端不结束响应：只有客户端主动收手（断开连接），服务器才会停下来。
    ///
    /// 证据是「客户端在超时之前就拿到了响应」。不用「服务器写出去多少字节」当证据：
    /// Windows 的 TCP 接收缓冲区会自动扩容，字节数那条证据在 Windows 上不成立。
    Endless {
        framing: BodyFraming,
        /// 循环发送的这一块。
        chunk: Vec<u8>,
    },
}

/// 服务器把 body 实际写出去了多少字节，以及它是不是因为「写不出去」而停下。
#[derive(Debug, Clone, Copy)]
struct ServerStats {
    body_bytes_written: u64,
    /// 写不动了（客户端断开或不再收数据）→ 服务器收工。
    stopped: bool,
}

/// 起一个本地 HTTP 服务器：回一份 body，并报告 body 实际写出去了多少字节。
///
/// 用裸 TCP 而不是某个测试框架：http_executor 只跟 reqwest 说话，而这里要控制的恰恰是
/// 「响应头长什么样」与「body 怎么分块送过去」——`Content-Length` 与 chunked 两条路的
/// 差异全在这些细节里，测试框架会把它们藏起来。
///
/// 只统计**第一个**连接的写入量：后来的连接是同一台服务器上另一次请求（例如
/// `legacy_fetch` 对照用的那次），不该混进统计。
async fn spawn_body_server(plan: BodyPlan) -> (u16, oneshot::Receiver<ServerStats>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = oneshot::channel();
    let mut first = Some(tx);
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                break;
            };
            let plan = plan.clone();
            let reporter = first.take();
            tokio::spawn(async move {
                let mut sock = sock;
                read_request_head(&mut sock).await;
                let stats = write_response(&mut sock, plan).await;
                if let Some(tx) = reporter {
                    let _ = tx.send(stats);
                }
            });
        }
    });
    (port, rx)
}

/// 把请求头读到 `\r\n\r\n` 为止。响应必须等请求头读完再发，否则客户端会先收到响应。
async fn read_request_head(sock: &mut TcpStream) {
    let mut seen: Vec<u8> = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let Ok(n) = sock.read(&mut buf).await else {
            return;
        };
        if n == 0 {
            return;
        }
        seen.extend_from_slice(&buf[..n]);
        if seen.windows(4).any(|w| w == b"\r\n\r\n") {
            return;
        }
        if seen.len() > 64 * 1024 {
            return;
        }
    }
}

/// 带超时的写：客户端不再收数据时，写会一直阻塞而不是报错，故超时也要算「写不出去」。
async fn write_with_timeout(sock: &mut TcpStream, data: &[u8]) -> Result<usize, ()> {
    match tokio::time::timeout(Duration::from_secs(5), sock.write(data)).await {
        Ok(Ok(n)) => Ok(n),
        Ok(Err(_)) => Err(()),
        Err(_) => Err(()),
    }
}

/// 写一个 chunked 块。返回 false 表示写不出去（客户端已经不在了）。
async fn write_chunk(sock: &mut TcpStream, part: &[u8]) -> bool {
    let head = format!("{:x}\r\n", part.len());
    if sock.write_all(head.as_bytes()).await.is_err() {
        return false;
    }
    // 块必须整块写出去：写一半就断会让 chunked 的分帧坏掉，客户端会报协议错误。
    match write_with_timeout(sock, part).await {
        Ok(n) if n == part.len() => {}
        _ => return false,
    }
    sock.write_all(b"\r\n").await.is_ok()
}

/// 写响应头与 body，返回 body 实际写出去了多少字节、以及服务器是不是因为写不出去而停下。
///
/// 写入用 `write` 而不是 `write_all`：客户端在上限处收手并断开连接后，我们需要知道它到底
/// 写出去多少（`write_all` 要么全写完要么什么都不算），否则「客户端提前收手」这条断言就
/// 没有证据。
async fn write_response(sock: &mut TcpStream, plan: BodyPlan) -> ServerStats {
    let head = match &plan {
        BodyPlan::Fixed {
            framing: BodyFraming::ContentLength,
            body,
        } => format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n",
            body.len()
        ),
        BodyPlan::Fixed {
            framing: BodyFraming::Chunked,
            ..
        } => {
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n"
                .to_string()
        }
        BodyPlan::Endless {
            framing: BodyFraming::ContentLength,
            ..
        } => {
            // 声明一个极大的长度：客户端读到上限就断开，不会注意到这个长度对不上。
            "HTTP/1.1 200 OK\r\nContent-Length: 1073741824\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n"
                .to_string()
        }
        BodyPlan::Endless {
            framing: BodyFraming::Chunked,
            ..
        } => {
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n"
                .to_string()
        }
    };
    if sock.write_all(head.as_bytes()).await.is_err() {
        return ServerStats {
            body_bytes_written: 0,
            stopped: true,
        };
    }

    let mut written: u64 = 0;
    let mut stopped = false;
    match plan {
        BodyPlan::Fixed { framing, body } => match framing {
            BodyFraming::ContentLength => {
                while written < body.len() as u64 {
                    match write_with_timeout(sock, &body[written as usize..]).await {
                        Ok(0) | Err(()) => {
                            stopped = true;
                            break;
                        }
                        Ok(n) => written += n as u64,
                    }
                }
            }
            BodyFraming::Chunked => {
                for part in body.chunks(64 * 1024) {
                    if !write_chunk(sock, part).await {
                        stopped = true;
                        break;
                    }
                    written += part.len() as u64;
                }
            }
        },
        BodyPlan::Endless { framing, chunk } => loop {
            match framing {
                BodyFraming::ContentLength => match write_with_timeout(sock, &chunk).await {
                    Ok(0) | Err(()) => {
                        stopped = true;
                        break;
                    }
                    Ok(n) => written += n as u64,
                },
                BodyFraming::Chunked => {
                    if !write_chunk(sock, &chunk).await {
                        stopped = true;
                        break;
                    }
                    written += chunk.len() as u64;
                }
            }
        },
    }
    ServerStats {
        body_bytes_written: written,
        stopped,
    }
}

/// 对照读法：把整个 body 读进内存，再交给 `truncate_body` 裁。
///
/// 测试拿它当基线：流式读取的裁剪结果必须与它逐字节相同。
async fn legacy_fetch(url: &str, max_bytes: u64) -> (String, bool) {
    let res = reqwest::Client::new().get(url).send().await.unwrap();
    let text = res.text().await.unwrap();
    truncate_body(text, max_bytes)
}

/// 流式读取的裁剪结果必须与对照读法（`res.text()` 之后交给 `truncate_body`）逐字节一致。
///
/// 上限之内的内容、UTF-8 字符边界的回退位置、以及 `truncated` 标记，三样都要对上：同一个
/// 响应在桌面形态与 web 形态下必须长得一模一样，而这两条形态走的是同一个
/// `execute_with_policy`。
///
/// 用的样本覆盖了几种容易出错的切点：多字节 rune 正好压在上限上、4 字节的 emoji 压在上限
/// 上、非法 UTF-8 落在上限之前、非法 UTF-8 正好压在上限上、恰好等于上限、只比上限多一个
/// 字节。
#[tokio::test]
async fn streamed_body_matches_legacy_truncation_byte_for_byte() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("纯 ASCII 且远超上限", b"a".repeat(2048)),
        ("多字节 rune 正好压在上限上", {
            // 「你」占 3 字节，从第 1023 字节开始：上限 1024 落在它中间。
            let mut v = b"a".repeat(1023);
            v.extend_from_slice("你好".as_bytes());
            v.extend_from_slice(&b"b".repeat(64));
            v
        }),
        ("4 字节的 emoji 正好压在上限上", {
            // emoji 占 4 字节，从第 1021 字节开始：上限 1024 落在它中间。
            let mut v = b"a".repeat(1021);
            v.extend_from_slice("😀".as_bytes());
            v.extend_from_slice(&b"b".repeat(64));
            v
        }),
        ("非法 UTF-8 落在上限之前", {
            let mut v = b"a".repeat(1000);
            v.extend_from_slice(&[0xFF, 0xFE, 0x80]);
            v.extend_from_slice(&b"b".repeat(200));
            v
        }),
        ("非法 UTF-8 正好压在上限上", {
            let mut v = b"a".repeat(1022);
            v.extend_from_slice(&[0xFF, 0xFF]);
            v.extend_from_slice(&b"b".repeat(200));
            v
        }),
        ("恰好等于上限", b"c".repeat(1024)),
        ("只比上限多一个字节", b"d".repeat(1025)),
    ];

    for (name, body) in cases {
        let (port, _stats) = spawn_body_server(BodyPlan::Fixed {
            framing: BodyFraming::ContentLength,
            body: body.clone(),
        })
        .await;
        let url = format!("http://127.0.0.1:{port}/case");

        let input = HttpRequestInput {
            method: "GET".into(),
            url: url.clone(),
            headers: vec![],
            body: None,
            body_mode: BodyMode::None,
            timeout_ms: 10_000,
            follow_redirects: true,
            max_response_size_kb: 1,
            tls: TlsSettings::default(),
        };
        let out = execute_with_policy(&input, OutboundPolicy::default()).await;
        let resp = out
            .response
            .unwrap_or_else(|| panic!("{name}: 期望拿到一个响应，实际是 {:?}", out.error));

        let legacy = legacy_fetch(&url, 1024).await;
        assert_eq!(
            resp.body, legacy.0,
            "{name}: 裁剪后的 body 与对照读法不一致"
        );
        assert_eq!(
            resp.truncated, legacy.1,
            "{name}: truncated 标记与对照读法不一致"
        );
    }
}

/// 上限处的切点落在一个多字节 rune 中间时，切点必须退到 rune 之前。
///
/// 「你」占 3 字节：从第 1023 字节开始放它，上限 1024 就落在它中间。裁出来的前缀因此是
/// 1023 字节，而不是「1024 字节里夹半个 rune」——半个 rune 在 JSON 里是非法的，前端解析器
/// 会直接报错。
#[tokio::test]
async fn cut_at_the_limit_backs_off_to_the_rune_boundary() {
    let mut payload = b"a".repeat(1023);
    payload.extend_from_slice("你好".as_bytes());
    payload.extend_from_slice(&b"b".repeat(64));

    let (port, _stats) = spawn_body_server(BodyPlan::Fixed {
        framing: BodyFraming::ContentLength,
        body: payload,
    })
    .await;
    let input = HttpRequestInput {
        method: "GET".into(),
        url: format!("http://127.0.0.1:{port}/rune"),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 10_000,
        follow_redirects: true,
        max_response_size_kb: 1,
        tls: TlsSettings::default(),
    };
    let out = execute_with_policy(&input, OutboundPolicy::default()).await;
    let resp = out.response.expect("期望拿到一个响应");

    assert!(
        resp.truncated,
        "1024 字节上限遇到 1087 字节的 body 必须被标记为已截断"
    );
    let prefix = resp
        .body
        .strip_suffix(TRUNCATION_MARKER_1KB)
        .expect("裁剪后的 body 必须以截断标记结尾");
    assert_eq!(
        prefix.len(),
        1023,
        "切点必须退到「你」之前，而不是切在它中间"
    );
    assert!(prefix.ends_with('a'), "前缀应停在 ASCII 上");
    assert!(
        std::str::from_utf8(prefix.as_bytes()).is_ok(),
        "前缀必须是合法 UTF-8，不能含半个 rune"
    );
}

/// 恰好等于上限的响应体不裁：这条边界决定了 `truncated` 标记在多长时出现。
#[tokio::test]
async fn body_exactly_at_the_limit_is_not_truncated() {
    let payload = b"e".repeat(1024);
    let (port, _stats) = spawn_body_server(BodyPlan::Fixed {
        framing: BodyFraming::ContentLength,
        body: payload.clone(),
    })
    .await;
    let input = HttpRequestInput {
        method: "GET".into(),
        url: format!("http://127.0.0.1:{port}/exact"),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 10_000,
        follow_redirects: true,
        max_response_size_kb: 1,
        tls: TlsSettings::default(),
    };
    let out = execute_with_policy(&input, OutboundPolicy::default()).await;
    let resp = out.response.expect("期望拿到一个响应");

    assert!(!resp.truncated, "恰好 1024 字节不应被标记为已截断");
    assert_eq!(resp.body, String::from_utf8_lossy(&payload));
    assert!(!resp.body.contains("[truncated"), "不应出现截断标记");
}

/// 带 `Content-Length` 的超大响应：客户端必须在上限处收手，不能把整个 body 收进内存。
///
/// 服务端**不结束**响应（一直发下去），于是「客户端收手了」有了一个不依赖平台行为的证据：
/// 客户端在请求超时（3 秒）之前就拿到了响应。
///
/// 请求超时故意设成 3 秒：它比「读完上限」所需的时间长得多，却比测试愿意等的时间短。
#[tokio::test]
async fn oversized_content_length_response_stops_reading_at_the_limit() {
    let chunk = b"a".repeat(64 * 1024);
    let (port, stats_rx) = spawn_body_server(BodyPlan::Endless {
        framing: BodyFraming::ContentLength,
        chunk: chunk.clone(),
    })
    .await;
    let input = HttpRequestInput {
        method: "GET".into(),
        url: format!("http://127.0.0.1:{port}/big"),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 3_000,
        follow_redirects: true,
        max_response_size_kb: 1,
        tls: TlsSettings::default(),
    };
    let out = execute_with_policy(&input, OutboundPolicy::default()).await;
    let resp = out
        .response
        .unwrap_or_else(|| panic!("客户端应当在上限处收手，而不是读到超时：{:?}", out.error));

    assert!(resp.truncated, "超出上限的响应必须被标记为已截断");
    let expected_head = "a".repeat(1024);
    assert!(
        resp.body.starts_with(&expected_head),
        "裁出来的前缀必须是响应的前 1024 字节"
    );
    assert!(resp.body.contains(TRUNCATION_MARKER_1KB));

    // 服务端最终会因为写不出去而停下：客户端断开连接了。
    let stats = tokio::time::timeout(Duration::from_secs(20), stats_rx)
        .await
        .expect("服务器任务应当结束")
        .expect("服务器应当报告写入量");
    assert!(
        stats.stopped,
        "服务器写出了 {} 字节却没有停下——客户端还在收数据",
        stats.body_bytes_written
    );
}

/// chunked 的超大响应：服务端不声明长度，收手的判据只能是边读边数的计数。
#[tokio::test]
async fn oversized_chunked_response_stops_reading_at_the_limit() {
    let chunk = b"a".repeat(64 * 1024);
    let (port, stats_rx) = spawn_body_server(BodyPlan::Endless {
        framing: BodyFraming::Chunked,
        chunk: chunk.clone(),
    })
    .await;
    let input = HttpRequestInput {
        method: "GET".into(),
        url: format!("http://127.0.0.1:{port}/chunked"),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 3_000,
        follow_redirects: true,
        max_response_size_kb: 1,
        tls: TlsSettings::default(),
    };
    let out = execute_with_policy(&input, OutboundPolicy::default()).await;
    let resp = out
        .response
        .unwrap_or_else(|| panic!("客户端应当在上限处收手，而不是读到超时：{:?}", out.error));

    assert!(resp.truncated, "超出上限的 chunked 响应必须被标记为已截断");
    let expected_head = "a".repeat(1024);
    assert!(
        resp.body.starts_with(&expected_head),
        "裁出来的前缀必须是响应的前 1024 字节"
    );
    assert!(resp.body.contains(TRUNCATION_MARKER_1KB));

    let stats = tokio::time::timeout(Duration::from_secs(20), stats_rx)
        .await
        .expect("服务器任务应当结束")
        .expect("服务器应当报告写入量");
    assert!(
        stats.stopped,
        "服务器写出了 {} 字节却没有停下——客户端还在收数据",
        stats.body_bytes_written
    );
}

// 传输进度
//
// 进度条按这些数字画：已交给传输层的字节数必须单调不减、末帧必须等于请求体总长度（否则
// 进度条永远停不到 100%），服务端自报的接收进度只能从它自己说的那几种通道里读出来。

/// 起一个服务器：读完请求头连请求体一起吃掉，然后回一份固定的响应。
async fn spawn_echo_server(content_type: &'static str, body: &'static str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut seen: Vec<u8> = Vec::new();
                let mut buf = [0u8; 8192];
                let mut head_end: Option<usize> = None;
                while head_end.is_none() {
                    let Ok(n) = sock.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    seen.extend_from_slice(&buf[..n]);
                    head_end = seen
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                        .map(|p| p + 4);
                }
                let head_end = head_end.unwrap();
                let head = String::from_utf8_lossy(&seen[..head_end]).to_string();
                let want = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                while seen.len() - head_end < want {
                    let Ok(n) = sock.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    seen.extend_from_slice(&buf[..n]);
                }
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.flush().await;
            });
        }
    });
    port
}

/// 上传阶段的进度：首帧是 0，末帧等于总长度，中间单调不减。
#[tokio::test]
async fn upload_progress_runs_from_zero_to_the_body_length() {
    let port = spawn_echo_server("text/plain", "ok").await;
    // 超过一个 32 KiB 分块才有多帧。
    let payload = "x".repeat(200 * 1024);
    let total = payload.len() as u64;

    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink_seen = seen.clone();
    let sink: ProgressSink = Box::new(move |p| sink_seen.lock().unwrap().push(p));

    let input = HttpRequestInput {
        method: "POST".into(),
        url: format!("http://127.0.0.1:{port}/upload"),
        headers: vec![("Content-Type".into(), "text/plain".into())],
        body: Some(payload),
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };
    let out = execute_with_policy_and_progress(&input, OutboundPolicy::default(), Some(sink)).await;
    assert!(out.ok, "请求应当成功：{:?}", out.error);

    let frames = seen.lock().unwrap();
    assert!(frames.len() >= 2, "200 KiB 的请求体不该只有一帧");
    assert_eq!(frames[0].sent_bytes, 0, "首帧在切第一块之前发出");
    assert_eq!(frames[0].total_bytes, total);
    for pair in frames.windows(2) {
        assert!(
            pair[1].sent_bytes >= pair[0].sent_bytes,
            "已发送字节数不能回退：{} → {}",
            pair[0].sent_bytes,
            pair[1].sent_bytes
        );
    }
    assert_eq!(
        frames.last().unwrap().sent_bytes,
        total,
        "末帧必须等于请求体总长度，否则进度条停不到 100%"
    );
    assert!(
        frames.iter().all(|f| f.server_received_bytes.is_none()),
        "上传阶段服务端还没说话"
    );
}

/// 没有请求体时不发任何进度帧：进度条没有东西可画。
#[tokio::test]
async fn a_request_without_a_body_emits_no_progress() {
    let port = spawn_echo_server("text/plain", "ok").await;
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink_seen = seen.clone();
    let sink: ProgressSink = Box::new(move |p| sink_seen.lock().unwrap().push(p));

    let input = HttpRequestInput {
        method: "GET".into(),
        url: format!("http://127.0.0.1:{port}/health"),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };
    execute_with_policy_and_progress(&input, OutboundPolicy::default(), Some(sink)).await;
    assert!(seen.lock().unwrap().is_empty());
}

/// 服务端在 NDJSON 响应体里自报接收进度时，客户端把它读出来。
#[tokio::test]
async fn receive_progress_is_read_from_ndjson_events() {
    let port = spawn_echo_server(
        "application/x-ndjson",
        "{\"type\":\"progress\",\"receivedBytes\":10,\"totalBytes\":40}\n\
         {\"type\":\"progress\",\"receivedBytes\":40,\"totalBytes\":40}\n",
    )
    .await;

    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink_seen = seen.clone();
    let sink: ProgressSink = Box::new(move |p| sink_seen.lock().unwrap().push(p));

    let input = HttpRequestInput {
        method: "POST".into(),
        url: format!("http://127.0.0.1:{port}/upload"),
        headers: vec![],
        body: Some("payload".into()),
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };
    let out = execute_with_policy_and_progress(&input, OutboundPolicy::default(), Some(sink)).await;
    assert!(out.ok, "请求应当成功：{:?}", out.error);

    let frames = seen.lock().unwrap();
    let received: Vec<u64> = frames
        .iter()
        .filter_map(|f| f.server_received_bytes)
        .collect();
    assert_eq!(received, vec![10, 40], "两帧自报进度都该被读出来");
    assert!(
        frames
            .iter()
            .filter(|f| f.server_received_bytes.is_some())
            .all(|f| f.server_total_bytes == Some(40)),
        "自报的总量也要一起带上，进度条拿它当分母"
    );
}

/// 服务端用响应头报接收进度时也认。
#[tokio::test]
async fn receive_progress_is_read_from_a_response_header() {
    // 头部必须在收到响应时就有，故这里手写一份带 `X-Received-Bytes` 的响应。
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let mut seen: Vec<u8> = Vec::new();
                loop {
                    let Ok(n) = sock.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    seen.extend_from_slice(&buf[..n]);
                    if seen.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\n\
                          Content-Type: text/plain\r\n\
                          X-Received-Bytes: 7\r\n\
                          X-Upload-Total-Bytes: 7\r\n\
                          Content-Length: 2\r\n\
                          Connection: close\r\n\r\nok",
                    )
                    .await;
                let _ = sock.flush().await;
            });
        }
    });

    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink_seen = seen.clone();
    let sink: ProgressSink = Box::new(move |p| sink_seen.lock().unwrap().push(p));

    let input = HttpRequestInput {
        method: "POST".into(),
        url: format!("http://127.0.0.1:{port}/upload"),
        headers: vec![],
        body: Some("payload".into()),
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };
    let out = execute_with_policy_and_progress(&input, OutboundPolicy::default(), Some(sink)).await;
    assert!(out.ok, "请求应当成功：{:?}", out.error);

    let frames = seen.lock().unwrap();
    let header_frame = frames
        .iter()
        .find(|f| f.server_received_bytes.is_some())
        .expect("响应头里的接收进度必须被读出来");
    assert_eq!(header_frame.server_received_bytes, Some(7));
    assert_eq!(header_frame.server_total_bytes, Some(7));
}

/// 普通响应体里出现长得像进度事件的 JSON 也不算：那条通道要显式声明。
#[tokio::test]
async fn a_plain_json_body_is_not_mistaken_for_progress() {
    let port = spawn_echo_server(
        "application/json",
        "{\"type\":\"progress\",\"receivedBytes\":1}",
    )
    .await;

    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink_seen = seen.clone();
    let sink: ProgressSink = Box::new(move |p| sink_seen.lock().unwrap().push(p));

    let input = HttpRequestInput {
        method: "GET".into(),
        url: format!("http://127.0.0.1:{port}/x"),
        headers: vec![],
        body: None,
        body_mode: BodyMode::None,
        timeout_ms: 5_000,
        follow_redirects: true,
        max_response_size_kb: 16,
        tls: TlsSettings::default(),
    };
    execute_with_policy_and_progress(&input, OutboundPolicy::default(), Some(sink)).await;
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .all(|f| f.server_received_bytes.is_none()),
        "普通的 JSON 响应不是进度通道"
    );
}

/// 请求体的上限在桌面与 REST 两侧是同一条线：判的是解码后的字节，边界正好等于上限时放行。
#[test]
fn body_size_limit_is_inclusive_and_named_in_the_message() {
    assert!(check_body_size(MAX_REQUEST_BODY_BYTES).is_ok());
    let err = check_body_size(MAX_REQUEST_BODY_BYTES + 1).expect_err("超出上限要拒绝");
    assert!(
        err.contains(&MAX_REQUEST_BODY_BYTES.to_string()),
        "消息里要写出上限，调用方才知道该缩到多少：{err}"
    );
}

/// 用户设置里的上限不是信任边界：一个写错的数字不该让每次请求都往内存里读几 GB。
#[test]
fn an_absurd_response_limit_is_clamped_to_64_mib() {
    assert_eq!(
        effective_limits(1_000, u64::MAX),
        (1_000, crate::domain::MAX_RESPONSE_SIZE_KB as u32)
    );
    assert_eq!(
        effective_limits(1_000, crate::domain::MAX_RESPONSE_SIZE_KB + 1),
        (1_000, crate::domain::MAX_RESPONSE_SIZE_KB as u32)
    );
    assert_eq!(
        effective_limits(1_000, crate::domain::MAX_RESPONSE_SIZE_KB),
        (1_000, crate::domain::MAX_RESPONSE_SIZE_KB as u32)
    );
}
