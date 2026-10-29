use crate::models::{DefaultFallback, ManagedNode, MatchType, StoredState, TargetKind};
use anyhow::{Result, anyhow, bail};
use serde_yaml::{Mapping, Value};

const HEALTH_CHECK_URL: &str = "https://www.gstatic.com/generate_204";

pub struct RuntimeConfig {
    pub yaml: String,
    pub controller_port: u16,
    pub controller_secret: String,
}

pub struct ExitSelection {
    pub code: String,
    pub nodes: Vec<ManagedNode>,
}

pub fn nodes_for_region(state: &StoredState, code: &str) -> Vec<ManagedNode> {
    let mut nodes = state
        .nodes
        .iter()
        .filter(|node| {
            node.geo
                .as_ref()
                .is_some_and(|geo| geo.country_code.eq_ignore_ascii_case(code))
        })
        .cloned()
        .collect::<Vec<_>>();
    nodes.sort_by(|left, right| {
        left.latency_ms
            .unwrap_or(u32::MAX)
            .cmp(&right.latency_ms.unwrap_or(u32::MAX))
            .then_with(|| left.name.cmp(&right.name))
    });
    nodes
}

pub fn pinned_node_for_region(state: &StoredState, code: &str) -> Option<ManagedNode> {
    let code = code.trim().to_ascii_uppercase();
    let node_id = state.region_pins.get(&code)?;
    state.node(node_id).and_then(|node| {
        node.geo
            .as_ref()
            .is_some_and(|geo| geo.country_code.eq_ignore_ascii_case(&code))
            .then(|| node.clone())
    })
}

pub fn selected_exit(state: &StoredState) -> Result<ExitSelection> {
    if let Some(code) = state.selected_region.as_deref() {
        let code = code.trim().to_ascii_uppercase();
        let nodes = nodes_for_region(state, &code);
        if nodes.is_empty() {
            bail!("{code} 地区暂无已检测节点，请重新检测或选择其它地区");
        }
        return Ok(ExitSelection { code, nodes });
    }
    bail!("请先选择一个地区")
}

pub fn build_runtime_config(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
) -> Result<RuntimeConfig> {
    build_runtime_config_inner(state, proxy_port, enable_tun, None)
}

pub fn build_runtime_config_with_controller(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
    controller_port: u16,
    controller_secret: &str,
) -> Result<RuntimeConfig> {
    build_runtime_config_inner(
        state,
        proxy_port,
        enable_tun,
        Some((controller_port, controller_secret)),
    )
}

fn build_runtime_config_inner(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
    controller: Option<(u16, &str)>,
) -> Result<RuntimeConfig> {
    if state.nodes.is_empty() {
        bail!("没有可用节点，请先导入订阅或手动添加节点");
    }
    let selection = selected_exit(state)?;
    let expected_country = selection.code.clone();
    if expected_country.is_empty() {
        bail!("当前固定节点还没有检测真实归属地，请先检测节点");
    }

    let mut root = root_base(
        proxy_port,
        enable_tun,
        state.allow_lan,
        state.dns_enhanced,
        state.ipv6_enabled,
    );
    let (controller_port, controller_secret) = match controller {
        Some((port, secret)) => (port, secret.to_string()),
        None => (
            crate::core::allocate_local_port(proxy_port)?,
            uuid::Uuid::new_v4().simple().to_string(),
        ),
    };
    insert_str(
        &mut root,
        "external-controller",
        &format!("127.0.0.1:{controller_port}"),
    );
    insert_str(&mut root, "secret", &controller_secret);
    let mut groups = Vec::new();

    groups.push(match pinned_node_for_region(state, &selection.code) {
        Some(node) => selector_group("PIN-CURRENT", &[node.name.clone()]),
        None => url_test_group("PIN-CURRENT", &node_names(&selection.nodes)),
    });

    let mut rules = Vec::new();
    if !state.direct_only && !state.global_proxy {
        for rule in rules_local_first(state)
            .into_iter()
            .filter(|rule| rule.enabled)
        {
            rule.validate().map_err(|error| anyhow!(error))?;
            let target = match rule.target.kind {
                TargetKind::Direct => "DIRECT".to_string(),
                TargetKind::Reject => "REJECT".to_string(),
                TargetKind::Default => "PIN-CURRENT".to_string(),
                TargetKind::Region => {
                    let code = rule
                        .target
                        .value
                        .as_deref()
                        .ok_or_else(|| anyhow!("地区规则缺少国家代码"))?
                        .to_ascii_uppercase();
                    let nodes = nodes_for_region(state, &code);
                    if nodes.is_empty() {
                        bail!(
                            "规则 {} 指向的 {} 地区暂无已检测节点，请先检测节点",
                            rule.value,
                            code
                        );
                    }
                    let group_name = format!("REGION-{code}");
                    if !groups.iter().any(|group| {
                        group
                            .get("name")
                            .and_then(Value::as_str)
                            .is_some_and(|name| name == group_name)
                    }) {
                        groups.push(match pinned_node_for_region(state, &code) {
                            Some(node) => selector_group(&group_name, &[node.name.clone()]),
                            None => url_test_group(&group_name, &node_names(&nodes)),
                        });
                    }
                    group_name
                }
                TargetKind::Node => {
                    let node_id = rule
                        .target
                        .value
                        .as_deref()
                        .ok_or_else(|| anyhow!("节点规则缺少节点"))?;
                    let node = state
                        .node(node_id)
                        .ok_or_else(|| anyhow!("规则 {} 指向的节点已不存在", rule.value))?;
                    if node.geo.is_none() {
                        bail!("规则 {} 指向的节点还没有验证真实归属地", rule.value);
                    }
                    let group_name = format!("NODE-{}", rule.id);
                    groups.push(selector_group(&group_name, &[node.name.clone()]));
                    group_name
                }
            };
            let mut line = match rule.match_type {
                MatchType::IpCidr | MatchType::IpCidr6 => {
                    format!("{},{}", rule.match_type.clash_name(), rule.value.trim())
                }
                MatchType::GeoIp => format!(
                    "{},{}",
                    rule.match_type.clash_name(),
                    rule.value.trim().to_ascii_uppercase()
                ),
                _ => format!("{},{}", rule.match_type.clash_name(), rule.value.trim()),
            };
            line.push(',');
            line.push_str(&target);
            if matches!(rule.match_type, MatchType::IpCidr | MatchType::IpCidr6) {
                line.push_str(",no-resolve");
            }
            rules.push(Value::String(line));
        }
    }
    rules.push(Value::String(
        if state.direct_only || state.fallback == DefaultFallback::Direct {
            "MATCH,DIRECT"
        } else {
            "MATCH,PIN-CURRENT"
        }
        .into(),
    ));

    let proxies = state
        .nodes
        .iter()
        .map(|node| node.proxy.clone())
        .collect::<Vec<_>>();
    root.insert(Value::String("proxies".into()), Value::Sequence(proxies));
    root.insert(
        Value::String("proxy-groups".into()),
        Value::Sequence(groups),
    );
    root.insert(Value::String("rules".into()), Value::Sequence(rules));

    let mapping = Value::Mapping(root);
    let yaml = serde_yaml::to_string(&mapping)?;
    Ok(RuntimeConfig {
        yaml,
        controller_port,
        controller_secret,
    })
}

pub fn build_probe_config(
    state: &StoredState,
    proxy_port: u16,
    controller_port: u16,
    secret: &str,
) -> Result<String> {
    if state.nodes.is_empty() {
        bail!("没有节点可检测");
    }
    let mut root = Mapping::new();
    insert_num(&mut root, "mixed-port", proxy_port);
    insert_str(&mut root, "bind-address", "127.0.0.1");
    insert_bool(&mut root, "allow-lan", false);
    insert_str(&mut root, "mode", "global");
    insert_str(&mut root, "log-level", "error");
    insert_bool(&mut root, "ipv6", false);
    insert_bool(&mut root, "unified-delay", true);
    insert_str(
        &mut root,
        "external-controller",
        &format!("127.0.0.1:{controller_port}"),
    );
    insert_str(&mut root, "secret", secret);
    let mut profile = Mapping::new();
    insert_bool(&mut profile, "store-selected", false);
    insert_bool(&mut profile, "store-fake-ip", false);
    root.insert(Value::String("profile".into()), Value::Mapping(profile));
    let mut dns = Mapping::new();
    insert_bool(&mut dns, "enable", false);
    root.insert(Value::String("dns".into()), Value::Mapping(dns));
    let proxies = state
        .nodes
        .iter()
        .map(|node| node.proxy.clone())
        .collect::<Vec<_>>();
    root.insert(Value::String("proxies".into()), Value::Sequence(proxies));
    Ok(serde_yaml::to_string(&Value::Mapping(root))?)
}

pub fn validate_for_connect(state: &StoredState) -> Result<()> {
    if state.nodes.is_empty() {
        bail!("没有可用节点，请先导入订阅或手动添加节点");
    }
    let selection = selected_exit(state)?;
    if selection.nodes.is_empty() {
        bail!("{} 地区暂无可用节点，请重新检测节点", selection.code);
    }
    if let Some(node) = pinned_node_for_region(state, &selection.code) {
        if node.geo.is_none() {
            bail!("{} 地区固定节点还没有检测真实归属地", selection.code);
        }
    }
    if !state.direct_only && !state.global_proxy {
        for rule in rules_local_first(state)
            .into_iter()
            .filter(|rule| rule.enabled)
        {
            rule.validate().map_err(|error| anyhow!(error))?;
            match rule.target.kind {
                TargetKind::Region => {
                    let code = rule
                        .target
                        .value
                        .as_deref()
                        .unwrap_or_default()
                        .to_ascii_uppercase();
                    if nodes_for_region(state, &code).is_empty() {
                        bail!("规则 {} 指向的 {} 地区暂无已检测节点", rule.value, code);
                    }
                }
                TargetKind::Node => {
                    let node_id = rule.target.value.as_deref().unwrap_or_default();
                    match state.node(node_id) {
                        Some(node) if node.geo.is_some() => {}
                        Some(_) => bail!("规则 {} 指向的节点还没有验证真实归属地", rule.value),
                        None => bail!("规则 {} 指向的节点不存在", rule.value),
                    }
                }
                TargetKind::Direct | TargetKind::Reject | TargetKind::Default => {}
            }
        }
    }
    Ok(())
}

fn rules_local_first(state: &StoredState) -> Vec<&crate::models::RouteRule> {
    let mut rules = state
        .rules
        .iter()
        .filter(|rule| rule.subscription_id.is_none())
        .collect::<Vec<_>>();
    rules.extend(
        state
            .rules
            .iter()
            .filter(|rule| rule.subscription_id.is_some()),
    );
    rules
}

fn root_base(
    proxy_port: u16,
    enable_tun: bool,
    allow_lan: bool,
    dns_enhanced: bool,
    ipv6_enabled: bool,
) -> Mapping {
    let mut root = Mapping::new();
    insert_num(&mut root, "mixed-port", proxy_port);
    insert_str(
        &mut root,
        "bind-address",
        if allow_lan { "0.0.0.0" } else { "127.0.0.1" },
    );
    insert_bool(&mut root, "allow-lan", allow_lan);
    insert_str(&mut root, "mode", "rule");
    insert_str(&mut root, "log-level", "warning");
    insert_bool(&mut root, "ipv6", ipv6_enabled);
    insert_bool(&mut root, "unified-delay", true);
    insert_bool(&mut root, "tcp-concurrent", true);
    insert_str(&mut root, "find-process-mode", "off");

    let mut profile = Mapping::new();
    insert_bool(&mut profile, "store-selected", false);
    insert_bool(&mut profile, "store-fake-ip", dns_enhanced);
    root.insert(Value::String("profile".into()), Value::Mapping(profile));

    let mut dns = Mapping::new();
    insert_bool(&mut dns, "enable", dns_enhanced);
    insert_bool(&mut dns, "ipv6", ipv6_enabled && dns_enhanced);
    if dns_enhanced {
        insert_str(&mut dns, "enhanced-mode", "fake-ip");
        insert_str(&mut dns, "fake-ip-range", "198.18.0.1/16");
        dns.insert(
            Value::String("default-nameserver".into()),
            strings(&["223.5.5.5", "119.29.29.29"]),
        );
        dns.insert(
            Value::String("nameserver".into()),
            strings(&[
                "https://dns.alidns.com/dns-query",
                "https://doh.pub/dns-query",
            ]),
        );
        dns.insert(
            Value::String("fake-ip-filter".into()),
            strings(&[
                "*.lan",
                "*.local",
                "*.home.arpa",
                "localhost.ptlogin2.qq.com",
                "*.msftconnecttest.com",
                "*.msftncsi.com",
            ]),
        );
    }
    root.insert(Value::String("dns".into()), Value::Mapping(dns));

    let mut sniffer = Mapping::new();
    insert_bool(&mut sniffer, "enable", true);
    let mut sniff = Mapping::new();
    let mut http = Mapping::new();
    http.insert(Value::String("ports".into()), strings(&["80", "8080-8880"]));
    sniff.insert(Value::String("HTTP".into()), Value::Mapping(http));
    let mut tls = Mapping::new();
    tls.insert(Value::String("ports".into()), strings(&["443", "8443"]));
    sniff.insert(Value::String("TLS".into()), Value::Mapping(tls));
    let mut quic = Mapping::new();
    quic.insert(Value::String("ports".into()), strings(&["443", "8443"]));
    sniff.insert(Value::String("QUIC".into()), Value::Mapping(quic));
    sniffer.insert(Value::String("sniff".into()), Value::Mapping(sniff));
    root.insert(Value::String("sniffer".into()), Value::Mapping(sniffer));

    let mut tun = Mapping::new();
    insert_bool(&mut tun, "enable", enable_tun);
    insert_str(&mut tun, "stack", "mixed");
    insert_bool(&mut tun, "auto-route", true);
    insert_bool(&mut tun, "auto-detect-interface", true);
    insert_bool(&mut tun, "strict-route", false);
    insert_num(&mut tun, "mtu", 9000u64);
    if dns_enhanced {
        tun.insert(
            Value::String("dns-hijack".into()),
            strings(&["any:53", "tcp://any:53"]),
        );
    }
    root.insert(Value::String("tun".into()), Value::Mapping(tun));
    root
}

fn selector_group(name: &str, proxies: &[String]) -> Value {
    let mut group = Mapping::new();
    insert_str(&mut group, "name", name);
    insert_str(&mut group, "type", "select");
    group.insert(
        Value::String("proxies".into()),
        Value::Sequence(proxies.iter().cloned().map(Value::String).collect()),
    );
    Value::Mapping(group)
}

fn url_test_group(name: &str, proxies: &[String]) -> Value {
    let mut group = Mapping::new();
    insert_str(&mut group, "name", name);
    insert_str(&mut group, "type", "url-test");
    insert_str(&mut group, "url", HEALTH_CHECK_URL);
    insert_num(&mut group, "interval", 300u64);
    insert_num(&mut group, "tolerance", 100u64);
    insert_bool(&mut group, "lazy", true);
    group.insert(
        Value::String("proxies".into()),
        Value::Sequence(proxies.iter().cloned().map(Value::String).collect()),
    );
    Value::Mapping(group)
}

fn node_names(nodes: &[ManagedNode]) -> Vec<String> {
    nodes.iter().map(|node| node.name.clone()).collect()
}

fn strings(values: &[&str]) -> Value {
    Value::Sequence(
        values
            .iter()
            .map(|value| Value::String((*value).into()))
            .collect(),
    )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ManagedNode, RuleTarget};
    use chrono::Utc;
    use serde_yaml::{Mapping, Value};

    fn node(id: &str, name: &str, country: &str, latency: u32) -> ManagedNode {
        ManagedNode {
            id: id.into(),
            name: name.into(),
            protocol: "ss".into(),
            server: "example.com".into(),
            port: 443,
            subscription_id: None,
            manual: true,
            proxy: serde_yaml::from_str(&format!(
                "name: {name}\ntype: ss\nserver: example.com\nport: 443\ncipher: aes-128-gcm\npassword: test"
            ))
            .unwrap(),
            geo: Some(crate::models::GeoInfo {
                ip: "1.2.3.4".into(),
                country_code: country.into(),
                country: country.into(),
                city: None,
                region: None,
                asn: None,
                organization: None,
                source: "test".into(),
                checked_at: Utc::now(),
            }),
            latency_ms: Some(latency),
            checked_at: Some(Utc::now()),
            probe_error: None,
        }
    }

    fn state_with_nodes() -> StoredState {
        let mut state = StoredState::default();
        state.nodes = vec![
            node("jp1", "Tokyo", "JP", 30),
            node("us1", "Seattle", "US", 90),
            node("us2", "Los Angeles", "US", 20),
            node("us3", "New York", "US", 120),
            node("de1", "Frankfurt", "DE", 60),
        ];
        state.selected_region = Some("US".into());
        state.fallback = DefaultFallback::Proxy;
        state
    }

    fn parsed(config: &RuntimeConfig) -> Value {
        serde_yaml::from_str(&config.yaml).unwrap()
    }

    fn group<'a>(document: &'a Value, name: &str) -> &'a Mapping {
        document["proxy-groups"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_mapping)
            .find(|group| group["name"].as_str() == Some(name))
            .unwrap()
    }

    fn group_type<'a>(document: &'a Value, name: &str) -> &'a str {
        group(document, name)["type"].as_str().unwrap()
    }

    fn group_proxies<'a>(document: &'a Value, name: &str) -> Vec<&'a str> {
        group(document, name)["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect()
    }

    #[test]
    fn selected_region_uses_url_test_with_matching_nodes_only() {
        let state = state_with_nodes();
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        assert_eq!(group_type(&document, "PIN-CURRENT"), "url-test");
        assert_eq!(
            group_proxies(&document, "PIN-CURRENT"),
            vec!["Los Angeles", "Seattle", "New York"]
        );
    }

    #[test]
    fn region_rule_gets_independent_auto_group() {
        let mut state = state_with_nodes();
        state.rules.push(crate::models::RouteRule {
            id: "r1".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget::region("DE"),
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        assert_eq!(group_type(&document, "REGION-DE"), "url-test");
        assert_eq!(group_proxies(&document, "REGION-DE"), vec!["Frankfurt"]);
        let rules = document["rules"].as_sequence().unwrap();
        assert!(rules.iter().any(|rule| {
            rule.as_str()
                .is_some_and(|line| line == "DOMAIN-SUFFIX,example.com,REGION-DE")
        }));
    }

    #[test]
    fn region_pin_locks_current_and_matching_rule_groups() {
        let mut state = state_with_nodes();
        state.region_pins.insert("US".into(), "us2".into());
        state.rules.push(crate::models::RouteRule {
            id: "r1".into(),
            match_type: MatchType::IpCidr,
            value: "203.0.113.0/24".into(),
            target: RuleTarget::region("US"),
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        assert_eq!(group_type(&document, "PIN-CURRENT"), "select");
        assert_eq!(group_proxies(&document, "PIN-CURRENT"), vec!["Los Angeles"]);
        assert_eq!(group_type(&document, "REGION-US"), "select");
        assert_eq!(group_proxies(&document, "REGION-US"), vec!["Los Angeles"]);
        assert_eq!(
            document["rules"]
                .as_sequence()
                .unwrap()
                .last()
                .and_then(Value::as_str),
            Some("MATCH,PIN-CURRENT")
        );
    }

    #[test]
    fn rule_direct_mode_falls_back_to_direct() {
        let mut state = state_with_nodes();
        state.fallback = DefaultFallback::Direct;
        state.rules.push(crate::models::RouteRule {
            id: "r1".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget::region("DE"),
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        let rules = document["rules"].as_sequence().unwrap();
        assert_eq!(rules.last().and_then(Value::as_str), Some("MATCH,DIRECT"));
        assert!(rules.iter().any(|rule| {
            rule.as_str()
                .is_some_and(|line| line == "DOMAIN-SUFFIX,example.com,REGION-DE")
        }));
    }

    #[test]
    fn global_proxy_ignores_rule_dispatch() {
        let mut state = state_with_nodes();
        state.global_proxy = true;
        state.rules.push(crate::models::RouteRule {
            id: "r1".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget::region("DE"),
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        let rules = document["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        assert_eq!(rules, vec!["MATCH,PIN-CURRENT"]);
    }

    #[test]
    fn direct_only_bypasses_rules_and_proxy() {
        let mut state = state_with_nodes();
        state.direct_only = true;
        state.rules.push(crate::models::RouteRule {
            id: "r1".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget::region("DE"),
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        let rules = document["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        assert_eq!(rules, vec!["MATCH,DIRECT"]);
    }

    #[test]
    fn default_target_rule_uses_selected_proxy_group() {
        let mut state = state_with_nodes();
        state.fallback = DefaultFallback::Direct;
        state.rules.push(crate::models::RouteRule {
            id: "r1".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: crate::models::RuleTarget {
                kind: TargetKind::Default,
                value: None,
            },
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        let rules = document["rules"].as_sequence().unwrap();
        assert!(rules.iter().any(|rule| {
            rule.as_str()
                .is_some_and(|line| line == "DOMAIN-SUFFIX,example.com,PIN-CURRENT")
        }));
    }

    #[test]
    fn local_rules_precede_subscription_rules() {
        let mut state = state_with_nodes();
        state.fallback = DefaultFallback::Direct;
        state.rules.push(crate::models::RouteRule {
            id: "subscription-rule".into(),
            match_type: MatchType::DomainSuffix,
            value: "imported.example".into(),
            target: RuleTarget {
                kind: TargetKind::Direct,
                value: None,
            },
            enabled: true,
            subscription_id: Some("sub-1".into()),
        });
        state.rules.push(crate::models::RouteRule {
            id: "local-rule".into(),
            match_type: MatchType::DomainSuffix,
            value: "local.example".into(),
            target: RuleTarget {
                kind: TargetKind::Reject,
                value: None,
            },
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        let rules = document["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        let local_index = rules
            .iter()
            .position(|rule| *rule == "DOMAIN-SUFFIX,local.example,REJECT")
            .unwrap();
        let imported_index = rules
            .iter()
            .position(|rule| *rule == "DOMAIN-SUFFIX,imported.example,DIRECT")
            .unwrap();
        assert!(local_index < imported_index);
    }

    #[test]
    fn region_without_detected_nodes_is_rejected() {
        let mut state = state_with_nodes();
        state.selected_region = Some("CA".into());
        let error = validate_for_connect(&state).err().unwrap();
        assert!(error.to_string().contains("CA 地区暂无已检测节点"));
    }

    #[test]
    fn region_rule_without_nodes_is_rejected() {
        let mut state = state_with_nodes();
        state.rules.push(crate::models::RouteRule {
            id: "r1".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget::region("CA"),
            enabled: true,
            subscription_id: None,
        });
        let error = validate_for_connect(&state).err().unwrap();
        assert!(error.to_string().contains("CA 地区暂无已检测节点"));
    }

    #[test]
    fn node_rule_uses_fixed_select_group() {
        let mut state = state_with_nodes();
        state.rules.push(crate::models::RouteRule {
            id: "rule-node-fixture".into(),
            match_type: MatchType::Domain,
            value: "example.net".into(),
            target: RuleTarget {
                kind: TargetKind::Node,
                value: Some("de1".into()),
            },
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        assert_eq!(group_type(&document, "NODE-rule-node-fixture"), "select");
        assert_eq!(
            group_proxies(&document, "NODE-rule-node-fixture"),
            vec!["Frankfurt"]
        );
    }

    #[test]
    fn system_proxy_mode_disables_tun() {
        let state = state_with_nodes();
        let config = build_runtime_config(&state, 17890, false).unwrap();
        let document = parsed(&config);
        assert_eq!(document["tun"]["enable"].as_bool(), Some(false));
    }

    #[test]
    fn lan_sharing_binds_all_interfaces() {
        let mut state = state_with_nodes();
        state.allow_lan = true;
        let config = build_runtime_config(&state, 17890, false).unwrap();
        let document = parsed(&config);
        assert_eq!(document["allow-lan"].as_bool(), Some(true));
        assert_eq!(document["bind-address"].as_str(), Some("0.0.0.0"));
    }

    #[test]
    fn dns_and_ipv6_settings_are_applied_to_runtime_config() {
        let mut state = state_with_nodes();
        state.dns_enhanced = true;
        state.ipv6_enabled = true;
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        assert_eq!(document["ipv6"].as_bool(), Some(true));
        assert_eq!(document["dns"]["enable"].as_bool(), Some(true));
        assert_eq!(document["dns"]["ipv6"].as_bool(), Some(true));
        assert!(document["tun"]["dns-hijack"].as_sequence().is_some());

        state.dns_enhanced = false;
        state.ipv6_enabled = false;
        let config = build_runtime_config(&state, 17890, true).unwrap();
        let document = parsed(&config);
        assert_eq!(document["ipv6"].as_bool(), Some(false));
        assert_eq!(document["dns"]["enable"].as_bool(), Some(false));
        assert!(document["tun"].get("dns-hijack").is_none());
    }

    #[test]
    fn hot_reload_reuses_existing_controller_credentials() {
        let state = state_with_nodes();
        let config =
            build_runtime_config_with_controller(&state, 17890, false, 45678, "reload-secret")
                .unwrap();
        let document = parsed(&config);
        assert_eq!(
            document["external-controller"].as_str(),
            Some("127.0.0.1:45678")
        );
        assert_eq!(document["secret"].as_str(), Some("reload-secret"));
        assert_eq!(document["mixed-port"].as_u64(), Some(17890));
    }
}
