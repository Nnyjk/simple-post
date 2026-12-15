//! 文档的装配：`Pending` 是显式工作栈，`Builder` 累积 paths / components / tags。

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{json, Map, Value};
use simple_post_core::domain::{ApiKeyLocation, AuthConfig, AuthType};

use crate::diagnostics::Diagnostic;
use crate::ir::{IrBaseUrl, IrCollection, IrEndpoint, IrModule, IrScripts};
use crate::spec::{escape_pointer_token, PATH_METHODS};

use super::{
    canonical_json, component_key, content_hash, document_tags, media_type_of,
    normalize_path_template, operation_id, parameters, path_key_is_expressible,
};

/// 一层待写的内容。地址随栈一起下潜：地址是 per 模块的，分组里的 endpoint
/// 不能借用兄弟模块的那一份。
pub(super) struct Pending<'a> {
    pub(super) base_url: Option<&'a IrBaseUrl>,
    pub(super) endpoints: &'a [IrEndpoint],
    pub(super) collections: &'a [IrCollection],
    /// 本层 endpoint 最外层集合的名字，即导出时当 tag 用的那个。模块直接挂着的
    /// endpoint 没有它，于是导出后不带 tag。
    pub(super) group: Option<&'a str>,
}

impl<'a> Pending<'a> {
    pub(super) fn module(m: &'a IrModule) -> Self {
        Self {
            base_url: m.base_url.as_ref(),
            endpoints: &m.endpoints,
            collections: &m.collections,
            group: None,
        }
    }

    /// `group` 是**最外层**那个集合的名字，从栈顶继承而来：已经在一层集合里时
    /// 继续沿用它，不被更内层的名字覆盖。
    pub(super) fn collection(
        c: &'a IrCollection,
        base_url: Option<&'a IrBaseUrl>,
        group: Option<&'a str>,
    ) -> Self {
        let group = group.or(Some(c.name.as_str()));
        Self {
            base_url,
            endpoints: &c.endpoints,
            collections: &c.collections,
            group,
        }
    }
}

#[derive(Default)]
pub(super) struct Builder {
    pub(super) paths: Map<String, Value>,
    pub(super) schemes: Map<String, Value>,
    pub(super) schemas: Map<String, Value>,
    /// `path + verb` → 已写入的端点名。同一对只能有一个 operation，故第二次撞上时
    /// 丢弃而不是覆盖：覆盖没有任何人看得见。
    taken: HashMap<String, String>,
    /// 已用过的 `operationId`。规范要求它在整份文档里唯一，而「动词 + 路径」的映射
    /// 不是单射，故撞上时给后来的那个编号。
    used_operation_ids: HashSet<String>,
    /// 手写 schema 的去重账本：规范文本 → 它在 components 里的名字。同一份内容只写一份。
    schema_seen: HashMap<String, String>,
    pub(super) tags: BTreeSet<String>,
    pub(super) diagnostics: Vec<Diagnostic>,
}

impl Builder {
    pub(super) fn operation(
        &mut self,
        ep: &IrEndpoint,
        base_url: Option<&IrBaseUrl>,
        group: Option<&str>,
    ) {
        let verb = ep.method.as_str().to_ascii_lowercase();
        let pointer = format!("/paths/{}/{}", escape_pointer_token(&ep.path), verb);
        if !PATH_METHODS.contains(&verb.as_str()) {
            self.diagnostics.push(
                Diagnostic::warn(
                    pointer,
                    "OpenAPI 3.0 的 paths 只有固定动词键集，该动词无法导出，整个操作被跳过",
                )
                .dropping(format!("{} {}", ep.method.as_str(), ep.path)),
            );
            return;
        }

        // 路径前缀改写：那一格的规则作用在端点自己的路径上。导出的 `servers` 写的是
        // 那一格的地址，路径若不改写，产物描述的那个请求就发不出去——地址与路径说的
        // 必须是同一个请求。
        let rewrites = base_url.map(|c| c.rewrites.as_slice()).unwrap_or(&[]);
        let rewritten = simple_post_core::url::apply_rewrites(&ep.path, rewrites);
        // `{{name}}` → `{name}`：两种方言的路径模板讲的是同一件事，换完才谈得上
        // 「这个键合不合规范」。指针仍指向原 path——那才是用户在预览里看到的那一行。
        let path = normalize_path_template(&rewritten);
        if !path_key_is_expressible(&path) {
            self.diagnostics.push(
                Diagnostic::warn(
                    &pointer,
                    "OpenAPI 的 paths 键必须以 / 开头，这条地址里没有一个可导出的路径",
                )
                .dropping(format!("{} {}", ep.method.as_str(), ep.path)),
            );
            return;
        }

        let slot = format!("{} {}", verb, path);
        if let Some(kept) = self.taken.get(&slot) {
            self.diagnostics.push(
                Diagnostic::warn(&pointer, "同一路径与动词下已经有另一个操作，只能留一个")
                    .dropping(format!("{} {}", ep.method.as_str(), ep.path)),
            );
            self.diagnostics.push(Diagnostic::info(
                &pointer,
                format!("被覆盖掉的是操作「{kept}」"),
            ));
            return;
        }
        self.taken.insert(slot, ep.name.clone());

        let mut op = Map::new();
        if !ep.name.is_empty() {
            op.insert("summary".into(), json!(ep.name));
        }
        // OpenAPI 没有脚本的对应构造。IR 里有而文档表达不了的，必须回诊断——
        // 「导出成功」四个字会让用户看不见自己少了什么。
        self.report_scripts(&ep.scripts, &pointer, "操作");
        // 由 `动词 + 路径` 拼，不取接口名：改名是用户随手做的事，而 operationId 是
        // 代码生成器拿来给方法取名的，它变了等于换了一个方法。`动词 + 路径` 只在
        // 同一路径同一动词下唯一——那正是上面 `taken` 守住的那一格。
        //
        // 但那**一格**之外还有撞名（`/a-b` 与 `/a_b`），故落笔前再过一次文档内的
        // 唯一性检查：规范要求 `operationId` 在文档内唯一，撞名会让代码生成器生成
        // 两个同名方法。
        op.insert(
            "operationId".into(),
            json!(self.claim_operation_id(&operation_id(&verb, &path))),
        );
        if let Some(d) = &ep.description {
            op.insert("description".into(), json!(d));
        }
        if let Some(servers) = servers_of(ep, base_url) {
            op.insert("servers".into(), servers);
        }

        let params = parameters(ep, &path, &pointer, &mut self.diagnostics);
        if !params.is_empty() {
            op.insert("parameters".into(), Value::Array(params));
        }

        // 请求体的 schema。端点自己带了就 `$ref` 到 `components.schemas` 里那一份；
        // 没带就只声明「这是一个 object」——字段**不猜**。
        //
        // 收集与引用必须**同进同出**：`mode = none` 的端点没有 requestBody，收集了
        // 却没人引用，`components.schemas` 里就留下一堆没人引用的定义（读文档的人
        // 看到它们会以为它们有意义）。故收集放在 media type 判定的里面 ——
        // 没有 requestBody 就没有 schema 可引。
        if let Some(media) = media_type_of(&ep.body.mode) {
            // `collect_schema` 必须**先**跑：它决定这份 schema 在 components 里叫什么，
            // `$ref` 要指的就是那个名字。
            let schema_name = self.collect_schema(ep, &pointer);
            let schema = match &schema_name {
                Some(name) => json!({ "$ref": format!("#/components/schemas/{name}") }),
                None => json!({ "type": "object" }),
            };
            let mut media_object = Map::new();
            media_object.insert("schema".into(), schema);
            // 投影出来的正文是**会发出去的实例值**，不是 schema。能解析就写解析后的
            // JSON，解析不了就写原串——文档里至少能看到它长什么样，而不是只有
            // 「一个 object」这句空话。
            if let Some(example) = &ep.body_example {
                let value = serde_json::from_str::<Value>(example)
                    .unwrap_or_else(|_| Value::String(example.clone()));
                media_object.insert("example".into(), value);
            }
            op.insert(
                "requestBody".into(),
                json!({ "content": { media: Value::Object(media_object) } }),
            );
        }

        // 端点自己声明的响应。一条都没有时才退回「200: OK」——规范要求 `responses`
        // 至少有一个成员。
        op.insert("responses".into(), self.responses_of(ep, &pointer));

        match self.register_scheme(&ep.auth, &pointer) {
            Some(name) => {
                let mut requirement = Map::new();
                requirement.insert(name, Value::Array(Vec::new()));
                op.insert(
                    "security".into(),
                    Value::Array(vec![Value::Object(requirement)]),
                );
            }
            // 显式写「这条不要求任何凭据」。`register_scheme` 只对 `AuthType::None`
            // 返回 None，所以这里写空数组是**真话**而不是「表达不出来」——
            // OAuth2 会拿到一条 flows 为空的 scheme，不会落到这个分支。
            //
            // 顺带消掉 `security-defined`：没有它，读者得自己推断「既没有根级
            // security、这条也没有」等于不需要凭据。
            None => {
                op.insert("security".into(), Value::Array(Vec::new()));
            }
        }
        let tags = document_tags(ep, group);
        if !tags.is_empty() {
            for t in &tags {
                self.tags.insert(t.clone());
            }
            op.insert("tags".into(), json!(tags));
        }

        let item = self
            .paths
            .entry(path)
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(map) = item.as_object_mut() {
            map.insert(verb, Value::Object(op));
        }
    }

    /// 端点的响应定义 → OpenAPI 的 `responses` 对象。
    ///
    /// 一条定义都没给时才退回 `{"200": {"description": "OK"}}`：规范要求 `responses` 至少有一个
    /// 成员，而「没写定义」与「回 200」在绝大多数接口上是同一件事。
    ///
    /// 写不进文档的定义（`status` 不合法、`schema` 不是对象、`contentType` 不是 media type）
    /// 落一条 `Diagnostic` 并**跳过这一条**：把过不了规范校验的键写进去，整份文档都会被判为
    /// 非法，那比少一条响应严重得多。`status` 重复时留第一条——同一个键写两遍，后一个会静默
    /// 覆盖前一个。
    ///
    /// `contentType` 为空时只写 `description`：没有 media type 就没有 `content` 块，`schema`
    /// 与 `example` 也就没有地方挂，此时回一条 `Info` 说明它们被丢下了。
    fn responses_of(&mut self, ep: &IrEndpoint, pointer: &str) -> Value {
        let mut out = Map::new();
        for response in &ep.responses {
            let slot = format!(
                "{pointer}/responses/{}",
                escape_pointer_token(&response.status)
            );
            if !simple_post_core::domain::is_response_status(&response.status) {
                self.diagnostics.push(Diagnostic::warn(
                    &slot,
                    "status 不是 `200`、`2XX` 或 `default` 这样的键，OpenAPI 里没有它的位置",
                ));
                continue;
            }
            if out.contains_key(response.status.as_str()) {
                self.diagnostics.push(Diagnostic::info(
                    &slot,
                    format!(
                        "同一个 status「{}」上已经有另一条响应定义，后出现的这一条被丢弃",
                        response.status
                    ),
                ));
                continue;
            }
            let schema = match &response.schema {
                Some(schema) if !schema.is_object() => {
                    self.diagnostics.push(Diagnostic::warn(
                        &slot,
                        "schema 必须是 JSON 对象（一份 JSON Schema），这一条响应被丢弃",
                    ));
                    continue;
                }
                other => other.clone(),
            };

            let mut item = Map::new();
            item.insert("description".into(), json!(response.description));
            let media = response.content_type.trim();
            if media.is_empty() {
                if schema.is_some() || response.example.is_some() {
                    self.diagnostics.push(Diagnostic::info(
                        &slot,
                        "响应没有 contentType，OpenAPI 没有地方安放它的 schema 与 example，只能导出 description",
                    ));
                }
            } else if !simple_post_core::domain::is_media_type(media) {
                self.diagnostics.push(Diagnostic::warn(
                    &slot,
                    format!("contentType「{media}」不是 `type/subtype` 形状，这一条响应被丢弃"),
                ));
                continue;
            } else {
                let mut body = Map::new();
                if let Some(schema) = schema {
                    body.insert("schema".into(), schema);
                }
                if let Some(example) = &response.example {
                    body.insert("example".into(), example_value(example));
                }
                item.insert("content".into(), json!({ media: body }));
            }
            out.insert(response.status.clone(), Value::Object(item));
        }
        if out.is_empty() {
            return json!({ "200": { "description": "OK" } });
        }
        Value::Object(out)
    }

    /// 端点 auth → 一条 securityScheme，返回它在 components 里的名字。
    ///
    /// 名字优先用可读基名（bearerAuth / basicAuth / oauth2Auth，apiKey 用键名），
    /// 但**只有内容相同才共用**：基名被另一份内容占着时追加内容哈希，仍是同一个
    /// 内容则复用。否则两个用同名键但位置不同的 apiKey（或与固定名的 scheme 撞名）
    /// 会悄悄复用前一个定义，第二个接口的 `security` 指着错的方案。
    pub(super) fn register_scheme(&mut self, auth: &AuthConfig, pointer: &str) -> Option<String> {
        let (base, value) = match auth.kind {
            AuthType::None => return None,
            AuthType::Bearer => (
                "bearerAuth".to_string(),
                json!({ "type": "http", "scheme": "bearer" }),
            ),
            AuthType::Basic => (
                "basicAuth".to_string(),
                json!({ "type": "http", "scheme": "basic" }),
            ),
            AuthType::Oauth2 => {
                self.diagnostics.push(Diagnostic::warn(
                    pointer,
                    "本仓库的 OAuth2 配置与 OpenAPI 的 flows 结构对不上，flows 留空",
                ));
                (
                    "oauth2Auth".to_string(),
                    json!({ "type": "oauth2", "flows": {} }),
                )
            }
            AuthType::Apikey => {
                let key = auth
                    .apikey
                    .as_ref()
                    .map(|a| a.key.trim().to_string())
                    .unwrap_or_default();
                let base = if key.is_empty() {
                    "apiKeyAuth".to_string()
                } else {
                    component_key(&key)
                };
                let loc = match auth
                    .apikey
                    .as_ref()
                    .map(|a| a.in_location)
                    .unwrap_or_default()
                {
                    ApiKeyLocation::Header => "header",
                    ApiKeyLocation::Query => "query",
                };
                (base, json!({ "type": "apiKey", "name": key, "in": loc }))
            }
        };
        let name = self.claim_scheme_name(&base, &value);
        self.schemes.insert(name.clone(), value);
        Some(name)
    }

    /// 给一份 securityScheme 找一个唯一且稳定的 component 键。
    ///
    /// 基名空闲就用基名；被同一份内容占着也复用。被另一份内容占着时用
    /// `基名_内容哈希`——名字由内容派生，不按出现顺序编号，同一份内容两次导出
    /// 仍是同一个名字，而不同内容绝不共用一个键。哈希也撞上时再追加序号。
    fn claim_scheme_name(&self, base: &str, value: &Value) -> String {
        if self
            .schemes
            .get(base)
            .is_none_or(|existing| existing == value)
        {
            return base.to_string();
        }
        let hashed = format!("{base}_{}", content_hash(&canonical_json(value)));
        match self.schemes.get(&hashed) {
            None => return hashed,
            Some(existing) if existing == value => return hashed,
            Some(_) => {}
        }
        let mut n = 2;
        loop {
            let candidate = format!("{hashed}_{n}");
            match self.schemes.get(&candidate) {
                None => return candidate,
                Some(existing) if existing == value => return candidate,
                Some(_) => n += 1,
            }
        }
    }

    /// 手写的 `body.schema` 透传到 `components.schemas`，返回它在 components 里的名字。
    ///
    /// **名字由内容派生，不按出现顺序编号。** 位置编号有两个毛病：它与内容无关，于是
    /// 文档里出现 `Schema1`、`Schema2`… 这种读不出任何信息的名字；而删掉一个接口之后，
    /// 后面每一个的名字都往前挪，同一份文档在两次导出之间对不上号。
    ///
    /// 派生规则（见 [`Builder::claim_schema_name`]）：
    ///
    /// 1. schema 里有非空 `title` → 用它（经 [`component_key`] 规范化成合法的
    ///    component 键）。`title` 是 JSON Schema 自己的字段，用户在界面的 Schema 编辑区
    ///    里写它，就是在给这份定义起名。
    /// 2. 没有 `title` → 名字是 `Schema_` + 该内容规范文本的短哈希。**一律带哈希**：
    ///    给它一个裸的 `Schema`，「哪个拿到 `Schema`」就取决于它在文档里的先后——那还是
    ///    按位置命名。
    /// 3. 上面那个名字已被**另一份内容**占用 → 追加 `_` + 内容短哈希。
    ///
    /// **同一份内容恒定同一个名字**：去重按**规范文本**（键序无关）比对，故同一份
    /// 定义出现在两个接口上时只写一份，两个 operation 都 `$ref` 它。
    ///
    /// 解析不成合法 JSON Schema 就忽略 + `Info`，**不报错**：界面的 schema 编辑区
    /// 手写的那份可能正写到一半，一份畸形 schema 不该让整次导出失败。
    ///
    /// **返回名字而不只是收集**：调用方拿它写 `requestBody` 里的 `$ref`。收集了却
    /// 不被引用是三种选择里最差的一种——`components.schemas` 里躺着一堆没人引用的
    /// 定义（读文档的人看到它们会以为它们有意义），而每个 requestBody 都在宣称一个
    /// 错的请求体形状。故调用方只在真的要写 `requestBody` 时才收集（见上）。
    pub(super) fn collect_schema(&mut self, ep: &IrEndpoint, pointer: &str) -> Option<String> {
        let raw = ep.body.schema.as_ref().filter(|s| !s.trim().is_empty())?;
        let parsed: Value = match serde_json::from_str::<Value>(raw) {
            Ok(v) if v.is_object() => v,
            _ => {
                self.diagnostics.push(
                    Diagnostic::info(
                        pointer,
                        "请求体上这个 schema 不是合法的 JSON Schema 对象，没有写进 components.schemas",
                    )
                    .dropping(raw.clone()),
                );
                return None;
            }
        };
        // 规范文本：键序不同的两份内容算同一份，故去重与命名都按它算。
        let canonical = canonical_json(&parsed);
        if let Some(name) = self.schema_seen.get(&canonical) {
            // 同一份 schema 只写一份，两个端点引同一个名字。
            return Some(name.clone());
        }
        let name = self.claim_schema_name(&parsed, &canonical);
        self.schema_seen.insert(canonical, name.clone());
        self.schemas.insert(name.clone(), parsed);
        Some(name)
    }

    /// 给一份 schema 找一个没被占用的 component 名字。
    ///
    /// 名字与内容**必须**分开看：两个不同的定义共用一个名字时，后写的那份会覆盖前一份，
    /// 产物里只剩一份定义，而两个 operation 都指着它——那是**错的**，比没有更糟。故基名
    /// 被别人占着时绝不覆盖，改为追加内容哈希。
    ///
    /// **没有 `title` 的那份一律带哈希**：若给它一个裸的 `Schema`，那么「哪个拿到
    /// `Schema`」就取决于它在文档里的先后——那还是按位置命名，与本规则相抵触。
    fn claim_schema_name(&mut self, value: &Value, canonical: &str) -> String {
        let hash = content_hash(canonical);
        let titled = value
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(component_key)
            // 全是非 ASCII 的标题（如中文）规范化之后只剩下划线，读不出任何信息，
            // 那就当这份没有 title，交给内容哈希命名。
            .filter(|k| k.chars().any(|c| c.is_ascii_alphanumeric()));
        let base = titled.clone().unwrap_or_else(|| "Schema".to_string());
        // 有 title 的那份可以用这个可读的名字；没有 title 的必须带哈希。
        if titled.is_some() && !self.schemas.contains_key(&base) {
            return base;
        }
        // 基名被另一份内容占着（或压根没有 title）→ 追加内容哈希。
        // 两份内容不同的 schema 绝不共用一个名字。
        let hashed = format!("{base}_{hash}");
        if !self.schemas.contains_key(&hashed) {
            return hashed;
        }
        // 哈希也撞上（两份内容的哈希相同）：再追加序号，保证不覆盖任何人。
        let mut n = 2;
        loop {
            let candidate = format!("{hashed}_{n}");
            if !self.schemas.contains_key(&candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    /// OpenAPI 没有脚本的对应构造，故 IR 里有脚本就要说出来。
    ///
    /// 「导出成功」四个字会让用户看不见自己少了什么。`what` 是这个节点在文档里的
    /// 身份（操作 / 集合 / 模块），指针指到它在文档或树里的位置。
    pub(super) fn report_scripts(&mut self, scripts: &IrScripts, pointer: &str, what: &str) {
        if scripts.is_empty() {
            return;
        }
        self.diagnostics.push(Diagnostic::warn(
            pointer,
            format!("这个{what}上配了脚本，OpenAPI 没有对应构造，这两段脚本没有写进文档"),
        ));
    }

    /// 给这个 operation 找一个文档内唯一的 `operationId`。
    ///
    /// [`operation_id`] 的映射不是单射：`/a-b` 与 `/a_b` 都映成同一个名字，而规范
    /// 要求 `operationId` 在整份文档里唯一。撞上时给后来的那个加编号后缀。
    fn claim_operation_id(&mut self, base: &str) -> String {
        let mut candidate = base.to_string();
        let mut n = 2u32;
        while self.used_operation_ids.contains(&candidate) {
            candidate = format!("{base}_{n}");
            n += 1;
        }
        self.used_operation_ids.insert(candidate.clone());
        candidate
    }
}

/// 响应示例的原文 → 文档里的 `example` 值。
///
/// 示例在库里是原文（用户粘贴的那一段）。能解析成 JSON 就写解析出来的值，故 `{"id": 1}` 在
/// 文档里是一个对象，而不是一段转义过的文本；解析不了（`<html>…`、纯文本）就原样当字符串写。
fn example_value(raw: &str) -> Value {
    serde_json::from_str::<Value>(raw).unwrap_or_else(|_| Value::String(raw.to_string()))
}

/// 这个 operation 的 `servers`。
///
/// **端点自己的地址优先于模块那一格。** 端点配了 `base_url_override` 时，端点打的就是那个
/// 地址，模块那一格与端点无关；产物写模块那一格的地址，描述的就不是端点实际会打的
/// 那个地址。
///
/// 三种情形：
///
/// - `base_url_override` 是非空串 → 写那个串。
/// - `base_url_override` 是空串 → **不写** `servers`：端点自带完整地址，没有服务器
///   前缀可写。
/// - `base_url_override` 是 `None` → 取模块那一格的地址；模块那一格没有地址、或者它
///   的地址是空串时都不写 `servers`（逐模块取，不回退到别的模块）。
///
/// **写的是那一格的地址。** 导入侧把文档级 `servers` 落进模块那一格的 `url`，path /
/// operation 级的 `servers` 落进端点自己的 `base_url_override`；那一格的路径改写规则
/// 不写进文档——它直接体现在每个 operation 的 `paths` 键上，故 `servers` 与 `paths`
/// 说的是同一个可用的请求。
fn servers_of(ep: &IrEndpoint, cell: Option<&IrBaseUrl>) -> Option<Value> {
    let url = match ep.base_url_override.as_deref() {
        Some(own) if !own.is_empty() => own,
        Some(_) => return None,
        None => {
            let url = cell.map(|c| c.url.as_str())?;
            if url.is_empty() {
                return None;
            }
            url
        }
    };
    Some(Value::Array(vec![json!({ "url": url })]))
}
