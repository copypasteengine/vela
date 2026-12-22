use super::{
    MAX_IMPORTED_RULES, ParsedProxy, ParsedSubscription, ParsedSubscriptionRule,
    decode_base64_text, parse_share_links,
};
use crate::models::{MatchType, RuleTarget, TargetKind};
use anyhow::{Context, Result, bail};
use serde_yaml::Value;
use std::collections::{HashMap, HashSet};

#[cfg(test)]
pub fn parse_subscription(input: &str) -> Result<Vec<ParsedProxy>> {
    Ok(parse_subscription_bundle(input)?.proxies)
}

pub fn parse_subscription_bundle(input: &str) -> Result<ParsedSubscription> {
    let mut bundle = parse_subscription_bundle_inner(input)?;
    let mut stripped_ifaces = 0usize;
    for node in &mut bundle.proxies {
        strip_remote_file_references(&mut node.proxy)?;
        if strip_remote_interface_binding(&mut node.proxy) {
            stripped_ifaces += 1;
        }
    }
    if stripped_ifaces > 0 {
        bundle.diagnostics.push(format!(
            "已移除订阅中 {stripped_ifaces} 个节点自带的本机网卡绑定（interface-name），避免跨设备失效"
        ));
    }
    Ok(bundle)
}

fn strip_remote_interface_binding(proxy: &mut Value) -> bool {
    let Some(map) = proxy.as_mapping_mut() else {
        return false;
    };
    map.remove(Value::String("interface-name".into())).is_some()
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
            mapped_direct_rules: 0,
            mapped_reject_rules: 0,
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
                mapped_direct_rules: 0,
                mapped_reject_rules: 0,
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
            "wireguard://",
            "wg://",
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
    let mut groups = ImportedGroups::new();
    let (items, rules): (Vec<Value>, Vec<String>) = match value {
        Value::Mapping(mapping) => {
            validate_clash_mapping(&mapping)?;
            groups = imported_groups(&mapping);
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
        mapped_direct_rules: 0,
        mapped_reject_rules: 0,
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
        match parse_subscription_rule(&raw, &groups) {
            ParsedRuleOutcome::Rule {
                rule,
                mapped_from_group,
            } => {
                let candidate = crate::models::RouteRule {
                    id: "validate".into(),
                    enabled: true,
                    match_type: rule.match_type,
                    value: rule.value.clone(),
                    target: rule.target.clone(),
                    outbound_interface: None,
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
                    if mapped_from_group {
                        match rule.target.kind {
                            TargetKind::Direct => parsed.mapped_direct_rules += 1,
                            TargetKind::Reject => parsed.mapped_reject_rules += 1,
                            TargetKind::Default => parsed.mapped_default_rules += 1,
                            TargetKind::Region | TargetKind::Node => {}
                        }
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
    Rule {
        rule: ParsedSubscriptionRule,
        mapped_from_group: bool,
    },
    CatchAll,
    Unsupported(&'static str),
}

fn parse_subscription_rule(raw: &str, groups: &ImportedGroups) -> ParsedRuleOutcome {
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
        "SRC-IP-CIDR" | "SRC-IP-CIDR6" => MatchType::SrcIpCidr,
        "GEOIP" => MatchType::GeoIp,
        "GEOSITE" => MatchType::GeoSite,
        "RULE-SET" => MatchType::RuleSet,
        "DST-PORT" => MatchType::DstPort,
        "IN-NAME" => MatchType::InName,
        "IN-PORT" => MatchType::InPort,
        "NETWORK" => MatchType::Network,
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
        let stripped = value
            .strip_prefix("+.")
            .or_else(|| value.strip_prefix("*."))
            .or_else(|| value.strip_prefix('.'))
            .unwrap_or(&value);
        let stripped = stripped.strip_suffix('.').unwrap_or(stripped);
        value = stripped.to_string();
    }
    if value.is_empty() {
        return ParsedRuleOutcome::Unsupported("规则格式或参数无效");
    }
    let mapped_from_group = !is_builtin_target(raw_target);
    let target = map_imported_target_with_groups(raw_target, groups);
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
    ParsedRuleOutcome::Rule {
        rule,
        mapped_from_group,
    }
}

/// Policy group declared by the subscription.
struct ImportedGroup {
    kind: String,
    members: Vec<String>,
    has_providers: bool,
}

type ImportedGroups = HashMap<String, ImportedGroup>;

fn imported_groups(mapping: &serde_yaml::Mapping) -> ImportedGroups {
    let mut groups = ImportedGroups::new();
    let Some(Value::Sequence(items)) = mapping.get(Value::String("proxy-groups".into())) else {
        return groups;
    };
    for item in items {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let kind = item
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("select")
            .trim()
            .to_ascii_lowercase();
        let members = item
            .get("proxies")
            .and_then(Value::as_sequence)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(|member| member.trim().to_string())
                    .filter(|member| !member.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let has_providers = match item.get("use") {
            Some(Value::Sequence(list)) => list
                .iter()
                .filter_map(Value::as_str)
                .any(|provider| !provider.trim().is_empty()),
            Some(Value::String(provider)) => !provider.trim().is_empty(),
            _ => false,
        };
        groups.insert(
            name.trim().to_string(),
            ImportedGroup {
                kind,
                members,
                has_providers,
            },
        );
    }
    groups
}

fn is_builtin_target(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_uppercase().as_str(),
        "DIRECT" | "REJECT" | "REJECT-DROP"
    )
}

/// Conservative exact-name semantic fallback used ONLY when the subscription
/// YAML omits `proxy-groups` entirely. Ambiguous custom names (e.g. "广告放行",
/// "直连优先", "REJECT-备选") intentionally remain on Default.
fn fallback_group_name_kind(raw: &str) -> TargetKind {
    let normalized = raw
        .trim()
        .trim_matches(|ch: char| !ch.is_alphanumeric())
        .trim();
    if normalized.is_empty() {
        return TargetKind::Default;
    }
    match normalized.to_ascii_lowercase().as_str() {
        "全球直连" | "国内直连" | "本地直连" | "直连" | "局域网" | "direct" | "lan" | "domestic" => {
            TargetKind::Direct
        }
        "全球拦截"
        | "广告拦截"
        | "应用净化"
        | "隐私防护"
        | "广告过滤"
        | "拦截"
        | "reject"
        | "adblock"
        | "adguard" => TargetKind::Reject,
        _ => TargetKind::Default,
    }
}

/// Rules in real subscriptions usually target policy groups such as
/// "🎯 全球直连" (select: DIRECT, 节点选择) rather than DIRECT itself. Resolve a
/// group to the route it uses by default so direct and block rules are not
/// silently turned into proxy rules. Unknown or mixed groups stay on the
/// default exit, matching the previous behaviour.
fn map_imported_target_with_groups(raw: &str, groups: &ImportedGroups) -> RuleTarget {
    let kind = resolve_group_kind(raw.trim(), groups, &mut HashSet::new());
    RuleTarget { kind, value: None }
}

fn resolve_group_kind(
    name: &str,
    groups: &ImportedGroups,
    visiting: &mut HashSet<String>,
) -> TargetKind {
    let direct = map_imported_target(name).kind;
    if direct != TargetKind::Default {
        return direct;
    }
    let Some(group) = groups.get(name) else {
        return if groups.is_empty() {
            fallback_group_name_kind(name)
        } else {
            TargetKind::Default
        };
    };
    if group.members.is_empty() || !visiting.insert(name.to_string()) {
        return TargetKind::Default;
    }
    let resolved = match group.kind.as_str() {
        // A select group starts on its first explicit member.
        "select" => resolve_group_kind(&group.members[0], groups, visiting),
        // Automatic groups only have a fixed meaning when every member agrees
        // and no external proxy-providers are mixed into the pool.
        "url-test" | "fallback" | "load-balance" => {
            if group.has_providers {
                TargetKind::Default
            } else {
                let kinds = group
                    .members
                    .iter()
                    .map(|member| resolve_group_kind(member, groups, visiting))
                    .collect::<Vec<_>>();
                if kinds.iter().all(|kind| *kind == kinds[0]) {
                    kinds[0]
                } else {
                    TargetKind::Default
                }
            }
        }
        _ => TargetKind::Default,
    };
    visiting.remove(name);
    resolved
}

pub(super) fn map_imported_target(raw: &str) -> RuleTarget {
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

#[cfg(test)]
mod interface_sanitization_tests {
    use super::*;

    #[test]
    fn strips_interface_name_from_remote_subscription_proxies_with_diagnostic() {
        let yaml = r#"
proxies:
  - name: node-a
    type: ss
    server: 198.51.100.1
    port: 443
    cipher: aes-128-gcm
    password: secret
    interface-name: eth9
  - name: node-b
    type: ss
    server: 198.51.100.2
    port: 443
    cipher: aes-128-gcm
    password: secret
"#;
        let bundle = parse_subscription_bundle(yaml).unwrap();
        assert_eq!(bundle.proxies.len(), 2);
        assert!(bundle.proxies[0].proxy.get("interface-name").is_none());
        assert!(
            bundle
                .diagnostics
                .iter()
                .any(|d| d.contains("1 个节点") && d.contains("interface-name")),
            "diagnostics={:?}",
            bundle.diagnostics
        );
    }
}
