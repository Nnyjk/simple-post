//! `security` → [`AuthConfig`]：operation 级覆盖文档级，映射不了的方案出声丢弃。

use serde_json::{Map, Value};
use simple_post_core::domain::{ApiKeyAuth, ApiKeyLocation, AuthConfig, AuthType, BasicAuth};

use crate::diagnostics::Diagnostic;
use crate::spec::escape_pointer_token;

use super::refs::deref;
use super::{text, Ctx, DocView};

/// operation 级 `security` 覆盖文档级。空数组是显式的「不要鉴权」。
///
/// OpenAPI 里外层数组是 OR（任一方案满足即可），一个要求对象里的多个键是 AND。
/// 本仓库一个接口只存得下一种鉴权，故选第一个可映射的方案；AND 的多方案与 OR 的
/// 其余备选都会点名诊断，不静默当成唯一方案。引用了不存在的 `securityScheme`
/// 同样出声。
pub(super) fn auth_of(
    ctx: &mut Ctx,
    view: &DocView,
    operation: &Map<String, Value>,
    pointer: &str,
) -> AuthConfig {
    let before = ctx.diagnostics.len();
    let (source, at) = match operation.get("security") {
        Some(value) => (value, format!("{pointer}/security")),
        None => match view.root.get("security") {
            Some(value) => (value, "/security".to_string()),
            None => return AuthConfig::default(),
        },
    };
    let Some(requirements) = source.as_array() else {
        ctx.diagnostics.push(Diagnostic::warn(
            &at,
            "security 不是数组，无法确定鉴权要求，已按无鉴权导入",
        ));
        return AuthConfig::default();
    };
    if requirements.is_empty() {
        return AuthConfig::default();
    }

    let mut chosen: Option<(Option<String>, AuthConfig)> = None;
    let mut all_names: Vec<String> = Vec::new();
    for (i, requirement) in requirements.iter().enumerate() {
        let req_at = format!("{at}/{i}");
        let Some(map) = requirement.as_object() else {
            ctx.diagnostics.push(Diagnostic::warn(
                &req_at,
                "security requirement 不是对象，已忽略这一项鉴权要求",
            ));
            continue;
        };
        if map.is_empty() {
            // 空 requirement 表示允许匿名；作为一种可选方案按无鉴权导入。
            if chosen.is_none() {
                chosen = Some((None, AuthConfig::default()));
            }
            continue;
        }
        let names: Vec<&str> = map.keys().map(String::as_str).collect();
        all_names.extend(names.iter().map(|name| (*name).to_string()));
        let mut mapped: Vec<(String, AuthConfig)> = Vec::new();
        for name in &names {
            if let Some(auth) = scheme_of(ctx, view, name, &req_at) {
                mapped.push(((*name).to_string(), auth));
            }
        }
        if names.len() > 1 {
            if let Some((picked, _)) = mapped.first() {
                let dropped: Vec<String> = names
                    .iter()
                    .filter(|name| **name != picked.as_str())
                    .map(|name| (*name).to_string())
                    .collect();
                let mut diagnostic = Diagnostic::warn(
                    &req_at,
                    "一个 security requirement 里的多个 scheme 是 AND 关系，本仓库一个接口只能配一种鉴权，只导入其中一个",
                );
                if !dropped.is_empty() {
                    diagnostic = diagnostic.dropping(dropped.join(", "));
                }
                ctx.diagnostics.push(diagnostic);
            } else {
                ctx.diagnostics.push(Diagnostic::warn(
                    &req_at,
                    "一个 security requirement 里的多个 scheme 是 AND 关系，本仓库一个接口只能配一种鉴权，这一项没有可导入的方案",
                ));
            }
        }
        if chosen.is_none() {
            if let Some((name, auth)) = mapped.into_iter().next() {
                chosen = Some((Some(name), auth));
            }
        }
    }

    match chosen {
        Some((picked, auth)) => {
            if requirements.len() > 1 {
                let mut dropped: Vec<String> = all_names
                    .into_iter()
                    .filter(|other| picked.as_deref() != Some(other.as_str()))
                    .collect();
                dropped.dedup();
                if !dropped.is_empty() {
                    ctx.diagnostics.push(
                        Diagnostic::warn(
                            &at,
                            "security 给出多个可选方案（OR），本仓库一个接口只能导入其中一种鉴权",
                        )
                        .dropping(dropped.join(", ")),
                    );
                }
            }
            auth
        }
        None => {
            if ctx.diagnostics.len() == before {
                ctx.diagnostics.push(Diagnostic::warn(
                    &at,
                    "security 里没有可导入的鉴权方案，已按无鉴权导入",
                ));
            }
            AuthConfig::default()
        }
    }
}

/// 一条 securityScheme → [`AuthConfig`]。映射不了返回 `None`，诊断已报在里面。
fn scheme_of(ctx: &mut Ctx, view: &DocView, name: &str, pointer: &str) -> Option<AuthConfig> {
    let at = format!("{pointer}/{}", escape_pointer_token(name));
    let raw = view
        .root
        .get("components")
        .and_then(|c| c.get("securitySchemes"))
        .and_then(|s| s.get(name));
    let Some(raw) = raw else {
        ctx.diagnostics.push(
            Diagnostic::warn(
                &at,
                format!(
                    "security 引用了 components.securitySchemes 里不存在的方案「{name}」，已跳过"
                ),
            )
            .dropping(name.to_string()),
        );
        return None;
    };
    let scheme = deref(ctx, view.root, raw, &at)?;
    let Some(scheme) = scheme.as_object() else {
        ctx.diagnostics
            .push(Diagnostic::warn(&at, "securityScheme 不是对象，已跳过"));
        return None;
    };

    match text(scheme, "type").unwrap_or_default().as_str() {
        "http" => {
            let http = text(scheme, "scheme")
                .unwrap_or_default()
                .to_ascii_lowercase();
            match http.as_str() {
                // 外来文档给不出 token。空串表示「用 bearer，token 待填」：
                // 发送链路因此不会加 Authorization 头，并把它报成缺失变量。
                "bearer" => Some(AuthConfig {
                    kind: AuthType::Bearer,
                    bearer: Some(String::new()),
                    ..Default::default()
                }),
                "basic" => Some(AuthConfig {
                    kind: AuthType::Basic,
                    basic: Some(BasicAuth::default()),
                    ..Default::default()
                }),
                other => {
                    ctx.diagnostics.push(
                        Diagnostic::warn(&at, "http 认证方案不是 bearer/basic，无法导入")
                            .dropping(format!("http {other}")),
                    );
                    None
                }
            }
        }
        "apiKey" => {
            let key = text(scheme, "name").unwrap_or_default();
            let location = match text(scheme, "in").unwrap_or_default().as_str() {
                "header" => ApiKeyLocation::Header,
                "query" => ApiKeyLocation::Query,
                other => {
                    ctx.diagnostics.push(
                        Diagnostic::warn(
                            &at,
                            "ApiKeyLocation 只有 header 与 query，这个 apiKey 无法导入",
                        )
                        .dropping(format!("apiKey in: {other}")),
                    );
                    return None;
                }
            };
            Some(AuthConfig {
                kind: AuthType::Apikey,
                apikey: Some(ApiKeyAuth {
                    key,
                    value: String::new(),
                    in_location: location,
                }),
                ..Default::default()
            })
        }
        other => {
            ctx.diagnostics.push(
                Diagnostic::warn(
                    &at,
                    if other.is_empty() {
                        "securityScheme 缺失 type，无法导入".to_string()
                    } else {
                        format!(
                            "securityScheme 的 type「{other}」无法导入（只支持 http 与 apiKey）"
                        )
                    },
                )
                .dropping(if other.is_empty() {
                    "缺失 type".to_string()
                } else {
                    other.to_string()
                }),
            );
            None
        }
    }
}
