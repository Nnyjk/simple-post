// 与 `src/lib/inherit.ts` 的 shared 样本：合并规则两侧逐条同规则。
//
// 样本只钉线上生效的两份结果（`effective_headers` / `effective_auth`）；某一层界面上的
// 勾选状态由参数判断，不在样本里。

use serde::Deserialize;

use super::*;
use crate::domain::{AuthConfig, KeyValue};

const SAMPLE: &str = include_str!("../../../../fixtures/inheritance-parity.json");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Sample {
    #[serde(rename = "$comment")]
    #[allow(dead_code)]
    comment: String,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Case {
    name: String,
    chain: Vec<ChainNodeSample>,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChainNodeSample {
    node_id: String,
    name: String,
    kind: ResourceNodeType,
    headers: Vec<KeyValue>,
    auth: AuthConfig,
    disabled_headers: Vec<String>,
    auth_inherit_disabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Expected {
    /// 生效 Header 的 `[key, value]` 列表，按生效顺序。
    headers: Vec<[String; 2]>,
    auth: AuthConfig,
}

#[test]
fn effective_results_match_the_shared_sample() {
    let sample: Sample = serde_json::from_str(SAMPLE).expect("inheritance-parity.json must parse");
    assert!(
        sample.cases.len() >= 6,
        "样本至少要有六个用例，否则这条测试会静默空转"
    );
    for case in sample.cases {
        let chain: Vec<ChainNode> = case
            .chain
            .into_iter()
            .map(|n| ChainNode {
                node_id: n.node_id,
                name: n.name,
                kind: n.kind,
                headers: n.headers,
                auth: n.auth,
                disabled_headers: n.disabled_headers,
                auth_inherit_disabled: n.auth_inherit_disabled,
            })
            .collect();
        let got: Vec<[String; 2]> = effective_headers(&chain)
            .into_iter()
            .map(|kv| [kv.key, kv.value])
            .collect();
        assert_eq!(got, case.expected.headers, "{}: headers", case.name);
        assert_eq!(
            effective_auth(&chain),
            case.expected.auth,
            "{}: auth",
            case.name
        );
    }
}
