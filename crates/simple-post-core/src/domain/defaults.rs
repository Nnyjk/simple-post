//! 节点上的继承配置：这一层自己的 Header / 鉴权，以及它关掉的上级条目。
//!
//! 模块与集合的这两份住在这里；接口自己的 Header 与鉴权在 [`super::EndpointDetail`]，
//! 接口行只用后两项（停用了哪些上级 Header、是否停用上级鉴权）。合并规则有两处实现：
//! [`crate::inherit`]（`core::inherit`）与 `src/lib/inherit.ts`，由 `fixtures/inheritance-parity.json` 对账。

use serde::{Deserialize, Serialize};

use super::{AuthConfig, KeyValue};

/// 一个节点上的继承配置。接口只填后两项——它自己的 Header 与鉴权在 `EndpointDetail` 里。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeDefaults {
    pub node_id: String,
    #[serde(default)]
    pub headers: Vec<KeyValue>,
    #[serde(default)]
    pub auth: AuthConfig,
    #[serde(default)]
    pub disabled_headers: Vec<String>,
    #[serde(default)]
    pub auth_inherit_disabled: bool,
}

impl NodeDefaults {
    /// 四项都是「没有配置」。`db::nodes::list_defaults_by_root` 用它过滤掉没配过的行——
    /// 一个项目里每条节点都有一行四列默认值，把全空的也送回渲染层只是给每个节点发一份噪声。
    pub fn is_empty(&self) -> bool {
        self.headers.is_empty()
            && self.auth == AuthConfig::default()
            && self.disabled_headers.is_empty()
            && !self.auth_inherit_disabled
    }
}

/// 继承配置的 patch：缺席 = 不动，设值 = 整份替换。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeDefaultsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<Vec<KeyValue>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_headers: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_inherit_disabled: Option<bool>,
    /// 认得但不写入：GET 回来整份 PATCH 回去是公开契约，`deny_unknown_fields` 要求它存在。
    #[serde(default, skip_serializing)]
    pub node_id: Option<String>,
}
