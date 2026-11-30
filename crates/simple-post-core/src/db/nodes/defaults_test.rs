// 四列的读写：写入后读回、按项目只回非空行、接口写 Header / 鉴权被拒、删节点带走配置。

use super::super::nodes_fixtures::*;
use super::*;
use crate::db;
use crate::domain::{AuthConfig, AuthType, KeyValue, NodeDefaultsPatch};

fn header(id: &str, key: &str, value: &str) -> KeyValue {
    KeyValue {
        id: id.into(),
        key: key.into(),
        value: value.into(),
        enabled: true,
        description: None,
    }
}

#[test]
fn set_then_get_round_trips() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);

    let written = db::with_tx(&pool, |c| {
        set_defaults(
            c,
            "m1",
            NodeDefaultsPatch {
                headers: Some(vec![header("h1", "X-Tenant", "acme")]),
                auth: Some(AuthConfig {
                    kind: AuthType::Bearer,
                    bearer: Some("token".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
    })
    .unwrap();
    assert_eq!(written.node_id, "m1");
    assert_eq!(written.headers[0].key, "X-Tenant");
    assert_eq!(written.auth.kind, AuthType::Bearer);

    let read = db::with_conn(&pool, |c| get_defaults(c, "m1")).unwrap();
    assert_eq!(read.headers.len(), 1);
    assert_eq!(read.auth.kind, AuthType::Bearer);
}

#[test]
fn list_by_root_drops_unconfigured_nodes() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    put(&pool, &collection("p1", "untouched", "m1", 1), None);

    db::with_tx(&pool, |c| {
        set_defaults(
            c,
            "c1",
            NodeDefaultsPatch {
                disabled_headers: Some(vec!["h1".into()]),
                ..Default::default()
            },
        )
    })
    .unwrap();

    let got = db::with_conn(&pool, |c| list_defaults_by_root(c, "p1")).unwrap();
    let ids: Vec<&str> = got.iter().map(|d| d.node_id.as_str()).collect();
    assert_eq!(ids, vec!["c1"]);
}

#[test]
fn endpoint_may_not_write_its_own_headers_or_auth() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    let (e, d) = endpoint("p1", "e1", "m1", 0);
    put(&pool, &e, Some(&d));

    let err = db::with_tx(&pool, |c| {
        set_defaults(
            c,
            "e1",
            NodeDefaultsPatch {
                headers: Some(vec![header("h1", "X-Ignored", "x")]),
                ..Default::default()
            },
        )
    })
    .unwrap_err();
    assert!(matches!(err, crate::error::AppError::Validation(_)));

    // `set_defaults` 允许接口写后两项：停用一条上级 Header。
    let ok = db::with_tx(&pool, |c| {
        set_defaults(
            c,
            "e1",
            NodeDefaultsPatch {
                disabled_headers: Some(vec!["h1".into()]),
                ..Default::default()
            },
        )
    })
    .unwrap();
    assert_eq!(ok.disabled_headers, vec!["h1".to_string()]);
}

#[test]
fn deleting_a_node_takes_its_defaults() {
    let (pool, _dir) = fresh_pool();
    put(&pool, &module("p1", "m1", 0), None);
    put(&pool, &collection("p1", "c1", "m1", 0), None);
    db::with_tx(&pool, |c| {
        set_defaults(
            c,
            "c1",
            NodeDefaultsPatch {
                disabled_headers: Some(vec!["h1".into()]),
                ..Default::default()
            },
        )
    })
    .unwrap();

    db::with_tx(&pool, |c| crate::db::nodes::delete(c, "c1")).unwrap();
    let err = db::with_conn(&pool, |c| get_defaults(c, "c1")).unwrap_err();
    assert!(matches!(err, crate::error::AppError::NotFound(_)));
}
