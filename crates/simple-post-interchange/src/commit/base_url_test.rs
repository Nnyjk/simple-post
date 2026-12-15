//! 地址：外来文档的 host → 环境的 (环境 × 模块) 那一格。

use simple_post_core::db::{self, DbPool};
use simple_post_core::domain::{HttpMethod, RewriteRule};
use simple_post_core::error::AppError;

use super::support::{fresh_project, seeded_module};
use super::{commit, plan_base_url, CommitReport, CommitTarget};
use crate::diagnostics::Severity;
use crate::ir::{Exchange, IrBaseUrl, IrEndpoint, IrModule};

/// 一个带地址的模块，底下挂一个端点。
fn module_with_cell(key: &str, name: &str, url: &str, endpoint_key: &str, path: &str) -> IrModule {
    IrModule {
        key: key.into(),
        name: name.into(),
        base_url: Some(IrBaseUrl {
            url: url.into(),
            rewrites: Vec::new(),
        }),
        endpoints: vec![IrEndpoint {
            key: endpoint_key.into(),
            ..IrEndpoint::new("接口", HttpMethod::Get, path)
        }],
        ..Default::default()
    }
}

/// 一个带地址与有序路径前缀改写规则的模块，底下挂一个端点。
fn module_with_cell_and_rewrite(
    key: &str,
    name: &str,
    url: &str,
    rewrites: &[RewriteRule],
    endpoint_key: &str,
    path: &str,
) -> IrModule {
    IrModule {
        key: key.into(),
        name: name.into(),
        base_url: Some(IrBaseUrl {
            url: url.into(),
            rewrites: rewrites.to_vec(),
        }),
        endpoints: vec![IrEndpoint {
            key: endpoint_key.into(),
            ..IrEndpoint::new("接口", HttpMethod::Get, path)
        }],
        ..Default::default()
    }
}

/// 一个模块，底下的端点带着自己的地址。
fn module_with_endpoint_override(
    key: &str,
    name: &str,
    url: &str,
    endpoint_key: &str,
    own: &str,
) -> IrModule {
    IrModule {
        key: key.into(),
        name: name.into(),
        base_url: Some(IrBaseUrl {
            url: url.into(),
            rewrites: Vec::new(),
        }),
        endpoints: vec![IrEndpoint {
            key: endpoint_key.into(),
            base_url_override: Some(own.into()),
            ..IrEndpoint::new("接口", HttpMethod::Get, "/ping")
        }],
        ..Default::default()
    }
}

fn exchange(modules: Vec<IrModule>) -> Exchange {
    Exchange {
        project_name: "p".into(),
        modules,
        ..Default::default()
    }
}

/// 落进项目顶层，勾满。
fn commit_to_root(
    pool: &DbPool,
    project_id: &str,
    ex: &Exchange,
    apply_base_url: bool,
) -> Result<CommitReport, AppError> {
    commit(
        pool,
        project_id,
        CommitTarget::ProjectRoot,
        ex,
        &ex.endpoint_keys(),
        apply_base_url,
    )
}

/// 落进一个已有的模块，勾满。
fn commit_into_module(
    pool: &DbPool,
    project_id: &str,
    module_id: &str,
    ex: &Exchange,
    apply_base_url: bool,
) -> Result<CommitReport, AppError> {
    commit(
        pool,
        project_id,
        CommitTarget::Module { module_id },
        ex,
        &ex.endpoint_keys(),
        apply_base_url,
    )
}

/// 项目默认环境的 id（最早创建的那个）。
fn default_env_id(pool: &DbPool, project_id: &str) -> String {
    db::with_conn(pool, |c| db::environments::get_default(c, project_id))
        .expect("default env")
        .expect("项目有默认环境")
        .id
}

/// 某模块在给定环境里那一格的地址。
fn cell_of(pool: &DbPool, env_id: &str, module_id: &str) -> Option<String> {
    db::with_conn(pool, |c| db::environments::get(c, env_id))
        .expect("env")
        .module_base_urls
        .get(module_id)
        .map(|c| c.url.clone())
}

/// 某模块在给定环境里那一格的路径前缀改写规则。
fn cell_rewrites_of(pool: &DbPool, env_id: &str, module_id: &str) -> Vec<RewriteRule> {
    db::with_conn(pool, |c| db::environments::get(c, env_id))
        .expect("env")
        .module_base_urls
        .get(module_id)
        .map(|c| c.rewrites.clone())
        .unwrap_or_default()
}

/// 给某模块在给定环境里的那一格写上地址与改写规则。
///
/// `rewrites` 传 `None` = 那一格的规则不动。
fn seed_cell(
    pool: &DbPool,
    env_id: &str,
    module_id: &str,
    url: &str,
    rewrites: Option<&[RewriteRule]>,
) {
    db::with_tx(pool, |c| {
        db::environments::set_module_base_url(c, env_id, module_id, Some(url), rewrites)?;
        Ok::<(), AppError>(())
    })
    .expect("写格子");
}

/// 项目里全部模块节点的 id。
fn module_ids(pool: &DbPool, project_id: &str) -> Vec<String> {
    db::with_conn(pool, |c| db::nodes::list_by_root(c, project_id))
        .expect("nodes")
        .into_iter()
        .filter(|n| n.kind == simple_post_core::domain::ResourceNodeType::Module)
        .map(|n| n.id)
        .collect()
}

/// 端点自己的地址。
fn override_of(pool: &DbPool, endpoint_id: &str) -> Option<String> {
    db::with_conn(pool, |c| db::endpoint_details::get(c, endpoint_id))
        .expect("detail")
        .base_url_override
}

#[test]
fn unresolved_placeholder_urls_are_not_base_url_candidates() {
    let (pool, project_id) = fresh_project();
    let placeholder_module = module_with_cell(
        "/item/0",
        "变量主机",
        "{{baseUrl}}",
        "/item/0/request/0",
        "/users",
    );
    let mut own_ep = IrEndpoint::new("接口", HttpMethod::Get, "/orders");
    own_ep.base_url_override = Some("https://{{host}}".into());
    let own_module = IrModule {
        key: "/item/1".into(),
        name: "占位端点".into(),
        base_url: Some(IrBaseUrl {
            url: "https://{{api}}".into(),
            rewrites: Vec::new(),
        }),
        endpoints: vec![own_ep],
        ..Default::default()
    };
    let real_module = module_with_cell(
        "/item/2",
        "真实",
        "https://api.example.com",
        "/item/2/request/0",
        "/health",
    );
    let ex = exchange(vec![placeholder_module, own_module, real_module]);

    let plan = db::with_conn(&pool, |c| plan_base_url(c, &project_id, &ex)).expect("plan");
    assert_eq!(
        plan.candidates,
        vec!["https://api.example.com".to_string()],
        "占位符不是确定的地址，不能进候选"
    );
    assert!(
        plan.multiple_diagnostic().is_none(),
        "只有真实地址时不该报多地址"
    );
}

#[test]
fn one_address_lands_in_the_module_cell_and_the_endpoint_follows_it() {
    let (pool, project_id) = fresh_project();
    let ex = exchange(vec![module_with_cell(
        "/item/0",
        "订单",
        "https://api.example.com",
        "/item/0/request/0",
        "/orders",
    )]);

    let report = commit_to_root(&pool, &project_id, &ex, true).expect("commit");

    assert_eq!(report.created_endpoint_ids.len(), 1);
    assert_eq!(report.base_urls.len(), 1, "一个模块写进一格");
    assert_eq!(report.base_urls[0].url, "https://api.example.com");
    assert!(report.base_urls[0].environment_name.is_some());

    let env_id = default_env_id(&pool, &project_id);
    let written_module = report.base_urls[0].module_id.clone();
    assert!(
        module_ids(&pool, &project_id).contains(&written_module),
        "写进的是这次新建的模块"
    );
    assert_eq!(
        cell_of(&pool, &env_id, &written_module).as_deref(),
        Some("https://api.example.com")
    );
    // 端点跟模块走，故不带自己的地址。
    assert_eq!(override_of(&pool, &report.created_endpoint_ids[0]), None);
}

#[test]
fn each_module_keeps_its_own_address() {
    let (pool, project_id) = fresh_project();
    let ex = exchange(vec![
        module_with_cell(
            "/item/0",
            "订单",
            "https://a.example.com",
            "/item/0/request/0",
            "/orders",
        ),
        module_with_cell(
            "/item/1",
            "用户",
            "https://b.example.com",
            "/item/1/request/0",
            "/users",
        ),
    ]);

    let report = commit_to_root(&pool, &project_id, &ex, true).expect("commit");
    assert_eq!(report.base_urls.len(), 2, "两个模块各写一格");

    let env_id = default_env_id(&pool, &project_id);
    let mut urls: Vec<String> = report
        .base_urls
        .iter()
        .map(|b| cell_of(&pool, &env_id, &b.module_id).unwrap_or_default())
        .collect();
    urls.sort();
    assert_eq!(urls, vec!["https://a.example.com", "https://b.example.com"]);
}

#[test]
fn an_endpoint_keeps_its_own_address_when_it_differs_from_the_module_cell() {
    let (pool, project_id) = fresh_project();
    let ex = exchange(vec![module_with_endpoint_override(
        "/item/0",
        "订单",
        "https://api.example.com",
        "/item/0/request/0",
        "https://other.example.com",
    )]);

    let report = commit_to_root(&pool, &project_id, &ex, true).expect("commit");
    assert_eq!(
        override_of(&pool, &report.created_endpoint_ids[0]).as_deref(),
        Some("https://other.example.com"),
        "端点与模块格子不同就带自己的地址"
    );
}

#[test]
fn importing_into_an_existing_module_gives_that_module_the_first_address() {
    let (pool, project_id) = fresh_project();
    let module_id = seeded_module(&pool, &project_id);
    let ex = exchange(vec![module_with_cell(
        "/item/0",
        "订单",
        "https://api.example.com",
        "/item/0/request/0",
        "/orders",
    )]);

    let report = commit_into_module(&pool, &project_id, &module_id, &ex, true).expect("commit");
    assert_eq!(report.base_urls.len(), 1);
    assert_eq!(report.base_urls[0].module_id, module_id);

    let env_id = default_env_id(&pool, &project_id);
    // 地址住在 (环境 × 模块) 那一格：这里是锚点模块在默认环境里的那一格。
    assert_eq!(
        cell_of(&pool, &env_id, &module_id).as_deref(),
        Some("https://api.example.com")
    );
    // 端点跟着锚点那一格走，故不带自己的地址。
    assert_eq!(override_of(&pool, &report.created_endpoint_ids[0]), None);
    // 顶层模块降级成集合：集合没有格子，地址只落在锚点模块那一格。
    assert_eq!(report.created_collection_ids.len(), 1);
    assert_eq!(report.created_endpoint_ids.len(), 1);
}

/// 规格没提代理时，那一格原有的代理保留：用户配的网关不被一次导入抹掉。
#[test]
fn the_cell_keeps_its_own_rewrite_when_the_spec_only_gives_an_address() {
    let (pool, project_id) = fresh_project();
    let module_id = seeded_module(&pool, &project_id);
    let env_id = default_env_id(&pool, &project_id);
    // 用户给锚点模块那一格配了路径改写规则。
    let seeded = [RewriteRule {
        from: "/api/air".into(),
        to: "/api/project-a/air".into(),
    }];
    seed_cell(
        &pool,
        &env_id,
        &module_id,
        "https://old.example.com",
        Some(&seeded),
    );

    let ex = exchange(vec![module_with_cell(
        "/item/0",
        "订单",
        "https://api.example.com",
        "/item/0/request/0",
        "/orders",
    )]);
    let report = commit_into_module(&pool, &project_id, &module_id, &ex, true).expect("commit");

    assert_eq!(
        cell_rewrites_of(&pool, &env_id, &module_id)
            .first()
            .map(|r| r.to.clone()),
        Some("/api/project-a/air".to_string()),
        "规格没提规则时那一格原有的规则保留"
    );
    assert_eq!(
        report.base_urls[0].rewrites.first().map(|r| r.to.clone()),
        Some("/api/project-a/air".to_string()),
        "报告里写回那一格实际的规则"
    );
}

/// 规格给了规则时，那一格的规则被改成规格给的值，报告里写的就是那个新值。
#[test]
fn a_rewrite_in_the_spec_replaces_the_rewrite_of_the_cell() {
    let (pool, project_id) = fresh_project();
    let module_id = seeded_module(&pool, &project_id);
    let env_id = default_env_id(&pool, &project_id);
    let seeded = [RewriteRule {
        from: "/api/air".into(),
        to: "/api/project-a/air".into(),
    }];
    seed_cell(
        &pool,
        &env_id,
        &module_id,
        "https://old.example.com",
        Some(&seeded),
    );

    let spec_rules = [RewriteRule {
        from: "/api/air".into(),
        to: "/api/project-b/air".into(),
    }];
    let ex = exchange(vec![module_with_cell_and_rewrite(
        "/item/0",
        "订单",
        "https://api.example.com",
        &spec_rules,
        "/item/0/request/0",
        "/orders",
    )]);
    let report = commit_into_module(&pool, &project_id, &module_id, &ex, true).expect("commit");

    assert_eq!(
        cell_rewrites_of(&pool, &env_id, &module_id)
            .first()
            .map(|r| r.to.clone()),
        Some("/api/project-b/air".to_string()),
        "规格给了规则就写规格那个"
    );
    assert_eq!(
        report.base_urls[0].rewrites.first().map(|r| r.to.clone()),
        Some("/api/project-b/air".to_string()),
        "报告里写的是那一格实际的规则"
    );
}

/// 那一格没有规则时，报告里写「没有规则」。
#[test]
fn a_cell_without_a_rewrite_reports_no_rewrite() {
    let (pool, project_id) = fresh_project();
    let module_id = seeded_module(&pool, &project_id);
    let env_id = default_env_id(&pool, &project_id);

    let ex = exchange(vec![module_with_cell(
        "/item/0",
        "订单",
        "https://api.example.com",
        "/item/0/request/0",
        "/orders",
    )]);
    let report = commit_into_module(&pool, &project_id, &module_id, &ex, true).expect("commit");

    assert!(
        cell_rewrites_of(&pool, &env_id, &module_id).is_empty(),
        "那一格没有规则"
    );
    assert!(report.base_urls[0].rewrites.is_empty(), "报告里写没有规则");
}

/// 本次导入一个接口都没写进去时，锚点那一格保持原样。
///
/// 本次没写任何东西，却把用户配好的地址改掉，是本次导入之外的事。
#[test]
fn an_import_that_writes_no_endpoint_leaves_the_anchor_cell_alone() {
    let (pool, project_id) = fresh_project();
    let module_id = seeded_module(&pool, &project_id);
    let env_id = default_env_id(&pool, &project_id);
    let ex = exchange(vec![module_with_cell(
        "/item/0",
        "订单",
        "https://api.example.com",
        "/item/0/request/0",
        "/orders",
    )]);

    // 第一次导入：接口写进去了，锚点那一格也写了。
    commit_into_module(&pool, &project_id, &module_id, &ex, true).expect("第一次导入");
    // 用户随后把那一格改成别的地址。
    seed_cell(&pool, &env_id, &module_id, "https://kept.example.com", None);

    // 第二次导入：接口全被指纹认出来，一个都没写。
    let report = commit_into_module(&pool, &project_id, &module_id, &ex, true).expect("第二次导入");

    assert_eq!(report.created_endpoint_ids.len(), 0, "接口全被指纹跳过");
    assert!(report.base_urls.is_empty(), "没写接口就不写锚点那一格");
    assert_eq!(
        cell_of(&pool, &env_id, &module_id).as_deref(),
        Some("https://kept.example.com"),
        "本次没写任何东西，锚点那一格保持原样"
    );
}

#[test]
fn turning_the_address_off_leaves_the_cell_and_the_endpoint_alone() {
    let (pool, project_id) = fresh_project();
    let ex = exchange(vec![module_with_endpoint_override(
        "/item/0",
        "订单",
        "https://api.example.com",
        "/item/0/request/0",
        "https://other.example.com",
    )]);

    let report = commit_to_root(&pool, &project_id, &ex, false).expect("commit");
    assert!(report.base_urls.is_empty(), "关掉就不写格子");
    assert_eq!(
        override_of(&pool, &report.created_endpoint_ids[0]),
        None,
        "关掉时端点也不带地址"
    );

    let env_id = default_env_id(&pool, &project_id);
    for m in module_ids(&pool, &project_id) {
        assert_eq!(cell_of(&pool, &env_id, &m), None);
    }
}

#[test]
fn without_a_default_environment_the_address_has_nowhere_to_go() {
    let (pool, project_id) = fresh_project();
    // 把项目的默认环境删掉。
    let env_id = default_env_id(&pool, &project_id);
    db::with_tx(&pool, |c| db::environments::delete(c, &env_id)).expect("delete the env");

    let ex = exchange(vec![module_with_cell(
        "/item/0",
        "订单",
        "https://api.example.com",
        "/item/0/request/0",
        "/orders",
    )]);

    let report = commit_to_root(&pool, &project_id, &ex, true).expect("commit");
    assert_eq!(report.base_urls.len(), 1);
    assert!(
        report.base_urls[0].environment_name.is_none(),
        "没有默认环境时地址没落进任何一格"
    );
    assert_eq!(report.base_urls[0].url, "https://api.example.com");

    let envs = db::with_conn(&pool, |c| db::environments::list_by_project(c, &project_id))
        .expect("读环境");
    assert!(
        envs.is_empty(),
        "那个环境已经被删了，故没有地方放地址：{envs:?}"
    );
}

#[test]
fn several_addresses_are_reported_without_blocking_the_import() {
    let (pool, project_id) = fresh_project();
    let ex = exchange(vec![
        module_with_cell(
            "/item/0",
            "订单",
            "https://a.example.com",
            "/item/0/request/0",
            "/orders",
        ),
        module_with_cell(
            "/item/1",
            "用户",
            "https://b.example.com",
            "/item/1/request/0",
            "/users",
        ),
    ]);

    let report = commit_to_root(&pool, &project_id, &ex, true).expect("commit");
    assert_eq!(report.created_endpoint_ids.len(), 2, "两个模块都落库");
    let info = report
        .diagnostics
        .iter()
        .find(|d| d.severity == Severity::Info)
        .expect("多个地址要出声");
    let dropped = info.dropped.as_deref().unwrap_or_default();
    assert!(
        dropped.contains("https://a.example.com") && dropped.contains("https://b.example.com"),
        "说明要点名两台机器: {info:?}"
    );
}

#[test]
fn a_module_without_an_address_writes_no_cell() {
    let (pool, project_id) = fresh_project();
    let ex = exchange(vec![IrModule {
        key: "/item/0".into(),
        name: "订单".into(),
        endpoints: vec![IrEndpoint::new("接口", HttpMethod::Get, "/ping")],
        ..Default::default()
    }]);

    let report = commit_to_root(&pool, &project_id, &ex, true).expect("commit");
    assert!(report.base_urls.is_empty(), "没有地址就没有格子可写");
    assert_eq!(report.created_endpoint_ids.len(), 1, "接口照样落库");
}

#[test]
fn the_project_created_here_keeps_the_default_environment() {
    // 建项目的动作会种下一个环境——地址才有地方落，且那个环境就是默认环境。
    let (pool, project_id) = fresh_project();
    let env_id = default_env_id(&pool, &project_id);
    assert!(!env_id.is_empty(), "建项目会种下一个环境");
    let env = db::with_conn(&pool, |c| db::environments::get(c, &env_id)).expect("环境行");
    assert_eq!(env.project_id, project_id, "默认环境属于这个项目");
    assert!(
        env.created_at > 0,
        "这一行带着创建时刻——默认环境就是最早创建的那个"
    );
    assert!(
        env.module_base_urls.is_empty(),
        "新项目不预置地址：每一格都要用户自己填"
    );
}
