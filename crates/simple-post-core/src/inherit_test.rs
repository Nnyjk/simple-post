// 链路读库行为：顺序、接口自己那份来自 `endpoint_details`、`apply` 把结果写回 `EndpointDetail`。

use super::*;
use crate::db;
use crate::domain::{
    AuthConfig, AuthType, EndpointDetail, HttpMethod, KeyValue, Project, RequestBody, ResourceNode,
    ResourceNodeType,
};

fn node(
    root: &str,
    id: &str,
    kind: ResourceNodeType,
    parent: Option<&str>,
    sort: i64,
) -> ResourceNode {
    ResourceNode {
        id: id.into(),
        root_id: root.into(),
        parent_id: parent.map(str::to_string),
        kind,
        name: id.into(),
        description: None,
        sort_order: sort,
        created_at: 1,
        updated_at: 1,
    }
}

fn detail(node_id: &str) -> EndpointDetail {
    EndpointDetail {
        node_id: node_id.into(),
        method: HttpMethod::Get,
        url: format!("/{node_id}"),
        base_url_override: None,
        params: vec![],
        path_params: vec![],
        headers: vec![],
        body: RequestBody::default(),
        auth: AuthConfig::default(),
        docs: None,
        notes: None,
        tags: vec![],
        pre_request_script: None,
        test_script: None,
        tls: None,
        responses: vec![],
        protocol: Default::default(),
        graphql: None,
    }
}

fn header(id: &str, key: &str, value: &str) -> KeyValue {
    KeyValue {
        id: id.into(),
        key: key.into(),
        value: value.into(),
        enabled: true,
        description: None,
    }
}

fn seeded(pool: &db::DbPool) {
    db::with_tx(pool, |c| {
        db::projects::create(
            c,
            &Project {
                id: "p1".into(),
                name: "P".into(),
                description: None,
                color: "#000000".into(),
                created_at: 1,
                updated_at: 1,
            },
        )
    })
    .unwrap();
    db::with_tx(pool, |c| {
        db::nodes::create(
            c,
            &node("p1", "m1", ResourceNodeType::Module, None, 0),
            None,
        )
    })
    .unwrap();
    db::with_tx(pool, |c| {
        db::nodes::create(
            c,
            &node("p1", "c1", ResourceNodeType::Collection, Some("m1"), 0),
            None,
        )
    })
    .unwrap();
    db::with_tx(pool, |c| {
        db::nodes::create(
            c,
            &node("p1", "c2", ResourceNodeType::Collection, Some("c1"), 0),
            None,
        )
    })
    .unwrap();
    let mut d = detail("e1");
    d.headers = vec![header("h3", "X-Tenant", "endpoint")];
    d.auth = AuthConfig {
        kind: AuthType::Basic,
        basic: Some(crate::domain::BasicAuth {
            username: "u".into(),
            password: "p".into(),
        }),
        ..Default::default()
    };
    db::with_tx(pool, |c| {
        db::nodes::create(
            c,
            &node("p1", "e1", ResourceNodeType::Endpoint, Some("c2"), 0),
            Some(&d),
        )
    })
    .unwrap();
}

#[test]
fn chain_reads_outer_first_and_endpoint_own_from_details() {
    let (pool, _dir) = db::test_helpers::fresh_empty_pool();
    seeded(&pool);

    db::with_tx(&pool, |c| {
        db::nodes::set_defaults(
            c,
            "m1",
            crate::domain::NodeDefaultsPatch {
                headers: Some(vec![header("h1", "X-Tenant", "module")]),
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

    let c = db::with_conn(&pool, |c| chain(c, "e1")).unwrap();
    let ids: Vec<&str> = c.iter().map(|n| n.node_id.as_str()).collect();
    assert_eq!(ids, vec!["m1", "c1", "c2", "e1"]);
    assert_eq!(c[3].kind, ResourceNodeType::Endpoint);
    assert_eq!(c[3].headers[0].value, "endpoint");
    assert_eq!(c[3].auth.kind, AuthType::Basic);
    assert_eq!(c[0].auth.kind, AuthType::Bearer);
}

#[test]
fn apply_writes_the_merged_headers_and_auth_back() {
    let (pool, _dir) = db::test_helpers::fresh_empty_pool();
    seeded(&pool);

    db::with_tx(&pool, |c| {
        db::nodes::set_defaults(
            c,
            "m1",
            crate::domain::NodeDefaultsPatch {
                headers: Some(vec![header("h1", "X-Tenant", "module")]),
                ..Default::default()
            },
        )
    })
    .unwrap();
    db::with_tx(&pool, |c| {
        db::nodes::set_defaults(
            c,
            "c1",
            crate::domain::NodeDefaultsPatch {
                headers: Some(vec![header("h2", "X-App", "app")]),
                ..Default::default()
            },
        )
    })
    .unwrap();

    let d = db::with_tx(&pool, |c| {
        let mut d = db::endpoint_details::get(c, "e1")?;
        apply(c, &mut d)?;
        Ok(d)
    })
    .unwrap();

    let pairs: Vec<(&str, &str)> = d
        .headers
        .iter()
        .map(|h| (h.key.as_str(), h.value.as_str()))
        .collect();
    assert_eq!(pairs, vec![("X-App", "app"), ("X-Tenant", "endpoint")]);
    assert_eq!(d.auth.kind, AuthType::Basic);
}

#[test]
fn unknown_node_is_not_found() {
    let (pool, _dir) = db::test_helpers::fresh_empty_pool();
    let err = db::with_conn(&pool, |c| chain(c, "nope")).unwrap_err();
    assert!(matches!(err, crate::error::AppError::NotFound(_)));
}

#[test]
fn a_database_failure_during_chain_is_propagated() {
    let (pool, dir) = db::test_helpers::fresh_empty_pool();
    {
        let conn = rusqlite::Connection::open(dir.join("store.db")).expect("open");
        conn.execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE nodes;")
            .expect("drop nodes");
    }
    let err = db::with_conn(&pool, |c| chain(c, "missing")).unwrap_err();
    assert!(
        matches!(err, crate::error::AppError::Sqlite(_)),
        "db failure must not be reported as NotFound: {err:?}"
    );
}
