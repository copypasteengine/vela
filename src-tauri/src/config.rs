use crate::models::{
    AutoSelectStrategy, DefaultExitMode, DefaultFallback, ManagedNode, MatchType, RouteRule,
    RoutingStrategyPreferences, StoredState, TargetKind,
};
use anyhow::{Context, Result, anyhow, bail};
use serde_yaml::{Mapping, Value};
use std::path::Path;

#[allow(dead_code)]
pub struct RuntimeConfig {
    pub yaml: String,
    pub controller_port: u16,
    pub controller_secret: String,
    pub exit_probe_port: u16,
}

pub struct ExitSelection {
    pub code: Option<String>,
    pub nodes: Vec<ManagedNode>,
}

fn stability_rank_bucket(score: Option<u8>) -> u8 {
    match score {
        Some(s) if s >= 85 => 0,
        None => 1,
        Some(s) if s >= 60 => 2,
        Some(_) => 3,
    }
}

pub fn nodes_for_auto(state: &StoredState) -> Vec<ManagedNode> {
    // The unrestricted default route uses core connectivity checks. Geography
    // lookup failures must not exclude a working node from this pool.
    let mut nodes = state
        .nodes
        .iter()
        .filter(|n| state.node_available(n))
        .cloned()
        .collect::<Vec<_>>();
    let is_fallback = state.routing_strategy.strategy == AutoSelectStrategy::Fallback;
    nodes.sort_by_key(|n| {
        let score = state.node_stability_scores.get(&n.id).copied();
        let bucket = stability_rank_bucket(score);
        let score_tie = if is_fallback {
            std::cmp::Reverse(score.unwrap_or(0))
        } else {
            std::cmp::Reverse(0)
        };
        (
            n.probe_error.is_some(),
            bucket,
            score_tie,
            n.latency_ms.unwrap_or(u32::MAX),
            n.name.clone(),
        )
    });
    nodes
}

pub fn nodes_for_region(state: &StoredState, code: &str) -> Vec<ManagedNode> {
    let mut nodes = state
        .nodes
        .iter()
        .filter(|node| state.node_available(node))
        .filter(|node| node.probe_error.is_none())
        .filter(|node| {
            node.geo
                .as_ref()
                .is_some_and(|geo| geo.country_code.eq_ignore_ascii_case(code))
        })
        .cloned()
        .collect::<Vec<_>>();
    let now = chrono::Utc::now();
    let is_fallback = state.routing_strategy.strategy == AutoSelectStrategy::Fallback;
    nodes.sort_by(|left, right| {
        let left_score = state.node_stability_scores.get(&left.id).copied();
        let right_score = state.node_stability_scores.get(&right.id).copied();
        let left_bucket = stability_rank_bucket(left_score);
        let right_bucket = stability_rank_bucket(right_score);
        let score_tie = if is_fallback {
            right_score.unwrap_or(0).cmp(&left_score.unwrap_or(0))
        } else {
            std::cmp::Ordering::Equal
        };
        let freshness = |node: &ManagedNode| {
            node.checked_at
                .or_else(|| node.geo.as_ref().map(|g| g.checked_at))
                .map(|at| (now - at).num_minutes().max(0) / 15)
                .unwrap_or(i64::MAX)
        };
        left_bucket
            .cmp(&right_bucket)
            .then_with(|| score_tie)
            .then_with(|| freshness(left).cmp(&freshness(right)))
            .then_with(|| {
                left.latency_ms
                    .unwrap_or(u32::MAX)
                    .cmp(&right.latency_ms.unwrap_or(u32::MAX))
            })
            .then_with(|| left.name.cmp(&right.name))
    });
    nodes
}

pub fn pinned_node_for_region(state: &StoredState, code: &str) -> Option<ManagedNode> {
    let code = code.trim().to_ascii_uppercase();
    let node_id = state.region_pins.get(&code)?;
    state
        .node(node_id)
        .filter(|node| state.node_available(node))
        .filter(|node| node.probe_error.is_none())
        .and_then(|node| {
            node.geo
                .as_ref()
                .is_some_and(|geo| geo.country_code.eq_ignore_ascii_case(&code))
                .then(|| node.clone())
        })
}

pub fn selected_exit(state: &StoredState) -> Result<ExitSelection> {
    if state.default_exit_mode == DefaultExitMode::Auto {
        let nodes = nodes_for_auto(state);
        anyhow::ensure!(
            !nodes.is_empty() || state.block_unavailable_regions,
            "没有启用的节点，请先导入或启用订阅"
        );
        return Ok(ExitSelection { code: None, nodes });
    }
    if let Some(code) = state.selected_region.as_deref() {
        let code = code.trim().to_ascii_uppercase();
        if state
            .region_pins
            .get(&code)
            .and_then(|id| state.node(id))
            .is_some_and(|n| {
                !state.node_available(n)
                    || n.geo
                        .as_ref()
                        .is_none_or(|g| !g.country_code.eq_ignore_ascii_case(&code))
                    || n.probe_error.is_some()
            })
            && !state.block_unavailable_regions
        {
            bail!("{code} 的固定节点暂不可用或地区已变化，请重新核验、更换节点或解除固定");
        }
        let nodes = nodes_for_region(state, &code);
        if nodes.is_empty() && !state.block_unavailable_regions {
            bail!("{code} 地区暂无已检测节点，请重新检测或选择其它地区");
        }
        return Ok(ExitSelection {
            code: Some(code),
            nodes,
        });
    }
    bail!("请先选择一个地区")
}

pub fn build_runtime_config(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
    file_base: &Path,
) -> Result<RuntimeConfig> {
    build_runtime_config_inner(state, proxy_port, enable_tun, None, file_base)
}

pub(crate) fn build_runtime_document(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
    file_base: &Path,
) -> Result<(Value, u16, String, u16)> {
    build_runtime_document_inner(state, proxy_port, enable_tun, None, file_base)
}

pub fn build_runtime_config_with_controller(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
    controller_port: u16,
    controller_secret: &str,
    exit_probe_port: u16,
    file_base: &Path,
) -> Result<RuntimeConfig> {
    build_runtime_config_inner(
        state,
        proxy_port,
        enable_tun,
        Some((controller_port, controller_secret, exit_probe_port)),
        file_base,
    )
}

pub(crate) fn build_runtime_document_with_controller(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
    controller_port: u16,
    controller_secret: &str,
    exit_probe_port: u16,
    file_base: &Path,
) -> Result<(Value, u16, String, u16)> {
    build_runtime_document_inner(
        state,
        proxy_port,
        enable_tun,
        Some((controller_port, controller_secret, exit_probe_port)),
        file_base,
    )
}

fn build_runtime_config_inner(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
    controller: Option<(u16, &str, u16)>,
    file_base: &Path,
) -> Result<RuntimeConfig> {
    let (mapping, controller_port, controller_secret, exit_probe_port) =
        build_runtime_document_inner(state, proxy_port, enable_tun, controller, file_base)?;
    let yaml = serde_yaml::to_string(&mapping)?;
    Ok(RuntimeConfig {
        yaml,
        controller_port,
        controller_secret,
        exit_probe_port,
    })
}

fn build_runtime_document_inner(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
    controller: Option<(u16, &str, u16)>,
    file_base: &Path,
) -> Result<(Value, u16, String, u16)> {
    validate_for_connect(state)?;
    if !state.direct_only {
        crate::nodes::validate_dependencies(
            state.nodes.iter().filter(|node| state.node_available(node)),
        )?;
    }

    let mut root = root_base(
        proxy_port,
        enable_tun,
        state.allow_lan,
        state.dns_enhanced,
        state.ipv6_enabled,
        &state.dns,
        &state.tun,
    )?;
    let (controller_port, controller_secret, exit_probe_port) = match controller {
        Some((port, secret, exit_port)) => (port, secret.to_string(), exit_port),
        None => {
            let port = crate::core::allocate_local_port(proxy_port)?;
            let exit_port = loop {
                let candidate = crate::core::allocate_local_port(proxy_port)?;
                if candidate != port {
                    break candidate;
                }
            };
            (port, uuid::Uuid::new_v4().simple().to_string(), exit_port)
        }
    };
    anyhow::ensure!(
        exit_probe_port != 0 && exit_probe_port != proxy_port && exit_probe_port != controller_port,
        "出口核验端口与代理或控制器端口冲突"
    );
    insert_str(
        &mut root,
        "external-controller",
        &format!("127.0.0.1:{controller_port}"),
    );
    insert_str(&mut root, "secret", &controller_secret);
    let mut groups = Vec::new();

    if !state.direct_only {
        let selection = selected_exit(state)?;
        groups.push(match selection.code {
            Some(code) => region_group(state, "PIN-CURRENT", &code, &selection.nodes),
            None if selection.nodes.is_empty() => selector_group("PIN-CURRENT", &["REJECT".into()]),
            None => auto_select_group(
                "PIN-CURRENT",
                &node_names(&selection.nodes),
                &state.routing_strategy,
            ),
        });
    }

    // A normal mixed-port request follows user rules, including GeoIP rules for
    // the lookup provider. This private listener measures the selected default
    // exit itself, even when the provider would otherwise go DIRECT or elsewhere.
    let mut exit_listener = Mapping::new();
    insert_str(&mut exit_listener, "name", "vela-exit-check");
    insert_str(&mut exit_listener, "type", "http");
    insert_str(&mut exit_listener, "listen", "127.0.0.1");
    insert_num(&mut exit_listener, "port", exit_probe_port);
    insert_str(
        &mut exit_listener,
        "proxy",
        if state.direct_only {
            "DIRECT"
        } else {
            "PIN-CURRENT"
        },
    );
    root.insert(
        Value::String("listeners".into()),
        Value::Sequence(vec![Value::Mapping(exit_listener)]),
    );

    let mut rules = Vec::new();
    if !state.direct_only && !state.global_proxy {
        let paused = state.rule_pause_reasons();
        for rule in rules_local_first(state)
            .into_iter()
            .filter(|rule| !paused.contains_key(&rule.id))
        {
            rule.validate().map_err(|error| anyhow!(error))?;
            if rule.match_type.is_process()
                || crate::rule_resources::key(rule.match_type, &rule.value)
                    .and_then(|key| state.rule_resources.get(&key))
                    .is_some_and(|resource| resource.needs_process())
            {
                insert_str(&mut root, "find-process-mode", "strict");
            }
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
                    if nodes.is_empty() && !state.block_unavailable_regions {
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
                        groups.push(region_group(state, &group_name, &code, &nodes));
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
                    let eligible = node.geo.is_some() && node.probe_error.is_none();
                    if !eligible && !state.block_unavailable_regions {
                        bail!("规则 {} 指向的节点还没有验证真实归属地", rule.value);
                    }
                    let group_name = format!("NODE-{}", rule.id);
                    groups.push(selector_group(
                        &group_name,
                        &[if eligible {
                            node.name.clone()
                        } else {
                            "REJECT".into()
                        }],
                    ));
                    group_name
                }
            };
            let mut line = match rule.match_type {
                MatchType::IpCidr | MatchType::IpCidr6 => {
                    format!("{},{}", rule.match_type.clash_name(), rule.value.trim())
                }
                MatchType::GeoSite => format!("RULE-SET,{}", crate::rule_resources::key(rule.match_type, &rule.value).unwrap()),
                MatchType::GeoIp => format!(
                    "{},{}",
                    rule.match_type.clash_name(),
                    rule.value.trim().to_ascii_uppercase()
                ),
                _ => format!("{},{}", rule.match_type.clash_name(), rule.value.trim()),
            };
            line.push(',');
            line.push_str(&target);
            if rule.no_resolve() {
                line.push_str(",no-resolve");
            }
            rules.push(Value::String(line));
        }
    }
    rules.push(
        Value::String(
            if state.direct_only
                || (!state.global_proxy && state.fallback == DefaultFallback::Direct)
            {
                "MATCH,DIRECT"
            } else {
                "MATCH,PIN-CURRENT"
            }
            .into(),
        ),
    );

    let proxies = state
        .nodes
        .iter()
        .filter(|node| !state.direct_only && state.node_available(node))
        .map(|node| runtime_proxy(node, enable_tun, file_base))
        .collect::<Result<Vec<_>>>()?;
    root.insert(Value::String("proxies".into()), Value::Sequence(proxies));
    root.insert(
        Value::String("proxy-groups".into()),
        Value::Sequence(groups),
    );
    root.insert(Value::String("rules".into()), Value::Sequence(rules));
    crate::rule_resources::attach(&mut root, state)?;

    let mapping = Value::Mapping(root);
    Ok((mapping, controller_port, controller_secret, exit_probe_port))
}

fn runtime_proxy(node: &ManagedNode, enable_tun: bool, file_base: &Path) -> Result<Value> {
    let mut proxy = node.proxy.clone();
    crate::node_files::inline(&mut proxy, file_base)
        .with_context(|| format!("节点 {} 的证书或密钥不可用", node.name))?;
    let server = node.server.trim_start_matches('[').trim_end_matches(']');
    let loopback = server.eq_ignore_ascii_case("localhost")
        || server
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if enable_tun && loopback && cfg!(any(target_os = "macos", target_os = "linux")) {
        if let Some(mapping) = proxy.as_mapping_mut() {
            let key = Value::String("interface-name".into());
            if !mapping.contains_key(&key) {
                insert_str(
                    mapping,
                    "interface-name",
                    if cfg!(target_os = "macos") {
                        "lo0"
                    } else {
                        "lo"
                    },
                );
            }
        }
    }
    Ok(proxy)
}

pub fn build_probe_config(
    state: &StoredState,
    proxy_port: u16,
    controller_port: u16,
    secret: &str,
    file_base: &Path,
) -> Result<String> {
    build_probe_config_with_interface(state, proxy_port, controller_port, secret, file_base, None)
}

pub fn build_probe_config_with_interface(
    state: &StoredState,
    proxy_port: u16,
    controller_port: u16,
    secret: &str,
    file_base: &Path,
    interface: Option<&str>,
) -> Result<String> {
    state.dns.validate()?;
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
    if let Some(interface) = interface {
        insert_str(&mut root, "interface-name", interface);
    }
    let mut tun = Mapping::new();
    insert_bool(&mut tun, "enable", false);
    root.insert(Value::String("tun".into()), Value::Mapping(tun));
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
    // Do not resolve node hosts through the system resolver: another client or
    // a just-stopped TUN can leave fake-IP answers in the system DNS cache.
    insert_bool(&mut dns, "enable", true);
    insert_bool(&mut dns, "ipv6", false);
    insert_bool(&mut dns, "respect-rules", false);
    insert_str(&mut dns, "enhanced-mode", "redir-host");
    dns.insert(
        Value::String("default-nameserver".into()),
        serde_yaml::to_value(&state.dns.bootstrap)?,
    );
    let resolvers = serde_yaml::to_value(&state.dns.upstreams)?;
    dns.insert(Value::String("nameserver".into()), resolvers.clone());
    dns.insert(Value::String("proxy-server-nameserver".into()), resolvers);
    state.dns.apply_to(&mut root, &mut dns)?;
    root.insert(Value::String("dns".into()), Value::Mapping(dns));
    let proxies = state
        .nodes
        .iter()
        .map(|node| runtime_proxy(node, interface.is_some(), file_base))
        .collect::<Result<Vec<_>>>()?;
    root.insert(Value::String("proxies".into()), Value::Sequence(proxies));
    Ok(serde_yaml::to_string(&Value::Mapping(root))?)
}

fn validate_region_pin(state: &StoredState, code: &str) -> Result<()> {
    let upper = code.to_ascii_uppercase();
    if state
        .region_pins
        .get(&upper)
        .and_then(|id| state.node(id))
        .is_some_and(|n| {
            !state.node_available(n)
                || n.geo
                    .as_ref()
                    .is_none_or(|g| !g.country_code.eq_ignore_ascii_case(&upper))
                || n.probe_error.is_some()
        })
    {
        bail!("{upper} 的固定节点暂不可用，请核验或更换节点");
    }
    Ok(())
}

fn validate_default_exit(state: &StoredState) -> Result<()> {
    if state.nodes.is_empty() {
        bail!("没有可用节点，请先导入订阅或手动添加节点");
    }
    let selection = selected_exit(state)?;
    if selection.nodes.is_empty() {
        bail!("默认出口暂无可用节点，请核验节点或启用订阅");
    }
    if let Some(code) = selection.code.as_deref() {
        validate_region_pin(state, code)?;
        if let Some(node) = pinned_node_for_region(state, code) {
            if node.geo.is_none() {
                bail!("默认地区固定节点还没有检测真实归属地");
            }
        }
    }
    Ok(())
}

fn validate_rule_target(state: &StoredState, rule: &RouteRule) -> Result<()> {
    match rule.target.kind {
        TargetKind::Region => {
            let code = rule
                .target
                .value
                .as_deref()
                .unwrap_or_default()
                .to_ascii_uppercase();
            validate_region_pin(state, &code)?;
            if nodes_for_region(state, &code).is_empty() {
                bail!("规则 {} 指向的 {} 地区暂无已检测节点", rule.value, code);
            }
        }
        TargetKind::Node => {
            let node_id = rule.target.value.as_deref().unwrap_or_default();
            match state.node(node_id) {
                Some(node) if node.geo.is_some() && node.probe_error.is_none() => {}
                Some(_) => bail!("规则 {} 指向的节点还没有验证真实归属地", rule.value),
                None => bail!("规则 {} 指向的节点不存在", rule.value),
            }
        }
        TargetKind::Direct | TargetKind::Reject | TargetKind::Default => {}
    }
    Ok(())
}

pub fn validate_for_connect(state: &StoredState) -> Result<()> {
    state.dns.validate()?;
    if state.direct_only {
        return Ok(());
    }
    if state.block_unavailable_regions {
        anyhow::ensure!(
            state.default_exit_mode == DefaultExitMode::Auto || state.selected_region.is_some(),
            "请先选择默认出口"
        );
        return Ok(());
    }
    validate_default_exit(state)?;
    if !state.direct_only && !state.global_proxy {
        let paused = state.rule_pause_reasons();
        for rule in rules_local_first(state)
            .into_iter()
            .filter(|rule| !paused.contains_key(&rule.id))
        {
            rule.validate().map_err(|error| anyhow!(error))?;
            validate_rule_target(state, rule)?;
        }
    }
    Ok(())
}

pub fn validate_live_routing_change(previous: &StoredState, next: &StoredState) -> Result<()> {
    next.dns.validate()?;
    if next.direct_only {
        return Ok(());
    }
    if next.block_unavailable_regions {
        anyhow::ensure!(
            next.default_exit_mode == DefaultExitMode::Auto || next.selected_region.is_some(),
            "请先选择默认出口"
        );
        return Ok(());
    }
    let default_target_changed = previous.direct_only != next.direct_only
        || previous.default_exit_mode != next.default_exit_mode
        || previous.selected_region != next.selected_region;
    let active_pin_set_or_changed = next.default_exit_mode == DefaultExitMode::Region
        && next.selected_region.as_deref().is_some_and(|code| {
            let upper = code.to_ascii_uppercase();
            let next_pin = next.region_pins.get(&upper);
            next_pin.is_some() && previous.region_pins.get(&upper) != next_pin
        });
    if default_target_changed
        || active_pin_set_or_changed
        || validate_default_exit(previous).is_ok()
    {
        validate_default_exit(next)?;
    } else if next.nodes.is_empty() {
        bail!("没有可用节点，请先导入订阅或手动添加节点");
    }

    if !next.direct_only && !next.global_proxy {
        let next_paused = next.rule_pause_reasons();
        let prev_rules_active = !previous.direct_only && !previous.global_proxy;
        let prev_paused = prev_rules_active
            .then(|| previous.rule_pause_reasons())
            .unwrap_or_default();
        let prev_rules = rules_local_first(previous);
        for rule in rules_local_first(next)
            .into_iter()
            .filter(|rule| !next_paused.contains_key(&rule.id))
        {
            rule.validate().map_err(|error| anyhow!(error))?;
            if let Err(err) = validate_rule_target(next, rule) {
                let pin_unchanged_or_cleared = match rule.target.kind {
                    TargetKind::Region => {
                        let code = rule
                            .target
                            .value
                            .as_deref()
                            .unwrap_or_default()
                            .to_ascii_uppercase();
                        next.region_pins.get(&code).is_none()
                            || previous.region_pins.get(&code) == next.region_pins.get(&code)
                    }
                    _ => true,
                };
                let already_failing = prev_rules_active
                    && pin_unchanged_or_cleared
                    && !prev_paused.contains_key(&rule.id)
                    && prev_rules
                        .iter()
                        .find(|prev_rule| prev_rule.id == rule.id)
                        .is_some_and(|prev_rule| {
                            prev_rule.enabled
                                && prev_rule.target == rule.target
                                && validate_rule_target(previous, prev_rule).is_err()
                        });
                if !already_failing {
                    return Err(err);
                }
            }
        }
    }
    Ok(())
}

fn rules_local_first(state: &StoredState) -> Vec<&crate::models::RouteRule> {
    state.ordered_rules()
}

fn root_base(
    proxy_port: u16,
    enable_tun: bool,
    allow_lan: bool,
    dns_enhanced: bool,
    ipv6_enabled: bool,
    preferences: &crate::dns::DnsPreferences,
    tun_preferences: &crate::tun::TunPreferences,
) -> Result<Mapping> {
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
            Value::Sequence(
                preferences
                    .bootstrap
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
        let resolvers = Value::Sequence(
            preferences
                .upstreams
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        );
        dns.insert(Value::String("nameserver".into()), resolvers.clone());
        dns.insert(Value::String("proxy-server-nameserver".into()), resolvers);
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
    if dns_enhanced {
        preferences.apply_to(&mut root, &mut dns)?;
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
    #[cfg(target_os = "windows")]
    insert_str(&mut tun, "device", "Vela");
    #[cfg(target_os = "linux")]
    insert_str(&mut tun, "device", "vela0");
    insert_str(&mut tun, "stack", "mixed");
    insert_bool(&mut tun, "auto-route", true);
    insert_bool(&mut tun, "auto-detect-interface", true);
    insert_bool(&mut tun, "strict-route", false);
    let tun_preferences = tun_preferences.clone().normalized()?;
    insert_num(&mut tun, "mtu", tun_preferences.mtu);
    if !tun_preferences.excluded_routes.is_empty() {
        tun.insert(Value::String("route-exclude-address".into()), Value::Sequence(tun_preferences.excluded_routes.into_iter().map(Value::String).collect()));
    }
    if dns_enhanced {
        tun.insert(
            Value::String("dns-hijack".into()),
            strings(&["any:53", "tcp://any:53"]),
        );
    }
    root.insert(Value::String("tun".into()), Value::Mapping(tun));
    Ok(root)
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

fn region_group(state: &StoredState, name: &str, country: &str, nodes: &[ManagedNode]) -> Value {
    if let Some(node) = pinned_node_for_region(state, country) {
        return selector_group(name, &[node.name]);
    }
    // A fixed node never silently becomes an automatic route. Empty regions
    // reject traffic while their nodes are being reverified.
    if nodes.is_empty() || state.region_pins.contains_key(country) {
        return selector_group(name, &["REJECT".into()]);
    }
    auto_select_group(name, &node_names(nodes), &state.routing_strategy)
}

fn auto_select_group(
    name: &str,
    proxies: &[String],
    strategy: &RoutingStrategyPreferences,
) -> Value {
    let normalized = strategy.clone().normalized().unwrap_or_default();
    let mut group = Mapping::new();
    insert_str(&mut group, "name", name);
    insert_str(
        &mut group,
        "type",
        match normalized.strategy {
            AutoSelectStrategy::UrlTest => "url-test",
            AutoSelectStrategy::Fallback => "fallback",
        },
    );
    insert_str(&mut group, "url", &normalized.health_check_url);
    insert_num(&mut group, "interval", normalized.interval_secs);
    insert_num(&mut group, "timeout", 3000u64);
    insert_num(&mut group, "max-failed-times", 1u64);
    if normalized.strategy == AutoSelectStrategy::UrlTest {
        insert_num(&mut group, "tolerance", normalized.tolerance_ms);
    }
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
    fn auto_default_spans_enabled_nodes_without_relaxing_explicit_regions() {
        let mut state = state_with_nodes();
        state.default_exit_mode = DefaultExitMode::Auto;
        state.nodes[0].geo = None;
        state.nodes[0].probe_error = Some("geography service unavailable".into());
        state.nodes[4].subscription_id = Some("disabled-source".into());
        state.region_pins.insert("US".into(), "us2".into());
        state.rules.push(crate::models::RouteRule {
            no_resolve: None,
            id: "us-rule".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget::region("US"),
            enabled: true,
            subscription_id: None,
        });
        let document = parsed(&build_runtime_config(&state, 17890, false, Path::new(".")).unwrap());
        assert_eq!(group_type(&document, "PIN-CURRENT"), "url-test");
        let pool = group_proxies(&document, "PIN-CURRENT");
        assert_eq!(pool.len(), 4);
        assert!(pool.contains(&"Tokyo"));
        assert!(!pool.contains(&"Frankfurt"));
        assert_eq!(group_proxies(&document, "REGION-US"), vec!["Los Angeles"]);
        state
            .nodes
            .iter_mut()
            .for_each(|node| node.probe_error = Some("unverified".into()));
        state.block_unavailable_regions = true;
        let document = parsed(&build_runtime_config(&state, 17890, false, Path::new(".")).unwrap());
        assert_eq!(group_proxies(&document, "PIN-CURRENT").len(), 4);
        assert_eq!(group_proxies(&document, "REGION-US"), vec!["REJECT"]);
        state.selected_region = None;
        assert!(validate_for_connect(&state).is_ok());
        state.nodes.clear();
        let document = parsed(&build_runtime_config(&state, 17890, false, Path::new(".")).unwrap());
        assert_eq!(group_proxies(&document, "PIN-CURRENT"), vec!["REJECT"]);
    }

    #[test]
    fn selected_region_uses_url_test_with_matching_nodes_only() {
        let state = state_with_nodes();
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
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
            no_resolve: None,
            id: "r1".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget::region("DE"),
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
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
            no_resolve: None,
            id: "r1".into(),
            match_type: MatchType::IpCidr,
            value: "203.0.113.0/24".into(),
            target: RuleTarget::region("US"),
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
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
            no_resolve: None,
            id: "r1".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget::region("DE"),
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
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
            no_resolve: None,
            id: "r1".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget::region("DE"),
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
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
    fn global_proxy_overrides_direct_fallback() {
        let mut state = state_with_nodes();
        state.fallback = DefaultFallback::Direct;
        state.global_proxy = true;
        let config = build_runtime_config(&state, 17890, false, Path::new(".")).unwrap();
        let document = parsed(&config);
        assert_eq!(
            document["rules"].as_sequence().unwrap(),
            &vec![Value::String("MATCH,PIN-CURRENT".into())]
        );
        state.global_proxy = false;
        let split = build_runtime_config(&state, 17890, false, Path::new(".")).unwrap();
        assert_eq!(
            parsed(&split)["rules"].as_sequence().unwrap(),
            &vec![Value::String("MATCH,DIRECT".into())]
        );
    }

    #[test]
    fn direct_only_connects_without_nodes_or_a_default_region() {
        let state = StoredState {
            direct_only: true,
            ..StoredState::default()
        };
        validate_for_connect(&state).unwrap();
        for enable_tun in [false, true] {
            let config = build_runtime_config(&state, 17890, enable_tun, Path::new(".")).unwrap();
            let document = parsed(&config);
            assert_eq!(
                document["rules"].as_sequence().unwrap(),
                &vec![Value::String("MATCH,DIRECT".into())]
            );
            assert!(document["proxies"].as_sequence().unwrap().is_empty());
            assert!(document["proxy-groups"].as_sequence().unwrap().is_empty());
            assert_eq!(document["tun"]["enable"].as_bool(), Some(enable_tun));
        }
    }

    #[test]
    fn direct_only_bypasses_rules_and_proxy() {
        let mut state = state_with_nodes();
        state.direct_only = true;
        state.rules.push(crate::models::RouteRule {
            no_resolve: None,
            id: "r1".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget::region("DE"),
            enabled: true,
            subscription_id: None,
        });
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
        let document = parsed(&config);
        let rules = document["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        assert_eq!(rules, vec!["MATCH,DIRECT"]);
        assert!(document["proxies"].as_sequence().unwrap().is_empty());
        assert!(document["proxy-groups"].as_sequence().unwrap().is_empty());
    }

    #[test]
    fn default_target_rule_uses_selected_proxy_group() {
        let mut state = state_with_nodes();
        state.fallback = DefaultFallback::Direct;
        state.rules.push(crate::models::RouteRule {
            no_resolve: None,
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
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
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
        state.subscriptions.push(
            serde_json::from_value(serde_json::json!({
                "id":"sub-1", "name":"Source", "url":null, "createdAt":chrono::Utc::now(),
                "updatedAt":null, "nodeCount":0, "lastError":null
            }))
            .unwrap(),
        );
        state.fallback = DefaultFallback::Direct;
        state.rules.push(crate::models::RouteRule {
            no_resolve: None,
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
            no_resolve: None,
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
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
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
        // Unified rule ordering preserves the exact list order regardless of source.
        assert!(imported_index < local_index);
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
            no_resolve: None,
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
            no_resolve: None,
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
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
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
        let config = build_runtime_config(&state, 17890, false, Path::new(".")).unwrap();
        let document = parsed(&config);
        assert_eq!(document["tun"]["enable"].as_bool(), Some(false));
    }

    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn tun_loopback_nodes_use_the_local_interface_without_overriding_explicit_settings() {
        let mut state = state_with_nodes();
        state.nodes[0].server = "127.0.0.1".into();
        state.nodes[0].proxy["server"] = Value::String("127.0.0.1".into());
        let document = parsed(&build_runtime_config(&state, 17890, true, Path::new(".")).unwrap());
        let proxies = document["proxies"].as_sequence().unwrap();
        assert_eq!(
            proxies[0]["interface-name"].as_str(),
            Some(if cfg!(target_os = "macos") {
                "lo0"
            } else {
                "lo"
            })
        );
        assert!(proxies[1].get("interface-name").is_none());
        let document = parsed(&build_runtime_config(&state, 17890, false, Path::new(".")).unwrap());
        assert!(document["proxies"][0].get("interface-name").is_none());
        state.nodes[0].proxy["interface-name"] = Value::String("explicit-interface".into());
        let document = parsed(&build_runtime_config(&state, 17890, true, Path::new(".")).unwrap());
        assert_eq!(
            document["proxies"][0]["interface-name"].as_str(),
            Some("explicit-interface")
        );
    }

    #[test]
    fn lan_sharing_binds_all_interfaces() {
        let mut state = state_with_nodes();
        state.allow_lan = true;
        let config = build_runtime_config(&state, 17890, false, Path::new(".")).unwrap();
        let document = parsed(&config);
        assert_eq!(document["allow-lan"].as_bool(), Some(true));
        assert_eq!(document["bind-address"].as_str(), Some("0.0.0.0"));
    }

    #[test]
    fn dns_and_ipv6_settings_are_applied_to_runtime_config() {
        let mut state = state_with_nodes();
        state.dns_enhanced = true;
        state.ipv6_enabled = true;
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
        let document = parsed(&config);
        assert_eq!(document["ipv6"].as_bool(), Some(true));
        assert_eq!(document["dns"]["enable"].as_bool(), Some(true));
        assert_eq!(document["dns"]["ipv6"].as_bool(), Some(true));
        assert!(document["tun"]["dns-hijack"].as_sequence().is_some());

        state.dns_enhanced = false;
        state.ipv6_enabled = false;
        let config = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
        let document = parsed(&config);
        assert_eq!(document["ipv6"].as_bool(), Some(false));
        assert_eq!(document["dns"]["enable"].as_bool(), Some(false));
        assert!(document["tun"].get("dns-hijack").is_none());
    }

    #[test]
    fn hot_reload_reuses_existing_controller_credentials() {
        let state = state_with_nodes();
        let config = build_runtime_config_with_controller(
            &state,
            17890,
            false,
            45678,
            "reload-secret",
            45679,
            Path::new("."),
        )
        .unwrap();
        let document = parsed(&config);
        assert_eq!(
            document["external-controller"].as_str(),
            Some("127.0.0.1:45678")
        );
        assert_eq!(document["secret"].as_str(), Some("reload-secret"));
        assert_eq!(document["mixed-port"].as_u64(), Some(17890));
        assert_eq!(document["listeners"][0]["port"].as_u64(), Some(45679));
        assert_eq!(
            document["listeners"][0]["proxy"].as_str(),
            Some("PIN-CURRENT")
        );
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core"]
    async fn exit_listener_bypasses_ip_rules_while_normal_requests_still_follow_them() {
        use crate::test_support::{HttpFixture, http_response};

        let directory = crate::test_support::TestDir::new();
        let core = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        let us_server = HttpFixture::new(|_| http_response("200 OK", "", b"selected-US")).await;
        let tw_server = HttpFixture::new(|_| http_response("200 OK", "", b"rule-TW")).await;
        let mut state = state_with_nodes();
        state.dns_enhanced = false;
        state.nodes = vec![node("us", "US", "US", 20), node("tw", "TW", "TW", 30)];
        for (node, port) in state.nodes.iter_mut().zip([us_server.port, tw_server.port]) {
            node.protocol = "http".into();
            node.server = "127.0.0.1".into();
            node.port = port;
            node.proxy = serde_yaml::from_str(&format!(
                "name: {}\ntype: http\nserver: 127.0.0.1\nport: {port}\n",
                node.name
            ))
            .unwrap();
        }
        state.rules = vec![crate::models::RouteRule {
            no_resolve: None,
            id: "ip-rule".into(),
            match_type: MatchType::IpCidr,
            value: "127.0.0.0/8".into(),
            target: RuleTarget {
                kind: TargetKind::Node,
                value: Some("tw".into()),
            },
            enabled: true,
            subscription_id: None,
        }];
        let ports = crate::core::ProbePorts::allocate().unwrap();
        let exit_port = loop {
            let port = crate::core::allocate_local_port(ports.proxy_port).unwrap();
            if port != ports.controller_port {
                break port;
            }
        };
        let config = build_runtime_config_with_controller(
            &state,
            ports.proxy_port,
            false,
            ports.controller_port,
            &ports.secret,
            exit_port,
            directory.path(),
        )
        .unwrap();
        let normal_port = ports.proxy_port;
        let running = crate::core::ProbeCore::start(&core, directory.path(), &config.yaml, ports)
            .await
            .unwrap();
        let query = |port| async move {
            reqwest::Client::builder()
                .no_proxy()
                .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).unwrap())
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .unwrap()
                .get("http://127.0.0.1:9/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        };
        assert_eq!(query(normal_port).await, "rule-TW");
        assert_eq!(query(exit_port).await, "selected-US");
        running.stop().await;
    }

    #[test]
    fn runtime_and_probe_inline_the_same_external_certificate_files() {
        let dir = crate::test_support::TestDir::new();
        let cert = "-----BEGIN CERTIFICATE-----\nfixture\n-----END CERTIFICATE-----\n";
        std::fs::write(dir.path().join("client.pem"), cert).unwrap();
        let mut state = state_with_nodes();
        state.nodes[0].proxy["certificate"] = Value::String("./client.pem".into());
        let runtime = build_runtime_config(&state, 17890, false, dir.path()).unwrap();
        let probe: Value = serde_yaml::from_str(
            &build_probe_config(&state, 17891, 17892, "fixture", dir.path()).unwrap(),
        )
        .unwrap();
        assert_eq!(
            parsed(&runtime)["proxies"][0]["certificate"].as_str(),
            Some(cert)
        );
        assert_eq!(probe["proxies"][0]["certificate"].as_str(), Some(cert));
        assert_eq!(
            state.nodes[0].proxy["certificate"].as_str(),
            Some("./client.pem")
        );
        std::fs::remove_file(dir.path().join("client.pem")).unwrap();
        let error = format!(
            "{:#}",
            build_probe_config(&state, 17891, 17892, "fixture", dir.path()).unwrap_err()
        );
        assert!(
            error.contains("证书或密钥不可用") && error.contains("无法读取引用文件"),
            "{error}"
        );
    }

    #[test]
    #[ignore = "requires a prepared Mihomo binary; run npm run prepare:sidecars first"]
    fn runtime_configs_are_accepted_by_mihomo() {
        let core = std::env::var_os("VELA_TEST_CORE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/bin")
                    .join(crate::core_manager::binary_name())
            });
        assert!(
            core.is_file(),
            "Mihomo binary not found: {}",
            core.display()
        );
        let directory =
            std::env::temp_dir().join(format!("vela-config-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let result = (|| -> anyhow::Result<()> {
            for policy in ["direct", "split", "global"] {
                for enable_tun in [false, true] {
                    let mut state = state_with_nodes();
                    state.tun = crate::tun::TunPreferences { mtu: 1400, excluded_routes: vec!["10.0.0.0/8".into(), "fd00::/64".into()] };
                    state.fallback = DefaultFallback::Direct;
                    state.direct_only = policy == "direct";
                    state.global_proxy = policy == "global";
                    if state.direct_only {
                        state.nodes.clear();
                        state.selected_region = None;
                    }
                    let config = build_runtime_config_with_controller(
                        &state,
                        17890,
                        enable_tun,
                        17891,
                        "test-secret",
                        17892,
                        Path::new("."),
                    )?;
                    let file = directory.join(format!("{policy}-{enable_tun}.yaml"));
                    std::fs::write(&file, config.yaml)?;
                    let output = std::process::Command::new(&core)
                        .arg("-t")
                        .arg("-d")
                        .arg(&directory)
                        .arg("-f")
                        .arg(&file)
                        .output()?;
                    if !output.status.success() {
                        anyhow::bail!(
                            "{policy} (tun={enable_tun}) rejected: {}{}",
                            String::from_utf8_lossy(&output.stdout),
                            String::from_utf8_lossy(&output.stderr)
                        );
                    }
                }
            }
            Ok(())
        })();
        std::fs::remove_dir_all(&directory).unwrap();
        result.unwrap();
    }
    #[test]
    fn disabled_sources_leave_candidate_pools_and_pause_their_rules_without_losing_intent() {
        let mut state = state_with_nodes();
        state.subscriptions.push(serde_json::from_value(serde_json::json!({"id":"source", "name":"Source", "enabled":false, "url":null, "createdAt":Utc::now(), "updatedAt":null,"nodeCount":1,"lastError":null})).unwrap());
        state.nodes[1].subscription_id = Some("source".into());
        state.nodes[1].manual = false;
        state.region_pins.insert("US".into(), "us1".into());
        let rule = crate::models::RouteRule {
            no_resolve: None,
            id: "source-rule".into(),
            match_type: MatchType::DomainSuffix,
            value: "source.example".into(),
            target: RuleTarget {
                kind: TargetKind::Direct,
                value: None,
            },
            enabled: true,
            subscription_id: Some("source".into()),
        };
        state.rules.push(rule);
        state.normalize();
        assert_eq!(state.region_pins.get("US").map(String::as_str), Some("us1"));
        assert!(validate_for_connect(&state).is_err());
        state.region_pins.clear();
        let yaml = build_runtime_config(&state, 17890, false, Path::new("."))
            .unwrap()
            .yaml;
        assert!(!yaml.contains("Seattle") && !yaml.contains("source.example"));
        assert!(state.rules[0].enabled && !state.rule_effective(&state.rules[0]));
        state.subscriptions[0].enabled = true;
        let yaml = build_runtime_config(&state, 17890, false, Path::new("."))
            .unwrap()
            .yaml;
        assert!(yaml.contains("Seattle") && yaml.contains("source.example"));
    }

    #[test]
    fn geoip_off_preserves_enabled_rules_but_omits_them_from_the_kernel() {
        let mut state = state_with_nodes();
        state.geoip.enabled = false;
        state.rules.push(crate::models::RouteRule {
            no_resolve: None,
            id: "geo".into(),
            match_type: MatchType::GeoIp,
            value: "CN".into(),
            target: RuleTarget {
                kind: TargetKind::Direct,
                value: None,
            },
            enabled: true,
            subscription_id: None,
        });
        assert!(state.rules[0].enabled);
        assert_eq!(
            state.rule_pause_reason(&state.rules[0]).as_deref(),
            Some("GeoIP 已关闭")
        );
        assert!(
            !build_runtime_config(&state, 17890, false, Path::new("."))
                .unwrap()
                .yaml
                .contains("GEOIP,CN")
        );
        state.geoip.enabled = true;
        assert!(
            build_runtime_config(&state, 17890, false, Path::new("."))
                .unwrap()
                .yaml
                .contains("GEOIP,CN")
        );
    }

    #[test]
    fn live_routing_change_allows_escaping_broken_pin_and_keeps_invariants() {
        let mut base = state_with_nodes();
        base.selected_region = Some("US".into());
        base.region_pins.insert("US".into(), "us1".into());
        base.nodes[1].probe_error = Some("出口地区已变化".into());
        base.rules.push(crate::models::RouteRule {
            no_resolve: None,
            id: "us-rule".into(),
            match_type: MatchType::DomainSuffix,
            value: "ai.example".into(),
            target: RuleTarget {
                kind: TargetKind::Region,
                value: Some("US".into()),
            },
            enabled: true,
            subscription_id: None,
        });

        let mut switch_to_jp = base.clone();
        switch_to_jp.default_exit_mode = DefaultExitMode::Region;
        switch_to_jp.selected_region = Some("JP".into());
        assert!(validate_live_routing_change(&base, &switch_to_jp).is_ok());

        let mut switch_to_auto = base.clone();
        switch_to_auto.default_exit_mode = DefaultExitMode::Auto;
        switch_to_auto.selected_region = None;
        assert!(validate_live_routing_change(&base, &switch_to_auto).is_ok());

        let mut unpin_us = base.clone();
        unpin_us.region_pins.remove("US");
        assert!(validate_live_routing_change(&base, &unpin_us).is_ok());

        let mut switch_to_broken = base.clone();
        switch_to_broken.selected_region = Some("GB".into());
        assert!(validate_live_routing_change(&base, &switch_to_broken).is_err());

        let mut add_broken_rule = switch_to_jp.clone();
        add_broken_rule.rules.push(crate::models::RouteRule {
            no_resolve: None,
            id: "uk-rule".into(),
            match_type: MatchType::DomainSuffix,
            value: "bbc.example".into(),
            target: RuleTarget {
                kind: TargetKind::Region,
                value: Some("GB".into()),
            },
            enabled: true,
            subscription_id: None,
        });
        assert!(validate_live_routing_change(&switch_to_jp, &add_broken_rule).is_err());

        let mut healthy = state_with_nodes();
        healthy.subscriptions.push(serde_json::from_value(serde_json::json!({"id":"jp-sub","name":"JP","enabled":true,"url":null,"createdAt":Utc::now(),"updatedAt":null,"nodeCount":1,"lastError":null})).unwrap());
        healthy.nodes[0].subscription_id = Some("jp-sub".into());
        healthy.nodes[0].manual = false;
        healthy.selected_region = Some("JP".into());
        let mut disable_jp_sub = healthy.clone();
        disable_jp_sub.subscriptions[0].enabled = false;
        assert!(validate_live_routing_change(&healthy, &disable_jp_sub).is_err());
    }

    #[test]
    fn routing_strategy_controls_url_test_vs_fallback_and_health_check_parameters() {
        let mut state = state_with_nodes();
        state.selected_region = Some("JP".into());
        state.routing_strategy = RoutingStrategyPreferences {
            strategy: AutoSelectStrategy::Fallback,
            health_check_url: "https://cp.cloudflare.com/generate_204".into(),
            interval_secs: 120,
            tolerance_ms: 150,
        };
        let built = build_runtime_config(&state, 7890, false, Path::new(".")).unwrap();
        let doc: Value = serde_yaml::from_str(&built.yaml).unwrap();
        let pin = doc["proxy-groups"]
            .as_sequence()
            .unwrap()
            .iter()
            .find(|g| g["name"].as_str() == Some("PIN-CURRENT"))
            .unwrap();
        assert_eq!(pin["type"].as_str(), Some("fallback"));
        assert_eq!(
            pin["url"].as_str(),
            Some("https://cp.cloudflare.com/generate_204")
        );
        assert_eq!(pin["interval"].as_u64(), Some(120));
        assert!(
            pin.get("tolerance").is_none(),
            "fallback groups must omit url-test tolerance"
        );

        state.routing_strategy.strategy = AutoSelectStrategy::UrlTest;
        let built = build_runtime_config(&state, 7890, false, Path::new(".")).unwrap();
        let doc: Value = serde_yaml::from_str(&built.yaml).unwrap();
        let pin = doc["proxy-groups"]
            .as_sequence()
            .unwrap()
            .iter()
            .find(|g| g["name"].as_str() == Some("PIN-CURRENT"))
            .unwrap();
        assert_eq!(pin["type"].as_str(), Some("url-test"));
        assert_eq!(pin["tolerance"].as_u64(), Some(150));

        // Validation rejects out-of-range values
        assert!(
            RoutingStrategyPreferences {
                interval_secs: 10,
                ..Default::default()
            }
            .normalized()
            .is_err()
        );
        assert!(
            RoutingStrategyPreferences {
                tolerance_ms: 800,
                ..Default::default()
            }
            .normalized()
            .is_err()
        );
        assert!(
            RoutingStrategyPreferences {
                health_check_url: "ftp://example.com".into(),
                ..Default::default()
            }
            .normalized()
            .is_err()
        );
    }

    #[test]
    fn fallback_and_pools_prioritize_steady_nodes_over_unstable_low_latency_nodes() {
        let mut state = state_with_nodes();
        state.selected_region = Some("US".into());
        state.default_exit_mode = DefaultExitMode::Region;
        state.routing_strategy.strategy = AutoSelectStrategy::Fallback;
        // us2 ("Los Angeles", 20ms) is unstable (40); us1 ("Seattle", 90ms) is unscored; us3 ("New York", 120ms) is steady (95).
        state.node_stability_scores.insert("us2".into(), 40);
        state.node_stability_scores.insert("us3".into(), 95);

        let region_ordered = nodes_for_region(&state, "US");
        let region_ids: Vec<&str> = region_ordered.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(region_ids, vec!["us3", "us1", "us2"]);

        let auto_ordered = nodes_for_auto(&state);
        assert_eq!(auto_ordered[0].id, "us3");

        let built = build_runtime_config(&state, 7890, false, Path::new(".")).unwrap();
        let doc: Value = serde_yaml::from_str(&built.yaml).unwrap();
        let proxies = group_proxies(&doc, "PIN-CURRENT");
        assert_eq!(proxies, vec!["New York", "Seattle", "Los Angeles"]);
    }
}
