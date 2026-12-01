use crate::{
    models::{DefaultFallback, MatchType, RuleTarget, StoredState, TargetKind},
    rule_resources::{Behavior, Resource},
};
use anyhow::{Context, Result, bail};
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::Path,
};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleTestInput {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub process: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub network: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleTestMatch {
    pub rule_id: String,
    pub priority: usize,
    pub match_type: MatchType,
    pub value: String,
    pub target: RuleTarget,
    pub source_name: Option<String>,
    pub matched_entry: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleTestResult {
    pub normalized_domain: Option<String>,
    pub normalized_ip: Option<String>,
    pub normalized_process: Option<String>,
    pub normalized_port: Option<u16>,
    pub normalized_network: Option<String>,
    pub routing_mode: String,
    pub effective_target: RuleTarget,
    pub effective_reason: String,
    pub matched_rule: Option<RuleTestMatch>,
    pub skipped_ip_rules: usize,
    pub geoip_country: Option<String>,
    pub geoip_available: bool,
    pub notes: Vec<String>,
}

struct ParsedTarget {
    domain: Option<String>,
    ip: Option<IpAddr>,
    process_name: Option<String>,
    process_path: Option<String>,
    port: Option<u16>,
    network: Option<String>,
}

fn extract_port_from_target(raw: &str) -> Option<u16> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("://") {
        let url = url::Url::parse(trimmed).ok()?;
        return url.port_or_known_default();
    }
    let before_slash = trimmed.split(['/', '?', '#']).next().unwrap_or(trimmed);
    if let Some(rest) = before_slash.strip_prefix('[') {
        let (_, tail) = rest.split_once(']')?;
        return tail.strip_prefix(':')?.parse::<u16>().ok().filter(|&p| p >= 1);
    }
    if before_slash.matches(':').count() == 1 {
        let (_, port_raw) = before_slash.split_once(':')?;
        return port_raw.parse::<u16>().ok().filter(|&p| p >= 1);
    }
    None
}

fn strip_host_port(raw: &str) -> &str {
    if let Some(rest) = raw.strip_prefix('[') {
        if let Some((host, _)) = rest.split_once(']') {
            return host;
        }
    }
    if raw.matches(':').count() == 1 {
        if let Some((host, port)) = raw.split_once(':') {
            if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
                return host;
            }
        }
    }
    raw
}

fn parse_ip_maybe_port(raw: &str) -> Option<IpAddr> {
    if let Ok(ip) = raw.parse::<IpAddr>() {
        return Some(ip);
    }
    strip_host_port(raw).parse::<IpAddr>().ok()
}

fn looks_like_path(raw: &str) -> bool {
    raw.starts_with('/')
        || raw.starts_with('\\')
        || (raw.len() >= 3
            && raw.as_bytes()[0].is_ascii_alphabetic()
            && raw.as_bytes()[1] == b':'
            && matches!(raw.as_bytes()[2], b'\\' | b'/'))
}

fn extract_process_name(raw: &str) -> String {
    raw.rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim()
        .to_string()
}

fn normalize_domain(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let host = if trimmed.contains("://") {
        let url = url::Url::parse(trimmed).ok()?;
        url.host_str()?.to_string()
    } else {
        let before_slash = trimmed.split(['/', '?', '#']).next().unwrap_or(trimmed);
        strip_host_port(before_slash).to_string()
    };
    let clean = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if clean.is_empty() || clean.chars().any(char::is_whitespace) {
        None
    } else {
        Some(clean)
    }
}

fn parse_target(input: &RuleTestInput) -> Result<ParsedTarget> {
    let explicit_ip = input
        .ip
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| parse_ip_maybe_port(s).context("IP 地址格式不正确"))
        .transpose()?;

    let explicit_process = input
        .process
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let query = input.query.trim();
    let mut domain = None;
    let mut query_ip = None;
    let mut query_process = None;

    if !query.is_empty() {
        if let Some(ip) = parse_ip_maybe_port(query) {
            query_ip = Some(ip);
        } else if looks_like_path(query) {
            query_process = Some(query.to_string());
        } else {
            let parsed_domain = normalize_domain(query).context("测试目标格式不正确")?;
            let is_single_token = !query.contains("://")
                && !query.contains('/')
                && !query.contains('\\')
                && !parsed_domain.contains('.');
            let is_exec_suffix = parsed_domain.ends_with(".exe")
                || parsed_domain.ends_with(".app");
            if explicit_process.is_none() && (is_single_token || is_exec_suffix) {
                query_process = Some(query.to_string());
            }
            if !is_exec_suffix {
                domain = Some(parsed_domain);
            }
        }
    }

    let explicit_network = input
        .network
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            crate::models::normalize_network_spec(s)
                .map_err(|error| anyhow::anyhow!(error))
        })
        .transpose()?;

    if let Some(port) = input.port {
        anyhow::ensure!(port >= 1, "测试端口需为 1–65535 的整数");
    }

    let ip = explicit_ip.or(query_ip);
    let process_raw = explicit_process.or(query_process);
    let port = input
        .port
        .or_else(|| extract_port_from_target(query))
        .or_else(|| input.ip.as_deref().and_then(extract_port_from_target));
    if domain.is_none()
        && ip.is_none()
        && process_raw.is_none()
        && port.is_none()
        && explicit_network.is_none()
    {
        bail!("请输入要测试的域名、IP、进程、端口或协议");
    }

    let (process_name, process_path) = match process_raw {
        Some(raw) => {
            let name = extract_process_name(&raw);
            let path = looks_like_path(&raw).then_some(raw);
            (Some(name), path)
        }
        None => (None, None),
    };

    Ok(ParsedTarget {
        domain,
        ip,
        process_name,
        process_path,
        port,
        network: explicit_network,
    })
}

fn is_private_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || (o[0] == 100 && (64..=127).contains(&o[1]))
}

fn is_private_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_private_v4(v4);
    }
    let s = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
}

fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_v4(v4),
        IpAddr::V6(v6) => is_private_v6(v6),
    }
}

fn extract_iso_code(val: &serde_json::Value) -> Option<String> {
    if let Some(code) = val.as_str() {
        let trimmed = code.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_ascii_uppercase());
        }
    }
    for path in [
        ["country", "iso_code"],
        ["registered_country", "iso_code"],
        ["represented_country", "iso_code"],
    ] {
        if let Some(code) = val
            .get(path[0])
            .and_then(|v| v.get(path[1]))
            .and_then(|v| v.as_str())
        {
            let trimmed = code.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_ascii_uppercase());
            }
        }
    }
    None
}

fn lookup_geoip(geoip_path: &Path, ip: IpAddr) -> Option<String> {
    let reader = maxminddb::Reader::open_readfile(geoip_path).ok()?;
    let value: Option<serde_json::Value> = reader.lookup(ip).ok()?;
    value.as_ref().and_then(extract_iso_code)
}

fn match_domain_suffix(domain: &str, suffix: &str) -> bool {
    let clean = suffix
        .trim()
        .trim_start_matches("+.")
        .trim_start_matches("*.")
        .trim_start_matches('.')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if clean.is_empty() {
        return false;
    }
    domain == clean
        || (domain.len() > clean.len()
            && domain.ends_with(&clean)
            && domain.as_bytes()[domain.len() - clean.len() - 1] == b'.')
}

fn match_wildcard_domain(domain: &str, pattern: &str) -> bool {
    let domain_labels: Vec<&str> = domain.split('.').collect();
    let pat_labels: Vec<&str> = pattern.trim_end_matches('.').split('.').collect();
    if pat_labels.len() != domain_labels.len() {
        return false;
    }
    pat_labels.iter().zip(domain_labels.iter()).all(|(&p, &d)| {
        if p == "*" {
            !d.is_empty()
        } else {
            p.eq_ignore_ascii_case(d)
        }
    })
}

fn match_domain_resource_entry(domain: &str, entry: &str) -> bool {
    let p = entry.trim().trim_end_matches('.').to_ascii_lowercase();
    if p.is_empty() {
        return false;
    }
    if let Some(rest) = p.strip_prefix("+.") {
        return match_domain_suffix(domain, rest);
    }
    if let Some(rest) = p.strip_prefix('.') {
        return domain.len() > rest.len()
            && domain.ends_with(rest)
            && domain.as_bytes()[domain.len() - rest.len() - 1] == b'.';
    }
    if p.contains('*') {
        return match_wildcard_domain(domain, &p);
    }
    domain == p
}

fn match_process(candidate: &str, rule_value: &str) -> bool {
    if cfg!(target_os = "windows") {
        candidate.eq_ignore_ascii_case(rule_value.trim())
    } else {
        candidate == rule_value.trim()
    }
}

fn match_dst_port(port: u16, spec: &str) -> bool {
    for part in spec.trim().split('/') {
        let part = part.trim();
        if let Some((start, end)) = part.split_once('-') {
            if let (Ok(s), Ok(e)) = (start.parse::<u16>(), end.parse::<u16>()) {
                if port >= s && port <= e {
                    return true;
                }
            }
        } else if let Ok(exact) = part.parse::<u16>() {
            if port == exact {
                return true;
            }
        }
    }
    false
}

enum AtomicMatch {
    Matched,
    SkippedIp,
    NoMatch,
}

fn evaluate_atomic(
    match_type: MatchType,
    value: &str,
    target: &ParsedTarget,
    geoip_country: Option<&str>,
) -> AtomicMatch {
    match match_type {
        MatchType::Domain => {
            let clean = value
                .trim()
                .trim_end_matches('.')
                .to_ascii_lowercase();
            if target.domain.as_deref() == Some(clean.as_str()) {
                AtomicMatch::Matched
            } else {
                AtomicMatch::NoMatch
            }
        }
        MatchType::DomainSuffix => {
            if target
                .domain
                .as_deref()
                .is_some_and(|d| match_domain_suffix(d, value))
            {
                AtomicMatch::Matched
            } else {
                AtomicMatch::NoMatch
            }
        }
        MatchType::DomainKeyword => {
            let needle = value.trim().to_ascii_lowercase();
            if !needle.is_empty()
                && target.domain.as_deref().is_some_and(|d| d.contains(&needle))
            {
                AtomicMatch::Matched
            } else {
                AtomicMatch::NoMatch
            }
        }
        MatchType::DomainRegex => {
            if let (Some(domain), Ok(re)) = (target.domain.as_deref(), regex::Regex::new(value.trim())) {
                if re.is_match(domain) {
                    return AtomicMatch::Matched;
                }
            }
            AtomicMatch::NoMatch
        }
        MatchType::IpCidr | MatchType::IpCidr6 => {
            if let Some(ip) = target.ip {
                if value
                    .trim()
                    .parse::<IpNet>()
                    .is_ok_and(|net| net.contains(&ip))
                {
                    AtomicMatch::Matched
                } else {
                    AtomicMatch::NoMatch
                }
            } else if target.domain.is_some() {
                AtomicMatch::SkippedIp
            } else {
                AtomicMatch::NoMatch
            }
        }
        MatchType::GeoIp => {
            if let Some(ip) = target.ip {
                let code = value.trim();
                let hit = if code.eq_ignore_ascii_case("PRIVATE") || code.eq_ignore_ascii_case("LAN") {
                    is_private_ip(ip)
                } else {
                    geoip_country.is_some_and(|c| c.eq_ignore_ascii_case(code))
                };
                if hit {
                    AtomicMatch::Matched
                } else {
                    AtomicMatch::NoMatch
                }
            } else if target.domain.is_some() {
                AtomicMatch::SkippedIp
            } else {
                AtomicMatch::NoMatch
            }
        }
        MatchType::ProcessName => {
            if target
                .process_name
                .as_deref()
                .is_some_and(|p| match_process(p, value))
            {
                AtomicMatch::Matched
            } else {
                AtomicMatch::NoMatch
            }
        }
        MatchType::ProcessPath => {
            if target
                .process_path
                .as_deref()
                .is_some_and(|p| match_process(p, value))
            {
                AtomicMatch::Matched
            } else {
                AtomicMatch::NoMatch
            }
        }
        MatchType::DstPort => {
            if target.port.is_some_and(|p| match_dst_port(p, value)) {
                AtomicMatch::Matched
            } else {
                AtomicMatch::NoMatch
            }
        }
        MatchType::Network => {
            if target
                .network
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(value.trim()))
            {
                AtomicMatch::Matched
            } else {
                AtomicMatch::NoMatch
            }
        }
        MatchType::GeoSite | MatchType::RuleSet => AtomicMatch::NoMatch,
    }
}

fn parse_classical_line(line: &str) -> Option<(MatchType, &str)> {
    let (kind, rest) = line.split_once(',')?;
    let match_type = match kind.trim() {
        "DOMAIN" => MatchType::Domain,
        "DOMAIN-SUFFIX" => MatchType::DomainSuffix,
        "DOMAIN-KEYWORD" => MatchType::DomainKeyword,
        "DOMAIN-REGEX" => MatchType::DomainRegex,
        "IP-CIDR" => MatchType::IpCidr,
        "IP-CIDR6" => MatchType::IpCidr6,
        "GEOIP" => MatchType::GeoIp,
        "PROCESS-NAME" => MatchType::ProcessName,
        "PROCESS-PATH" => MatchType::ProcessPath,
        "DST-PORT" => MatchType::DstPort,
        "NETWORK" => MatchType::Network,
        _ => return None,
    };
    let val = if match_type.supports_resolution() {
        rest.strip_suffix(",no-resolve").unwrap_or(rest)
    } else {
        rest
    };
    Some((match_type, val))
}

fn evaluate_resource(
    resource: &Resource,
    target: &ParsedTarget,
    geoip_country: Option<&str>,
) -> (Option<String>, bool) {
    match resource.behavior {
        Behavior::Domain => {
            if let Some(domain) = target.domain.as_deref() {
                for line in &resource.payload {
                    if match_domain_resource_entry(domain, line) {
                        return (Some(line.clone()), false);
                    }
                }
            }
            (None, false)
        }
        Behavior::Ipcidr => {
            if let Some(ip) = target.ip {
                for line in &resource.payload {
                    if line.trim().parse::<IpNet>().is_ok_and(|net| net.contains(&ip)) {
                        return (Some(line.clone()), false);
                    }
                }
                (None, false)
            } else {
                (None, target.domain.is_some() && !resource.payload.is_empty())
            }
        }
        Behavior::Classical => {
            let mut saw_ip = false;
            for line in &resource.payload {
                let Some((mt, val)) = parse_classical_line(line) else {
                    continue;
                };
                match evaluate_atomic(mt, val, target, geoip_country) {
                    AtomicMatch::Matched => return (Some(line.clone()), false),
                    AtomicMatch::SkippedIp => saw_ip = true,
                    AtomicMatch::NoMatch => {}
                }
            }
            (None, saw_ip)
        }
    }
}

pub fn evaluate(data: &StoredState, data_dir: &Path, input: RuleTestInput) -> Result<RuleTestResult> {
    let target = parse_target(&input)?;
    let geoip_path = crate::geodata::path(data_dir);
    let geoip_file_exists = geoip_path.is_file();
    let geoip_available = geoip_file_exists && data.geoip.enabled;
    let geoip_country = if geoip_available {
        target.ip.and_then(|ip| lookup_geoip(&geoip_path, ip))
    } else {
        None
    };

    let paused = data.rule_pause_reasons_with_geo(!geoip_file_exists);
    let source_names = data
        .subscriptions
        .iter()
        .map(|s| (s.id.as_str(), s.name.as_str()))
        .collect::<HashMap<_, _>>();

    let mut matched_rule: Option<RuleTestMatch> = None;
    let mut skipped_ip_rules: usize = 0;

    for (index, rule) in data.ordered_rules().into_iter().enumerate() {
        if paused.contains_key(&rule.id) {
            continue;
        }
        let source_name = rule
            .subscription_id
            .as_deref()
            .and_then(|id| source_names.get(id).copied())
            .map(str::to_owned);

        match rule.match_type {
            MatchType::GeoSite | MatchType::RuleSet => {
                if let Some(key) = crate::rule_resources::key(rule.match_type, &rule.value) {
                    if let Some(resource) = data.rule_resources.get(&key) {
                        let (entry, skipped_ip) =
                            evaluate_resource(resource, &target, geoip_country.as_deref());
                        if let Some(entry) = entry {
                            matched_rule = Some(RuleTestMatch {
                                rule_id: rule.id.clone(),
                                priority: index + 1,
                                match_type: rule.match_type,
                                value: rule.value.clone(),
                                target: rule.target.clone(),
                                source_name,
                                matched_entry: Some(entry),
                            });
                            break;
                        }
                        if skipped_ip {
                            skipped_ip_rules += 1;
                        }
                    }
                }
            }
            _ => match evaluate_atomic(rule.match_type, &rule.value, &target, geoip_country.as_deref()) {
                AtomicMatch::Matched => {
                    matched_rule = Some(RuleTestMatch {
                        rule_id: rule.id.clone(),
                        priority: index + 1,
                        match_type: rule.match_type,
                        value: rule.value.clone(),
                        target: rule.target.clone(),
                        source_name,
                        matched_entry: None,
                    });
                    break;
                }
                AtomicMatch::SkippedIp => skipped_ip_rules += 1,
                AtomicMatch::NoMatch => {}
            },
        }
    }

    let (routing_mode, effective_target, effective_reason) = if data.direct_only {
        (
            "direct".to_string(),
            RuleTarget {
                kind: TargetKind::Direct,
                value: None,
            },
            "当前为全部直连模式，所有分流规则已暂停".to_string(),
        )
    } else if data.global_proxy {
        (
            "global".to_string(),
            RuleTarget {
                kind: TargetKind::Default,
                value: None,
            },
            "当前为全局代理模式，流量直接走默认代理出口".to_string(),
        )
    } else if let Some(hit) = &matched_rule {
        (
            "split".to_string(),
            hit.target.clone(),
            format!("命中第 {} 条规则", hit.priority),
        )
    } else {
        (
            "split".to_string(),
            match data.fallback {
                DefaultFallback::Direct => RuleTarget {
                    kind: TargetKind::Direct,
                    value: None,
                },
                DefaultFallback::Proxy => RuleTarget {
                    kind: TargetKind::Default,
                    value: None,
                },
            },
            "未命中任何规则，走默认兜底出口".to_string(),
        )
    };

    let mut notes = Vec::new();
    if routing_mode == "split" && skipped_ip_rules > 0 {
        notes.push(format!(
            "离线仿真不做 DNS 解析，已跳过 {skipped_ip_rules} 条 IP / GeoIP 规则；可附加 IP 一并测试。"
        ));
    }
    if target.ip.is_some()
        && !geoip_file_exists
        && data
            .rules
            .iter()
            .any(|r| r.enabled && r.match_type == MatchType::GeoIp)
    {
        notes.push("本地尚未安装 GeoIP 数据库，IP 归属国规则已暂停。".to_string());
    }

    Ok(RuleTestResult {
        normalized_domain: target.domain,
        normalized_ip: target.ip.map(|ip| ip.to_string()),
        normalized_process: target.process_path.or(target.process_name),
        normalized_port: target.port,
        normalized_network: target.network,
        routing_mode,
        effective_target,
        effective_reason,
        matched_rule,
        skipped_ip_rules,
        geoip_country,
        geoip_available,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{MatchType, RouteRule, RuleTarget};
    use crate::test_support::{self, TestDir};
    use chrono::Utc;

    fn local_rule(id: &str, match_type: MatchType, value: &str, target: RuleTarget) -> RouteRule {
        RouteRule {
            id: id.into(),
            match_type,
            value: value.into(),
            target,
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        }
    }

    #[test]
    fn evaluates_domains_urls_cidrs_processes_and_resources() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.direct_only = false;
        data.global_proxy = false;
        data.fallback = DefaultFallback::Direct;
        data.rule_resources.insert(
            "rs-dev".into(),
            Resource {
                name: "dev".into(),
                behavior: Behavior::Domain,
                payload: vec!["+.github.com".into(), "api.openai.com".into()],
                url: None,
                format: Some("yaml".into()),
                updated_at: Utc::now(),
            },
        );
        data.rules = vec![
            RouteRule {
                enabled: false,
                ..local_rule("disabled", MatchType::Domain, "api.github.com", RuleTarget { kind: TargetKind::Reject, value: None })
            },
            local_rule("proc", MatchType::ProcessName, "curl", RuleTarget { kind: TargetKind::Direct, value: None }),
            local_rule("cidr", MatchType::IpCidr, "10.0.0.0/8", RuleTarget { kind: TargetKind::Direct, value: None }),
            local_rule("lan", MatchType::GeoIp, "PRIVATE", RuleTarget { kind: TargetKind::Direct, value: None }),
            local_rule("rs", MatchType::RuleSet, "rs-dev", RuleTarget::region("US")),
            local_rule("kw", MatchType::DomainKeyword, "internal", RuleTarget::region("JP")),
        ];

        // URL normalizes and skips IP rules safely
        let hit_rs = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "https://api.github.com:443/users?a=1".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hit_rs.normalized_domain.as_deref(), Some("api.github.com"));
        assert_eq!(hit_rs.normalized_port, Some(443));
        assert_eq!(hit_rs.matched_rule.as_ref().unwrap().rule_id, "rs");
        assert_eq!(hit_rs.matched_rule.as_ref().unwrap().priority, 5);
        assert_eq!(hit_rs.matched_rule.as_ref().unwrap().matched_entry.as_deref(), Some("+.github.com"));
        // LAN GeoIp rule is paused when Country.mmdb is absent, so only CIDR is skipped.
        assert_eq!(hit_rs.skipped_ip_rules, 1);

        // Private IP hits CIDR directly
        let hit_ip = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "10.1.2.3:8080".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hit_ip.normalized_ip.as_deref(), Some("10.1.2.3"));
        assert_eq!(hit_ip.normalized_port, Some(8080));
        assert_eq!(hit_ip.matched_rule.as_ref().unwrap().rule_id, "cidr");

        // Explicit IP alongside domain hits IP rules before lower-priority domain rules
        let hit_domain_with_ip = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "unmatched.example.org".into(),
                ip: Some("10.9.8.7".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hit_domain_with_ip.matched_rule.as_ref().unwrap().rule_id, "cidr");

        // Process name matches bare query
        let hit_proc = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "curl".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hit_proc.matched_rule.as_ref().unwrap().rule_id, "proc");

        // Fallback when unmatched
        let miss = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "unmatched.example.org".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(miss.matched_rule.is_none());
        assert_eq!(miss.effective_target.kind, TargetKind::Direct);
    }

    #[test]
    fn evaluates_classical_and_ipcidr_resources_and_ipv6() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.direct_only = false;
        data.global_proxy = false;
        data.rule_resources.insert(
            "rs-cls".into(),
            Resource {
                name: "cls".into(),
                behavior: Behavior::Classical,
                payload: vec![
                    "DOMAIN-SUFFIX,openai.com".into(),
                    "IP-CIDR,192.0.2.0/24,no-resolve".into(),
                ],
                url: None,
                format: Some("yaml".into()),
                updated_at: Utc::now(),
            },
        );
        data.rules = vec![
            local_rule("cls", MatchType::RuleSet, "rs-cls", RuleTarget::region("US")),
            local_rule("v6", MatchType::IpCidr6, "2001:db8::/32", RuleTarget::region("JP")),
        ];

        let hit_cls = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "chat.openai.com".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hit_cls.matched_rule.as_ref().unwrap().matched_entry.as_deref(), Some("DOMAIN-SUFFIX,openai.com"));

        let hit_v6 = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "2001:db8::1".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(hit_v6.matched_rule.as_ref().unwrap().rule_id, "v6");
        assert!(is_private_ip("192.168.1.1".parse().unwrap()));
        assert!(!is_private_ip("8.8.8.8".parse().unwrap()));
    }

    #[test]
    fn direct_and_global_modes_override_rules() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.direct_only = true;
        data.rules = vec![local_rule(
            "r1",
            MatchType::Domain,
            "example.com",
            RuleTarget::region("US"),
        )];
        let res = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "example.com".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.routing_mode, "direct");
        assert!(res.matched_rule.is_none());
        assert_eq!(res.effective_target.kind, TargetKind::Direct);
    }

    #[test]
    fn evaluates_dst_port_and_network_rules() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.direct_only = false;
        data.global_proxy = false;
        data.fallback = DefaultFallback::Direct;
        data.rules = vec![
            local_rule(
                "quic-udp",
                MatchType::Network,
                "udp",
                RuleTarget {
                    kind: TargetKind::Reject,
                    value: None,
                },
            ),
            local_rule(
                "ssh-web",
                MatchType::DstPort,
                "22/8000-8080",
                RuleTarget::region("JP"),
            ),
        ];

        let udp_hit = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "example.com:443".into(),
                network: Some("UDP".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(udp_hit.matched_rule.as_ref().unwrap().rule_id, "quic-udp");
        assert_eq!(udp_hit.normalized_network.as_deref(), Some("udp"));

        let port_hit = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "dev.example.com:8042".into(),
                network: Some("tcp".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(port_hit.matched_rule.as_ref().unwrap().rule_id, "ssh-web");
        assert_eq!(port_hit.normalized_port, Some(8042));

        let explicit_port = evaluate(
            &data,
            dir.path(),
            RuleTestInput {
                query: "".into(),
                port: Some(22),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            explicit_port.matched_rule.as_ref().unwrap().rule_id,
            "ssh-web"
        );
    }
}
