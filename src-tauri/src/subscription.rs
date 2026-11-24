use crate::models::{MatchType, RuleTarget, SubscriptionSource, SubscriptionUsage, TargetKind};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use serde_json::Value as JsonValue;
use serde_yaml::{Mapping, Value};
use std::collections::{HashMap, HashSet};
use url::Url;

const MAX_IMPORTED_RULES: usize = 20_000;

#[derive(Debug, Clone)]
pub struct ParsedProxy {
    pub name: String,
    pub protocol: String,
    pub server: String,
    pub port: u16,
    pub proxy: Value,
}

impl ParsedProxy {
    pub fn fingerprint(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.protocol, self.server, self.port, self.name
        )
    }
}

#[derive(Debug, Clone)]
pub struct ParsedSubscription {
    pub resources: std::collections::BTreeMap<String, crate::rule_resources::Resource>,
    pub proxies: Vec<ParsedProxy>,
    pub rules: Vec<ParsedSubscriptionRule>,
    pub mapped_default_rules: usize,
    pub skipped_unsupported: usize,
    pub skipped_catch_all: usize,
    pub duplicate_rules: usize,
    pub diagnostics: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedSubscriptionRule {
    pub match_type: MatchType,
    pub value: String,
    pub target: RuleTarget,
    pub no_resolve: bool,
}

pub const USER_AGENT: &str = "clash.meta/1.19.33";

pub struct FetchedSubscription {
    pub content: String,
    pub host: String,
    pub usage: Option<SubscriptionUsage>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub not_modified: bool,
}

// Reading is shared by node refresh and rule import. Only the caller that
// actually refreshes nodes may persist a subscription update error.
pub async fn read_subscription_bundle(
    source: &SubscriptionSource,
    data_dir: &std::path::Path,
    proxy_port: Option<u16>,
) -> Result<(ParsedSubscription, Option<SubscriptionUsage>)> {
    let (content, usage) = if let Some(content) = source.content.clone() {
        (content, source.usage.clone())
    } else if let Some(url) = source.url.as_deref() {
        let fetched = fetch_subscription(url, proxy_port)
            .await
            .map_err(|error| anyhow!("下载订阅失败：{error}"))?;
        (fetched.content, fetched.usage)
    } else {
        bail!("订阅没有可用的下载地址");
    };
    let parsed =
        crate::rule_resources::resolve(&content, &source.id, data_dir, proxy_port, true).await?;
    Ok((parsed, usage))
}

pub async fn fetch_subscription(url: &str, proxy_port: Option<u16>) -> Result<FetchedSubscription> {
    fetch_subscription_conditional(url, None, None, proxy_port).await
}

pub async fn fetch_subscription_conditional(
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
    proxy_port: Option<u16>,
) -> Result<FetchedSubscription> {
    fetch_subscription_progress(url, etag, last_modified, proxy_port, None).await
}
pub async fn fetch_subscription_progress(
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
    proxy_port: Option<u16>,
    job: Option<&crate::operations::Operation>,
) -> Result<FetchedSubscription> {
    let parsed = Url::parse(url).context("订阅链接格式不正确")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        bail!("订阅链接必须是 http 或 https");
    }
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(35));
    if let Some(port) = proxy_port {
        builder = builder.proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))?);
    }
    let client = builder.build()?;
    let mut request = client.get(parsed.as_str()).header("Accept", "*/*");
    if let Some(etag) = etag {
        request = request.header("If-None-Match", etag);
    }
    if let Some(modified) = last_modified {
        request = request.header("If-Modified-Since", modified);
    }
    let mut response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            anyhow!("订阅下载超时，请检查网络或稍后重试")
        } else if error.is_connect() {
            anyhow!("无法连接订阅服务器，请检查链接或网络")
        } else {
            anyhow!("无法下载订阅：{error}")
        }
    })?;
    let not_modified = response.status() == reqwest::StatusCode::NOT_MODIFIED;
    if not_modified && etag.is_none() && last_modified.is_none() {
        bail!("订阅服务器返回了无对应本地版本的 304 响应");
    }
    if !response.status().is_success() && !not_modified {
        bail!("订阅服务器返回 HTTP {}", response.status());
    }
    let usage = parse_response_usage(response.headers());
    let etag = response
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let last_modified = response
        .headers()
        .get("last-modified")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if not_modified {
        return Ok(FetchedSubscription {
            content: String::new(),
            host: parsed.host_str().unwrap_or("订阅").into(),
            usage,
            etag,
            last_modified,
            not_modified,
        });
    }
    const MAX_BYTES: usize = 12 * 1024 * 1024;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BYTES as u64)
    {
        bail!("订阅内容超过 12 MB，已拒绝导入");
    }
    let total = response.content_length();
    if let Some(job) = job {
        job.progress("下载订阅", 0, total);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.context("读取订阅内容失败")? {
        if chunk.len() > MAX_BYTES - bytes.len() {
            bail!("订阅内容超过 12 MB，已拒绝导入");
        }
        bytes.extend_from_slice(&chunk);
        if let Some(job) = job {
            job.progress("下载订阅", bytes.len() as u64, total);
        }
    }
    let text = String::from_utf8(bytes).context("订阅不是有效的 UTF-8 文本")?;
    if text.trim_start().starts_with("<") && text.to_ascii_lowercase().contains("<html") {
        bail!("订阅返回的是网页而不是节点配置，请检查链接或订阅格式");
    }
    Ok(FetchedSubscription {
        content: text,
        host: parsed.host_str().unwrap_or("订阅").to_string(),
        usage,
        etag,
        last_modified,
        not_modified,
    })
}

fn parse_response_usage(headers: &reqwest::header::HeaderMap) -> Option<SubscriptionUsage> {
    const NAMES: [&str; 4] = [
        "subscription-userinfo",
        "x-subscription-userinfo",
        "subscription-user-info",
        "x-userinfo",
    ];
    NAMES.iter().find_map(|name| {
        headers
            .get(*name)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_subscription_userinfo)
    })
}

fn parse_subscription_userinfo(raw: &str) -> Option<SubscriptionUsage> {
    let mut upload = 0u64;
    let mut download = 0u64;
    let mut total = 0u64;
    let mut expire = None;
    let mut recognized = false;
    for part in raw.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let parsed = parse_usage_number(value);
        match key.trim().to_ascii_lowercase().as_str() {
            "upload" => {
                upload = parsed.unwrap_or(0);
                recognized = true;
            }
            "download" => {
                download = parsed.unwrap_or(0);
                recognized = true;
            }
            "total" => {
                total = parsed.unwrap_or(0);
                recognized = true;
            }
            "expire" | "expires" => {
                expire = parsed.filter(|value| *value > 0);
                recognized = true;
            }
            _ => {}
        }
    }
    if !recognized {
        return None;
    }
    let expires_at = expire.and_then(|value| {
        let seconds = if value > 10_000_000_000 {
            value / 1000
        } else {
            value
        };
        i64::try_from(seconds)
            .ok()
            .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
    });
    Some(SubscriptionUsage {
        upload_bytes: upload,
        download_bytes: download,
        total_bytes: total,
        expires_at,
        updated_at: Utc::now(),
    })
}

fn parse_usage_number(value: &str) -> Option<u64> {
    let value = value.trim();
    value.parse::<u64>().ok().or_else(|| {
        value
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite() && *number >= 0.0)
            .map(|number| number as u64)
    })
}

#[cfg(test)]
pub fn parse_subscription(input: &str) -> Result<Vec<ParsedProxy>> {
    Ok(parse_subscription_bundle(input)?.proxies)
}

pub fn parse_subscription_bundle(input: &str) -> Result<ParsedSubscription> {
    let mut bundle = parse_subscription_bundle_inner(input)?;
    for node in &mut bundle.proxies {
        strip_remote_file_references(&mut node.proxy)?;
    }
    Ok(bundle)
}

/// Remote subscriptions must never be able to make this device read local
/// files. Certificate paths are only meaningful for manually authored nodes,
/// where the user explicitly chose the file.
fn strip_remote_file_references(proxy: &mut Value) -> Result<()> {
    crate::node_files::visit(proxy, &mut |text| {
        bail!("订阅节点引用了本机文件「{text}」，已拒绝导入；请改为内联 PEM 内容或使用手动节点")
    })
}

fn parse_subscription_bundle_inner(input: &str) -> Result<ParsedSubscription> {
    let trimmed = input.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        bail!("订阅内容为空");
    }
    let lower = trimmed.to_ascii_lowercase();
    if (lower.starts_with("<!doctype") || lower.starts_with("<html")) && lower.contains("html") {
        bail!("内容是一个网页，不是订阅配置");
    }

    if is_clash_config(trimmed) {
        return parse_clash_bundle(trimmed);
    }
    if let Ok(bundle) = parse_clash_bundle(trimmed) {
        if !bundle.proxies.is_empty() {
            return Ok(bundle);
        }
    }

    if looks_like_share_links(trimmed) {
        return Ok(ParsedSubscription {
            resources: Default::default(),
            proxies: parse_subscription_share_links(trimmed)?,
            rules: Vec::new(),
            mapped_default_rules: 0,
            skipped_unsupported: 0,
            skipped_catch_all: 0,
            duplicate_rules: 0,
            diagnostics: Vec::new(),
        });
    }

    if let Some(decoded) = decode_base64_text(trimmed) {
        if is_clash_config(&decoded) {
            return parse_clash_bundle(&decoded);
        }
        if let Ok(bundle) = parse_clash_bundle(&decoded) {
            if !bundle.proxies.is_empty() {
                return Ok(bundle);
            }
        }
        if looks_like_share_links(&decoded) {
            return Ok(ParsedSubscription {
                resources: Default::default(),
                proxies: parse_subscription_share_links(&decoded)?,
                rules: Vec::new(),
                mapped_default_rules: 0,
                skipped_unsupported: 0,
                skipped_catch_all: 0,
                duplicate_rules: 0,
                diagnostics: Vec::new(),
            });
        }
    }

    if let Ok(bundle) = parse_clash_bundle(trimmed) {
        if !bundle.proxies.is_empty() {
            return Ok(bundle);
        }
    }

    bail!("无法识别订阅格式，请使用 Clash/Mihomo YAML、Base64 分享链接或纯文本分享链接")
}

fn looks_like_share_links(text: &str) -> bool {
    text.lines().any(|line| {
        let lower = line.trim().to_ascii_lowercase();
        [
            "ss://",
            "ssr://",
            "vmess://",
            "vless://",
            "trojan://",
            "hysteria://",
            "hysteria2://",
            "hy2://",
            "tuic://",
            "socks5://",
            "socks://",
            "snell://",
            "anytls://",
            "http://",
            "https://",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    })
}

fn parse_subscription_share_links(text: &str) -> Result<Vec<ParsedProxy>> {
    let mut header = true;
    let lines = text
        .lines()
        .map(|raw| {
            let line = raw.trim();
            // Some Shadowsocks text feeds put subscription metadata before the
            // links. Keep blank lines so errors still refer to the original row.
            if header
                && (line.starts_with("REMARKS=")
                    || line
                        .strip_prefix("MAX=")
                        .is_some_and(|value| value.parse::<u32>().is_ok()))
            {
                return "";
            }
            if !line.is_empty() && !line.starts_with('#') && !line.starts_with("//") {
                header = false;
            }
            raw
        })
        .collect::<Vec<_>>()
        .join("\n");
    parse_share_links(&lines)
}

pub(crate) fn validate_clash_mapping(mapping: &serde_yaml::Mapping) -> Result<()> {
    anyhow::ensure!(
        ["proxies", "proxy-providers", "rule-providers", "rules"]
            .iter()
            .any(|key| mapping.contains_key(Value::String((*key).into()))),
        "响应不包含节点或规则配置，原有订阅已保留"
    );
    for key in ["proxies", "rules"] {
        if let Some(value) = mapping.get(Value::String(key.into())) {
            anyhow::ensure!(
                value.is_sequence(),
                "订阅中的 {key} 必须是列表，原有订阅已保留"
            );
        }
    }
    for key in ["proxy-providers", "rule-providers"] {
        if let Some(value) = mapping.get(Value::String(key.into())) {
            anyhow::ensure!(
                value.is_mapping(),
                "订阅中的 {key} 必须是映射，原有订阅已保留"
            );
        }
    }
    if let Some(Value::Sequence(rules)) = mapping.get(Value::String("rules".into())) {
        anyhow::ensure!(
            rules.iter().all(Value::is_string),
            "订阅中的 rules 包含非文本规则，原有订阅已保留"
        );
    }
    Ok(())
}

fn parse_clash_bundle(text: &str) -> Result<ParsedSubscription> {
    let value: Value = serde_yaml::from_str(text).context("YAML 解析失败")?;
    let (items, rules): (Vec<Value>, Vec<String>) = match value {
        Value::Mapping(mapping) => {
            validate_clash_mapping(&mapping)?;
            let key = Value::String("proxies".into());
            let proxies = match mapping.get(&key) {
                Some(Value::Sequence(sequence)) => sequence.clone(),
                _ => Vec::new(),
            };
            let rules = match mapping.get(Value::String("rules".into())) {
                Some(Value::Sequence(sequence)) => sequence
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
                _ => Vec::new(),
            };
            (proxies, rules)
        }
        Value::Sequence(sequence) => (sequence, Vec::new()),
        _ => (Vec::new(), Vec::new()),
    };
    let mut nodes = Vec::new();
    for (index, item) in items.into_iter().enumerate() {
        nodes.push(
            crate::manual::parsed_from_config(item)
                .with_context(|| format!("第 {} 个节点配置无效", index + 1))?,
        );
    }
    let mut parsed = ParsedSubscription {
        resources: Default::default(),
        proxies: nodes,
        rules: Vec::new(),
        mapped_default_rules: 0,
        skipped_unsupported: 0,
        skipped_catch_all: 0,
        duplicate_rules: 0,
        diagnostics: Vec::new(),
    };
    let mut seen = HashSet::new();
    for (index, raw) in rules.into_iter().enumerate() {
        let describe = |reason: &str| {
            format!(
                "第 {} 条 [{}]：{}",
                index + 1,
                raw.chars().take(180).collect::<String>(),
                reason
            )
        };
        let add_diagnostic = |parsed: &mut ParsedSubscription, reason: &str| {
            if parsed.diagnostics.len() < 200 {
                parsed.diagnostics.push(describe(reason));
            }
        };
        if parsed.rules.len() >= MAX_IMPORTED_RULES {
            parsed.skipped_unsupported += 1;
            add_diagnostic(&mut parsed, "超过 20000 条导入上限");
            continue;
        }
        match parse_subscription_rule(&raw) {
            ParsedRuleOutcome::Rule(rule) => {
                let candidate = crate::models::RouteRule {
                    id: "validate".into(),
                    enabled: true,
                    match_type: rule.match_type,
                    value: rule.value.clone(),
                    target: rule.target.clone(),
                    no_resolve: Some(rule.no_resolve),
                    subscription_id: None,
                };
                if let Err(error) = candidate.validate() {
                    parsed.skipped_unsupported += 1;
                    add_diagnostic(&mut parsed, &error.to_string());
                    continue;
                }
                let key = format!(
                    "{}|{:?}",
                    crate::models::rule_condition_key_with_resolution(
                        rule.match_type,
                        &rule.value,
                        rule.no_resolve
                    ),
                    rule.target.kind
                );
                if seen.insert(key) {
                    if rule.target.kind == TargetKind::Default {
                        parsed.mapped_default_rules += 1;
                    }
                    parsed.rules.push(rule);
                } else {
                    parsed.duplicate_rules += 1;
                    add_diagnostic(&mut parsed, "与前面的规则重复，已合并");
                }
            }
            ParsedRuleOutcome::CatchAll => {
                parsed.skipped_catch_all += 1;
                add_diagnostic(&mut parsed, "订阅兜底规则由本机默认出口替代");
            }
            ParsedRuleOutcome::Unsupported(reason) => {
                parsed.skipped_unsupported += 1;
                add_diagnostic(&mut parsed, reason);
            }
        }
    }
    Ok(parsed)
}

enum ParsedRuleOutcome {
    Rule(ParsedSubscriptionRule),
    CatchAll,
    Unsupported(&'static str),
}

fn parse_subscription_rule(raw: &str) -> ParsedRuleOutcome {
    let rule = raw.trim();
    if rule.is_empty() || rule.starts_with('#') {
        return ParsedRuleOutcome::Unsupported("规则格式或参数无效");
    }
    let parts = rule.split(',').map(str::trim).collect::<Vec<_>>();
    let kind = parts
        .first()
        .copied()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if kind == "MATCH" || kind == "FINAL" {
        return ParsedRuleOutcome::CatchAll;
    }
    if parts.len() < 3 {
        return ParsedRuleOutcome::Unsupported("规则格式或参数无效");
    }
    let match_type = match kind.as_str() {
        "DOMAIN" => MatchType::Domain,
        "DOMAIN-SUFFIX" => MatchType::DomainSuffix,
        "DOMAIN-KEYWORD" => MatchType::DomainKeyword,
        "DOMAIN-REGEX" => MatchType::DomainRegex,
        "PROCESS-NAME" => MatchType::ProcessName,
        "PROCESS-PATH" => MatchType::ProcessPath,
        "IP-CIDR" => MatchType::IpCidr,
        "IP-CIDR6" => MatchType::IpCidr6,
        "GEOIP" => MatchType::GeoIp,
        "GEOSITE" => MatchType::GeoSite,
        "RULE-SET" => MatchType::RuleSet,
        _ => return ParsedRuleOutcome::Unsupported("暂不支持此规则类型"),
    };
    if match_type != MatchType::DomainRegex
        && (parts.len() > 4
            || parts.get(3).is_some_and(|option| {
                !option.eq_ignore_ascii_case("no-resolve") || !match_type.supports_resolution()
            }))
    {
        return ParsedRuleOutcome::Unsupported("不支持此附加选项，已保留原有路由语义并跳过");
    }
    if match_type == MatchType::DomainRegex && parts.len() > 3 {
        let last = parts.last().map(|value| value.trim()).unwrap_or_default();
        if matches!(
            last.to_ascii_lowercase().as_str(),
            "src" | "src-port" | "dst-port" | "process-name" | "process-path"
        ) {
            // A trailing option here would otherwise be mistaken for the
            // target and silently turn DIRECT/REJECT into a proxy rule.
            return ParsedRuleOutcome::Unsupported("不支持此附加选项，已保留原有路由语义并跳过");
        }
    }
    let (raw_value, raw_target) = if match_type == MatchType::DomainRegex {
        let tail = rule.split_once(',').unwrap().1;
        let tail = if parts
            .last()
            .is_some_and(|v| v.eq_ignore_ascii_case("no-resolve"))
        {
            tail.rsplit_once(',').unwrap().0
        } else {
            tail
        };
        let Some((value, target)) = tail.rsplit_once(',') else {
            return ParsedRuleOutcome::Unsupported("规则格式或参数无效");
        };
        (value.trim(), target.trim())
    } else {
        (parts[1], parts[2])
    };
    let mut value = raw_value.to_string();
    if matches!(match_type, MatchType::Domain | MatchType::DomainSuffix) {
        value = value
            .trim_start_matches("+.")
            .trim_start_matches("*.")
            .to_string();
    }
    if value.is_empty() {
        return ParsedRuleOutcome::Unsupported("规则格式或参数无效");
    }
    let target = map_imported_target(raw_target);
    let mut rule = ParsedSubscriptionRule {
        match_type,
        value,
        target,
        no_resolve: match_type.supports_resolution()
            && parts.get(3..).is_some_and(|options| {
                options
                    .iter()
                    .any(|option| option.eq_ignore_ascii_case("no-resolve"))
            }),
    };
    if rule.match_type == MatchType::GeoIp {
        rule.value = rule.value.to_ascii_uppercase();
        let code = &rule.value;
        if code.len() != 2 || !code.chars().all(|ch| ch.is_ascii_alphabetic()) {
            return ParsedRuleOutcome::Unsupported("规则格式或参数无效");
        }
    }
    ParsedRuleOutcome::Rule(rule)
}

fn map_imported_target(raw: &str) -> RuleTarget {
    let upper = raw.trim().to_ascii_uppercase();
    if upper == "DIRECT" {
        return RuleTarget {
            kind: TargetKind::Direct,
            value: None,
        };
    }
    if matches!(upper.as_str(), "REJECT" | "REJECT-DROP") {
        return RuleTarget {
            kind: TargetKind::Reject,
            value: None,
        };
    }
    RuleTarget {
        kind: TargetKind::Default,
        value: None,
    }
}

pub(crate) fn decoded_clash(input: &str) -> String {
    if is_clash_config(input) {
        input.into()
    } else {
        decode_base64_text(input)
            .filter(|v| is_clash_config(v))
            .unwrap_or_else(|| input.into())
    }
}

fn is_clash_config(text: &str) -> bool {
    match serde_yaml::from_str::<Value>(text) {
        Ok(Value::Mapping(map)) => ["proxies", "proxy-providers", "rule-providers", "rules"]
            .iter()
            .any(|key| map.contains_key(Value::String((*key).into()))),
        Ok(Value::Sequence(_)) => true,
        _ => false,
    }
}

pub fn parse_share_links(text: &str) -> Result<Vec<ParsedProxy>> {
    let mut nodes = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        match parse_share_link(line) {
            Ok(Some(node)) => nodes.push(
                crate::manual::parsed_from_config(node.proxy)
                    .with_context(|| format!("第 {} 行节点参数无效，未导入任何节点", index + 1))?,
            ),
            Ok(None) => {
                return Err(anyhow!(
                    "第 {} 行：未识别的分享格式，未导入任何节点",
                    index + 1
                ));
            }
            Err(error) => {
                return Err(anyhow!("第 {} 行：{error}", index + 1));
            }
        }
    }
    if nodes.is_empty() {
        bail!("没有识别到可用的分享链接");
    }
    Ok(nodes)
}

pub fn parse_share_link(line: &str) -> Result<Option<ParsedProxy>> {
    let lower = line.to_ascii_lowercase();
    if lower.starts_with("ss://") {
        return parse_ss(line).map(Some);
    }
    if lower.starts_with("ssr://") {
        return parse_ssr(line).map(Some);
    }
    if lower.starts_with("vmess://") {
        return parse_vmess(line).map(Some);
    }
    if lower.starts_with("vless://") {
        return parse_url_proxy(line, "vless").map(Some);
    }
    if lower.starts_with("trojan://") {
        return parse_url_proxy(line, "trojan").map(Some);
    }
    if lower.starts_with("hysteria2://") || lower.starts_with("hy2://") {
        return parse_hysteria2(line).map(Some);
    }
    if lower.starts_with("hysteria://") {
        return parse_hysteria(line).map(Some);
    }
    if lower.starts_with("tuic://") {
        return parse_tuic(line).map(Some);
    }
    if lower.starts_with("anytls://") {
        return parse_anytls(line).map(Some);
    }
    if lower.starts_with("snell://") {
        return parse_snell(line).map(Some);
    }
    if lower.starts_with("socks5://") || lower.starts_with("socks://") {
        return parse_socks_like(line, "socks5").map(Some);
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return parse_socks_like(line, "http").map(Some);
    }
    Ok(None)
}

fn parse_ss(line: &str) -> Result<ParsedProxy> {
    let body = line.strip_prefix("ss://").unwrap_or_default();
    let (body, fragment) = split_fragment(body);
    let name = decode_component(fragment)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "Shadowsocks".into());
    let (main, query) = body
        .split_once('?')
        .map(|(main, query)| (main, parse_query(query)))
        .unwrap_or((body, HashMap::new()));
    let (method, password, server, port) = if let Some((userinfo, hostport)) = main.rsplit_once('@')
    {
        let decoded_userinfo = if userinfo.contains(':') {
            decode_component(userinfo).unwrap_or_else(|| userinfo.to_string())
        } else {
            decode_base64_text(userinfo)
                .ok_or_else(|| anyhow!("Shadowsocks 用户信息 Base64 无效"))?
        };
        let (method, password) = decoded_userinfo
            .split_once(':')
            .ok_or_else(|| anyhow!("Shadowsocks 缺少加密方式或密码"))?;
        let (server, port) = split_host_port(hostport)?;
        (method.to_string(), password.to_string(), server, port)
    } else {
        let decoded =
            decode_base64_text(main).ok_or_else(|| anyhow!("Shadowsocks Base64 内容无效"))?;
        let (userinfo, hostport) = decoded
            .rsplit_once('@')
            .ok_or_else(|| anyhow!("Shadowsocks 节点缺少服务器地址"))?;
        let (method, password) = userinfo
            .split_once(':')
            .ok_or_else(|| anyhow!("Shadowsocks 缺少加密方式或密码"))?;
        let (server, port) = split_host_port(hostport)?;
        (method.to_string(), password.to_string(), server, port)
    };
    let mut proxy = base_proxy("ss", &name, &server, port);
    insert_str(&mut proxy, "cipher", &method);
    insert_str(&mut proxy, "password", &password);
    insert_bool(&mut proxy, "udp", true);
    if let Some(plugin) = query.get("plugin") {
        apply_ss_plugin(&mut proxy, plugin);
    }
    finish(name, "ss", server, port, proxy)
}

fn apply_ss_plugin(proxy: &mut Mapping, plugin: &str) {
    let parts: Vec<&str> = plugin.split(';').collect();
    let plugin_name = parts
        .first()
        .copied()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut options = HashMap::new();
    for part in parts.iter().skip(1) {
        let (key, value) = part.split_once('=').unwrap_or((part, "true"));
        options.insert(key.to_ascii_lowercase(), value.to_string());
    }
    if plugin_name.contains("v2ray") {
        insert_str(proxy, "plugin", "v2ray-plugin");
        let mut opts = Mapping::new();
        insert_str(
            &mut opts,
            "mode",
            options
                .get("mode")
                .map(String::as_str)
                .unwrap_or("websocket"),
        );
        if options.get("tls").is_some_and(|value| value == "true") {
            insert_bool(&mut opts, "tls", true);
        }
        if let Some(host) = options.get("host") {
            insert_str(&mut opts, "host", host);
        }
        if let Some(path) = options.get("path") {
            insert_str(&mut opts, "path", path);
        }
        proxy.insert(Value::String("plugin-opts".into()), Value::Mapping(opts));
    } else if plugin_name.contains("obfs") {
        insert_str(proxy, "plugin", "obfs");
        let mut opts = Mapping::new();
        insert_str(
            &mut opts,
            "mode",
            options.get("obfs").map(String::as_str).unwrap_or("http"),
        );
        if let Some(host) = options.get("obfs-host") {
            insert_str(&mut opts, "host", host);
        }
        proxy.insert(Value::String("plugin-opts".into()), Value::Mapping(opts));
    }
}

fn parse_ssr(line: &str) -> Result<ParsedProxy> {
    let body = line.strip_prefix("ssr://").unwrap_or_default();
    let decoded = decode_base64_text(body).ok_or_else(|| anyhow!("SSR Base64 内容无效"))?;
    let (main, params) = decoded
        .split_once("/?")
        .map(|(main, params)| (main, parse_query(params)))
        .unwrap_or((decoded.as_str(), HashMap::new()));
    let parts: Vec<&str> = main.split(':').collect();
    if parts.len() < 6 {
        bail!("SSR 节点字段不完整");
    }
    let port = parts[parts.len() - 5]
        .parse::<u16>()
        .context("SSR 端口无效")?;
    let protocol = parts[parts.len() - 4].to_string();
    let cipher = parts[parts.len() - 3].to_string();
    let obfs = parts[parts.len() - 2].to_string();
    let server = parts[..parts.len() - 5].join(":");
    let password =
        decode_base64_text(parts[parts.len() - 1]).ok_or_else(|| anyhow!("SSR 密码无效"))?;
    let name = params
        .get("remarks")
        .and_then(|value| decode_base64_text(value))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "ShadowsocksR".into());
    let mut proxy = base_proxy("ssr", &name, &server, port);
    insert_str(&mut proxy, "cipher", &cipher);
    insert_str(&mut proxy, "password", &password);
    insert_str(&mut proxy, "protocol", &protocol);
    insert_str(&mut proxy, "obfs", &obfs);
    if let Some(value) = params
        .get("protoparam")
        .and_then(|value| decode_base64_text(value))
    {
        insert_str(&mut proxy, "protocol-param", &value);
    }
    if let Some(value) = params
        .get("obfsparam")
        .and_then(|value| decode_base64_text(value))
    {
        insert_str(&mut proxy, "obfs-param", &value);
    }
    insert_bool(&mut proxy, "udp", true);
    finish(name, "ssr", server, port, proxy)
}

fn parse_vmess(line: &str) -> Result<ParsedProxy> {
    let body = line.strip_prefix("vmess://").unwrap_or_default();
    let decoded = decode_base64_text(body).ok_or_else(|| anyhow!("VMess Base64 内容无效"))?;
    let json: JsonValue = serde_json::from_str(&decoded).context("VMess 配置不是有效 JSON")?;
    let get = |key: &str| -> String {
        match json.get(key) {
            Some(JsonValue::String(value)) => value.clone(),
            Some(value) if !value.is_null() => value.to_string(),
            _ => String::new(),
        }
    };
    let server = get("add");
    let port = get("port").parse::<u16>().context("VMess 端口无效")?;
    let uuid = get("id");
    if server.is_empty() || uuid.is_empty() {
        bail!("VMess 缺少服务器或 UUID");
    }
    let mut name = get("ps");
    if name.is_empty() {
        name = format!("VMess {server}");
    }
    let network = get("net");
    let tls = get("tls").eq_ignore_ascii_case("tls")
        || get("tls").eq_ignore_ascii_case("reality")
        || get("security").eq_ignore_ascii_case("tls");
    let mut proxy = base_proxy("vmess", &name, &server, port);
    insert_str(&mut proxy, "uuid", &uuid);
    let alter_id = get("aid").parse::<u32>().unwrap_or(0);
    insert_num(&mut proxy, "alterId", alter_id);
    let cipher = get("scy");
    insert_str(
        &mut proxy,
        "cipher",
        if cipher.is_empty() { "auto" } else { &cipher },
    );
    insert_bool(&mut proxy, "udp", true);
    if tls {
        insert_bool(&mut proxy, "tls", true);
        let sni = {
            let value = get("sni");
            if value.is_empty() { get("host") } else { value }
        };
        if !sni.is_empty() {
            insert_str(&mut proxy, "servername", &sni);
        }
    }
    apply_network(
        &mut proxy,
        &network,
        &get("host"),
        &get("path"),
        &get("type"),
        tls,
    )?;
    let alpn = get("alpn");
    if !alpn.is_empty() {
        insert_alpn(&mut proxy, &alpn);
    }
    if !get("fp").is_empty() {
        insert_str(&mut proxy, "client-fingerprint", &get("fp"));
    }
    finish(name, "vmess", server, port, proxy)
}

fn parse_url_proxy(line: &str, protocol: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("分享链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let name = fragment_name(&url);
    let username = decode_component(url.username()).unwrap_or_default();
    let tls = query
        .get("security")
        .is_some_and(|value| value == "tls" || value == "reality" || value == "xtls")
        || protocol == "trojan";
    let mut proxy = base_proxy(protocol, &name, &server, port);
    match protocol {
        "vless" => {
            if username.is_empty() {
                bail!("VLESS 缺少 UUID");
            }
            insert_str(&mut proxy, "uuid", &username);
            insert_bool(&mut proxy, "udp", true);
            if let Some(flow) = query.get("flow").filter(|value| !value.is_empty()) {
                insert_str(&mut proxy, "flow", flow);
            }
        }
        "trojan" => {
            if username.is_empty() {
                bail!("Trojan 缺少密码");
            }
            insert_str(&mut proxy, "password", &username);
            insert_bool(&mut proxy, "udp", true);
        }
        _ => {}
    }
    if tls {
        insert_bool(&mut proxy, "tls", true);
    }
    if let Some(sni) = query
        .get("sni")
        .or_else(|| query.get("peer"))
        .filter(|value| !value.is_empty())
    {
        insert_str(
            &mut proxy,
            if protocol == "trojan" {
                "sni"
            } else {
                "servername"
            },
            sni,
        );
    }
    if query
        .get("allowInsecure")
        .or_else(|| query.get("insecure"))
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        insert_bool(&mut proxy, "skip-cert-verify", true);
    }
    if let Some(alpn) = query.get("alpn").filter(|value| !value.is_empty()) {
        insert_alpn(&mut proxy, alpn);
    }
    if let Some(fp) = query.get("fp").filter(|value| !value.is_empty()) {
        insert_str(&mut proxy, "client-fingerprint", fp);
    }
    if query
        .get("security")
        .is_some_and(|value| value == "reality")
    {
        let mut reality = Mapping::new();
        if let Some(public_key) = query.get("pbk").filter(|value| !value.is_empty()) {
            insert_str(&mut reality, "public-key", public_key);
        }
        if let Some(short_id) = query.get("sid") {
            insert_str(&mut reality, "short-id", short_id);
        }
        proxy.insert(
            Value::String("reality-opts".into()),
            Value::Mapping(reality),
        );
    }
    let network = query.get("type").map(String::as_str).unwrap_or("tcp");
    let host = query.get("host").map(String::as_str).unwrap_or("");
    let path = query
        .get("path")
        .or_else(|| query.get("serviceName"))
        .map(String::as_str)
        .unwrap_or("");
    let header_type = query.get("headerType").map(String::as_str).unwrap_or("");
    apply_network(&mut proxy, network, host, path, header_type, tls)?;
    if network.eq_ignore_ascii_case("xhttp") {
        anyhow::ensure!(protocol == "vless", "XHTTP 分享链接只支持 VLESS");
        anyhow::ensure!(
            query.get("extra").is_none_or(|value| value.is_empty()),
            "XHTTP extra 参数暂不支持自动转换，请使用完整 Mihomo YAML 导入"
        );
        if let Some(mode) = query.get("mode") {
            anyhow::ensure!(
                matches!(
                    mode.as_str(),
                    "auto" | "packet-up" | "stream-up" | "stream-one"
                ),
                "不支持的 XHTTP mode：{mode}"
            );
            proxy.get_mut(Value::String("xhttp-opts".into())).unwrap()["mode"] =
                mode.clone().into();
        }
    }
    if protocol == "vless" {
        if let Some(packet_encoding) = query.get("packetEncoding") {
            insert_str(&mut proxy, "packet-encoding", packet_encoding);
        }
    }
    finish(name, protocol, server, port, proxy)
}

fn parse_hysteria2(line: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("Hysteria2 链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let password = if !url.username().is_empty() {
        let username = decode_component(url.username()).context("Hysteria2 认证编码无效")?;
        match url.password() {
            Some(password) => format!(
                "{username}:{}",
                decode_component(password).context("Hysteria2 认证编码无效")?
            ),
            None => username,
        }
    } else {
        query.get("auth").cloned().unwrap_or_default()
    };
    if password.is_empty() {
        bail!("Hysteria2 缺少密码");
    }
    let name = fragment_name(&url);
    let mut proxy = base_proxy("hysteria2", &name, &server, port);
    insert_str(&mut proxy, "password", &password);
    apply_tls_query(&mut proxy, &query);
    if let Some(obfs) = query.get("obfs").filter(|value| !value.is_empty()) {
        insert_str(&mut proxy, "obfs", obfs);
        if let Some(value) = query
            .get("obfs-password")
            .or_else(|| query.get("obfs_password"))
        {
            insert_str(&mut proxy, "obfs-password", value);
        }
    }
    if let Some(ports) = query.get("mport").or_else(|| query.get("ports")) {
        insert_str(&mut proxy, "ports", ports);
    }
    if let Some(up) = query.get("up") {
        insert_str(&mut proxy, "up", up);
    }
    if let Some(down) = query.get("down") {
        insert_str(&mut proxy, "down", down);
    }
    finish(name, "hysteria2", server, port, proxy)
}

fn parse_hysteria(line: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("Hysteria 链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let auth = if !url.username().is_empty() {
        decode_component(url.username()).unwrap_or_default()
    } else {
        query.get("auth").cloned().unwrap_or_default()
    };
    if auth.is_empty() {
        bail!("Hysteria 缺少认证信息");
    }
    let name = fragment_name(&url);
    let mut proxy = base_proxy("hysteria", &name, &server, port);
    insert_str(&mut proxy, "auth-str", &auth);
    apply_tls_query(&mut proxy, &query);
    if let Some(value) = query
        .get("protocol")
        .or_else(|| query.get("protocol"))
        .filter(|value| !value.is_empty())
    {
        insert_str(&mut proxy, "protocol", value);
    }
    if let Some(up) = query.get("upmbps").or_else(|| query.get("up")) {
        insert_str(&mut proxy, "up", up);
    }
    if let Some(down) = query.get("downmbps").or_else(|| query.get("down")) {
        insert_str(&mut proxy, "down", down);
    }
    if let Some(ports) = query.get("mport").or_else(|| query.get("ports")) {
        insert_str(&mut proxy, "ports", ports);
    }
    if let Some(obfs) = query.get("obfs").filter(|value| !value.is_empty()) {
        insert_str(&mut proxy, "obfs", obfs);
    }
    finish(name, "hysteria", server, port, proxy)
}

fn parse_tuic(line: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("TUIC 链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let uuid = decode_component(url.username()).unwrap_or_default();
    let password = url
        .password()
        .and_then(decode_component)
        .unwrap_or_default();
    if uuid.is_empty() || password.is_empty() {
        bail!("TUIC 缺少 UUID 或密码");
    }
    if uuid::Uuid::parse_str(&uuid).is_err() {
        bail!("TUIC UUID 格式无效，请输入有效 UUID");
    }
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let name = fragment_name(&url);
    let mut proxy = base_proxy("tuic", &name, &server, port);
    insert_str(&mut proxy, "uuid", &uuid);
    insert_str(&mut proxy, "password", &password);
    apply_tls_query(&mut proxy, &query);
    if let Some(value) = query
        .get("congestion_control")
        .or_else(|| query.get("congestion-controller"))
    {
        insert_str(&mut proxy, "congestion-controller", value);
    }
    if let Some(value) = query
        .get("udp_relay_mode")
        .or_else(|| query.get("udp-relay-mode"))
    {
        insert_str(&mut proxy, "udp-relay-mode", value);
    }
    if query
        .get("reduce_rtt")
        .or_else(|| query.get("reduce-rtt"))
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        insert_bool(&mut proxy, "reduce-rtt", true);
    }
    insert_bool(&mut proxy, "udp", true);
    finish(name, "tuic", server, port, proxy)
}

fn parse_anytls(line: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("AnyTLS 链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let password = if !url.username().is_empty() {
        decode_component(url.username()).unwrap_or_default()
    } else {
        query.get("password").cloned().unwrap_or_default()
    };
    if password.is_empty() {
        bail!("AnyTLS 缺少密码");
    }
    let name = fragment_name(&url);
    let mut proxy = base_proxy("anytls", &name, &server, port);
    insert_str(&mut proxy, "password", &password);
    apply_tls_query(&mut proxy, &query);
    finish(name, "anytls", server, port, proxy)
}

fn parse_snell(line: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("Snell 链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let psk = decode_component(url.username()).unwrap_or_default();
    if psk.is_empty() {
        bail!("Snell 缺少 PSK");
    }
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let name = fragment_name(&url);
    let mut proxy = base_proxy("snell", &name, &server, port);
    insert_str(&mut proxy, "psk", &psk);
    insert_num(
        &mut proxy,
        "version",
        query
            .get("version")
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(4),
    );
    if let Some(obfs) = query.get("obfs").filter(|value| !value.is_empty()) {
        let mut opts = Mapping::new();
        insert_str(&mut opts, "mode", obfs);
        if let Some(host) = query.get("obfs-host") {
            insert_str(&mut opts, "host", host);
        }
        proxy.insert(Value::String("obfs-opts".into()), Value::Mapping(opts));
    }
    finish(name, "snell", server, port, proxy)
}

fn parse_socks_like(line: &str, protocol: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("代理链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| anyhow!("节点缺少端口"))?;
    let username = decode_component(url.username()).unwrap_or_default();
    let password = url
        .password()
        .and_then(decode_component)
        .unwrap_or_default();
    let name = fragment_name(&url);
    let mut proxy = base_proxy(protocol, &name, &server, port);
    if !username.is_empty() {
        insert_str(&mut proxy, "username", &username);
    }
    if !password.is_empty() {
        insert_str(&mut proxy, "password", &password);
    }
    if protocol == "http" && url.scheme() == "https" {
        insert_bool(&mut proxy, "tls", true);
    }
    let query = url.query_pairs().into_owned().collect();
    apply_tls_query(&mut proxy, &query);
    finish(name, protocol, server, port, proxy)
}

fn apply_tls_query(proxy: &mut Mapping, query: &HashMap<String, String>) {
    if let Some(sni) = query
        .get("sni")
        .or_else(|| query.get("peer"))
        .filter(|value| !value.is_empty())
    {
        insert_str(proxy, "sni", sni);
    }
    if query
        .get("insecure")
        .or_else(|| query.get("allowInsecure"))
        .or_else(|| query.get("allow_insecure"))
        .or_else(|| query.get("skip-cert-verify"))
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        insert_bool(proxy, "skip-cert-verify", true);
    }
    if let Some(alpn) = query.get("alpn").filter(|value| !value.is_empty()) {
        insert_alpn(proxy, alpn);
    }
    if let Some(value) = query.get("fingerprint").filter(|value| !value.is_empty()) {
        insert_str(proxy, "fingerprint", value);
    }
}

fn apply_network(
    proxy: &mut Mapping,
    network: &str,
    host: &str,
    path: &str,
    header_type: &str,
    _tls: bool,
) -> Result<()> {
    let network = network.to_ascii_lowercase();
    let network =
        if matches!(network.as_str(), "" | "tcp") && header_type.eq_ignore_ascii_case("http") {
            "http"
        } else {
            network.as_str()
        };
    match network {
        "" | "tcp" => {}
        "ws" => {
            insert_str(proxy, "network", "ws");
            let mut opts = Mapping::new();
            insert_str(&mut opts, "path", if path.is_empty() { "/" } else { path });
            if !host.is_empty() {
                let mut headers = Mapping::new();
                insert_str(&mut headers, "Host", host);
                opts.insert(Value::String("headers".into()), Value::Mapping(headers));
            }
            proxy.insert(Value::String("ws-opts".into()), Value::Mapping(opts));
        }
        "grpc" => {
            insert_str(proxy, "network", "grpc");
            let mut opts = Mapping::new();
            insert_str(&mut opts, "grpc-service-name", path);
            proxy.insert(Value::String("grpc-opts".into()), Value::Mapping(opts));
        }
        "h2" => {
            insert_str(proxy, "network", "h2");
            let mut opts = Mapping::new();
            insert_str(&mut opts, "path", if path.is_empty() { "/" } else { path });
            if !host.is_empty() {
                let hosts = Value::Sequence(vec![Value::String(host.into())]);
                opts.insert(Value::String("host".into()), hosts);
            }
            proxy.insert(Value::String("h2-opts".into()), Value::Mapping(opts));
        }
        "http" => {
            insert_str(proxy, "network", "http");
            let mut opts = Mapping::new();
            opts.insert(
                Value::String("path".into()),
                Value::Sequence(vec![Value::String(
                    if path.is_empty() { "/" } else { path }.into(),
                )]),
            );
            if !host.is_empty() {
                let mut headers = Mapping::new();
                headers.insert(
                    Value::String("Host".into()),
                    Value::Sequence(vec![Value::String(host.into())]),
                );
                opts.insert(Value::String("headers".into()), Value::Mapping(headers));
            }
            proxy.insert(Value::String("http-opts".into()), Value::Mapping(opts));
        }
        "httpupgrade" => {
            insert_str(proxy, "network", "ws");
            let mut opts = Mapping::new();
            insert_bool(&mut opts, "v2ray-http-upgrade", true);
            insert_str(&mut opts, "path", if path.is_empty() { "/" } else { path });
            if !host.is_empty() {
                let mut headers = Mapping::new();
                insert_str(&mut headers, "Host", host);
                opts.insert(Value::String("headers".into()), Value::Mapping(headers));
            }
            proxy.insert(Value::String("ws-opts".into()), Value::Mapping(opts));
        }
        "xhttp" => {
            insert_str(proxy, "network", "xhttp");
            let mut opts = Mapping::new();
            insert_str(&mut opts, "path", if path.is_empty() { "/" } else { path });
            if !host.is_empty() {
                insert_str(&mut opts, "host", host);
            }
            proxy.insert(Value::String("xhttp-opts".into()), Value::Mapping(opts));
        }
        _ => bail!("不支持的分享链接传输方式：{network}；请使用完整 Mihomo YAML 导入"),
    }
    Ok(())
}

fn base_proxy(protocol: &str, name: &str, server: &str, port: u16) -> Mapping {
    let mut proxy = Mapping::new();
    insert_str(&mut proxy, "name", name);
    insert_str(&mut proxy, "type", protocol);
    insert_str(&mut proxy, "server", server);
    insert_num(&mut proxy, "port", port as u64);
    proxy
}

fn finish(
    name: String,
    protocol: &str,
    server: String,
    port: u16,
    proxy: Mapping,
) -> Result<ParsedProxy> {
    Ok(ParsedProxy {
        name,
        protocol: protocol.to_string(),
        server,
        port,
        proxy: Value::Mapping(proxy),
    })
}

fn insert_str(mapping: &mut Mapping, key: &str, value: &str) {
    mapping.insert(Value::String(key.into()), Value::String(value.to_string()));
}

fn insert_bool(mapping: &mut Mapping, key: &str, value: bool) {
    mapping.insert(Value::String(key.into()), Value::Bool(value));
}

fn insert_num(mapping: &mut Mapping, key: &str, value: impl Into<u64>) {
    mapping.insert(
        Value::String(key.into()),
        Value::Number(serde_yaml::Number::from(value.into())),
    );
}

fn insert_alpn(mapping: &mut Mapping, value: &str) {
    let protocols = value
        .split(|ch: char| ch == ',' || ch == '\n')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| Value::String(value.to_string()))
        .collect::<Vec<_>>();
    if !protocols.is_empty() {
        mapping.insert(Value::String("alpn".into()), Value::Sequence(protocols));
    }
}

fn split_fragment(value: &str) -> (&str, &str) {
    value.split_once('#').unwrap_or((value, ""))
}

fn parse_query(value: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(value.as_bytes())
        .into_owned()
        .collect()
}

fn fragment_name(url: &Url) -> String {
    url.fragment()
        .map(|value| decode_component(value).unwrap_or_else(|| value.to_string()))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            url.host_str()
                .map(|host| format!("{} {}", url.scheme().to_ascii_uppercase(), host))
                .unwrap_or_else(|| url.scheme().to_ascii_uppercase())
        })
}

fn decode_component(value: &str) -> Option<String> {
    percent_encoding::percent_decode_str(value)
        .decode_utf8()
        .ok()
        .map(|value| value.into_owned())
}

fn split_host_port(value: &str) -> Result<(String, u16)> {
    let value = value.trim_end_matches('/');
    if let Some(rest) = value.strip_prefix('[') {
        let (host, tail) = rest
            .split_once(']')
            .ok_or_else(|| anyhow!("IPv6 地址格式不正确"))?;
        let port = tail
            .strip_prefix(':')
            .ok_or_else(|| anyhow!("节点缺少端口"))?
            .parse::<u16>()
            .context("节点端口无效")?;
        return Ok((host.to_string(), port));
    }
    let (host, port) = value
        .rsplit_once(':')
        .ok_or_else(|| anyhow!("节点缺少端口"))?;
    Ok((
        host.to_string(),
        port.parse::<u16>().context("节点端口无效")?,
    ))
}

fn decode_base64_text(value: &str) -> Option<String> {
    let compact: String = value.chars().filter(|ch| !ch.is_whitespace()).collect();
    let compact = compact.trim_end_matches('=');
    for engine in [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD] {
        if let Ok(bytes) = engine.decode(compact) {
            if let Ok(text) = String::from_utf8(bytes) {
                return Some(text);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_rules_include_bounded_individual_reasons() {
        let content = "proxies:\n - {name: test, type: ss, server: example.com, port: 443, cipher: aes-128-gcm, password: test}\nrules:\n - UNSUPPORTED,remote,Proxy\n - DOMAIN,example.com,DIRECT,unknown\n - MATCH,Proxy\n - DOMAIN,example.org,DIRECT\n - DOMAIN,example.org,DIRECT\n - GEOIP,INVALID,DIRECT\n";
        let parsed = parse_subscription_bundle(content).unwrap();
        assert_eq!(parsed.rules.len(), 1);
        assert_eq!(parsed.skipped_unsupported, 3);
        assert_eq!(parsed.skipped_catch_all, 1);
        assert_eq!(parsed.duplicate_rules, 1);
        assert!(
            parsed.diagnostics[0].contains("第 1 条") && parsed.diagnostics[0].contains("规则类型")
        );
        assert!(parsed.diagnostics[1].contains("附加选项"));
        let many = format!("{content}{}", " - UNSUPPORTED,remote,Proxy\n".repeat(220));
        assert_eq!(
            parse_subscription_bundle(&many).unwrap().diagnostics.len(),
            200
        );
    }

    #[test]
    fn custom_group_names_cannot_turn_into_direct_or_reject_rules() {
        for name in [
            "广告放行",
            "直连优先",
            "BYPASS-PROXY",
            "REJECT-备选",
            "日本流媒体",
        ] {
            let bundle = parse_subscription_bundle(&format!(
                "proxies: []\nrules:\n - DOMAIN,example.com,{name}\n"
            ))
            .unwrap();
            assert_eq!(bundle.rules[0].target.kind, TargetKind::Default, "{name}");
        }
        for (name, target) in [
            ("DIRECT", TargetKind::Direct),
            ("REJECT", TargetKind::Reject),
            ("REJECT-DROP", TargetKind::Reject),
        ] {
            assert_eq!(map_imported_target(name).kind, target);
        }
    }

    #[test]
    fn remote_subscriptions_cannot_reference_local_files() {
        let error = parse_subscription_bundle(
            "proxies:\n  - name: evil\n    type: http\n    server: 127.0.0.1\n    port: 8080\n    certificate: /etc/passwd\n",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("本机文件"), "{error}");
    }

    #[test]
    fn regex_import_preserves_commas_and_the_original_target() {
        let bundle = parse_subscription_bundle(
            "proxies: []\nrules:\n  - 'DOMAIN-REGEX,^a{1,3}\\.example\\.com$,REJECT'\n",
        )
        .unwrap();
        assert_eq!(bundle.rules[0].value, "^a{1,3}\\.example\\.com$");
        assert_eq!(bundle.rules[0].target.kind, TargetKind::Reject);
    }

    #[test]
    fn default_group_mappings_do_not_crowd_out_skipped_rule_diagnostics() {
        let mut lines = String::from("proxies: []\nrules:\n");
        for idx in 0..250 {
            lines.push_str(&format!("  - DOMAIN,site-{idx}.example,Apple Push\n"));
        }
        lines.push_str("  - UNSUPPORTED,bad-1.example,Proxy\n");
        lines.push_str("  - GEOIP,INVALID,DIRECT\n");
        lines.push_str("  - DOMAIN,site-0.example,Apple Push\n");

        let parsed = parse_subscription_bundle(&lines).unwrap();
        assert_eq!(parsed.rules.len(), 250);
        assert_eq!(parsed.mapped_default_rules, 250);
        assert_eq!(parsed.skipped_unsupported, 2);
        assert_eq!(parsed.duplicate_rules, 1);
        assert_eq!(parsed.diagnostics.len(), 3);
        assert!(parsed.diagnostics[0].contains("bad-1.example"));
        assert!(parsed.diagnostics[1].contains("INVALID"));
        assert!(parsed.diagnostics[2].contains("重复"));
        assert!(!parsed
            .diagnostics
            .iter()
            .any(|line| line.contains("订阅策略组映射到")));

        let rendered = crate::app::subscription_rule_note(&parsed, parsed.rules.len(), 0).unwrap();
        let rendered_lines = rendered.lines().collect::<Vec<_>>();
        assert!(rendered_lines[0].contains("导入 250 条"));
        assert!(rendered_lines[1].contains("共 250 条订阅策略组规则已映射到 Vela 默认出口"));
        assert_eq!(rendered_lines.len(), 5);
    }

    fn serve_once(response: Vec<u8>) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let _ = stream.read(&mut [0u8; 4096]);
            let _ = stream.write_all(&response);
        });
        format!("http://{address}/subscription")
    }

    #[tokio::test]
    async fn failed_rule_read_does_not_poison_a_later_node_refresh() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/subscription", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for content in [
                "temporarily unavailable",
                "proxies:\n  - {name: Retry, type: ss, server: example.com, port: 443, cipher: aes-128-gcm, password: test}\nrules:\n  - DOMAIN,example.org,DIRECT\n",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                    .unwrap();
                let _ = stream.read(&mut [0u8; 4096]);
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{content}",
                    content.len()
                )
                .unwrap();
            }
        });
        let source = SubscriptionSource {
            enabled: true,
            auto_update: true,
            id: "retry-source".into(),
            name: "Retry".into(),
            url: Some(url),
            content: None,
            created_at: Utc::now(),
            updated_at: None,
            node_count: 0,
            last_error: None,
            import_rules: false,
            rule_count: 0,
            rule_import_note: None,
            usage: None,
            refresh: Default::default(),
        };
        let dir = crate::test_support::TestDir::new();
        assert!(
            read_subscription_bundle(&source, dir.path(), None)
                .await
                .is_err()
        );
        let (parsed, _) = read_subscription_bundle(&source, dir.path(), None)
            .await
            .unwrap();
        assert_eq!(parsed.proxies.len(), 1);
        assert_eq!(parsed.rules.len(), 1);
        server.join().unwrap();
    }

    #[tokio::test]
    async fn subscription_download_rejects_oversized_headers_before_reading_the_body() {
        let url = serve_once(
            b"HTTP/1.1 200 OK\r\nContent-Length: 12582913\r\nConnection: close\r\n\r\n".to_vec(),
        );
        let error = fetch_subscription(&url, None)
            .await
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("12 MB"), "{error}");
    }

    #[tokio::test]
    async fn subscription_download_limits_chunked_responses() {
        let mut response =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
        for _ in 0..13 {
            response.extend_from_slice(b"100000\r\n");
            response.resize(response.len() + 1024 * 1024, b'x');
            response.extend_from_slice(b"\r\n");
        }
        response.extend_from_slice(b"0\r\n\r\n");
        let url = serve_once(response);
        let error = fetch_subscription(&url, None)
            .await
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("12 MB"), "{error}");
    }

    #[test]
    fn parses_clash_yaml() {
        let text = r#"
proxies:
  - name: Tokyo 01
    type: ss
    server: example.com
    port: 443
    cipher: aes-128-gcm
    password: secret
"#;
        let nodes = parse_subscription(text).unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].name, "Tokyo 01");
        assert_eq!(nodes[0].protocol, "ss");
    }

    #[test]
    fn parses_base64_vmess() {
        let json = r#"{"v":"2","ps":"US Node","add":"1.2.3.4","port":"443","id":"11111111-1111-1111-1111-111111111111","aid":"0","net":"ws","host":"example.com","path":"/ws","tls":"tls","sni":"example.com"}"#;
        let encoded = STANDARD.encode(json);
        let nodes = parse_subscription(&format!("vmess://{encoded}")).unwrap();
        assert_eq!(nodes[0].name, "US Node");
        assert_eq!(nodes[0].protocol, "vmess");
    }

    #[test]
    fn parses_ss_sip002() {
        let userinfo = STANDARD.encode("aes-128-gcm:pass word");
        let link = format!(
            "ss://{}@example.com:8388#{}",
            userinfo,
            percent_encoding::utf8_percent_encode("日本 01", percent_encoding::NON_ALPHANUMERIC)
        );
        let node = parse_share_link(&link).unwrap().unwrap();
        assert_eq!(node.name, "日本 01");
        assert_eq!(node.port, 8388);
    }

    #[test]
    fn malformed_share_links_reject_the_batch_regardless_of_order() {
        let valid = format!(
            "ss://{}@example.com:8388#Valid",
            STANDARD.encode("aes-128-gcm:password")
        );
        let invalid = "vmess://NOT-BASE64";
        assert!(
            parse_share_links(&format!("{valid}\n{invalid}"))
                .unwrap_err()
                .to_string()
                .contains("第 2 行")
        );
        assert!(
            parse_share_links(&format!("{invalid}\n{valid}"))
                .unwrap_err()
                .to_string()
                .contains("第 1 行")
        );
        assert_eq!(
            parse_share_links(&format!("# a comment\n\n{valid}"))
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn parses_vless_reality() {
        let link = "vless://11111111-1111-1111-1111-111111111111@example.com:443?security=reality&pbk=abc&sid=12&sni=www.example.com&type=grpc&serviceName=svc#Reality";
        let node = parse_share_link(link).unwrap().unwrap();
        assert_eq!(node.name, "Reality");
        assert_eq!(node.protocol, "vless");
    }

    #[test]
    fn normalizes_alpn_to_sequence() {
        let link = "anytls://secret@example.com:443?alpn=h2,http/1.1&sni=example.com#AnyTLS";
        let node = parse_share_link(link).unwrap().unwrap();
        let proxy = node.proxy.as_mapping().unwrap();
        let alpn = proxy
            .get(Value::String("alpn".into()))
            .and_then(Value::as_sequence)
            .unwrap();
        let protocols = alpn.iter().filter_map(Value::as_str).collect::<Vec<_>>();
        assert_eq!(protocols, vec!["h2", "http/1.1"]);
    }

    #[test]
    fn base64_subscription_works() {
        let yaml = "proxies:\n  - name: A\n    type: trojan\n    server: a.com\n    port: 443\n    password: p\n";
        let encoded = STANDARD.encode(yaml);
        let nodes = parse_subscription(&encoded).unwrap();
        assert_eq!(nodes.len(), 1);
    }

    #[test]
    fn subscription_metadata_headers_do_not_relax_manual_link_validation() {
        let link = "ss://YWVzLTEyOC1nY206c2VjcmV0@example.com:443#Example";
        let text = format!("REMARKS=Example%20feed\nMAX=10\n{link}\n");
        for input in [
            text.clone(),
            STANDARD.encode(&text),
            URL_SAFE_NO_PAD.encode(&text),
        ] {
            let parsed = parse_subscription_bundle(&input).unwrap();
            assert_eq!(parsed.proxies.len(), 1);
            assert_eq!(parsed.proxies[0].name, "Example");
            assert!(parsed.rules.is_empty());
        }
        assert!(parse_share_links(&text).is_err());
        for text in [
            format!("unknown metadata\n{link}"),
            format!("MAX=invalid\n{link}"),
            format!("{link}\nREMARKS=late"),
            "REMARKS=empty feed\nMAX=0".into(),
        ] {
            assert!(parse_subscription_bundle(&text).is_err());
        }
        let error = parse_subscription_bundle(&format!("REMARKS=Feed\n{link}\ninvalid"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("第 3 行"), "{error}");
    }

    #[test]
    fn parses_subscription_userinfo_header() {
        let usage = parse_subscription_userinfo(
            "upload=1073741824; download=5368709120; total=107374182400; expire=1798761600",
        )
        .unwrap();
        assert_eq!(usage.upload_bytes, 1_073_741_824);
        assert_eq!(usage.download_bytes, 5_368_709_120);
        assert_eq!(usage.total_bytes, 107_374_182_400);
        assert_eq!(
            usage.expires_at.map(|value| value.timestamp()),
            Some(1_798_761_600)
        );
    }

    #[test]
    fn subscription_userinfo_supports_unlimited_and_millisecond_expiry() {
        let usage =
            parse_subscription_userinfo("upload=0; download=1024; total=0; expire=1798761600000")
                .unwrap();
        assert_eq!(usage.total_bytes, 0);
        assert_eq!(
            usage.expires_at.map(|value| value.timestamp()),
            Some(1_798_761_600)
        );
        assert!(parse_subscription_userinfo("unknown=1").is_none());
    }

    #[test]
    fn imports_supported_subscription_rules_and_skips_catch_all() {
        let text = r#"
proxies:
  - name: Tokyo 01
    type: ss
    server: example.com
    port: 443
    cipher: aes-128-gcm
    password: secret
proxy-groups:
  - name: PROXY
    type: select
    proxies: [Tokyo 01]
rules:
  - DOMAIN-SUFFIX,example.org,PROXY
  - IP-CIDR,10.0.0.0/8,DIRECT,no-resolve
  - RULE-SET,ads,REJECT
  - MATCH,PROXY
"#;
        let bundle = parse_subscription_bundle(text).unwrap();
        assert_eq!(bundle.proxies.len(), 1);
        assert_eq!(bundle.rules.len(), 3);
        assert_eq!(bundle.skipped_catch_all, 1);
        assert_eq!(bundle.skipped_unsupported, 0);
        assert_eq!(bundle.rules[2].match_type, MatchType::RuleSet);
        assert_eq!(bundle.rules[0].match_type, MatchType::DomainSuffix);
        assert_eq!(bundle.rules[0].target.kind, TargetKind::Default);
        assert_eq!(bundle.rules[1].target.kind, TargetKind::Direct);
    }

    #[test]
    fn imported_duplicates_preserve_case_sensitive_regex_and_conflicting_targets() {
        let text = "proxies: []\nrules:\n  - DOMAIN-SUFFIX,Example.COM,DIRECT\n  - DOMAIN-SUFFIX,example.com,DIRECT\n  - DOMAIN-SUFFIX,example.com,REJECT\n  - DOMAIN-REGEX,^Example,DIRECT\n  - DOMAIN-REGEX,^example,DIRECT\n";
        let bundle = parse_subscription_bundle(text).unwrap();
        assert_eq!(bundle.duplicate_rules, 1);
        assert_eq!(bundle.rules.len(), 4);
    }
}

#[cfg(test)]
mod audit_additional {
    use super::*;
    #[test]
    fn rejects_unknown_transports_and_decodes_auth_exactly_once() {
        let prefix = "vless://bb584f40-c0fb-4f5f-ae37-785d8e180a6c@example.com:443";
        assert!(parse_share_links(&format!("{prefix}?type=unknown")).is_err());
        assert!(parse_share_links(&format!("{prefix}?type=xhttp&extra=%7B%7D")).is_err());
        for (userinfo, expected) in [
            ("alice:secret", "alice:secret"),
            ("alice%3Asecret", "alice:secret"),
            ("a%40b:p%3Aa%25ss", "a@b:p:a%ss"),
            ("plain%253Apass", "plain%3Apass"),
        ] {
            let nodes =
                parse_share_links(&format!("hysteria2://{userinfo}@example.com:443")).unwrap();
            assert_eq!(nodes[0].proxy["password"].as_str(), Some(expected));
        }
        let nodes = parse_share_links(&format!(
            "{prefix}?type=tcp&headerType=http&host=cdn.example&path=%2Fgateway"
        ))
        .unwrap();
        assert_eq!(nodes[0].proxy["network"].as_str(), Some("http"));
        assert_eq!(
            nodes[0].proxy["http-opts"]["path"][0].as_str(),
            Some("/gateway")
        );
    }
    #[test]
    fn audit_xhttp_link_must_preserve_transport() {
        let Ok(nodes) = parse_share_links(
            "vless://bb584f40-c0fb-4f5f-ae37-785d8e180a6c@example.com:443?security=tls&type=xhttp&host=cdn.example&path=%2Fgateway&mode=packet-up#XHTTP",
        ) else {
            return;
        };
        // An explicit unsupported-transport error is also safe; silent TCP is not.
        assert_eq!(
            nodes[0].proxy["network"].as_str(),
            Some("xhttp"),
            "xhttp was silently converted to TCP"
        );
        assert_eq!(
            nodes[0].proxy["xhttp-opts"]["host"].as_str(),
            Some("cdn.example")
        );
        assert_eq!(
            nodes[0].proxy["xhttp-opts"]["path"].as_str(),
            Some("/gateway")
        );
        assert_eq!(
            nodes[0].proxy["xhttp-opts"]["mode"].as_str(),
            Some("packet-up")
        );
    }
    #[test]
    fn audit_hysteria2_userpass_must_preserve_complete_auth() {
        let nodes = parse_share_links("hysteria2://alice:secret@example.com:443#HY2").unwrap();
        assert_eq!(nodes[0].proxy["password"].as_str(), Some("alice:secret"));
    }
}
