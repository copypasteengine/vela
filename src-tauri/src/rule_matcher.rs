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
    #[serde(default)]
    pub src_ip: Option<String>,
    #[serde(default)]
    pub inbound_name: Option<String>,
    #[serde(default)]
    pub inbound_port: Option<u16>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleTestMatch {
    pub rule_id: String,
    pub priority: usize,
    pub match_type: MatchType,
    pub value: String,
    pub target: RuleTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outbound_interface: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalized_src_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalized_inbound_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalized_inbound_port: Option<u16>,
    pub routing_mode: String,
    pub effective_target: RuleTarget,
    pub effective_reason: String,
    pub matched_rule: Option<RuleTestMatch>,
    pub skipped_ip_rules: usize,
    pub geoip_country: Option<String>,
    pub geoip_available: bool,
    pub resolved_node_name: Option<String>,
    pub resolved_node_protocol: Option<String>,
    pub outbound_interface: Option<String>,
    pub outbound_interface_source: Option<String>,
    pub notes: Vec<String>,
}

struct ParsedTarget {
    domain: Option<String>,
    ip: Option<IpAddr>,
    process_name: Option<String>,
    process_path: Option<String>,
    port: Option<u16>,
    network: Option<String>,
    src_ip: Option<IpAddr>,
    inbound_name: Option<String>,
    inbound_port: Option<u16>,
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

    let explicit_src_ip = input
        .src_ip
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<IpAddr>().context("来源 IP 地址格式不正确"))
        .transpose()?;

    let explicit_inbound_name = match input.inbound_name.as_deref() {
        Some(raw) => {
            if raw.chars().any(char::is_control) {
                bail!("入站名称不能包含控制字符");
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else if trimmed.len() > 128 || trimmed.chars().any(|ch| ch.is_whitespace() || ch == ',') {
                bail!("入站名称不能包含空格、逗号或超过 128 字节");
            } else {
                Some(trimmed.to_string())
            }
        }
        None => None,
    };

    if let Some(port) = input.inbound_port {
        anyhow::ensure!(port >= 1, "入站端口需为 1–65535 的整数");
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
        && explicit_src_ip.is_none()
        && explicit_inbound_name.is_none()
        && input.inbound_port.is_none()
    {
        bail!("请输入要测试的域名、IP、进程、端口、协议或来源 / 入站条件");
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
        src_ip: explicit_src_ip,
        inbound_name: explicit_inbound_name,
        inbound_port: input.inbound_port,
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
        MatchType::SrcIpCidr => {
            if let Some(src_ip) = target.src_ip {
                if value
                    .trim()
                    .parse::<IpNet>()
                    .is_ok_and(|net| net.contains(&src_ip))
                {
                    AtomicMatch::Matched
                } else {
                    AtomicMatch::NoMatch
                }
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
        MatchType::InName => {
            if target
                .inbound_name
                .as_deref()
                .is_some_and(|name| name == value.trim())
            {
                AtomicMatch::Matched
            } else {
                AtomicMatch::NoMatch
            }
        }
        MatchType::InPort => {
            if target
                .inbound_port
                .is_some_and(|p| match_dst_port(p, value))
            {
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
        "SRC-IP-CIDR" | "SRC-IP-CIDR6" => MatchType::SrcIpCidr,
        "GEOIP" => MatchType::GeoIp,
        "PROCESS-NAME" => MatchType::ProcessName,
        "PROCESS-PATH" => MatchType::ProcessPath,
        "DST-PORT" => MatchType::DstPort,
        "IN-NAME" => MatchType::InName,
        "IN-PORT" => MatchType::InPort,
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

fn resolve_test_outbound(
    notes: Vec<String>,
    data: &StoredState,
    effective_target: &RuleTarget,
    rule_outbound_interface: Option<&str>,
    os_outbound: Option<&str>,
    active_interfaces: Option<&std::collections::HashSet<String>>,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Vec<String>,
) {
    let mut notes = notes;
    let enable_tun = data.connection_mode == crate::models::ConnectionMode::Tun;
    let mut resolved_node_name = None;
    let mut resolved_node_protocol = None;
    let rule_iface = (effective_target.kind != TargetKind::Reject)
        .then(|| {
            rule_outbound_interface
                .map(str::trim)
                .filter(|v| !v.is_empty())
        })
        .flatten();
    let mut rule_candidates: Vec<crate::models::ManagedNode> = Vec::new();
    let (mut outbound_interface, mut outbound_interface_source) = match effective_target.kind {
        TargetKind::Reject => (None, Some("none".to_string())),
        TargetKind::Direct => {
            let res = crate::network_interfaces::resolve_outbound_interface(
                None,
                true,
                false,
                data,
                os_outbound,
                enable_tun,
            );
            (
                res.interface,
                (res.source != "none").then(|| res.source.to_string()),
            )
        }
        TargetKind::Node => {
            let node = effective_target
                .value
                .as_deref()
                .and_then(|id| data.node(id));
            if let Some(node) = node {
                resolved_node_name = Some(node.name.clone());
                resolved_node_protocol = Some(node.protocol.clone());
                rule_candidates.push(node.clone());
                let res = crate::network_interfaces::resolve_outbound_interface(
                    Some(node),
                    false,
                    false,
                    data,
                    os_outbound,
                    enable_tun,
                );
                if rule_iface.is_none() {
                    if let (Some(iface), Some(active)) =
                        (res.interface.as_deref(), active_interfaces)
                    {
                        if matches!(res.source, "node" | "chain_entry" | "global")
                            && !active.contains(iface)
                        {
                            notes.push(format!(
                                "当前规则解析的出站网卡「{iface}」未检测到在线状态，请确认网卡已连接或调整绑定。"
                            ));
                        }
                    }
                }
                (
                    res.interface,
                    (res.source != "none").then(|| res.source.to_string()),
                )
            } else {
                (None, None)
            }
        }
        TargetKind::Region | TargetKind::Default => {
            let candidates: Vec<crate::models::ManagedNode> = match effective_target.kind {
                TargetKind::Region => effective_target
                    .value
                    .as_deref()
                    .and_then(|code| {
                        crate::config::pinned_node_for_region(data, code)
                            .map(|node| vec![node])
                            .or_else(|| Some(crate::config::nodes_for_region(data, code)))
                    })
                    .unwrap_or_default(),
                TargetKind::Default => crate::config::selected_exit(data)
                    .map(|sel| {
                        if let Some(code) = sel.code.as_deref() {
                            crate::config::pinned_node_for_region(data, code)
                                .map(|n| vec![n])
                                .unwrap_or(sel.nodes)
                        } else {
                            sel.nodes
                        }
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            if let Some(single) = (candidates.len() == 1).then(|| &candidates[0]) {
                resolved_node_name = Some(single.name.clone());
                resolved_node_protocol = Some(single.protocol.clone());
            }
            if rule_iface.is_some() {
                rule_candidates = candidates;
                (None, None)
            } else {
                let resolutions: Vec<_> = candidates
                    .iter()
                    .map(|node| {
                        crate::network_interfaces::resolve_outbound_interface(
                            Some(node),
                            false,
                            false,
                            data,
                            os_outbound,
                            enable_tun,
                        )
                    })
                    .collect();
                if let Some(first) = resolutions.first() {
                    if resolutions
                        .iter()
                        .all(|r| r.interface == first.interface && r.source == first.source)
                    {
                        (
                            first.interface.clone(),
                            (first.source != "none").then(|| first.source.to_string()),
                        )
                    } else {
                        let distinct: std::collections::BTreeSet<_> = resolutions
                            .iter()
                            .filter_map(|r| r.interface.as_deref())
                            .collect();
                        let list = distinct.into_iter().collect::<Vec<_>>().join("、");
                        notes.push(format!("候选节点池包含不同出站网卡：{list}"));
                        (None, Some("mixed".to_string()))
                    }
                } else {
                    let res = crate::network_interfaces::resolve_outbound_interface(
                        None,
                        false,
                        false,
                        data,
                        os_outbound,
                        enable_tun,
                    );
                    (
                        res.interface,
                        (res.source != "none").then(|| res.source.to_string()),
                    )
                }
            }
        }
    };
    if let Some(iface) = rule_iface.filter(|_| effective_target.kind != TargetKind::Reject) {
        let loopback_count = if cfg!(any(target_os = "macos", target_os = "linux")) {
            rule_candidates
                .iter()
                .filter(|node| {
                    if node.is_direct() {
                        return false;
                    }
                    let (entry, _) = crate::network_interfaces::resolve_entry_hop(node, data);
                    !entry.is_direct() && crate::network_interfaces::is_loopback_node(entry)
                })
                .count()
        } else {
            0
        };
        if !rule_candidates.is_empty() && loopback_count == rule_candidates.len() {
            outbound_interface = Some(
                crate::network_interfaces::loopback_interface_name().to_string(),
            );
            outbound_interface_source = Some("loopback".to_string());
            notes.push(
                "目标代理指向本机回环地址，当前系统下会经回环接口连接，规则指定的物理出站网卡不会直接绑定该回环代理。"
                    .to_string(),
            );
        } else {
            outbound_interface = Some(iface.to_string());
            outbound_interface_source = Some("rule".to_string());
            if loopback_count > 0 {
                notes.push(
                    "候选节点池包含本机回环代理，当前系统下这些回环节点会经本地回环接口连接，而非直接绑定规则指定的物理出站网卡。"
                        .to_string(),
                );
            }
            if let Some(active) = active_interfaces {
                if !active.contains(iface) {
                    notes.push(format!(
                        "当前规则指定的出站网卡「{iface}」未检测到在线状态，请确认网卡已连接或调整绑定。"
                    ));
                }
            }
        }
    }
    (
        resolved_node_name,
        resolved_node_protocol,
        outbound_interface,
        outbound_interface_source,
        notes,
    )
}

#[cfg(test)]
pub fn evaluate(data: &StoredState, data_dir: &Path, input: RuleTestInput) -> Result<RuleTestResult> {
    evaluate_with_interface(data, data_dir, input, None, None)
}

pub fn evaluate_with_interface(
    data: &StoredState,
    data_dir: &Path,
    input: RuleTestInput,
    os_outbound: Option<&str>,
    active_interfaces: Option<&std::collections::HashSet<String>>,
) -> Result<RuleTestResult> {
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
                                outbound_interface: data
                                    .effective_rule_interface(rule)
                                    .map(str::to_string),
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
                        outbound_interface: data
                            .effective_rule_interface(rule)
                            .map(str::to_string),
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

    let rule_outbound_interface = (routing_mode == "split")
        .then(|| {
            matched_rule
                .as_ref()
                .and_then(|hit| hit.outbound_interface.as_deref())
        })
        .flatten();
    let (
        resolved_node_name,
        resolved_node_protocol,
        outbound_interface,
        outbound_interface_source,
        notes,
    ) = resolve_test_outbound(
        notes,
        data,
        &effective_target,
        rule_outbound_interface,
        os_outbound,
        active_interfaces,
    );

    Ok(RuleTestResult {
        normalized_domain: target.domain,
        normalized_ip: target.ip.map(|ip| ip.to_string()),
        normalized_process: target.process_path.or(target.process_name),
        normalized_port: target.port,
        normalized_network: target.network,
        normalized_src_ip: target.src_ip.map(|ip| ip.to_string()),
        normalized_inbound_name: target.inbound_name,
        normalized_inbound_port: target.inbound_port,
        routing_mode,
        effective_target,
        effective_reason,
        matched_rule,
        skipped_ip_rules,
        geoip_country,
        geoip_available,
        resolved_node_name,
        resolved_node_protocol,
        outbound_interface,
        outbound_interface_source,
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
            outbound_interface: None,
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

    #[test]
    fn evaluates_direct_node_target_with_interface_attribution() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.direct_only = false;
        data.global_proxy = false;
        data.nodes.push(crate::models::ManagedNode {
            id: "nic1".into(),
            name: "LAN Direct".into(),
            protocol: "direct".into(),
            server: String::new(),
            port: 0,
            subscription_id: None,
            manual: true,
            proxy: serde_yaml::from_str("name: LAN Direct\ntype: direct\ninterface-name: en5")
                .unwrap(),
            geo: None,
            latency_ms: None,
            checked_at: None,
            probe_error: None,
        });
        data.rules = vec![local_rule(
            "corp",
            MatchType::DomainSuffix,
            "corp.example",
            RuleTarget {
                kind: TargetKind::Node,
                value: Some("nic1".into()),
            },
        )];
        let mut active = std::collections::HashSet::new();
        active.insert("en0".to_string());

        let offline = evaluate_with_interface(
            &data,
            dir.path(),
            RuleTestInput {
                query: "git.corp.example".into(),
                ..Default::default()
            },
            Some("en0"),
            Some(&active),
        )
        .unwrap();
        assert_eq!(offline.resolved_node_protocol.as_deref(), Some("direct"));
        assert_eq!(offline.outbound_interface.as_deref(), Some("en5"));
        assert_eq!(offline.outbound_interface_source.as_deref(), Some("node"));
        assert!(offline.notes.iter().any(|n| n.contains("en5")));
    }

    #[test]
    fn rule_level_outbound_interface_overrides_target_and_detects_offline_nic() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.direct_only = false;
        data.global_proxy = false;
        data.default_outbound_interface = Some("en0".into());
        data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({
            "ip": "203.0.113.10", "countryCode": "US", "country": "US",
            "source": "test", "checkedAt": Utc::now()
        })).unwrap());
        let mut r_direct = local_rule(
            "r-direct-nic",
            MatchType::DomainSuffix,
            "lan-rule.example",
            RuleTarget {
                kind: TargetKind::Direct,
                value: None,
            },
        );
        r_direct.outbound_interface = Some("en5".into());
        let mut r_region = local_rule(
            "r-region-nic",
            MatchType::DomainSuffix,
            "us-rule.example",
            RuleTarget::region("US"),
        );
        r_region.outbound_interface = Some("en0".into());
        data.rules = vec![r_direct, r_region];

        let active = std::collections::HashSet::from(["en0".to_string()]);
        let hit_direct = evaluate_with_interface(
            &data,
            dir.path(),
            RuleTestInput {
                query: "app.lan-rule.example".into(),
                ..Default::default()
            },
            Some("en0"),
            Some(&active),
        )
        .unwrap();
        assert_eq!(hit_direct.effective_target.kind, TargetKind::Direct);
        assert_eq!(hit_direct.outbound_interface.as_deref(), Some("en5"));
        assert_eq!(hit_direct.outbound_interface_source.as_deref(), Some("rule"));
        assert_eq!(
            hit_direct
                .matched_rule
                .as_ref()
                .and_then(|m| m.outbound_interface.as_deref()),
            Some("en5")
        );
        assert!(hit_direct.notes.iter().any(|n| n.contains("en5")));

        let hit_region = evaluate_with_interface(
            &data,
            dir.path(),
            RuleTestInput {
                query: "api.us-rule.example".into(),
                ..Default::default()
            },
            Some("en0"),
            Some(&active),
        )
        .unwrap();
        assert_eq!(hit_region.effective_target.kind, TargetKind::Region);
        assert_eq!(hit_region.outbound_interface.as_deref(), Some("en0"));
        assert_eq!(hit_region.outbound_interface_source.as_deref(), Some("rule"));
        assert!(hit_region.notes.is_empty());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn rule_nic_on_loopback_proxy_reports_loopback_with_note_on_unix() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.direct_only = false;
        data.global_proxy = false;
        data.nodes.push(crate::models::ManagedNode {
            id: "loop1".into(),
            name: "Local Proxy".into(),
            protocol: "ss".into(),
            server: "127.0.0.1".into(),
            port: 8388,
            subscription_id: None,
            manual: true,
            proxy: serde_yaml::from_str(
                "name: Local Proxy\ntype: ss\nserver: 127.0.0.1\nport: 8388\ncipher: aes-256-gcm\npassword: secret",
            )
            .unwrap(),
            geo: None,
            latency_ms: None,
            checked_at: None,
            probe_error: None,
        });
        let mut r_loop = local_rule(
            "r-loop",
            MatchType::DomainSuffix,
            "loop.example",
            RuleTarget {
                kind: TargetKind::Node,
                value: Some("loop1".into()),
            },
        );
        r_loop.outbound_interface = Some("en5".into());
        data.rules = vec![r_loop];

        let active = std::collections::HashSet::from(["en0".to_string(), "en5".to_string()]);
        let hit = evaluate_with_interface(
            &data,
            dir.path(),
            RuleTestInput {
                query: "svc.loop.example".into(),
                ..Default::default()
            },
            Some("en0"),
            Some(&active),
        )
        .unwrap();
        assert_eq!(
            hit.outbound_interface.as_deref(),
            Some(crate::network_interfaces::loopback_interface_name())
        );
        assert_eq!(hit.outbound_interface_source.as_deref(), Some("loopback"));
        assert!(hit.notes.iter().any(|n| n.contains("回环")));
    }

    #[test]
    fn matches_src_ip_in_name_in_port_and_respects_rule_interface_overrides() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.direct_only = false;
        data.global_proxy = false;
        data.default_outbound_interface = Some("en0".into());

        let mut r_src = local_rule(
            "r-src",
            MatchType::SrcIpCidr,
            "192.168.10.0/24",
            RuleTarget { kind: TargetKind::Direct, value: None },
        );
        r_src.outbound_interface = Some("en-remote".into());
        let r_src6 = local_rule(
            "r-src6",
            MatchType::SrcIpCidr,
            "fd00::/64",
            RuleTarget { kind: TargetKind::Reject, value: None },
        );
        let r_in_name = local_rule(
            "r-in-name",
            MatchType::InName,
            "vela-lan-0",
            RuleTarget { kind: TargetKind::Direct, value: None },
        );
        let r_in_port = local_rule(
            "r-in-port",
            MatchType::InPort,
            "7890/7895-7899",
            RuleTarget { kind: TargetKind::Default, value: None },
        );
        data.rules = vec![r_src, r_src6, r_in_name, r_in_port];
        data.rule_interface_overrides.insert("r-src".into(), "en5".into());
        data.normalize();

        let active = std::collections::HashSet::from(["en0".to_string(), "en5".to_string()]);
        let hit_src = evaluate_with_interface(
            &data,
            dir.path(),
            RuleTestInput {
                src_ip: Some("192.168.10.42".into()),
                ..Default::default()
            },
            Some("en0"),
            Some(&active),
        )
        .unwrap();
        assert_eq!(hit_src.matched_rule.as_ref().unwrap().rule_id, "r-src");
        assert_eq!(hit_src.outbound_interface.as_deref(), Some("en5"));
        assert_eq!(hit_src.outbound_interface_source.as_deref(), Some("rule"));

        // Overriding with __default__ falls back to default_outbound_interface.
        data.rule_interface_overrides
            .insert("r-src".into(), crate::models::INTERFACE_OVERRIDE_DEFAULT.into());
        let hit_src_default = evaluate_with_interface(
            &data,
            dir.path(),
            RuleTestInput {
                src_ip: Some("192.168.10.42".into()),
                ..Default::default()
            },
            Some("en0"),
            Some(&active),
        )
        .unwrap();
        assert_eq!(hit_src_default.outbound_interface.as_deref(), Some("en0"));
        assert_eq!(hit_src_default.outbound_interface_source.as_deref(), Some("global"));

        let hit_src6 = evaluate_with_interface(
            &data,
            dir.path(),
            RuleTestInput {
                src_ip: Some("fd00::12".into()),
                ..Default::default()
            },
            Some("en0"),
            Some(&active),
        )
        .unwrap();
        assert_eq!(hit_src6.matched_rule.as_ref().unwrap().rule_id, "r-src6");

        let hit_name = evaluate_with_interface(
            &data,
            dir.path(),
            RuleTestInput {
                inbound_name: Some("vela-lan-0".into()),
                ..Default::default()
            },
            Some("en0"),
            Some(&active),
        )
        .unwrap();
        assert_eq!(hit_name.matched_rule.as_ref().unwrap().rule_id, "r-in-name");

        let hit_port = evaluate_with_interface(
            &data,
            dir.path(),
            RuleTestInput {
                inbound_port: Some(7897),
                ..Default::default()
            },
            Some("en0"),
            Some(&active),
        )
        .unwrap();
        assert_eq!(hit_port.matched_rule.as_ref().unwrap().rule_id, "r-in-port");

        // Validation guards
        let mut bad_in_name = local_rule(
            "bad",
            MatchType::InName,
            "vela-lan-0\n",
            RuleTarget { kind: TargetKind::Direct, value: None },
        );
        assert!(bad_in_name.validate().is_err());
        bad_in_name.value = "a,b".into();
        assert!(bad_in_name.validate().is_err());
    }
}
