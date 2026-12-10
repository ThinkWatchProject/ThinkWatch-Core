//! 语义校验。**解析成功不等于配置对**，而错误信息要能直接行动。

use tw_types::{Msg, msg};

use crate::{Config, SCHEMA_VERSION};

/// 配置合起来不成立的地方。
///
/// **英文只写一遍**：`Display` 就是 [`ValidationError::msg`] 的原句，界面拿码去翻。
/// `what` 这类参数是一个英文词（`upstream`、`redaction`），界面按它查自己的词表。
#[derive(Debug, thiserror::Error)]
pub enum ValidationError {
    #[error("{}", self.msg())]
    SchemaTooNew { found: u32, supported: u32 },
    #[error("{}", self.msg())]
    NoClients,
    #[error("{}", self.msg())]
    DuplicateProvider(String),
    #[error("{}", self.msg())]
    DuplicateClient(String),
    #[error("{}", self.msg())]
    DuplicateKey(String, String),
    #[error("{}", self.msg())]
    MissingDefaultKey(String),
    #[error("{}", self.msg())]
    DisabledDefaultKey(String),
    #[error("{}", self.msg())]
    DuplicateClientKey(String, String, String),
    #[error("{}", self.msg())]
    BadBaseUrl { name: String, url: String },
    /// 地址里有反斜杠：URL 库把它当成路径的分隔（`https://a\\@b/` 连的是 a），人读起来
    /// 像是 b —— 两种读法对不上的地址一律不收
    #[error("{}", self.msg())]
    BaseUrlBackslash { name: String, url: String },
    /// 地址的主机前面写了用户名或密码（`https://user:pass@host`）：凭据写在 `key` 或
    /// `headers` 里。消息里不带地址：那一段就是密码
    #[error("{}", self.msg())]
    BaseUrlUserinfo { name: String },
    #[error("{}", self.msg())]
    ManagedExtraBodyField { name: String, field: String },
    #[error("{}", self.msg())]
    EmptyKey { name: String },
    #[error("{}", self.msg())]
    ZeroConcurrency { name: String },
    #[error("{}", self.msg())]
    ProviderConcurrency { name: String, value: u32 },
    #[error("{}", self.msg())]
    MinSpeedRange {
        name: String,
        /// `tokens_per_sec` / `window_secs`
        field: &'static str,
        value: u32,
        min: u32,
        max: u32,
    },
    #[error("{}", self.msg())]
    Routing(#[from] tw_engine::RouteError),
    #[error("{}", self.msg())]
    NameCollision(String),
    #[error("{}", self.msg())]
    BadCidr { entry: String },
    #[error("{}", self.msg())]
    Credential {
        name: String,
        source: crate::CredentialError,
    },
    #[error(transparent)]
    Pricing(#[from] tw_pricing::SheetError),
    #[error("{}", self.msg())]
    UnknownPriceSheet { provider: String, sheet: String },
    #[error("{}", self.msg())]
    EmptyModelsOnly { name: String },
    #[error("{}", self.msg())]
    BlankModelsOnly { name: String },
    #[error("{}", self.msg())]
    ReservedName { what: &'static str, name: String },
    /// 安全防护的策略过不了共享层的校验（[`tw_guard::policy::Security::check`]）：自定义
    /// 规则的名字、正则、码位、占位符名称，按 id 引用的内置规则
    #[error("{}", self.msg())]
    Security(crate::PolicyError),
    #[error("{}", self.msg())]
    WebTools(String),
    #[error("{}", self.msg())]
    FailoverRange {
        field: &'static str,
        value: u64,
        min: u64,
        max: u64,
    },
    #[error("{}", self.msg())]
    ControlKeyMissing,
    #[error("{}", self.msg())]
    ControlKeyInvalid,
    #[error("{}", self.msg())]
    RemotePortZero,
    #[error("{}", self.msg())]
    RemotePortIsGateway { port: u16 },
    #[error("{}", self.msg())]
    BadRemoteCidr { entry: String },
    #[error("{}", self.msg())]
    PluginId { id: String },
    #[error("{}", self.msg())]
    DuplicatePlugin { id: String },
    #[error("{}", self.msg())]
    PluginFile { id: String, file: String },
    #[error("{}", self.msg())]
    PluginSha256 { id: String },
    #[error("{}", self.msg())]
    AliasEmptyName,
    #[error("{}", self.msg())]
    AliasWildcard { alias: String },
    #[error("{}", self.msg())]
    AliasReserved { alias: String },
    #[error("{}", self.msg())]
    AliasDuplicate { alias: String },
    #[error("{}", self.msg())]
    AliasNoModels { alias: String },
    #[error("{}", self.msg())]
    AliasBlankModel { alias: String },
    #[error("{}", self.msg())]
    AliasChained { alias: String, model: String },
    #[error("{}", self.msg())]
    AliasOnlyItself { alias: String },
    #[error("{}", self.msg())]
    ManualModelBlank { upstream: String },
    #[error("{}", self.msg())]
    ManualModelPadded { upstream: String, model: String },
    #[error("{}", self.msg())]
    ManualModelWildcard { upstream: String, model: String },
    #[error("{}", self.msg())]
    ManualModelDuplicate { upstream: String, model: String },
    /// 太长的那个 ID 不进句子：几百个字符的一串放进提示里，比说「太长」更看不清
    #[error("{}", self.msg())]
    ManualModelTooLong { upstream: String },
    #[error("{}", self.msg())]
    ModelSpecBlankModel { upstream: String },
    #[error("{}", self.msg())]
    ModelSpecWildcard { upstream: String, model: String },
    #[error("{}", self.msg())]
    ModelSpecEmpty { upstream: String, model: String },
    #[error("{}", self.msg())]
    ModelSpecEffortDuplicate {
        upstream: String,
        model: String,
        level: String,
    },
    #[error("{}", self.msg())]
    ModelSpecEffortDefault { upstream: String, model: String },
    #[error("{}", self.msg())]
    ModelSpecEffortDisabled { upstream: String, model: String },
    /// `field` 是字段名本身（`context_window`、`max_output_tokens`），不翻
    #[error("{}", self.msg())]
    ModelSpecZero {
        upstream: String,
        model: String,
        field: &'static str,
    },
    #[error("{}", self.msg())]
    KeyLimitEmpty { key: String },
    #[error("{}", self.msg())]
    KeyLimitTwoMeasures { key: String, measures: String },
    #[error("{}", self.msg())]
    KeyLimitNotPositive {
        key: String,
        per: &'static str,
        measure: &'static str,
        value: String,
    },
    #[error("{}", self.msg())]
    KeyLimitDuplicate {
        key: String,
        per: &'static str,
        measure: &'static str,
    },
    #[error("{}", self.msg())]
    KeyLimitCacheReads { key: String, measure: &'static str },
    #[error("{}", self.msg())]
    KeyLimitCostTooSmall {
        key: String,
        per: &'static str,
        value: String,
    },
    #[error("{}", self.msg())]
    KeyLimitRetention {
        key: String,
        per: &'static str,
        days: u64,
        min: u64,
    },
    /// `every` 超出了这种时间单位能写的范围（分钟 1 到 60、小时 1 到 24）
    #[error("{}", self.msg())]
    KeyLimitEvery {
        key: String,
        per: &'static str,
        every: u32,
        max: u32,
    },
    /// 天、周、月写了 `every`：自然周期没有「每 3 天」
    #[error("{}", self.msg())]
    KeyLimitEveryCalendar { key: String, per: &'static str },
    // 上游的用量上限（`providers[].limits`）：和密钥的一条一条对应，码另起一套 —— 句子里
    // 说的是上游，不是密钥
    #[error("{}", self.msg())]
    UpstreamLimitEmpty { upstream: String },
    #[error("{}", self.msg())]
    UpstreamLimitTwoMeasures { upstream: String, measures: String },
    #[error("{}", self.msg())]
    UpstreamLimitNotPositive {
        upstream: String,
        per: &'static str,
        measure: &'static str,
        value: String,
    },
    #[error("{}", self.msg())]
    UpstreamLimitDuplicate {
        upstream: String,
        per: &'static str,
        measure: &'static str,
    },
    #[error("{}", self.msg())]
    UpstreamLimitCacheReads {
        upstream: String,
        measure: &'static str,
    },
    #[error("{}", self.msg())]
    UpstreamLimitCostTooSmall {
        upstream: String,
        per: &'static str,
        value: String,
    },
    #[error("{}", self.msg())]
    UpstreamLimitRetention {
        upstream: String,
        per: &'static str,
        days: u64,
        min: u64,
    },
    #[error("{}", self.msg())]
    UpstreamLimitEvery {
        upstream: String,
        per: &'static str,
        every: u32,
        max: u32,
    },
    #[error("{}", self.msg())]
    UpstreamLimitEveryCalendar { upstream: String, per: &'static str },
    /// `sync` 一节写得不对（[`crate::sync::SyncError`]）
    #[error("{}", self.msg())]
    Sync(crate::sync::SyncError),
    /// 自定义余额接口（`providers[].balance` 对象形式）写得不对
    #[error("{}", self.msg())]
    BadCustomBalance { name: String, detail: String },
}

impl ValidationError {
    /// 给人看的那句话，带码。
    pub fn msg(&self) -> Msg {
        use ValidationError::*;
        match self {
            SchemaTooNew { found, supported } => msg!(
                "config.schema_too_new", found = found, supported = supported =>
                "the configuration is schema version {found}, and this twcore supports up to \
                 {supported}. Upgrade the app, or put the configuration back in the older form"
            ),
            NoClients => msg!(
                "config.no_clients" =>
                "the configuration has no gateway key under `clients`, so every request is \
                 refused. One is generated on first start"
            ),
            DuplicateProvider(name) => msg!(
                "config.duplicate_upstream", upstream = name =>
                "the upstream name {upstream} appears twice. Routing rules refer to an upstream by \
                 name, so names have to be unique"
            ),
            DuplicateClient(name) => msg!(
                "config.duplicate_key_name", key = name =>
                "the gateway key name {key} appears twice"
            ),
            DuplicateKey(a, b) => msg!(
                "config.duplicate_key_value", key = a, other = b =>
                "gateway keys `{key}` and `{other}` have the same value. The gateway tells clients \
                 apart by key, so the values have to be unique"
            ),
            MissingDefaultKey(key) => msg!(
                "config.default_key_missing", key = key =>
                "default_key points at gateway key `{key}`, which does not exist"
            ),
            DisabledDefaultKey(key) => msg!(
                "config.default_key_disabled", key = key =>
                "the default gateway key `{key}` is disabled. Every client that has not been \
                 pointed at the gateway explicitly uses it, and disabling it breaks all of them"
            ),
            DuplicateClientKey(a, b, client) => msg!(
                "config.duplicate_client_key", key = a, other = b, client = client =>
                "gateway keys `{key}` and `{other}` both say they were made for client `{client}`. \
                 A client has exactly one"
            ),
            BadBaseUrl { name, url } => msg!(
                "config.bad_base_url", upstream = name, url = url =>
                "the endpoint of upstream `{upstream}` is neither http nor https: {url}"
            ),
            BaseUrlBackslash { name, url } => msg!(
                "config.base_url_backslash", upstream = name, url = url =>
                "the endpoint of upstream `{upstream}` contains a backslash: {url}. Write the \
                 address with forward slashes only"
            ),
            BaseUrlUserinfo { name } => msg!(
                "config.base_url_userinfo", upstream = name =>
                "the endpoint of upstream `{upstream}` has a user name or password before the \
                 host. Put the credential in `key` or `headers` instead"
            ),
            BadCustomBalance { name, detail } => msg!(
                "config.bad_custom_balance", upstream = name, detail = detail =>
                "the custom balance setting of upstream `{upstream}` is invalid: {detail}"
            ),
            ManagedExtraBodyField { name, field } => msg!(
                "config.extra_body_managed_field", upstream = name, field = field =>
                "Upstream `{upstream}`: the gateway manages `{field}`, so it cannot be set in Extra request body."
            ),
            EmptyKey { name } => msg!(
                "config.empty_key", key = name =>
                "the value of gateway key `{key}` is empty"
            ),
            ZeroConcurrency { name } => msg!(
                "config.zero_concurrency", key = name =>
                "gateway key `{key}` has max_concurrent: 0, so every request made with it would \
                 wait forever. Leave max_concurrent out for no limit"
            ),
            ProviderConcurrency { name, value } => msg!(
                "config.provider_concurrency_range", upstream = name, value = value,
                max = crate::MAX_PROVIDER_CONCURRENCY =>
                "upstream `{upstream}` has max_concurrent: {value}; it has to be between 1 and \
                 {max}. Leave max_concurrent out for no limit"
            ),
            MinSpeedRange {
                name,
                field,
                value,
                min,
                max,
            } => msg!(
                "config.min_speed_range", upstream = name, field = field, value = value,
                min = min, max = max =>
                "upstream `{upstream}` has min_speed.{field}: {value}; it has to be between \
                 {min} and {max}"
            ),
            // 路由那几句本身就说清了是哪条规则、哪个组，前面不用再垫一句
            Routing(e) => e.msg(),
            NameCollision(name) => msg!(
                "config.name_collision", name = name =>
                "`{name}` is the name of both an upstream and a group, so a rule's `to` cannot say \
                 which one it means. Rename one of them"
            ),
            BadCidr { entry } => msg!(
                "config.bad_allow_from", entry = entry =>
                "`{entry}` in listen.gateway.allow_from is wrong: not a valid IP address or CIDR; \
                 it is written as 192.168.0.0/16"
            ),
            // **码还是凭据那一条的码，多带一个 `upstream`。**同一句话在编辑上游的
            // 对话框里不用说是哪个上游（就是正在改的那个），在整份配置的校验里
            // 必须说 —— 为此给每一条再造一个「带上游名」的码，码表就翻了一倍
            Credential { name, source } => {
                let mut m = source.msg();
                m.text = format!("the credential of upstream `{name}`: {}", m.text);
                m.args.insert("upstream".into(), name.clone());
                m
            }
            Pricing(e) => e.msg(),
            UnknownPriceSheet { provider, sheet } => msg!(
                "config.unknown_price_sheet", upstream = provider, sheet = sheet =>
                "upstream `{upstream}` uses price sheet `{sheet}`, which does not exist"
            ),
            EmptyModelsOnly { name } => msg!(
                "config.empty_models_only", upstream = name =>
                "the scope of upstream `{upstream}` (models_only) is empty, so it offers no model \
                 at all. To pause the upstream, disable it instead (disabled: true)"
            ),
            BlankModelsOnly { name } => msg!(
                "config.blank_models_only", upstream = name =>
                "the scope of upstream `{upstream}` (models_only) has an empty entry"
            ),
            ReservedName { what, name } => msg!(
                "config.reserved_name", what = what, name = name =>
                "the {what} name `{name}` starts with __, which is reserved for built-ins. Use a \
                 different name"
            ),
            Security(e) => crate::policy_msg(e),
            WebTools(detail) => {
                msg!("config.web_tools.invalid", detail = detail => "web_tools: {detail}")
            }
            FailoverRange {
                field,
                value,
                min,
                max,
            } => msg!(
                "config.failover_range", field = field, value = value, min = min, max = max =>
                "failover.{field} is {value}; it has to be between {min} and {max}"
            ),
            ControlKeyMissing => msg!(
                "config.control_key_missing" =>
                "the configuration has no listen.control.key, the key the desktop app connects \
                 with. twcore serve writes one when it starts; twcore control-key --rotate \
                 writes a new one"
            ),
            ControlKeyInvalid => msg!(
                "config.control_key_invalid" =>
                "listen.control.key has to be 64 hexadecimal characters. twcore control-key \
                 --rotate writes a new one"
            ),
            RemotePortZero => msg!(
                "config.remote_port_zero" =>
                "listen.control.remote.port is 0; it has to be between 1 and 65535. twcore remote \
                 enable picks a free one"
            ),
            RemotePortIsGateway { port } => msg!(
                "config.remote_port_is_gateway", port = port =>
                "listen.control.remote.port is {port}, the same as the gateway's port. The two \
                 need different ports"
            ),
            BadRemoteCidr { entry } => msg!(
                "config.bad_remote_allow_from", entry = entry =>
                "`{entry}` in listen.control.remote.allow_from is wrong: not a valid IP address or \
                 CIDR; it is written as 192.168.0.0/16"
            ),
            PluginId { id } => msg!(
                "config.plugin.bad_id", plugin = id, max = crate::plugins::ID_MAX =>
                "the plugin id `{plugin}` is written wrongly: lowercase letters, digits and \
                 hyphens, 1 to {max} characters"
            ),
            DuplicatePlugin { id } => msg!(
                "config.plugin.duplicate", plugin = id =>
                "the plugin id `{plugin}` appears twice"
            ),
            PluginFile { id, file } => msg!(
                "config.plugin.file", plugin = id, file = file =>
                "the file of plugin `{plugin}` is {file}; it has to be plugins/{plugin}.js"
            ),
            PluginSha256 { id } => msg!(
                "config.plugin.sha256", plugin = id =>
                "the sha256 of plugin `{plugin}` has to be 64 lowercase hexadecimal characters"
            ),
            AliasEmptyName => msg!(
                "config.alias_empty_name" =>
                "an alias under `aliases` has an empty name"
            ),
            AliasWildcard { alias } => msg!(
                "config.alias_wildcard", alias = alias =>
                "the alias name `{alias}` contains * or ?. An alias is one exact name; to match \
                 several models, write the pattern in a key's allow or a rule's when.model"
            ),
            AliasReserved { alias } => msg!(
                "config.alias_reserved", alias = alias =>
                "the alias name `{alias}` starts with __, which is reserved for built-ins. Use a \
                 different name"
            ),
            AliasDuplicate { alias } => msg!(
                "config.alias_duplicate", alias = alias =>
                "the alias `{alias}` appears twice"
            ),
            AliasNoModels { alias } => msg!(
                "config.alias_no_models", alias = alias =>
                "alias `{alias}` lists no model. List the name each upstream uses for the model, \
                 or remove the alias"
            ),
            AliasBlankModel { alias } => msg!(
                "config.alias_blank_model", alias = alias =>
                "alias `{alias}` lists an empty model name"
            ),
            AliasChained { alias, model } => msg!(
                "config.alias_chained", alias = alias, model = model =>
                "alias `{alias}` lists `{model}`, which is itself an alias. An alias lists the \
                 names upstreams use, not other aliases"
            ),
            AliasOnlyItself { alias } => msg!(
                "config.alias_only_itself", alias = alias =>
                "alias `{alias}` lists only itself, so it changes nothing. List the names the \
                 upstreams use, or remove the alias"
            ),
            ManualModelBlank { upstream } => msg!(
                "config.manual_model_blank", upstream = upstream =>
                "upstream `{upstream}` has an empty entry among the models added by hand (models)"
            ),
            ManualModelPadded { upstream, model } => msg!(
                "config.manual_model_padded", upstream = upstream, model = model =>
                "the model `{model}` added by hand to upstream `{upstream}` begins or ends with \
                 whitespace. Write the model id without it"
            ),
            ManualModelWildcard { upstream, model } => msg!(
                "config.manual_model_wildcard", upstream = upstream, model = model =>
                "the model `{model}` added by hand to upstream `{upstream}` contains * or ?. A \
                 model added by hand is one exact model id; to use only some of an upstream's \
                 models, set its scope (models_only)"
            ),
            ManualModelDuplicate { upstream, model } => msg!(
                "config.manual_model_duplicate", upstream = upstream, model = model =>
                "the model `{model}` is added by hand to upstream `{upstream}` more than once"
            ),
            ManualModelTooLong { upstream } => msg!(
                "config.manual_model_too_long", upstream = upstream,
                max = crate::MANUAL_MODEL_MAX =>
                "a model added by hand to upstream `{upstream}` is longer than {max} characters"
            ),
            ModelSpecBlankModel { upstream } => msg!(
                "config.model_spec_blank_model", upstream = upstream =>
                "upstream `{upstream}` has a model spec (model_specs) for an empty model id"
            ),
            ModelSpecWildcard { upstream, model } => msg!(
                "config.model_spec_wildcard", upstream = upstream, model = model =>
                "the model spec `{model}` of upstream `{upstream}` contains * or ?. A model spec \
                 is for one exact model id"
            ),
            ModelSpecEmpty { upstream, model } => msg!(
                "config.model_spec_nothing_set", upstream = upstream, model = model =>
                "the model spec `{model}` of upstream `{upstream}` sets no specifications. Set at least one, or remove it"
            ),
            ModelSpecEffortDuplicate {
                upstream,
                model,
                level,
            } => msg!(
                "config.model_spec_effort_duplicate", upstream = upstream, model = model, level = level =>
                "the model spec `{model}` of upstream `{upstream}` repeats reasoning level `{level}`"
            ),
            ModelSpecEffortDefault { upstream, model } => msg!(
                "config.model_spec_effort_default", upstream = upstream, model = model =>
                "the model spec `{model}` of upstream `{upstream}` has a default reasoning level outside supported_levels"
            ),
            ModelSpecEffortDisabled { upstream, model } => msg!(
                "config.model_spec_effort_disabled", upstream = upstream, model = model =>
                "the model spec `{model}` of upstream `{upstream}` disables reasoning but declares nonempty reasoning levels"
            ),
            ModelSpecZero {
                upstream,
                model,
                field,
            } => msg!(
                "config.model_spec_zero", upstream = upstream, model = model, field = field =>
                "the model spec `{model}` of upstream `{upstream}` has {field}: 0; it has to be a \
                 number of tokens above 0. Leave it out to use the price table"
            ),
            KeyLimitEmpty { key } => msg!(
                "config.key_limit_empty", key = key =>
                "a limit of gateway key `{key}` names nothing to count. Each entry under limits \
                 takes one of requests, tokens or cost"
            ),
            KeyLimitTwoMeasures { key, measures } => msg!(
                "config.key_limit_two_measures", key = key, measures = measures =>
                "a limit of gateway key `{key}` names {measures} together. Each entry takes one \
                 of requests, tokens or cost; write one entry for each"
            ),
            KeyLimitNotPositive {
                key,
                per,
                measure,
                value,
            } => msg!(
                "config.key_limit_not_positive", key = key, per = per, measure = measure,
                value = value =>
                "the {measure} limit per {per} of gateway key `{key}` is {value}; it has to be \
                 more than 0"
            ),
            KeyLimitDuplicate { key, per, measure } => msg!(
                "config.key_limit_duplicate", key = key, per = per, measure = measure =>
                "gateway key `{key}` has two {measure} limits per {per}. Keep one of them"
            ),
            KeyLimitCacheReads { key, measure } => msg!(
                "config.key_limit_cache_reads", key = key, measure = measure =>
                "the {measure} limit of gateway key `{key}` sets cache_reads, which only a \
                 tokens limit takes"
            ),
            KeyLimitCostTooSmall { key, per, value } => msg!(
                "config.key_limit_cost_too_small", key = key, per = per, value = value =>
                "the cost limit per {per} of gateway key `{key}` is {value}; it has to be at \
                 least 0.01"
            ),
            KeyLimitRetention {
                key,
                per,
                days,
                min,
            } => msg!(
                "config.key_limit_retention", key = key, per = per, days = days, min = min =>
                "gateway key `{key}` has a limit per {per}, and retention.row_days is {days}. \
                 After a restart the total for the {per} is added up again from the request \
                 records, so row_days has to be at least {min}"
            ),
            KeyLimitEvery {
                key,
                per,
                every,
                max,
            } => msg!(
                "config.key_limit_every", key = key, per = per, every = every, max = max =>
                "a limit per {per} of gateway key `{key}` has every: {every}. With per: {per}, \
                 every takes 1 to {max}"
            ),
            KeyLimitEveryCalendar { key, per } => msg!(
                "config.key_limit_every_calendar", key = key, per = per =>
                "a limit per {per} of gateway key `{key}` sets every, which only per: minute and \
                 per: hour take. A day, a week and a month start again at local midnight"
            ),
            UpstreamLimitEmpty { upstream } => msg!(
                "config.upstream_limit_empty", upstream = upstream =>
                "a limit of upstream `{upstream}` names nothing to count. Each entry under limits \
                 takes one of requests, tokens or cost"
            ),
            UpstreamLimitTwoMeasures { upstream, measures } => msg!(
                "config.upstream_limit_two_measures", upstream = upstream, measures = measures =>
                "a limit of upstream `{upstream}` names {measures} together. Each entry takes one \
                 of requests, tokens or cost; write one entry for each"
            ),
            UpstreamLimitNotPositive {
                upstream,
                per,
                measure,
                value,
            } => msg!(
                "config.upstream_limit_not_positive", upstream = upstream, per = per,
                measure = measure, value = value =>
                "the {measure} limit per {per} of upstream `{upstream}` is {value}; it has to be \
                 more than 0"
            ),
            UpstreamLimitDuplicate {
                upstream,
                per,
                measure,
            } => msg!(
                "config.upstream_limit_duplicate", upstream = upstream, per = per,
                measure = measure =>
                "upstream `{upstream}` has two {measure} limits per {per}. Keep one of them"
            ),
            UpstreamLimitCacheReads { upstream, measure } => msg!(
                "config.upstream_limit_cache_reads", upstream = upstream, measure = measure =>
                "the {measure} limit of upstream `{upstream}` sets cache_reads, which only a \
                 tokens limit takes"
            ),
            UpstreamLimitCostTooSmall {
                upstream,
                per,
                value,
            } => msg!(
                "config.upstream_limit_cost_too_small", upstream = upstream, per = per,
                value = value =>
                "the cost limit per {per} of upstream `{upstream}` is {value}; it has to be at \
                 least 0.01"
            ),
            UpstreamLimitRetention {
                upstream,
                per,
                days,
                min,
            } => msg!(
                "config.upstream_limit_retention", upstream = upstream, per = per, days = days,
                min = min =>
                "upstream `{upstream}` has a limit per {per}, and retention.row_days is {days}. \
                 After a restart the total for the {per} is added up again from the request \
                 records, so row_days has to be at least {min}"
            ),
            UpstreamLimitEvery {
                upstream,
                per,
                every,
                max,
            } => msg!(
                "config.upstream_limit_every", upstream = upstream, per = per, every = every,
                max = max =>
                "a limit per {per} of upstream `{upstream}` has every: {every}. With per: {per}, \
                 every takes 1 to {max}"
            ),
            UpstreamLimitEveryCalendar { upstream, per } => msg!(
                "config.upstream_limit_every_calendar", upstream = upstream, per = per =>
                "a limit per {per} of upstream `{upstream}` sets every, which only per: minute \
                 and per: hour take. A day, a week and a month start again at local midnight"
            ),
            Sync(e) => e.msg(),
        }
    }
}

/// The first extra field that would override a gateway-managed request value.
/// 校验声明式自定义余额接口配置（`providers[].balance` 对象形式）
fn validate_custom_balance(
    name: &str,
    custom: &crate::CustomBalance,
) -> Result<(), ValidationError> {
    let err = |detail: String| ValidationError::BadCustomBalance {
        name: name.to_string(),
        detail,
    };
    let url = custom.url.trim();
    if url.is_empty() {
        return Err(err("`url` must not be empty".into()));
    }
    if url.contains('\\') {
        return Err(err("`url` must not contain backslashes".into()));
    }
    if !url.starts_with('/') {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(err(
                "`url` must start with `/`, `http://`, or `https://`".into()
            ));
        }
        let parsed = url::Url::parse(url).map_err(|_| err(format!("invalid `url`: {url}")))?;
        if parsed.host_str().is_none() {
            return Err(err(format!("`url` has no host: {url}")));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(err(
                "`url` must not contain userinfo; use `headers` instead".into(),
            ));
        }
    }
    if !custom.scale.is_finite() || custom.scale <= 0.0 {
        return Err(err("`scale` must be a finite positive number".into()));
    }
    if custom.unit.trim().is_empty() {
        return Err(err("`unit` must not be empty".into()));
    }
    if !custom.has_mapping() {
        return Err(err(
            "at least one of `wallet`, `quota`, `windows`, or `spent` must be configured".into(),
        ));
    }
    let check_scale = |label: &str, scale: Option<f64>| -> Result<(), ValidationError> {
        if let Some(s) = scale
            && (!s.is_finite() || s <= 0.0)
        {
            return Err(err(format!(
                "`{label}.scale` must be a finite positive number"
            )));
        }
        Ok(())
    };
    if let Some(w) = &custom.wallet {
        if w.amount.trim().is_empty() {
            return Err(err("`wallet.amount` must not be empty".into()));
        }
        check_scale("wallet", w.scale)?;
    }
    if let Some(q) = &custom.quota {
        if q.limit.trim().is_empty() {
            return Err(err("`quota.limit` must not be empty".into()));
        }
        let has_used = q.used.as_deref().is_some_and(|s| !s.trim().is_empty());
        let has_rem = q.remaining.as_deref().is_some_and(|s| !s.trim().is_empty());
        if !has_used && !has_rem {
            return Err(err("`quota` requires `used` or `remaining`".into()));
        }
        check_scale("quota", q.scale)?;
    }
    for (i, win) in custom.windows.iter().enumerate() {
        if win.window.trim().is_empty() {
            return Err(err(format!("`windows[{i}].window` must not be empty")));
        }
        if win.limit.trim().is_empty() {
            return Err(err(format!("`windows[{i}].limit` must not be empty")));
        }
        let has_used = win.used.as_deref().is_some_and(|s| !s.trim().is_empty());
        let has_rem = win
            .remaining
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        if !has_used && !has_rem {
            return Err(err(format!(
                "`windows[{i}]` requires `used` or `remaining`"
            )));
        }
        check_scale(&format!("windows[{i}]"), win.scale)?;
    }
    if let Some(s) = &custom.spent {
        if s.amount.trim().is_empty() {
            return Err(err("`spent.amount` must not be empty".into()));
        }
        check_scale("spent", s.scale)?;
    }
    Ok(())
}

pub fn managed_extra_body_field(
    fields: &serde_json::Map<String, serde_json::Value>,
) -> Option<&'static str> {
    const MANAGED_BODY_FIELDS: &[&str] = &[
        "model",
        "stream",
        "stream_options",
        "type",
        "messages",
        "input",
        "contents",
        "instructions",
        "system",
        "systemInstruction",
        "system_instruction",
        "tools",
        "tool_choice",
        "toolConfig",
        "tool_config",
        "previous_response_id",
        "max_tokens",
        "max_completion_tokens",
        "max_output_tokens",
        "generationConfig",
        "generation_config",
        "thinking",
        "reasoning",
        "reasoning_effort",
    ];
    MANAGED_BODY_FIELDS
        .iter()
        .copied()
        .find(|&field| fields.contains_key(field))
}

pub fn validate(cfg: &Config) -> Result<(), ValidationError> {
    crate::web_tools::validate(cfg).map_err(ValidationError::WebTools)?;
    // 版本检查放在最前面：一个来自更新版本的配置，我们对它的任何
    // 其他判断都不作数（「schema 太新」）。
    if cfg.version > SCHEMA_VERSION {
        return Err(ValidationError::SchemaTooNew {
            found: cfg.version,
            supported: SCHEMA_VERSION,
        });
    }
    // **零个 provider 是合法的**，这是实现时改的一个设计：
    //
    // 首次运行的第一步是生成一份还没有上游的配置，如果那样的
    // 配置过不了校验，core 就起不来 —— 而 core 起不来意味着控制面也
    // 起不来，UI 连「你还没配上游」都说不出口，只能显示一个启动失败。
    //
    // 正确的分工是：**配置合法 ≠ 能转发**。零 provider 的配置能加载、
    // 控制面能起来、引导流程能跑；数据面在收到请求时给一条说清楚下一
    // 步的错误。这和「配一个 API 就能用」是同一条线 —— 那句话的
    // 前提是应用能打开。
    if cfg.clients.is_empty() {
        return Err(ValidationError::NoClients);
    }

    let mut seen = std::collections::HashSet::new();
    for p in &cfg.providers {
        if !seen.insert(&p.name) {
            return Err(ValidationError::DuplicateProvider(p.name.clone()));
        }
        if !(p.base_url.starts_with("http://") || p.base_url.starts_with("https://")) {
            return Err(ValidationError::BadBaseUrl {
                name: p.name.clone(),
                url: p.base_url.clone(),
            });
        }
        if p.base_url.contains('\\') {
            return Err(ValidationError::BaseUrlBackslash {
                name: p.name.clone(),
                url: p.base_url.clone(),
            });
        }
        if let Ok(u) = url::Url::parse(p.base_url.trim())
            && (!u.username().is_empty() || u.password().is_some())
        {
            return Err(ValidationError::BaseUrlUserinfo {
                name: p.name.clone(),
            });
        }
        if let Some(field) = managed_extra_body_field(&p.extra_body) {
            return Err(ValidationError::ManagedExtraBodyField {
                name: p.name.clone(),
                field: field.into(),
            });
        }
        p.check_credential()
            .map_err(|source| ValidationError::Credential {
                name: p.name.clone(),
                source,
            })?;
        if let Some(custom) = p.balance.custom() {
            validate_custom_balance(&p.name, custom)?;
        }
        // 0 的话发给这家的请求一个都发不出去：留在它上面的对话每次都白等一场，别的请求
        // 每次都跳过它。不想用它是停用
        if let Some(n) = p.max_concurrent
            && !(1..=crate::MAX_PROVIDER_CONCURRENCY).contains(&n)
        {
            return Err(ValidationError::ProviderConcurrency {
                name: p.name.clone(),
                value: n,
            });
        }
        // 最低生成速度：0 等于不管（那是不写），上千的话正常的回答也会被掐断；判定时长太短
        // 是拿几秒的波动下结论，太长等于不管。**速度先查**：一键修复按它删掉整项，判定时长
        // 跟着没了
        if let Some(m) = p.min_speed {
            let (lo, hi) = crate::MIN_SPEED_WINDOW_SECS;
            let out = if !(1..=crate::MIN_SPEED_MAX_RATE).contains(&m.tokens_per_sec) {
                Some((
                    "tokens_per_sec",
                    m.tokens_per_sec,
                    1,
                    crate::MIN_SPEED_MAX_RATE,
                ))
            } else if !(lo..=hi).contains(&m.window_secs) {
                Some(("window_secs", m.window_secs, lo, hi))
            } else {
                None
            };
            if let Some((field, value, min, max)) = out {
                return Err(ValidationError::MinSpeedRange {
                    name: p.name.clone(),
                    field,
                    value,
                    min,
                    max,
                });
            }
        }
        // **空范围不是「全部」，也不是一个合理的「停用」。**两种读法各有
        // 人会当真，而停用有自己的开关
        if let Some(only) = &p.models_only {
            if only.is_empty() {
                return Err(ValidationError::EmptyModelsOnly {
                    name: p.name.clone(),
                });
            }
            if only.iter().any(|m| m.trim().is_empty()) {
                return Err(ValidationError::BlankModelsOnly {
                    name: p.name.clone(),
                });
            }
        }
        check_manual_models(&p.name, &p.models)?;
        check_upstream_limits(p, cfg.retention.row_days)?;
        for (model, spec) in &p.model_specs {
            check_model_spec(&p.name, model, Some(spec))?;
        }
    }

    let mut names = std::collections::HashSet::new();
    let mut keys: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    let mut for_client: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for c in &cfg.clients {
        if !names.insert(&c.name) {
            return Err(ValidationError::DuplicateClient(c.name.clone()));
        }
        if c.key.trim().is_empty() {
            return Err(ValidationError::EmptyKey {
                name: c.name.clone(),
            });
        }
        // 超出上限的请求不拒绝、也不设等待时限（见 tw-gateway 的 limits），
        // 上限是 0 的话，这把密钥的每个请求都会一直等下去
        if c.max_concurrent == Some(0) {
            return Err(ValidationError::ZeroConcurrency {
                name: c.name.clone(),
            });
        }
        check_limits(c, cfg.retention.row_days)?;
        if let Some(prev) = keys.insert(&c.key, &c.name) {
            return Err(ValidationError::DuplicateKey(
                prev.to_string(),
                c.name.clone(),
            ));
        }
        // 一个客户端两把钥匙，接管时就得猜用哪把 —— 而猜错的后果要等到
        // 那个客户端下一次发请求才看得见
        if let Some(owner) = c.client.as_deref().map(str::trim).filter(|x| !x.is_empty())
            && let Some(prev) = for_client.insert(owner, &c.name)
        {
            return Err(ValidationError::DuplicateClientKey(
                prev.to_string(),
                c.name.clone(),
                owner.to_string(),
            ));
        }
    }
    // 默认密钥是一个身份，不是「列表里的第一把」：指到一把不存在的钥匙上，
    // 接管和手动配置会各自落到不同的地方
    if let Some(name) = cfg
        .default_key
        .as_deref()
        .map(str::trim)
        .filter(|x| !x.is_empty())
    {
        match cfg.clients.iter().find(|c| c.name == name) {
            None => return Err(ValidationError::MissingDefaultKey(name.to_string())),
            Some(c) if c.disabled => {
                return Err(ValidationError::DisabledDefaultKey(name.to_string()));
            }
            Some(_) => {}
        }
    }
    // `__` 开头的名字留给内置项（「全部上游」在配置里叫 `__all__`）。**撞上了
    // 不是报一个重名那么简单**：规则写 `to: __all__` 时指的是谁，就取决于
    // 实现顺序了
    let reserved = |n: &str| n.starts_with(tw_engine::RESERVED_PREFIX);
    let named = cfg
        .providers
        .iter()
        .map(|p| ("upstream", &p.name))
        .chain(cfg.groups.iter().map(|g| ("group", &g.name)))
        .chain(cfg.routes.iter().map(|r| ("route", &r.name)));
    for (what, name) in named {
        if reserved(name) {
            return Err(ValidationError::ReservedName {
                what,
                name: name.clone(),
            });
        }
    }

    check_aliases(&cfg.aliases)?;

    // provider 和组不能同名。`to: x` 指向哪个会变成一个靠实现顺序决定
    // 的问题 —— 而那种问题在换一个人读代码的时候就会变成 bug。
    let group_names: std::collections::HashSet<&str> =
        cfg.groups.iter().map(|g| g.name.as_str()).collect();
    for p in &cfg.providers {
        if group_names.contains(p.name.as_str()) {
            return Err(ValidationError::NameCollision(p.name.clone()));
        }
    }

    // 来源白名单的 CIDR 在加载时查。**写错一条的后果是它永远不匹配**，
    // 而表现是「局域网里那台机器连不上」—— 一条完全看不出原因的故障。
    for entry in &cfg.listen.gateway.allow_from {
        if let Err(e) = entry.parse::<std::net::IpAddr>()
            && entry.parse::<CidrLike>().is_err()
        {
            let _ = e;
            return Err(ValidationError::BadCidr {
                entry: entry.clone(),
            });
        }
    }

    // 价目表本身（名字、倍率、单价），以及上游选的价目表在不在。
    // **选了一张不存在的价目表不能静默退回默认价** —— 那样算出来的钱
    // 看起来正常，而用户设的折扣从来没生效过。
    cfg.pricing.validate()?;
    for p in &cfg.providers {
        if let Some(sheet) = &p.pricing
            && cfg.pricing.sheet(sheet).is_none()
        {
            return Err(ValidationError::UnknownPriceSheet {
                provider: p.name.clone(),
                sheet: sheet.clone(),
            });
        }
    }

    // 路由规则的目标、比较式写法，都在这里查。**一条永远不命中、或者
    // 指向不存在的 provider 的规则，在运行时是完全静默的**（
    // 「我明明配了为什么不生效」）。
    cfg.engine().validate()?;

    // 安全防护：自定义规则的名字、正则、码位、占位符名称，按 id 写到的内置规则，和企业版
    // 存进系统设置时是同一套校验。**写坏的正则在这里就拒绝**，而不是加载之后跳过那一条：
    // 一条静默失效的安全规则比没有更糟，因为用户以为它在；写错一个内置规则的 id 和写错
    // 一个字段名是同一种错，跳过它，用户停用的那条会照样在报
    cfg.security.check().map_err(ValidationError::Security)?;
    if let Some((field, value, min, max)) = cfg.failover.out_of_range() {
        return Err(ValidationError::FailoverRange {
            field,
            value,
            min,
            max,
        });
    }
    // 控制面的钥匙。**缺了、短了、不是十六进制，整份配置都不收**，旧的继续
    // 服务：一份没有钥匙的配置换进来，下一条连接谁都进不来 —— 包括要把它
    // 改回去的那个界面；一把好猜的短钥匙和没有差不多
    match cfg.listen.control.key.as_deref() {
        None => return Err(ValidationError::ControlKeyMissing),
        Some(k) if tw_api::control::ControlKey::parse(k).is_err() => {
            return Err(ValidationError::ControlKeyInvalid);
        }
        Some(_) => {}
    }
    // 插件。**只查不看插件文件也判断得了的**：文件变没变、设置对不对得上 manifest，
    // 是网关加载那一个插件时的事，出了问题只停那一个，不挡整份配置
    crate::plugins::check(&cfg.plugins)?;
    // 远程控制端口。**没开也照样查**：开关一拨就生效，写错的地方要在写下去
    // 的那一刻说，不是等到有人打开它的时候
    if let Some(r) = &cfg.listen.control.remote {
        if r.port == 0 {
            return Err(ValidationError::RemotePortZero);
        }
        if r.port == cfg.listen.gateway.port {
            return Err(ValidationError::RemotePortIsGateway { port: r.port });
        }
        for entry in &r.allow_from {
            if entry.parse::<std::net::IpAddr>().is_err() && entry.parse::<CidrLike>().is_err() {
                return Err(ValidationError::BadRemoteCidr {
                    entry: entry.clone(),
                });
            }
        }
    }
    // 同步。**代理名要对得上** `proxies`：同步位置的请求经它发出，指到一个不存在的代理上，
    // 表现是每一次同步都失败，而原因不在同步设置里
    if let Some(sync) = &cfg.sync {
        sync.check().map_err(ValidationError::Sync)?;
        crate::sync::check_proxy(&sync.target, &cfg.proxies).map_err(ValidationError::Sync)?;
    }
    Ok(())
}

/// 天、周、月的上限要请求记录最少留几天：这一期的用量在重启之后（和这一期的开头变了的
/// 时候，比如时区改了）从请求记录里重新加起来，留得比一期短，这一期开头那几天的就加不回来。
/// 分钟、小时从空的开始，不要记录
fn row_days_needed(per: crate::LimitPer) -> Option<u64> {
    match per {
        crate::LimitPer::Day => Some(1),
        crate::LimitPer::Week => Some(7),
        crate::LimitPer::Month => Some(31),
        crate::LimitPer::Minute | crate::LimitPer::Hour => None,
    }
}

/// 费用上限最小是多少美元：再小的话换成微分是 0（不到一微分），或者小到一个请求就用完
const COST_MIN: f64 = 0.01;

/// 一条用量上限哪儿写得不对。密钥的和上游的写法、规则一样，报的码各是各的（见
/// [`check_limits`]、[`check_upstream_limits`]）
enum LimitFault {
    Empty,
    TwoMeasures(String),
    NotPositive {
        per: &'static str,
        measure: &'static str,
        value: String,
    },
    CostTooSmall {
        per: &'static str,
        value: String,
    },
    CacheReads(&'static str),
    Duplicate {
        per: &'static str,
        measure: &'static str,
    },
    Retention {
        per: &'static str,
        days: u64,
        min: u64,
    },
    Every {
        per: &'static str,
        every: u32,
        max: u32,
    },
    EveryCalendar(&'static str),
}

/// 一组用量上限写得对不对。
///
/// **每一条恰好数一种量**：一条里写两种，读的人分不清是「都要过」还是「过一个就行」。
/// 同一段时间、同一种量写两条（缓存读算不算进去也一样）的，两条里总有一条不起作用，
/// 而用户以为它在起作用。
fn check_limit_entries(limits: &[crate::KeyLimit], row_days: u64) -> Result<(), LimitFault> {
    for (i, l) in limits.iter().enumerate() {
        let measures = l.measures();
        let measure = match measures.as_slice() {
            [] => return Err(LimitFault::Empty),
            [one] => *one,
            many => {
                return Err(LimitFault::TwoMeasures(
                    many.iter()
                        .map(|m| m.word())
                        .collect::<Vec<_>>()
                        .join(" and "),
                ));
            }
        };
        // 写了 `.nan`、`.inf` 的费用也在这里挡：前者比什么都不大，后者换不成微分
        let positive = match measure {
            crate::LimitMeasure::Requests => l.requests.is_some_and(|n| n > 0),
            crate::LimitMeasure::Tokens => l.tokens.is_some_and(|n| n > 0),
            crate::LimitMeasure::Cost => l.cost.is_some_and(|x| x.is_finite() && x > 0.0),
        };
        if !positive {
            let value = match measure {
                crate::LimitMeasure::Requests => l.requests.unwrap_or_default().to_string(),
                crate::LimitMeasure::Tokens => l.tokens.unwrap_or_default().to_string(),
                crate::LimitMeasure::Cost => l.cost.unwrap_or_default().to_string(),
            };
            return Err(LimitFault::NotPositive {
                per: l.per.word(),
                measure: measure.word(),
                value,
            });
        }
        if let Some(x) = l.cost.filter(|x| *x < COST_MIN) {
            return Err(LimitFault::CostTooSmall {
                per: l.per.word(),
                value: x.to_string(),
            });
        }
        if l.cache_reads && measure != crate::LimitMeasure::Tokens {
            return Err(LimitFault::CacheReads(measure.word()));
        }
        // 「每 0 分钟」没有意思；「每 90 分钟」写成每 2 小时之外，就是写错了单位
        if let Some(every) = l.every {
            match l.per.every_max() {
                None => return Err(LimitFault::EveryCalendar(l.per.word())),
                Some(max) if every == 0 || every > max => {
                    return Err(LimitFault::Every {
                        per: l.per.word(),
                        every,
                        max,
                    });
                }
                Some(_) => {}
            }
        }
        if limits[..i].iter().any(|o| o.same_as(l)) {
            return Err(LimitFault::Duplicate {
                per: l.per.word(),
                measure: measure.word(),
            });
        }
        if let Some(min) = row_days_needed(l.per).filter(|min| row_days < *min) {
            return Err(LimitFault::Retention {
                per: l.per.word(),
                days: row_days,
                min,
            });
        }
    }
    Ok(())
}

/// 一把密钥的用量上限写得对不对（[`check_limit_entries`]）。
fn check_limits(c: &crate::Client, row_days: u64) -> Result<(), ValidationError> {
    let key = c.name.clone();
    check_limit_entries(&c.limits, row_days).map_err(|f| match f {
        LimitFault::Empty => ValidationError::KeyLimitEmpty { key },
        LimitFault::TwoMeasures(measures) => ValidationError::KeyLimitTwoMeasures { key, measures },
        LimitFault::NotPositive {
            per,
            measure,
            value,
        } => ValidationError::KeyLimitNotPositive {
            key,
            per,
            measure,
            value,
        },
        LimitFault::CostTooSmall { per, value } => {
            ValidationError::KeyLimitCostTooSmall { key, per, value }
        }
        LimitFault::CacheReads(measure) => ValidationError::KeyLimitCacheReads { key, measure },
        LimitFault::Duplicate { per, measure } => {
            ValidationError::KeyLimitDuplicate { key, per, measure }
        }
        LimitFault::Retention { per, days, min } => ValidationError::KeyLimitRetention {
            key,
            per,
            days,
            min,
        },
        LimitFault::Every { per, every, max } => ValidationError::KeyLimitEvery {
            key,
            per,
            every,
            max,
        },
        LimitFault::EveryCalendar(per) => ValidationError::KeyLimitEveryCalendar { key, per },
    })
}

/// 一家上游的用量上限写得对不对：和密钥的同一套规则（[`check_limit_entries`]），天、周、月
/// 一样要请求记录留够那一期 —— 重启之后上游这一期用了多少也是从记录里加回来的。
fn check_upstream_limits(p: &crate::Provider, row_days: u64) -> Result<(), ValidationError> {
    let upstream = p.name.clone();
    check_provider_limits(&upstream, &p.limits, row_days)
}

/// Validate provider usage rules for a host with a different storage backend.
pub fn check_provider_limits(
    upstream: &str,
    limits: &[crate::KeyLimit],
    row_days: u64,
) -> Result<(), ValidationError> {
    let upstream = upstream.to_owned();
    check_limit_entries(limits, row_days).map_err(|f| match f {
        LimitFault::Empty => ValidationError::UpstreamLimitEmpty { upstream },
        LimitFault::TwoMeasures(measures) => {
            ValidationError::UpstreamLimitTwoMeasures { upstream, measures }
        }
        LimitFault::NotPositive {
            per,
            measure,
            value,
        } => ValidationError::UpstreamLimitNotPositive {
            upstream,
            per,
            measure,
            value,
        },
        LimitFault::CostTooSmall { per, value } => ValidationError::UpstreamLimitCostTooSmall {
            upstream,
            per,
            value,
        },
        LimitFault::CacheReads(measure) => {
            ValidationError::UpstreamLimitCacheReads { upstream, measure }
        }
        LimitFault::Duplicate { per, measure } => ValidationError::UpstreamLimitDuplicate {
            upstream,
            per,
            measure,
        },
        LimitFault::Retention { per, days, min } => ValidationError::UpstreamLimitRetention {
            upstream,
            per,
            days,
            min,
        },
        LimitFault::Every { per, every, max } => ValidationError::UpstreamLimitEvery {
            upstream,
            per,
            every,
            max,
        },
        LimitFault::EveryCalendar(per) => {
            ValidationError::UpstreamLimitEveryCalendar { upstream, per }
        }
    })
}

/// 别名表写得对不对，和整份配置的校验是同一套（界面预览一个别名时也用它）。
/// **模型名在不在上游清单里不在这里查**：清单是运行时问来的，
/// 上游一时没列出来不该让整份配置不收。
pub fn check_aliases(aliases: &crate::Aliases) -> Result<(), ValidationError> {
    let mut seen = std::collections::HashSet::new();
    for a in aliases.iter() {
        let alias = || a.name.clone();
        if a.name.trim().is_empty() {
            return Err(ValidationError::AliasEmptyName);
        }
        // 别名没有通配：`claude-*` 写成别名，读的人会以为它匹配一批模型
        if a.name.contains(['*', '?']) {
            return Err(ValidationError::AliasWildcard { alias: alias() });
        }
        if a.name.starts_with(tw_engine::RESERVED_PREFIX) {
            return Err(ValidationError::AliasReserved { alias: alias() });
        }
        if !seen.insert(a.name.as_str()) {
            return Err(ValidationError::AliasDuplicate { alias: alias() });
        }
        if a.models.is_empty() {
            return Err(ValidationError::AliasNoModels { alias: alias() });
        }
        if a.models.iter().any(|m| m.trim().is_empty()) {
            return Err(ValidationError::AliasBlankModel { alias: alias() });
        }
        // **别名不能指向别名**：指向了，那个名字在请求里是别名、在这里却要当上游的
        // 名称发出去，两种读法只能有一种。列着自己的名字可以 —— 那是某家上游的真名
        if let Some(m) = a
            .models
            .iter()
            .find(|m| **m != a.name && aliases.contains(m))
        {
            return Err(ValidationError::AliasChained {
                alias: alias(),
                model: m.clone(),
            });
        }
        if a.models.iter().all(|m| *m == a.name) {
            return Err(ValidationError::AliasOnlyItself { alias: alias() });
        }
    }
    Ok(())
}

/// 一家上游的一项手写模型规格写得对不对，和整份配置的校验是同一套（控制面保存一项
/// 之前也用它）。`spec` 是 `None` 时只查模型 ID：界面要删掉这一项。**模型在不在这家的
/// 清单里不查**：清单是运行时问来的。
/// 一家上游手动添加的模型（`models`）写得对不对：每一项是一个确切的模型 ID —— 不空、
/// 首尾没有空白、不带通配、不超过 [`crate::MANUAL_MODEL_MAX`] 个字符 —— 而且不重复。
///
/// 配置的校验和控制面设清单的端点用的是同一份：端点先去掉首尾空白再交过来。
pub fn check_manual_models(upstream: &str, models: &[String]) -> Result<(), ValidationError> {
    let named = |model: &str| (upstream.to_string(), model.to_string());
    let mut seen = std::collections::HashSet::new();
    for model in models {
        if model.trim().is_empty() {
            return Err(ValidationError::ManualModelBlank {
                upstream: upstream.to_string(),
            });
        }
        if model.trim() != model {
            let (upstream, model) = named(model);
            return Err(ValidationError::ManualModelPadded { upstream, model });
        }
        if model.chars().count() > crate::MANUAL_MODEL_MAX {
            return Err(ValidationError::ManualModelTooLong {
                upstream: upstream.to_string(),
            });
        }
        // `gpt-*` 写在这里，读的人会以为一批模型都加上了 —— 而它只是一个叫 `gpt-*` 的名字
        if model.contains(['*', '?']) {
            let (upstream, model) = named(model);
            return Err(ValidationError::ManualModelWildcard { upstream, model });
        }
        if !seen.insert(model.as_str()) {
            let (upstream, model) = named(model);
            return Err(ValidationError::ManualModelDuplicate { upstream, model });
        }
    }
    Ok(())
}

pub fn check_model_spec(
    upstream: &str,
    model: &str,
    spec: Option<&crate::ModelSpec>,
) -> Result<(), ValidationError> {
    if model.trim().is_empty() {
        return Err(ValidationError::ModelSpecBlankModel {
            upstream: upstream.to_string(),
        });
    }
    let named = || (upstream.to_string(), model.to_string());
    // 没有通配：`glm-*` 写在这里，读的人会以为一批模型都按它算
    if model.contains(['*', '?']) {
        let (upstream, model) = named();
        return Err(ValidationError::ModelSpecWildcard { upstream, model });
    }
    let Some(spec) = spec else {
        return Ok(());
    };
    if spec.is_empty() {
        let (upstream, model) = named();
        return Err(ValidationError::ModelSpecEmpty { upstream, model });
    }
    if let Some(effort) = &spec.reasoning_effort {
        for (index, level) in effort.supported_levels.iter().enumerate() {
            if effort.supported_levels[..index].contains(level) {
                let (upstream, model) = named();
                return Err(ValidationError::ModelSpecEffortDuplicate {
                    upstream,
                    model,
                    level: level.to_string(),
                });
            }
        }
        if effort
            .default_level
            .is_some_and(|level| !effort.supported_levels.contains(&level))
        {
            let (upstream, model) = named();
            return Err(ValidationError::ModelSpecEffortDefault { upstream, model });
        }
        if spec.reasoning == Some(false) && !effort.supported_levels.is_empty() {
            let (upstream, model) = named();
            return Err(ValidationError::ModelSpecEffortDisabled { upstream, model });
        }
    }
    // 0 不是「不知道」：上下文窗口是 0 的模型什么都装不下，输出上限是 0 的什么都答不出
    for (field, v) in [
        ("context_window", spec.context_window),
        ("max_output_tokens", spec.max_output_tokens),
    ] {
        if v == Some(0) {
            let (upstream, model) = named();
            return Err(ValidationError::ModelSpecZero {
                upstream,
                model,
                field,
            });
        }
    }
    Ok(())
}

/// 最小的 CIDR 形状校验。**真正的匹配逻辑在 tw-gateway::access** ——
/// 这里只是不想让 tw-config 依赖数据面，而「这条写法对不对」是配置层
/// 该回答的问题。
struct CidrLike;

impl std::str::FromStr for CidrLike {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        let (ip, prefix) = s.split_once('/').ok_or(())?;
        let addr: std::net::IpAddr = ip.parse().map_err(|_| ())?;
        let p: u8 = prefix.parse().map_err(|_| ())?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        if p > max { Err(()) } else { Ok(CidrLike) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Client, Listen, Provider};

    fn cfg(clients: Vec<Client>, providers: Vec<Provider>) -> Config {
        Config {
            version: 1,
            listen: Listen {
                control: crate::ControlListen {
                    key: Some("c0ffee00".repeat(8)),
                    remote: None,
                },
                ..Default::default()
            },
            clients,
            providers,
            ..Default::default()
        }
    }
    fn c(name: &str, key: &str) -> Client {
        Client {
            name: name.into(),
            key: key.into(),
            ..Default::default()
        }
    }
    fn p(name: &str, url: &str) -> Provider {
        Provider {
            name: name.into(),
            base_url: url.into(),
            key: Some(crate::Secret::new("sk-x")),
            protocol: None,
            ..Default::default()
        }
    }

    /// 控制面的钥匙：缺了、短了、不是十六进制，都不收。
    #[test]
    fn the_control_key_has_to_be_there_and_be_64_hex_characters() {
        let with = |k: Option<&str>| {
            let mut c = cfg(vec![c("d", "tw-1")], vec![]);
            c.listen.control.key = k.map(str::to_string);
            validate(&c)
        };
        assert!(with(Some(&"ab".repeat(32))).is_ok());
        assert!(with(Some(&"AB".repeat(32))).is_ok(), "大写也是十六进制");
        assert!(matches!(
            with(None),
            Err(ValidationError::ControlKeyMissing)
        ));
        for bad in [
            "",
            "abc",
            &"ab".repeat(31),
            &"zz".repeat(32),
            tw_api::control::KEY_MASK,
        ] {
            assert!(
                matches!(with(Some(bad)), Err(ValidationError::ControlKeyInvalid)),
                "{bad}"
            );
        }
        let m = ValidationError::ControlKeyMissing.msg();
        assert_eq!(m.code, "config.control_key_missing");
        assert!(m.text.contains("twcore control-key --rotate"), "{m:?}");
    }

    #[test]
    fn a_valid_minimal_config_passes() {
        assert!(validate(&cfg(vec![c("d", "tw-1")], vec![p("r", "https://x.com")])).is_ok());
    }

    #[test]
    fn models_added_by_hand_are_exact_ids_written_once() {
        let parse = |models: &str| {
            crate::try_parse(&format!(
                "version: 1\nlisten:\n  control:\n    key: {}\nclients:\n  - name: c\n    key: tw-k\nproviders:\n  - name: relay\n    base_url: https://relay.example.com/v1\n    models: {models}\n",
                "c0".repeat(32)
            ))
        };
        let ok = parse("[gpt-6-luna, \"us.anthropic.claude-fable-5-v1:0\"]").unwrap();
        assert_eq!(
            ok.providers[0].models,
            ["gpt-6-luna", "us.anthropic.claude-fable-5-v1:0"]
        );
        let long = "m".repeat(crate::MANUAL_MODEL_MAX + 1);
        for (models, code) in [
            ("[\"\"]", "config.manual_model_blank"),
            ("[\"  \"]", "config.manual_model_blank"),
            ("[\" gpt-6\"]", "config.manual_model_padded"),
            ("[gpt-*]", "config.manual_model_wildcard"),
            ("[gpt-6, gpt-6]", "config.manual_model_duplicate"),
            (long.as_str(), "config.manual_model_too_long"),
        ] {
            let models = if models.starts_with('[') {
                models.to_string()
            } else {
                format!("[{models}]")
            };
            let m = parse(&models).unwrap_err().msg();
            assert_eq!(m.code, code, "{models}: {m:?}");
            assert_eq!(m.arg("upstream"), "relay", "{m:?}");
        }
        // 正好那么长的可以
        let longest = "m".repeat(crate::MANUAL_MODEL_MAX);
        assert!(parse(&format!("[{longest}]")).is_ok());
        let m = parse("[gpt-6, gpt-6]").unwrap_err().msg();
        assert_eq!(m.arg("model"), "gpt-6");
    }

    #[test]
    fn model_specs_name_one_exact_model_and_set_a_positive_number() {
        let parse = |specs: &str| {
            crate::try_parse(&format!(
                "version: 1\nlisten:\n  control:\n    key: {}\nclients:\n  - name: c\n    key: tw-k\nproviders:\n  - name: relay\n    base_url: https://relay.example.com/v1\n    model_specs:\n{specs}",
                "c0".repeat(32)
            ))
        };
        let ok = parse(
            "      glm-5-air: { context_window: 128000, max_output_tokens: 16384 }\n      \"us.anthropic.claude-fable-5-v1:0\": { max_output_tokens: 32000 }\n      kimi-k3: { reasoning: true, image_input: false }\n",
        )
        .unwrap();
        let specs = &ok.providers[0].model_specs;
        // 只写会不会推理、收不收图也算写了
        assert_eq!(specs["kimi-k3"].reasoning, Some(true));
        assert_eq!(specs["kimi-k3"].image_input, Some(false));
        assert_eq!(specs["glm-5-air"].context_window, Some(128_000));
        assert_eq!(
            specs["us.anthropic.claude-fable-5-v1:0"].max_output_tokens,
            Some(32_000)
        );
        for (specs, code) in [
            (
                "      \"\": { context_window: 1000 }\n",
                "config.model_spec_blank_model",
            ),
            (
                "      glm-*: { context_window: 1000 }\n",
                "config.model_spec_wildcard",
            ),
            ("      glm-5-air: {}\n", "config.model_spec_nothing_set"),
            (
                "      glm-5-air: { context_window: 0 }\n",
                "config.model_spec_zero",
            ),
            (
                "      glm-5-air: { context_window: 1000, max_output_tokens: 0 }\n",
                "config.model_spec_zero",
            ),
        ] {
            let m = parse(specs).unwrap_err().msg();
            assert_eq!(m.code, code, "{specs}: {m:?}");
        }
        let m = parse("      glm-5-air: { max_output_tokens: 0 }\n")
            .unwrap_err()
            .msg();
        assert_eq!(m.arg("field"), "max_output_tokens");
        assert_eq!(m.arg("upstream"), "relay");
        // 字段名写错、写成负数，serde 自己说
        assert!(parse("      glm-5-air: { context: 1000 }\n").is_err());
        assert!(parse("      glm-5-air: { context_window: -1 }\n").is_err());
    }

    #[test]
    fn a_newer_schema_is_refused_before_anything_else_is_judged() {
        // 顺序很重要：来自新版本的配置，我们对它的其他判断都不作数。
        let mut k = cfg(vec![], vec![]); // 同时还缺 provider 和 client
        k.version = 99;
        assert!(matches!(
            validate(&k),
            Err(ValidationError::SchemaTooNew { found: 99, .. })
        ));
    }

    #[test]
    fn duplicate_client_keys_are_refused() {
        // 密钥即身份，两个客户端共用一把等于它们分不开 —— 分开算钱、
        // 分开路由都做不到，而用户会以为配好了。
        let e = validate(&cfg(
            vec![c("a", "tw-same"), c("b", "tw-same")],
            vec![p("r", "https://x.com")],
        ));
        assert!(matches!(e, Err(ValidationError::DuplicateKey(..))));
    }

    #[test]
    fn a_key_written_as_a_mapping_says_what_to_write_instead() {
        let y = "version: 1\nclients:\n  - name: c\n    key: tw-k\nproviders:\n  - name: p\n    base_url: https://api.example.com\n    key:\n      whatever: 1\n";
        let e = crate::try_parse(y).unwrap_err().message.text;
        assert!(e.contains("a string"), "没说该写成什么：{e}");
    }

    #[test]
    fn an_oauth_typo_lets_serde_say_which_field() {
        // **serde 自己的话比我们能补的任何一句都准**
        let y = "version: 1\nclients:\n  - name: c\n    key: tw-k\nproviders:\n  - name: p\n    base_url: https://api.example.com\n    oauth:\n      refresh: r\n      endpoint: https://a/token\n      refresh_befor: 5m\n";
        let e = crate::try_parse(y).unwrap_err().message.text;
        assert!(e.contains("refresh_befor"), "{e}");
        assert!(e.contains("refresh_before"), "没提示正确的拼法：{e}");
    }

    #[test]
    fn an_oauth_missing_a_required_field_says_which_one() {
        let y = "version: 1\nclients:\n  - name: c\n    key: tw-k\nproviders:\n  - name: p\n    base_url: https://api.example.com\n    oauth:\n      endpoint: https://a/token\n";
        let e = crate::try_parse(y).unwrap_err().message.text;
        assert!(e.contains("refresh"), "{e}");
    }

    #[test]
    fn a_credential_problem_names_the_upstream() {
        let mut x = p("r", "https://relay.example");
        x.key = Some(crate::Secret::new("  "));
        let e = validate(&cfg(vec![c("d", "tw-1")], vec![x]))
            .unwrap_err()
            .to_string();
        assert!(e.contains("`r`"), "{e}");
    }

    #[test]
    fn an_upstream_without_any_credential_is_valid() {
        // 本地 Ollama 这类不要密钥。以前要写一个占位值，那是在让配置说谎
        let mut x = p("ollama", "http://127.0.0.1:11434");
        x.key = None;
        assert!(validate(&cfg(vec![c("d", "tw-1")], vec![x])).is_ok());
    }

    #[test]
    fn a_config_with_no_providers_is_valid_because_the_app_must_still_open() {
        // 首次运行生成的就是这种配置。如果它过不了校验，core 起不来，
        // 控制面也起不来，UI 连「你还没配上游」都说不出口。
        assert!(validate(&cfg(vec![c("d", "tw-1")], vec![])).is_ok());
    }

    #[test]
    fn a_config_with_no_clients_is_still_refused() {
        // 没有网关密钥的话任何请求都会被拒 —— 那不是「还没配完」，
        // 是首次运行的生成逻辑出了问题。
        assert!(matches!(
            validate(&cfg(vec![], vec![p("r", "https://x.com")])),
            Err(ValidationError::NoClients)
        ));
    }

    #[test]
    fn a_broken_cidr_in_the_allow_list_is_caught_at_load_time() {
        // 写错一条的后果是它永远不匹配，而表现是「局域网里那台机器连
        // 不上」—— 一条完全看不出原因的故障。
        let mut k = cfg(vec![c("d", "tw-1")], vec![p("r", "https://x.com")]);
        k.listen.gateway.allow_from = vec!["192.168.0.0/99".into()];
        assert!(matches!(validate(&k), Err(ValidationError::BadCidr { .. })));
        k.listen.gateway.allow_from = vec!["192.168.0.0/16".into(), "10.0.0.5".into()];
        assert!(validate(&k).is_ok(), "裸 IP 也该接受");
    }

    #[test]
    fn a_zero_concurrency_limit_is_refused_rather_than_waiting_forever() {
        let mut k = cfg(vec![c("d", "tw-1")], vec![p("r", "https://x.com")]);
        k.clients[0].max_concurrent = Some(0);
        assert!(matches!(
            validate(&k),
            Err(ValidationError::ZeroConcurrency { .. })
        ));
        k.clients[0].max_concurrent = Some(1);
        assert!(validate(&k).is_ok());
    }

    #[test]
    fn an_upstreams_concurrency_limit_is_between_1_and_1000() {
        let with = |n: Option<u32>| {
            let mut prov = p("relay", "https://relay.example");
            prov.max_concurrent = n;
            validate(&cfg(vec![c("a", "tw-a")], vec![prov]))
        };
        assert!(with(None).is_ok(), "不写是不限");
        assert!(with(Some(1)).is_ok());
        assert!(with(Some(crate::MAX_PROVIDER_CONCURRENCY)).is_ok());
        for bad in [0, crate::MAX_PROVIDER_CONCURRENCY + 1] {
            let e = with(Some(bad)).unwrap_err();
            assert_eq!(e.msg().code, "config.provider_concurrency_range", "{e}");
            assert!(e.to_string().contains("relay"), "{e}");
        }
    }

    #[test]
    fn a_minimum_speed_is_1_to_1000_tokens_per_second_over_5_to_120_seconds() {
        let with = |m: Option<(u32, u32)>| {
            let mut prov = p("relay", "https://relay.example");
            prov.min_speed = m.map(|(tokens_per_sec, window_secs)| crate::MinSpeed {
                tokens_per_sec,
                window_secs,
            });
            validate(&cfg(vec![c("a", "tw-a")], vec![prov]))
        };
        assert!(with(None).is_ok(), "不写是不管");
        for ok in [(1, 5), (1000, 120), (15, 20)] {
            assert!(with(Some(ok)).is_ok(), "{ok:?}");
        }
        for (bad, field) in [
            ((0, 20), "tokens_per_sec"),
            ((1001, 20), "tokens_per_sec"),
            ((15, 4), "window_secs"),
            ((15, 121), "window_secs"),
            // 两样都不对：先说速度（一键修复按它删掉整项）
            ((0, 0), "tokens_per_sec"),
        ] {
            let e = with(Some(bad)).unwrap_err();
            let m = e.msg();
            assert_eq!(m.code, "config.min_speed_range", "{e}");
            assert_eq!(m.arg("upstream"), "relay");
            assert_eq!(m.arg("field"), field, "{bad:?}");
            assert!(e.to_string().contains(&format!("min_speed.{field}")), "{e}");
        }
    }

    #[test]
    fn a_minimum_speed_reads_with_a_default_window_and_writes_it_back_explicitly() {
        let prov: crate::Provider = serde_yaml_ng::from_str(
            "name: local\nbase_url: http://127.0.0.1:8000\nmin_speed: { tokens_per_sec: 15 }\n",
        )
        .unwrap();
        assert_eq!(
            prov.min_speed,
            Some(crate::MinSpeed {
                tokens_per_sec: 15,
                window_secs: crate::DEFAULT_MIN_SPEED_WINDOW_SECS
            })
        );
        let out = serde_yaml_ng::to_string(&prov).unwrap();
        assert!(out.contains("window_secs: 20"), "{out}");
        // 拼错的字段照样报出来
        assert!(
            serde_yaml_ng::from_str::<crate::Provider>(
                "name: local\nbase_url: http://x\nmin_speed: { tokens_per_sec: 15, window: 20 }\n",
            )
            .is_err()
        );
    }

    #[test]
    fn an_empty_model_scope_is_refused_and_points_at_disabling_instead() {
        let mut prov = p("relay", "https://relay.example");
        prov.models_only = Some(vec![]);
        let e = validate(&cfg(vec![c("a", "tw-a")], vec![prov])).unwrap_err();
        assert!(matches!(e, ValidationError::EmptyModelsOnly { .. }), "{e}");
        assert!(e.to_string().contains("disabled"), "{e}");
    }

    #[test]
    fn a_base_url_without_a_scheme_is_refused() {
        // 「api.example.com」是最常见的手滑，而它的失败模式是建连时的
        // 一个费解错误。在这里挡住，说清楚。
        assert!(matches!(
            validate(&cfg(vec![c("d", "tw-1")], vec![p("r", "api.example.com")])),
            Err(ValidationError::BadBaseUrl { .. })
        ));
    }

    /// 两种读法对不上的地址不收：反斜杠（URL 库当成路径分隔，人读成主机前的一段）、主机前
    /// 的用户名和密码
    #[test]
    fn a_base_url_that_reads_two_ways_is_refused() {
        for url in [
            "https://evil.example\\@relay.example/v1",
            "https://relay.example\\v1",
        ] {
            let e = validate(&cfg(vec![c("d", "tw-1")], vec![p("r", url)])).unwrap_err();
            assert!(
                matches!(e, ValidationError::BaseUrlBackslash { .. }),
                "{url}: {e}"
            );
            assert_eq!(e.msg().code, "config.base_url_backslash");
        }
        for url in [
            "https://user:pass@relay.example/v1",
            "https://user@relay.example",
            "http://:secret@10.0.0.1:3000",
        ] {
            let e = validate(&cfg(vec![c("d", "tw-1")], vec![p("r", url)])).unwrap_err();
            assert!(
                matches!(e, ValidationError::BaseUrlUserinfo { .. }),
                "{url}: {e}"
            );
            assert!(
                !e.to_string().contains("user:pass") && !e.to_string().contains("secret"),
                "{e}"
            );
        }
        // `@` 在路径里没关系
        assert!(
            validate(&cfg(
                vec![c("d", "tw-1")],
                vec![p("r", "https://relay.example/v1/@team")]
            ))
            .is_ok()
        );
    }

    #[test]
    fn names_that_start_with_two_underscores_are_reserved() {
        // 「全部上游」在配置里叫 `__all__`。一个同名的上游或策略组会让
        // `to: __all__` 指向谁取决于实现顺序
        let e = validate(&cfg(
            vec![c("d", "tw-1")],
            vec![p("__all__", "https://relay.example")],
        ))
        .unwrap_err();
        assert!(matches!(e, ValidationError::ReservedName { .. }), "{e}");
        assert!(e.to_string().contains("__all__"), "{e}");
    }

    /// 手写的配置里一个组把同一家写了几遍：加载时就拒绝。控制面保存时本来就拦着，
    /// 拦不着的是手改的文件 —— 那时候选不去重，故障转移会把同一家再试几遍
    #[test]
    fn a_group_member_written_twice_or_misspelled_is_refused_at_load_time() {
        let text = "version: 1
listen:
  control:
    key: c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00
clients:
  - name: c
    key: tw-k
providers:
  - name: a
    base_url: https://a.example
    key: sk-a
  - name: b
    base_url: https://b.example
    key: sk-b
groups:
  - name: pool
    type: load-balance
    providers: [a, a, a, b]
";
        let m = crate::try_parse(text).unwrap_err().msg();
        assert_eq!(m.code, "engine.group_upstream_twice", "{m:?}");
        assert_eq!((m.arg("group"), m.arg("upstream")), ("pool", "a"));
        // 每家写一次就收下
        let once = text.replace("[a, a, a, b]", "[a, b]");
        assert!(crate::try_parse(&once).is_ok(), "{once}");
        // 写了一个不是上游的名字也拒绝
        let typo = text.replace("[a, a, a, b]", "[a, typo]");
        let m = crate::try_parse(&typo).unwrap_err().msg();
        assert_eq!(m.code, "engine.group_unknown_upstream", "{m:?}");
        assert_eq!((m.arg("group"), m.arg("upstream")), ("pool", "typo"));
    }

    /// 手写的权重：`load-balance` 收 1 到 100，别的类型写了不是 1 的权重、或者超出范围，
    /// 加载时就拒绝
    #[test]
    fn a_weight_is_checked_at_load_time() {
        let text = |kind: &str, b: &str| {
            format!(
                "version: 1
listen:
  control:
    key: c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00
clients:
  - name: c
    key: tw-k
providers:
  - name: a
    base_url: https://a.example
    key: sk-a
  - name: b
    base_url: https://b.example
    key: sk-b
groups:
  - name: pool
    type: {kind}
    providers:
      - a
      - {b}
"
            )
        };
        let ok = crate::try_parse(&text("load-balance", "{ name: b, weight: 7 }")).unwrap();
        assert_eq!(ok.groups[0].weight("b"), 7);
        let code = |kind: &str, b: &str| crate::try_parse(&text(kind, b)).unwrap_err().msg().code;
        assert_eq!(
            code("fallback", "{ name: b, weight: 7 }"),
            "engine.group_weight_not_load_balance"
        );
        assert_eq!(
            code("load-balance", "{ name: b, weight: 0 }"),
            "engine.group_weight_out_of_range"
        );
        assert_eq!(
            code("load-balance", "{ name: b, weight: 101 }"),
            "engine.group_weight_out_of_range"
        );
        // 拼错的字段照常说是哪一个
        let m = crate::try_parse(&text("load-balance", "{ name: b, wieght: 7 }"))
            .unwrap_err()
            .msg();
        assert_eq!(m.code, "config.unknown_field", "{m:?}");
        assert_eq!(m.arg("field"), "groups[0].providers[1].wieght", "{m:?}");
    }

    /// `balance_by` 写在不是负载均衡的组上：加载时就拒绝，它在那里什么都不做。写在负载
    /// 均衡组上的照收，写回时原样；默认的不写进去
    #[test]
    fn balance_by_belongs_to_load_balance_groups_and_round_trips() {
        let text = "version: 1
listen:
  control:
    key: c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00
clients:
  - name: c
    key: tw-k
providers:
  - name: a
    base_url: https://a.example
    key: sk-a
  - name: b
    base_url: https://b.example
    key: sk-b
groups:
  - name: pool
    type: load-balance
    providers: [a, b]
    balance_by: latency-health
";
        let cfg = crate::try_parse(text).unwrap();
        assert_eq!(
            cfg.groups[0].balance_by,
            tw_engine::BalanceBy::LatencyHealth
        );
        let back = serde_yaml_ng::to_string(&cfg.groups).unwrap();
        assert!(back.contains("balance_by: latency-health"), "{back}");

        let fallback = text.replace("type: load-balance", "type: fallback");
        let m = crate::try_parse(&fallback).unwrap_err().msg();
        assert_eq!(m.code, "engine.group_balance_not_load_balance", "{m:?}");
        assert_eq!(
            (m.arg("group"), m.arg("balance_by")),
            ("pool", "latency-health")
        );
        // 写明默认值的照收：它本来就什么都不做
        let weights = fallback.replace("latency-health", "weights");
        assert!(crate::try_parse(&weights).is_ok(), "{weights}");

        let plain = text.replace("    balance_by: latency-health\n", "");
        let cfg = crate::try_parse(&plain).unwrap();
        let back = serde_yaml_ng::to_string(&cfg.groups).unwrap();
        assert!(!back.contains("balance_by"), "{back}");
    }

    #[test]
    fn error_messages_say_what_to_do_next() {
        // 错误信息是降低使用难度最有效的杠杆。判据不是「说清
        // 哪里错了」，是「说清接下来做什么」。
        let e = validate(&cfg(vec![c("d", "tw-1")], vec![p("r", "api.example.com")])).unwrap_err();
        assert!(e.to_string().contains("http"), "{e}");
    }

    fn with_rules(redact: &[(&str, &str)], tools: &[(&str, &str)]) -> Config {
        let mut x = cfg(vec![c("default", "tw-a")], vec![]);
        x.security.redact.custom = redact
            .iter()
            .map(|(n, pat)| crate::CustomRedactRule {
                name: n.to_string(),
                pattern: pat.to_string(),
                matching: crate::ContentMatch::Regex,
                case_sensitive: true,
                label: None,
                action: Default::default(),
                disabled: false,
            })
            .collect();
        x.security.inspect_tools.custom = tools
            .iter()
            .map(|(n, pat)| crate::CustomToolRule {
                name: n.to_string(),
                pattern: pat.to_string(),
                action: crate::ToolAction::Cut,
                disabled: false,
            })
            .collect();
        x
    }

    #[test]
    fn custom_rules_that_compile_are_accepted() {
        let x = with_rules(
            &[("公司令牌", r"corp_[A-Za-z0-9]{32}")],
            &[("删除集群资源", r"kubectl\s+delete")],
        );
        assert!(validate(&x).is_ok(), "{:?}", validate(&x));
    }

    #[test]
    fn a_broken_pattern_is_refused_and_named() {
        // 一条静默失效的安全规则比没有更糟：用户以为它在
        let e = validate(&with_rules(&[("写坏了", "(")], &[])).unwrap_err();
        let m = e.to_string();
        assert!(m.contains("写坏了"), "{m}");
        assert!(
            matches!(
                e,
                ValidationError::Security(crate::PolicyError::BadPattern { .. })
            ),
            "{e:?}"
        );
        assert!(validate(&with_rules(&[], &[("空的", "")])).is_err());
    }

    #[test]
    fn a_rule_name_is_required_and_unique_within_its_line_of_defence() {
        assert!(matches!(
            validate(&with_rules(&[(" ", "x")], &[])),
            Err(ValidationError::Security(
                crate::PolicyError::EmptyName { .. }
            ))
        ));
        assert!(matches!(
            validate(&with_rules(&[("同名", "a"), ("同名", "b")], &[])),
            Err(ValidationError::Security(
                crate::PolicyError::DuplicateName { .. }
            ))
        ));
        // 两项防护各管各的名字
        assert!(validate(&with_rules(&[("同名", "a")], &[("同名", "b")])).is_ok());
    }

    #[test]
    fn content_rules_are_checked_like_the_others_and_a_keyword_is_not_a_regex() {
        let mut x = with_rules(&[], &[]);
        let rule = |name: &str, pattern: &str, matching| crate::CustomContentRule {
            name: name.into(),
            pattern: pattern.into(),
            scope: tw_guard::policy::request_only(),
            matching,
            case_sensitive: false,
            action: crate::ContentAction::Block,
            replacement: tw_guard::policy::DEFAULT_REPLACEMENT.into(),
            disabled: false,
        };
        // 子串里的括号不是正则
        x.security.content.custom = vec![rule("括号", "f(", crate::ContentMatch::Contains)];
        assert!(validate(&x).is_ok(), "{:?}", validate(&x));
        x.security.content.custom = vec![rule("括号", "f(", crate::ContentMatch::Regex)];
        assert!(matches!(
            validate(&x),
            Err(ValidationError::Security(crate::PolicyError::BadPattern {
                guard: tw_guard::policy::Guard::Content,
                ..
            }))
        ));
        x.security.content.custom = vec![
            rule("同名", "a", crate::ContentMatch::Contains),
            rule("同名", "b", crate::ContentMatch::Contains),
        ];
        assert!(matches!(
            validate(&x),
            Err(ValidationError::Security(
                crate::PolicyError::DuplicateName { .. }
            ))
        ));
        // 码位写错了说出是哪一项
        x.security.content.custom = vec![rule(
            "码位",
            "U+200D-U+200B",
            crate::ContentMatch::Codepoints,
        )];
        let e = validate(&x).unwrap_err();
        assert_eq!(e.msg().code, "config.rule_codepoints_bad");
        assert!(e.to_string().contains("U+200D"), "{e}");
    }

    /// 停用时长写成 0 等于没有停用，上限比起点还小等于翻倍从一开始就封顶 ——
    /// 都是写错了，说出是哪一项
    #[test]
    fn failover_numbers_have_to_be_in_range() {
        let base = with_rules(&[], &[]);
        assert!(validate(&base).is_ok());
        type Bend = fn(&mut crate::Failover);
        let cases: [(&str, Bend); 6] = [
            ("failures_to_pause", |f| f.failures_to_pause = 0),
            ("pause_secs", |f| f.pause_secs = 0),
            ("max_pause_secs", |f| {
                f.pause_secs = 120;
                f.max_pause_secs = 60;
            }),
            ("idle_timeout_secs", |f| {
                f.idle_timeout_secs = crate::MIN_IDLE_TIMEOUT_SECS - 1
            }),
            ("idle_timeout_secs", |f| {
                f.idle_timeout_secs = crate::MAX_IDLE_TIMEOUT_SECS + 1
            }),
            ("wait_secs", |f| f.wait_secs = crate::MAX_WAIT_SECS + 1),
        ];
        for (want, bend) in cases {
            let mut x = base.clone();
            bend(&mut x.failover);
            match validate(&x) {
                Err(ValidationError::FailoverRange { field, .. }) => assert_eq!(field, want),
                other => panic!("{want} 该被拒，实际 {other:?}"),
            }
        }
        // 等待写 0 是不等，不是写错；上限本身也收
        for secs in [0, crate::MAX_WAIT_SECS] {
            let mut x = base.clone();
            x.failover.wait_secs = secs;
            assert!(validate(&x).is_ok(), "{secs}");
        }
        // 无响应超时的两头都收
        for secs in [crate::MIN_IDLE_TIMEOUT_SECS, crate::MAX_IDLE_TIMEOUT_SECS] {
            let mut x = base.clone();
            x.failover.idle_timeout_secs = secs;
            assert!(validate(&x).is_ok(), "{secs}");
        }
    }

    /// 别名表：名字一个一个、不带通配、不撞内置前缀，每个别名列着别的名称，
    /// 不指向别的别名。
    #[test]
    fn aliases_are_checked_one_rule_at_a_time() {
        let with = |yaml: &str| {
            let mut x = cfg(vec![c("d", "tw-1")], vec![]);
            x.aliases = serde_yaml_ng::from_str(yaml).unwrap();
            validate(&x)
        };
        let ok = "deepseek-v4.1: DeepSeek-v4.1-flash\nclaude-sonnet-5: [claude-sonnet-5, us.anthropic.claude-sonnet-5-v1:0]\n";
        assert!(with(ok).is_ok(), "{:?}", with(ok));
        let code = |yaml: &str| with(yaml).unwrap_err().msg().code;
        assert_eq!(code("'': x\n"), "config.alias_empty_name");
        assert_eq!(code("'claude-*': x\n"), "config.alias_wildcard");
        assert_eq!(code("gpt-?: x\n"), "config.alias_wildcard");
        assert_eq!(code("__x: y\n"), "config.alias_reserved");
        assert_eq!(code("x: []\n"), "config.alias_no_models");
        assert_eq!(code("x:\n"), "config.alias_no_models");
        assert_eq!(code("x: [a, '']\n"), "config.alias_blank_model");
        assert_eq!(code("x: [a, y]\ny: b\n"), "config.alias_chained");
        assert_eq!(code("x: x\n"), "config.alias_only_itself");
        let e = with("x: [a, y]\ny: b\n").unwrap_err();
        assert!(e.to_string().contains("`y`"), "{e}");
        // 重名：YAML 读得进来的话（界面交来的、或者解析器不拦）也要拒
        let mut x = cfg(vec![c("d", "tw-1")], vec![]);
        x.aliases = crate::Aliases(vec![
            crate::Alias {
                name: "x".into(),
                models: vec!["a".into()],
                hide_originals: false,
            },
            crate::Alias {
                name: "x".into(),
                models: vec!["b".into()],
                hide_originals: false,
            },
        ]);
        assert_eq!(
            validate(&x).unwrap_err().msg().code,
            "config.alias_duplicate"
        );
        // 文件里写了两遍同一个别名
        let text = "version: 1\nlisten:\n  control:\n    key: c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00\nclients:\n  - name: c\n    key: tw-k\naliases:\n  x: a\n  x: b\n";
        assert!(crate::try_parse(text).is_err());
    }

    /// 按 id 写到的内置规则得真的存在：写错的 id 和写错的字段名一样拒绝，
    /// 说出是哪一项下的哪个 id。
    #[test]
    fn a_builtin_rule_id_that_does_not_exist_is_refused_and_named() {
        let mut x = with_rules(&[], &[]);
        x.security.redact.disable = vec!["jwt".into()];
        x.security.inspect_tools.actions = [("rm-rf-root".to_string(), crate::ToolAction::Record)]
            .into_iter()
            .collect();
        assert!(validate(&x).is_ok(), "{:?}", validate(&x));

        let mut typo = x.clone();
        typo.security.redact.enable = vec!["jwtt".into()];
        let e = validate(&typo).unwrap_err();
        assert!(
            matches!(
                e,
                ValidationError::Security(crate::PolicyError::UnknownRule {
                    guard: tw_guard::policy::Guard::Redact,
                    ..
                })
            ),
            "{e:?}"
        );
        assert!(e.to_string().contains("jwtt"), "{e}");

        for tools in [
            crate::ToolPolicy {
                disable: vec!["rm-rf-rooot".into()],
                ..Default::default()
            },
            crate::ToolPolicy {
                actions: [("没有这条".to_string(), crate::ToolAction::Cut)]
                    .into_iter()
                    .collect(),
                ..Default::default()
            },
        ] {
            let mut bad = x.clone();
            bad.security.inspect_tools = tools;
            assert!(
                matches!(
                    validate(&bad),
                    Err(ValidationError::Security(crate::PolicyError::UnknownRule {
                        guard: tw_guard::policy::Guard::InspectTools,
                        ..
                    }))
                ),
                "{:?}",
                validate(&bad)
            );
        }
    }

    /// 用量上限：每一条恰好一种量、大于 0、费用至少一分、`cache_reads` 只给 token、不重复；
    /// 天、周、月的上限要请求记录留够那一期。
    #[test]
    fn key_limits_are_checked_one_entry_at_a_time() {
        let with = |limits: &str, row_days: u64| {
            let mut key = c("k", "tw-1");
            key.limits = serde_yaml_ng::from_str(limits).unwrap();
            let mut cfg = cfg(vec![key], vec![]);
            cfg.retention.row_days = row_days;
            validate(&cfg).map_err(|e| e.msg())
        };
        let code = |limits: &str| with(limits, 90).unwrap_err().code;
        assert!(
            with(
                "[{per: minute, requests: 30}, {per: day, cost: 5.5}, \
                 {per: day, tokens: 100000}, {per: day, tokens: 900000, cache_reads: true}, \
                 {per: month, cost: 100}]",
                90
            )
            .is_ok(),
            "缓存读算不算进去不一样，就是两条"
        );
        assert_eq!(code("[{per: day}]"), "config.key_limit_empty");
        let m = with("[{per: day, requests: 3, cost: 1}]", 90).unwrap_err();
        assert_eq!(m.code, "config.key_limit_two_measures");
        assert_eq!(m.arg("measures"), "requests and cost");
        for bad in [
            "[{per: day, requests: 0}]",
            "[{per: day, tokens: -5}]",
            "[{per: day, cost: 0}]",
            "[{per: day, cost: -1.5}]",
            "[{per: day, cost: .nan}]",
            "[{per: day, cost: .inf}]",
        ] {
            assert_eq!(code(bad), "config.key_limit_not_positive", "{bad}");
        }
        let m = with("[{per: hour, cost: -1.5}]", 90).unwrap_err();
        assert_eq!(
            (m.arg("per"), m.arg("measure"), m.arg("value")),
            ("hour", "cost", "-1.5")
        );
        assert_eq!(
            code("[{per: day, requests: 3, cache_reads: true}]"),
            "config.key_limit_cache_reads"
        );
        assert_eq!(
            code("[{per: day, cost: 3}, {per: day, cost: 5}]"),
            "config.key_limit_duplicate"
        );
        assert_eq!(
            code(
                "[{per: week, tokens: 3, cache_reads: true}, {per: week, tokens: 5, cache_reads: true}]"
            ),
            "config.key_limit_duplicate"
        );
        // 天、周、月的用量在重启之后从记录里加回来：记录要留够那一期 —— 月 31 天、周 7 天、
        // 天 1 天。分钟、小时从空的开始，不看
        for (per, need) in [("month", 31), ("week", 7), ("day", 1)] {
            let limits = format!("[{{per: {per}, requests: 3}}]");
            let m = with(&limits, need - 1).unwrap_err();
            assert_eq!(m.code, "config.key_limit_retention", "{per}");
            assert_eq!(
                (m.arg("per"), m.arg("days"), m.arg("min")),
                (
                    per,
                    (need - 1).to_string().as_str(),
                    need.to_string().as_str()
                )
            );
            assert!(with(&limits, need).is_ok(), "{per}");
        }
        assert!(with("[{per: hour, requests: 3}, {per: minute, cost: 1}]", 0).is_ok());
        // 费用不到一分：换成微分是 0，或者小到没有意义
        for bad in [
            "[{per: day, cost: 0.009}]",
            "[{per: hour, cost: 0.0000001}]",
        ] {
            let m = with(bad, 90).unwrap_err();
            assert_eq!(m.code, "config.key_limit_cost_too_small", "{bad}");
        }
        let m = with("[{per: day, cost: 0.005}]", 90).unwrap_err();
        assert_eq!(
            (m.arg("key"), m.arg("per"), m.arg("value")),
            ("k", "day", "0.005")
        );
        assert!(with("[{per: day, cost: 0.01}]", 90).is_ok());
        // every：分钟 1 到 60、小时 1 到 24；天、周、月不能写
        assert!(
            with(
                "[{per: minute, every: 60, requests: 3}, {per: hour, every: 24, requests: 3}, \
                 {per: hour, every: 5, cost: 1}, {per: hour, cost: 1}]",
                90
            )
            .is_ok(),
            "每 5 小时和每小时是两条"
        );
        for bad in [
            "[{per: minute, every: 0, requests: 3}]",
            "[{per: minute, every: 61, requests: 3}]",
            "[{per: hour, every: 25, requests: 3}]",
        ] {
            assert_eq!(code(bad), "config.key_limit_every", "{bad}");
        }
        let m = with("[{per: minute, every: 90, requests: 3}]", 90).unwrap_err();
        assert_eq!(
            (m.arg("key"), m.arg("per"), m.arg("every"), m.arg("max")),
            ("k", "minute", "90", "60")
        );
        for per in ["day", "week", "month"] {
            let m = with(&format!("[{{per: {per}, every: 1, requests: 3}}]"), 90).unwrap_err();
            assert_eq!(m.code, "config.key_limit_every_calendar", "{per}");
            assert_eq!(m.arg("per"), per);
        }
        assert_eq!(
            code("[{per: hour, every: 5, cost: 3}, {per: hour, every: 5, cost: 5}]"),
            "config.key_limit_duplicate"
        );
        assert_eq!(
            code("[{per: hour, every: 1, cost: 3}, {per: hour, cost: 5}]"),
            "config.key_limit_duplicate",
            "写明的 1 和不写是同一条"
        );
    }

    /// 上游的用量上限：和密钥的同一套规则，报的是上游自己的码
    #[test]
    fn upstream_limits_follow_the_key_rules_with_their_own_codes() {
        let with = |limits: &str, row_days: u64| {
            let mut up = p("u", "https://api.example.com");
            up.limits = serde_yaml_ng::from_str(limits).unwrap();
            let mut cfg = cfg(vec![c("k", "tw-1")], vec![up]);
            cfg.retention.row_days = row_days;
            validate(&cfg).map_err(|e| e.msg())
        };
        let code = |limits: &str| with(limits, 90).unwrap_err().code;
        assert!(
            with(
                "[{per: hour, every: 5, requests: 300}, {per: minute, tokens: 100000}, \
                 {per: day, tokens: 900000, cache_reads: true}, {per: month, cost: 100}]",
                90
            )
            .is_ok()
        );
        for (bad, want) in [
            ("[{per: day}]", "config.upstream_limit_empty"),
            (
                "[{per: day, requests: 3, cost: 1}]",
                "config.upstream_limit_two_measures",
            ),
            (
                "[{per: day, requests: 0}]",
                "config.upstream_limit_not_positive",
            ),
            (
                "[{per: day, cost: .nan}]",
                "config.upstream_limit_not_positive",
            ),
            (
                "[{per: day, cost: 0.005}]",
                "config.upstream_limit_cost_too_small",
            ),
            (
                "[{per: day, requests: 3, cache_reads: true}]",
                "config.upstream_limit_cache_reads",
            ),
            (
                "[{per: day, cost: 3}, {per: day, cost: 5}]",
                "config.upstream_limit_duplicate",
            ),
            (
                "[{per: minute, every: 61, requests: 3}]",
                "config.upstream_limit_every",
            ),
            (
                "[{per: hour, every: 0, requests: 3}]",
                "config.upstream_limit_every",
            ),
            (
                "[{per: month, every: 2, requests: 3}]",
                "config.upstream_limit_every_calendar",
            ),
        ] {
            assert_eq!(code(bad), want, "{bad}");
        }
        let m = with("[{per: hour, every: 30, tokens: 5}]", 90).unwrap_err();
        assert_eq!(
            (
                m.arg("upstream"),
                m.arg("per"),
                m.arg("every"),
                m.arg("max")
            ),
            ("u", "hour", "30", "24")
        );
        // 天、周、月要请求记录留够那一期：重启之后从记录里加回来
        let m = with("[{per: week, requests: 3}]", 6).unwrap_err();
        assert_eq!(m.code, "config.upstream_limit_retention");
        assert_eq!((m.arg("days"), m.arg("min")), ("6", "7"));
        assert!(with("[{per: hour, requests: 3}]", 0).is_ok());
    }

    #[test]
    fn a_key_without_limits_writes_nothing_back() {
        let out = serde_yaml_ng::to_string(&c("k", "tw-1")).unwrap();
        assert!(!out.contains("limits"), "{out}");
    }
}

#[cfg(test)]
mod msg_codes {
    use super::*;
    use crate::edit::EditError;
    use crate::store::StoreError;
    use crate::{CredentialError, PolicyError};
    use tw_guard::policy::Guard;

    /// 码非空、带层名、英文就是 `Display`、同一个枚举里不重复。
    fn check(prefix: &str, all: &[(Msg, String)]) {
        let mut seen = std::collections::HashSet::new();
        for (m, display) in all {
            assert!(m.code.starts_with(prefix), "{m:?}");
            assert!(!m.text.is_empty(), "{m:?}");
            assert_eq!(&m.text, display, "{m:?}");
            assert!(seen.insert(m.code.clone()), "码重复了：{}", m.code);
        }
    }

    #[test]
    fn every_credential_error_has_its_own_code() {
        use CredentialError::*;
        let all = [
            EmptyKey,
            KeyAndOauth,
            EmptyOauth,
            ClaudeSubscription,
            GoogleSubscription,
            ChatgptWithoutLogin,
            ChatgptClientIdentity,
            IdentityHeader("h".into()),
            TooManyHeaders,
            BadHeaderName("h".into()),
            ReservedHeader("h".into()),
            DuplicateHeader("h".into()),
            BadHeaderValue("h".into()),
            UnknownPlaceholder {
                name: "h".into(),
                placeholder: "{{x}}".into(),
            },
            TokenWithoutOauth("h".into()),
            KeyAndAuthHeader("h".into()),
            OauthAndAuthHeader("h".into()),
            NoToken,
        ];
        check(
            "config.credential.",
            &all.iter()
                .map(|e| (e.msg(), e.to_string()))
                .collect::<Vec<_>>(),
        );
        // `${ENV}` 展开不了的那几种自己有码，凭据里的 `Env` 原样用它们
        let env = [
            crate::SecretResolveError::MissingEnv("X".into()),
            crate::SecretResolveError::Unterminated { pos: 3 },
            crate::SecretResolveError::EmptyName,
        ];
        check(
            "config.secret.",
            &env.iter()
                .map(|e| (CredentialError::Env(e.clone()).msg(), e.to_string()))
                .collect::<Vec<_>>(),
        );
    }

    #[test]
    fn every_store_and_edit_error_has_its_own_code() {
        let path = std::path::PathBuf::from("/x/config.yaml");
        let store = [
            StoreError::Io {
                path: path.clone(),
                source: std::io::Error::other("denied"),
            },
            StoreError::Missing { path },
            StoreError::Conflict {
                expected: "a".into(),
                current: "b".into(),
            },
        ];
        check(
            "config.store.",
            &store
                .iter()
                .map(|e| (e.msg(), e.to_string()))
                .collect::<Vec<_>>(),
        );
        let edit = [
            EditError::NameTaken {
                what: "proxy",
                name: "hk".into(),
            },
            EditError::NotFound {
                what: "proxy",
                name: "hk".into(),
            },
            EditError::Parse("x".into()),
            EditError::Multiline,
            EditError::Nameless { what: "proxy" },
            EditError::Unwritable("x".into()),
            EditError::SelfCheck("x".into()),
        ];
        check(
            "config.edit.",
            &edit
                .iter()
                .map(|e| (e.msg(), e.to_string()))
                .collect::<Vec<_>>(),
        );
        // 包着的那一层直接用它自己的码
        let e = EditError::Yaml(tw_yaml::PatchError::NotScalar("a".into()));
        assert_eq!(e.msg().code, "yaml.not_scalar");
    }

    #[test]
    fn every_validation_error_has_its_own_code() {
        use ValidationError::*;
        let all = [
            SchemaTooNew {
                found: 9,
                supported: 1,
            },
            NoClients,
            DuplicateProvider("a".into()),
            DuplicateClient("k".into()),
            DuplicateKey("k".into(), "j".into()),
            MissingDefaultKey("k".into()),
            DisabledDefaultKey("k".into()),
            DuplicateClientKey("k".into(), "j".into(), "codex".into()),
            BadBaseUrl {
                name: "a".into(),
                url: "ftp://x".into(),
            },
            BaseUrlBackslash {
                name: "a".into(),
                url: "https://a\\@b".into(),
            },
            BaseUrlUserinfo { name: "a".into() },
            BadCustomBalance {
                name: "a".into(),
                detail: "bad".into(),
            },
            ManagedExtraBodyField {
                name: "a".into(),
                field: "stream".into(),
            },
            EmptyKey { name: "k".into() },
            ZeroConcurrency { name: "k".into() },
            ProviderConcurrency {
                name: "a".into(),
                value: 0,
            },
            MinSpeedRange {
                name: "a".into(),
                field: "window_secs",
                value: 1,
                min: 5,
                max: 120,
            },
            NameCollision("a".into()),
            BadCidr { entry: "x".into() },
            UnknownPriceSheet {
                provider: "a".into(),
                sheet: "s".into(),
            },
            EmptyModelsOnly { name: "a".into() },
            BlankModelsOnly { name: "a".into() },
            ReservedName {
                what: "upstream",
                name: "__a".into(),
            },
            Security(PolicyError::EmptyName {
                guard: Guard::Redact,
            }),
            Security(PolicyError::DuplicateName {
                guard: Guard::Redact,
                name: "r".into(),
            }),
            Security(PolicyError::EmptyPattern {
                guard: Guard::Redact,
                name: "r".into(),
            }),
            Security(PolicyError::BadPattern {
                guard: Guard::Redact,
                name: "r".into(),
                detail: "unclosed group".into(),
            }),
            Security(PolicyError::BadCodepoints {
                name: "r".into(),
                reason: tw_guard::content::CodepointError::Empty,
            }),
            Security(PolicyError::BadLabel {
                name: "r".into(),
                label: "x".into(),
            }),
            Security(PolicyError::UnknownRule {
                guard: Guard::Redact,
                id: "x".into(),
            }),
            AliasEmptyName,
            AliasWildcard { alias: "a".into() },
            AliasReserved { alias: "a".into() },
            AliasDuplicate { alias: "a".into() },
            AliasNoModels { alias: "a".into() },
            AliasBlankModel { alias: "a".into() },
            AliasChained {
                alias: "a".into(),
                model: "b".into(),
            },
            AliasOnlyItself { alias: "a".into() },
            ModelSpecBlankModel {
                upstream: "a".into(),
            },
            ModelSpecWildcard {
                upstream: "a".into(),
                model: "m*".into(),
            },
            ModelSpecEmpty {
                upstream: "a".into(),
                model: "m".into(),
            },
            ModelSpecZero {
                upstream: "a".into(),
                model: "m".into(),
                field: "context_window",
            },
            KeyLimitEmpty { key: "k".into() },
            KeyLimitTwoMeasures {
                key: "k".into(),
                measures: "requests and cost".into(),
            },
            KeyLimitNotPositive {
                key: "k".into(),
                per: "day",
                measure: "cost",
                value: "0".into(),
            },
            KeyLimitDuplicate {
                key: "k".into(),
                per: "day",
                measure: "cost",
            },
            KeyLimitCacheReads {
                key: "k".into(),
                measure: "cost",
            },
            KeyLimitCostTooSmall {
                key: "k".into(),
                per: "day",
                value: "0.005".into(),
            },
            KeyLimitRetention {
                key: "k".into(),
                per: "month",
                days: 30,
                min: 31,
            },
            KeyLimitEvery {
                key: "k".into(),
                per: "minute",
                every: 90,
                max: 60,
            },
            KeyLimitEveryCalendar {
                key: "k".into(),
                per: "day",
            },
            UpstreamLimitEmpty {
                upstream: "u".into(),
            },
            UpstreamLimitTwoMeasures {
                upstream: "u".into(),
                measures: "requests and cost".into(),
            },
            UpstreamLimitNotPositive {
                upstream: "u".into(),
                per: "day",
                measure: "cost",
                value: "0".into(),
            },
            UpstreamLimitDuplicate {
                upstream: "u".into(),
                per: "day",
                measure: "cost",
            },
            UpstreamLimitCacheReads {
                upstream: "u".into(),
                measure: "cost",
            },
            UpstreamLimitCostTooSmall {
                upstream: "u".into(),
                per: "day",
                value: "0.005".into(),
            },
            UpstreamLimitRetention {
                upstream: "u".into(),
                per: "month",
                days: 30,
                min: 31,
            },
            UpstreamLimitEvery {
                upstream: "u".into(),
                per: "hour",
                every: 0,
                max: 24,
            },
            UpstreamLimitEveryCalendar {
                upstream: "u".into(),
                per: "week",
            },
        ];
        check(
            "config.",
            &all.iter()
                .map(|e| (e.msg(), e.to_string()))
                .collect::<Vec<_>>(),
        );
        // 包着的那几层：码是里面那一句的，不是一个套话
        assert_eq!(
            Routing(tw_engine::RouteError::EmptyGroup("g".into()))
                .msg()
                .code,
            "engine.empty_group"
        );
        assert_eq!(
            Pricing(tw_pricing::SheetError::EmptyName).msg().code,
            "pricing.sheet.empty_name"
        );
        // 凭据那一条多带一个上游名，英文前面也补上
        let e = Credential {
            name: "官方".into(),
            source: CredentialError::EmptyKey,
        };
        let m = e.msg();
        assert_eq!(m.code, "config.credential.empty_key");
        assert_eq!(m.arg("upstream"), "官方");
        assert_eq!(m.text, e.to_string());
        assert!(m.text.contains("官方"), "{m:?}");
    }

    /// 规则的时间窗口写错了，配置读不进来，而且那句话说的是哪条规则、哪个值
    #[test]
    fn a_rule_with_a_malformed_time_window_is_refused_at_load_with_rule_and_value() {
        let text = "version: 1\nlisten:\n  control:\n    key: c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00\nclients:\n  - name: c\n    key: tw-k\nproviders:\n  - name: a\n    base_url: https://x\n    key: k\nroutes:\n  - name: default\n    rules:\n      - name: 白天\n        when: { time: ['mon-fri 09:00-18:00', '9-5'] }\n        to: a\n      - name: 其余\n        to: a\n";
        let m = crate::try_parse(text).unwrap_err().msg();
        assert_eq!(m.code, "engine.rule_time_syntax", "{m:?}");
        assert_eq!((m.arg("rule"), m.arg("value")), ("白天", "9-5"));
        // 写对了就读得进来，而且原样保留
        let ok = crate::try_parse(&text.replace("'9-5'", "'sat,sun 00:00-24:00'")).unwrap();
        let w = &ok.routes[0].rules[0].when;
        assert_eq!(
            w.time.as_ref().map(|t| t.iter().collect::<Vec<_>>()),
            Some(vec!["mon-fri 09:00-18:00", "sat,sun 00:00-24:00"])
        );
    }

    #[test]
    fn a_rejected_config_says_which_stage_and_line_around_serdes_words() {
        // 语法错：serde 的原话翻不了，外面那一层（哪一关、第几行）带码
        let r =
            crate::try_parse("version: 1\nclients:\n  - name: \"c\n    key: tw-k\n").unwrap_err();
        let m = r.msg();
        assert_eq!(m.code, "config.rejected_at", "{m:?}");
        assert_eq!(m.arg("stage"), "syntax");
        assert!(
            !m.arg("line").is_empty() && !m.arg("detail").is_empty(),
            "{m:?}"
        );
        // 语义错：直接就是那一句
        let r = crate::try_parse("version: 1\n").unwrap_err();
        assert_eq!(r.msg().code, "config.no_clients");
    }
}
