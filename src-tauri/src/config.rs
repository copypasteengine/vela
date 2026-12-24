use crate::models::{
    AutoSelectStrategy, DefaultExitMode, DefaultFallback, ManagedNode, MatchType, RouteRule,
    RoutingStrategyPreferences, StoredState, TargetKind,
};
use anyhow::{Context, Result, anyhow, bail};
use serde_yaml::{Mapping, Value};
use std::path::Path;

pub(crate) fn nic_tag(iface: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(iface.trim().as_bytes());
    format!(
        "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5]
    )
}

pub(crate) fn nic_direct_proxy_name(iface: &str) -> String {
    format!("NIC-DIRECT-{}", nic_tag(iface))
}

pub(crate) fn nic_cloned_proxy_name(node_id: &str, iface: &str) -> String {
    format!("NIC-NODE-{}-{}", nic_tag(iface), node_id)
}

pub(crate) fn rule_runtime_group_name(state: &StoredState, rule: &RouteRule) -> Option<String> {
    let nic = state.effective_rule_interface(rule);
    match (rule.target.kind, nic) {
        (TargetKind::Reject, _) => None,
        (TargetKind::Direct, None) => None,
        (TargetKind::Direct, Some(_)) => Some(format!("RULE-NIC-{}", rule.id)),
        (TargetKind::Default, None) => Some("PIN-CURRENT".to_string()),
        (TargetKind::Default, Some(iface)) => Some(format!("PIN-CURRENT-NIC-{}", nic_tag(iface))),
        (TargetKind::Region, None) => rule
            .target
            .value
            .as_deref()
            .map(|code| format!("REGION-{}", code.to_ascii_uppercase())),
        (TargetKind::Region, Some(iface)) => rule
            .target
            .value
            .as_deref()
            .map(|code| format!("REGION-{}-NIC-{}", code.to_ascii_uppercase(), nic_tag(iface))),
        (TargetKind::Node, _) => Some(format!("NODE-{}", rule.id)),
    }
}

pub(crate) fn unwrap_runtime_proxy_node_id(runtime_name: &str) -> Option<&str> {
    let rest = runtime_name.strip_prefix("NIC-NODE-")?;
    let (tag, node_id) = rest.split_once('-')?;
    (tag.len() == 12 && tag.bytes().all(|b| b.is_ascii_hexdigit()) && !node_id.is_empty())
        .then_some(node_id)
}

pub(crate) enum ResolvedRuntimeProxy<'a> {
    RuleDirect {
        iface: Option<&'a str>,
    },
    RuleClonedNode {
        node: Option<&'a ManagedNode>,
        iface: Option<&'a str>,
    },
}

pub(crate) struct RuleNicIndex<'a> {
    tag_to_iface: std::collections::HashMap<String, &'a str>,
    nodes_by_id: std::collections::HashMap<&'a str, &'a ManagedNode>,
    rules_by_id: std::collections::HashMap<&'a str, &'a RouteRule>,
}

impl<'a> RuleNicIndex<'a> {
    pub(crate) fn new(state: &'a StoredState) -> Self {
        let mut tag_to_iface = std::collections::HashMap::new();
        let mut rules_by_id = std::collections::HashMap::new();
        for rule in &state.rules {
            if let Some(iface) = state.effective_rule_interface(rule) {
                tag_to_iface.entry(nic_tag(iface)).or_insert(iface);
                rules_by_id.insert(rule.id.as_str(), rule);
            }
        }
        let nodes_by_id = if tag_to_iface.is_empty() {
            std::collections::HashMap::new()
        } else {
            state
                .nodes
                .iter()
                .map(|node| (node.id.as_str(), node))
                .collect()
        };
        Self {
            tag_to_iface,
            nodes_by_id,
            rules_by_id,
        }
    }

    pub(crate) fn resolve(&self, runtime_name: &str, state: &'a StoredState) -> Option<ResolvedRuntimeProxy<'a>> {
        if let Some(tag) = runtime_name.strip_prefix("NIC-DIRECT-") {
            if tag.len() == 12 && tag.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Some(ResolvedRuntimeProxy::RuleDirect {
                    iface: self.tag_to_iface.get(tag).copied(),
                });
            }
        }
        if let Some(rest) = runtime_name.strip_prefix("NIC-NODE-") {
            if let Some((tag, node_id)) = rest.split_once('-') {
                if tag.len() == 12 && tag.bytes().all(|b| b.is_ascii_hexdigit()) && !node_id.is_empty() {
                    let node = self
                        .nodes_by_id
                        .get(node_id)
                        .copied()
                        .or_else(|| state.node(node_id));
                    return Some(ResolvedRuntimeProxy::RuleClonedNode {
                        node,
                        iface: self.tag_to_iface.get(tag).copied(),
                    });
                }
            }
        }
        None
    }

    pub(crate) fn display_chain(&self, raw: &str, state: &'a StoredState) -> String {
        if let Some(tag) = raw.strip_prefix("NIC-DIRECT-") {
            if tag.len() == 12 && tag.bytes().all(|b| b.is_ascii_hexdigit()) {
                let iface = self.tag_to_iface.get(tag).copied().unwrap_or("规则网卡");
                return format!("DIRECT ({iface})");
            }
        }
        if let Some(rest) = raw.strip_prefix("NIC-NODE-") {
            if let Some((tag, node_id)) = rest.split_once('-') {
                if tag.len() == 12 && tag.bytes().all(|b| b.is_ascii_hexdigit()) && !node_id.is_empty() {
                    let node = self
                        .nodes_by_id
                        .get(node_id)
                        .copied()
                        .or_else(|| state.node(node_id));
                    let iface = self.tag_to_iface.get(tag).copied();
                    return match (node, iface) {
                        (Some(node), Some(iface)) => format!("{} ({iface})", node.name),
                        (Some(node), None) => format!("{} (规则网卡)", node.name),
                        (None, Some(iface)) => format!("规则网卡节点 ({iface})"),
                        (None, None) => "规则网卡节点".to_string(),
                    };
                }
            }
        }
        if let Some(rule_id) = raw.strip_prefix("RULE-NIC-") {
            if let Some(iface) = self
                .rules_by_id
                .get(rule_id)
                .and_then(|rule| state.effective_rule_interface(rule))
                .or_else(|| {
                    state
                        .rules
                        .iter()
                        .find(|rule| rule.id == rule_id)
                        .and_then(|rule| state.effective_rule_interface(rule))
                })
            {
                return format!("规则指定网卡 ({iface})");
            }
            return "规则指定网卡".to_string();
        }
        if let Some(tag) = raw.strip_prefix("PIN-CURRENT-NIC-") {
            if tag.len() == 12 && tag.bytes().all(|b| b.is_ascii_hexdigit()) {
                let iface = self.tag_to_iface.get(tag).copied().unwrap_or("规则网卡");
                return format!("PIN-CURRENT ({iface})");
            }
        }
        if let Some(rest) = raw.strip_prefix("REGION-") {
            if let Some((code, tag)) = rest.rsplit_once("-NIC-") {
                if !code.is_empty() && tag.len() == 12 && tag.bytes().all(|b| b.is_ascii_hexdigit()) {
                    let iface = self.tag_to_iface.get(tag).copied().unwrap_or("规则网卡");
                    return format!("REGION-{code} ({iface})");
                }
            }
        }
        raw.to_string()
    }
}

struct NicRuntimeRegistry<'a> {
    state: &'a StoredState,
    file_base: &'a Path,
    proxies: Vec<Value>,
    emitted_proxy_names: std::collections::HashSet<String>,
}

impl<'a> NicRuntimeRegistry<'a> {
    fn new(state: &'a StoredState, file_base: &'a Path) -> Self {
        Self {
            state,
            file_base,
            proxies: Vec::new(),
            emitted_proxy_names: std::collections::HashSet::new(),
        }
    }

    fn ensure_direct(&mut self, iface: &str) -> String {
        let iface = iface.trim();
        let name = nic_direct_proxy_name(iface);
        if self.emitted_proxy_names.insert(name.clone()) {
            let mut mapping = Mapping::new();
            insert_str(&mut mapping, "name", &name);
            insert_str(&mut mapping, "type", "direct");
            insert_str(&mut mapping, "interface-name", iface);
            self.proxies.push(Value::Mapping(mapping));
        }
        name
    }

    fn ensure_cloned_node(&mut self, node: &ManagedNode, iface: &str) -> Result<String> {
        let mut visiting = std::collections::HashSet::new();
        visiting.insert(node.id.clone());
        self.ensure_cloned_node_inner(node, iface.trim(), &mut visiting)
    }

    fn ensure_cloned_node_inner(
        &mut self,
        node: &ManagedNode,
        iface: &str,
        visiting: &mut std::collections::HashSet<String>,
    ) -> Result<String> {
        let cloned_name = nic_cloned_proxy_name(&node.id, iface);
        if self.emitted_proxy_names.contains(&cloned_name) {
            return Ok(cloned_name);
        }
        let dialer_node = (!node.is_direct())
            .then(|| {
                node.proxy["dialer-proxy"]
                    .as_str()
                    .map(str::trim)
                    .filter(|value| !value.is_empty() && *value != "DIRECT")
            })
            .flatten()
            .and_then(|dialer| {
                self.state
                    .nodes
                    .iter()
                    .find(|candidate| candidate.name == dialer && self.state.node_available(candidate))
            });

        let cloned_dialer = if let Some(dialer) = dialer_node {
            if visiting.insert(dialer.id.clone()) {
                let name = self.ensure_cloned_node_inner(dialer, iface, visiting)?;
                visiting.remove(&dialer.id);
                Some(name)
            } else {
                None
            }
        } else {
            None
        };

        let mut proxy = node.proxy.clone();
        crate::node_files::inline(&mut proxy, self.file_base)
            .with_context(|| format!("节点 {} 的证书或密钥不可用", node.name))?;
        if let Some(mapping) = proxy.as_mapping_mut() {
            insert_str(mapping, "name", &cloned_name);
            if let Some(dialer_name) = cloned_dialer {
                insert_str(mapping, "dialer-proxy", &dialer_name);
                mapping.remove(&Value::String("interface-name".into()));
            } else if !node.is_direct()
                && cfg!(any(target_os = "macos", target_os = "linux"))
                && crate::network_interfaces::is_loopback_node(node)
            {
                insert_str(
                    mapping,
                    "interface-name",
                    crate::network_interfaces::loopback_interface_name(),
                );
            } else {
                insert_str(mapping, "interface-name", iface);
            }
        }
        self.emitted_proxy_names.insert(cloned_name.clone());
        self.proxies.push(proxy);
        Ok(cloned_name)
    }
}

fn has_group(groups: &[Value], group_name: &str) -> bool {
    groups.iter().any(|group| {
        group
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name == group_name)
    })
}

fn region_group_with_nic(
    state: &StoredState,
    name: &str,
    country: &str,
    nodes: &[ManagedNode],
    iface: &str,
    registry: &mut NicRuntimeRegistry<'_>,
) -> Result<Value> {
    if let Some(node) = pinned_node_for_region(state, country) {
        let cloned = registry.ensure_cloned_node(&node, iface)?;
        return Ok(selector_group(name, &[cloned]));
    }
    if nodes.is_empty() || state.region_pins.contains_key(country) {
        return Ok(selector_group(name, &["REJECT".into()]));
    }
    let names = nodes
        .iter()
        .map(|node| registry.ensure_cloned_node(node, iface))
        .collect::<Result<Vec<_>>>()?;
    Ok(auto_select_group(name, &names, &state.routing_strategy))
}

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
        .filter(|n| !n.is_direct() && state.node_available(n))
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
        .filter(|node| !node.is_direct() && state.node_available(node))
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
        .filter(|node| !node.is_direct() && state.node_available(node))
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

#[cfg(test)]
pub(crate) fn build_runtime_document_with_lan_ips(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
    controller: Option<(u16, &str, u16)>,
    file_base: &Path,
    lan_bind_ips: &[String],
) -> Result<(Value, u16, String, u16)> {
    let system_dns = crate::system_dns::discover_cached();
    build_runtime_document_with_lan_ips_inner(
        state,
        proxy_port,
        enable_tun,
        controller,
        file_base,
        Some(lan_bind_ips),
        &system_dns,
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
    let system_dns = crate::system_dns::discover_cached();
    build_runtime_document_with_lan_ips_inner(
        state,
        proxy_port,
        enable_tun,
        controller,
        file_base,
        None,
        &system_dns,
    )
}

fn build_runtime_document_with_lan_ips_inner(
    state: &StoredState,
    proxy_port: u16,
    enable_tun: bool,
    controller: Option<(u16, &str, u16)>,
    file_base: &Path,
    override_lan_bind_ips: Option<&[String]>,
    system_dns: &crate::system_dns::SystemDnsInfo,
) -> Result<(Value, u16, String, u16)> {
    validate_for_connect(state)?;
    if !state.direct_only {
        crate::nodes::validate_dependencies(
            state.nodes.iter().filter(|node| state.node_available(node)),
        )?;
    }

    let per_nic_lan = state.allow_lan && !state.lan_listen_interfaces.is_empty();
    let resolved_lan_bind_ips: Vec<String> = if per_nic_lan {
        match override_lan_bind_ips {
            Some(ips) => ips.to_vec(),
            None => crate::core::resolve_lan_bind_ips(
                &state.lan_listen_interfaces,
                state.ipv6_enabled,
                &[],
                Some(state.dns.effective_fake_ip_net()),
            ),
        }
    } else {
        Vec::new()
    };
    let wildcard_lan = state.allow_lan && state.lan_listen_interfaces.is_empty();
    let effective_lan_allowed_ips: Vec<String> = if state.allow_lan && !state.lan_allowed_ips.is_empty() {
        let mut allowed = vec!["127.0.0.0/8".to_string(), "::1/128".to_string()];
        for cidr in crate::core::normalize_lan_allowed_ips(&state.lan_allowed_ips)? {
            if !allowed.iter().any(|existing| existing == &cidr) {
                allowed.push(cidr);
            }
        }
        allowed
    } else {
        Vec::new()
    };

    let (dns_outbound_aliases, dns_groups) = dns_outbound_aliases(state);
    let intranet_plan = crate::intranet::plan_for(state, system_dns);
    let mut root = root_base(
        proxy_port,
        enable_tun,
        wildcard_lan,
        &effective_lan_allowed_ips,
        state.dns_enhanced,
        state.ipv6_enabled,
        state.default_outbound_interface.as_deref(),
        &state.dns,
        &state.tun,
        &dns_outbound_aliases,
        &intranet_plan,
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
    let mut nic_registry = NicRuntimeRegistry::new(state, file_base);

    let default_selection = if !state.direct_only {
        let selection = selected_exit(state)?;
        groups.push(match &selection.code {
            Some(code) => region_group(state, "PIN-CURRENT", code, &selection.nodes),
            None if selection.nodes.is_empty() => selector_group("PIN-CURRENT", &["REJECT".into()]),
            None => auto_select_group(
                "PIN-CURRENT",
                &node_names(&selection.nodes),
                &state.routing_strategy,
            ),
        });
        Some(selection)
    } else {
        None
    };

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
    let mut listeners = vec![Value::Mapping(exit_listener)];
    for (idx, ip) in resolved_lan_bind_ips.iter().enumerate() {
        let mut lan_listener = Mapping::new();
        insert_str(&mut lan_listener, "name", &format!("vela-lan-{idx}"));
        insert_str(&mut lan_listener, "type", "mixed");
        insert_str(&mut lan_listener, "listen", ip);
        insert_num(&mut lan_listener, "port", proxy_port);
        listeners.push(Value::Mapping(lan_listener));
    }
    root.insert(
        Value::String("listeners".into()),
        Value::Sequence(listeners),
    );

    let mut rules = Vec::new();
    // TUN captures traffic that the OS proxy bypass list would otherwise keep
    // local. Emit the shared intranet DIRECT rules first so a company domain
    // resolving to a public split-horizon address is still dialed locally.
    if enable_tun && !state.direct_only {
        rules.extend(intranet_plan.rules.iter().cloned().map(Value::String));
    }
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
            let rule_iface = state.effective_rule_interface(rule);
            let target = match rule.target.kind {
                TargetKind::Direct => {
                    if let Some(iface) = rule_iface {
                        let direct_proxy = nic_registry.ensure_direct(iface);
                        let group_name = format!("RULE-NIC-{}", rule.id);
                        groups.push(selector_group(&group_name, &[direct_proxy]));
                        group_name
                    } else {
                        "DIRECT".to_string()
                    }
                }
                TargetKind::Reject => "REJECT".to_string(),
                TargetKind::Default => {
                    if let Some(iface) = rule_iface {
                        let group_name = format!("PIN-CURRENT-NIC-{}", nic_tag(iface));
                        if !has_group(&groups, &group_name) {
                            let selection = default_selection
                                .as_ref()
                                .expect("default selection exists when !direct_only");
                            let group = match selection.code.as_deref() {
                                Some(code) => region_group_with_nic(
                                    state,
                                    &group_name,
                                    code,
                                    &selection.nodes,
                                    iface,
                                    &mut nic_registry,
                                )?,
                                None if selection.nodes.is_empty() => {
                                    selector_group(&group_name, &["REJECT".into()])
                                }
                                None => {
                                    let names = selection
                                        .nodes
                                        .iter()
                                        .map(|node| nic_registry.ensure_cloned_node(node, iface))
                                        .collect::<Result<Vec<_>>>()?;
                                    auto_select_group(
                                        &group_name,
                                        &names,
                                        &state.routing_strategy,
                                    )
                                }
                            };
                            groups.push(group);
                        }
                        group_name
                    } else {
                        "PIN-CURRENT".to_string()
                    }
                }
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
                    if let Some(iface) = rule_iface {
                        let group_name = format!("REGION-{code}-NIC-{}", nic_tag(iface));
                        if !has_group(&groups, &group_name) {
                            groups.push(region_group_with_nic(
                                state,
                                &group_name,
                                &code,
                                &nodes,
                                iface,
                                &mut nic_registry,
                            )?);
                        }
                        group_name
                    } else {
                        let group_name = format!("REGION-{code}");
                        if !has_group(&groups, &group_name) {
                            groups.push(region_group(state, &group_name, &code, &nodes));
                        }
                        group_name
                    }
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
                    let eligible = node.is_rule_target_ready();
                    if !eligible && !state.block_unavailable_regions {
                        bail!("规则 {} 指向的节点还没有验证真实归属地", rule.value);
                    }
                    let group_name = format!("NODE-{}", rule.id);
                    let proxy_name = if !eligible {
                        "REJECT".into()
                    } else if let Some(iface) = rule_iface {
                        nic_registry.ensure_cloned_node(node, iface)?
                    } else {
                        node.name.clone()
                    };
                    groups.push(selector_group(&group_name, &[proxy_name]));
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

    let dns_node_ids: std::collections::HashSet<&str> = dns_groups
        .iter()
        .map(|(node_id, _, _)| node_id.as_str())
        .collect();
    for (_, alias, node_name) in &dns_groups {
        groups.push(selector_group(alias, &[node_name.clone()]));
    }

    let has_global_interface = state
        .default_outbound_interface
        .as_deref()
        .is_some_and(|iface| !iface.trim().is_empty());
    let mut proxies = state
        .nodes
        .iter()
        .filter(|node| {
            state.node_available(node)
                && (!state.direct_only || dns_node_ids.contains(node.id.as_str()))
        })
        .map(|node| {
            runtime_proxy(
                node,
                enable_tun || has_global_interface,
                state.effective_node_interface(node),
                file_base,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    proxies.extend(nic_registry.proxies);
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

fn dns_outbound_aliases(
    state: &StoredState,
) -> (
    std::collections::BTreeMap<String, String>,
    Vec<(String, String, String)>,
) {
    let mut aliases = std::collections::BTreeMap::new();
    let mut groups = Vec::new();
    if !state.dns_enhanced {
        return (aliases, groups);
    }
    let mut seen_ids = std::collections::HashSet::new();
    for node_id in state.dns.policy_outbounds.values() {
        let trimmed = node_id.trim();
        if trimmed.is_empty() || !seen_ids.insert(trimmed.to_string()) {
            continue;
        }
        if let Some(node) = state
            .node(trimmed)
            .filter(|node| node.is_direct() && state.node_available(node))
        {
            let alias = format!("DNS-OUT-{}", groups.len() + 1);
            aliases.insert(node.id.clone(), alias.clone());
            groups.push((node.id.clone(), alias, node.name.clone()));
        }
    }
    (aliases, groups)
}

fn runtime_proxy(
    node: &ManagedNode,
    bind_loopback: bool,
    effective_interface: Option<&str>,
    file_base: &Path,
) -> Result<Value> {
    let mut proxy = node.proxy.clone();
    crate::node_files::inline(&mut proxy, file_base)
        .with_context(|| format!("节点 {} 的证书或密钥不可用", node.name))?;
    if node.is_direct() {
        if let (Some(mapping), Some(iface)) = (proxy.as_mapping_mut(), effective_interface) {
            insert_str(mapping, "interface-name", iface);
        }
        return Ok(proxy);
    }
    if let Some(mapping) = proxy.as_mapping_mut() {
        if let Some(iface) = effective_interface {
            insert_str(mapping, "interface-name", iface);
        } else {
            mapping.remove(Value::String("interface-name".into()));
        }
    }
    let server = node.server.trim_start_matches('[').trim_end_matches(']');
    let loopback = server.eq_ignore_ascii_case("localhost")
        || server
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if bind_loopback && loopback && cfg!(any(target_os = "macos", target_os = "linux")) {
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
    let (dns_outbound_aliases, dns_groups) = dns_outbound_aliases(state);
    state.dns.apply_to(&mut root, &mut dns, &dns_outbound_aliases)?;
    let system_dns = crate::system_dns::discover_cached();
    crate::intranet::plan_for(state, &system_dns).apply_dns(&mut dns);
    // Probe configs stay redir-host; fake-ip-filter is ignored in that mode.
    dns.remove(Value::String("fake-ip-filter".into()));
    root.insert(Value::String("dns".into()), Value::Mapping(dns));
    if !dns_groups.is_empty() {
        let groups = dns_groups
            .iter()
            .map(|(_, alias, node_name)| selector_group(alias, &[node_name.clone()]))
            .collect();
        root.insert(
            Value::String("proxy-groups".into()),
            Value::Sequence(groups),
        );
    }
    let proxies = state
        .nodes
        .iter()
        .map(|node| {
            runtime_proxy(
                node,
                interface.is_some(),
                state.effective_node_interface(node),
                file_base,
            )
        })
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
                Some(node) if node.is_rule_target_ready() => {}
                Some(_) => bail!("规则 {} 指向的节点还没有验证真实归属地", rule.value),
                None => bail!("规则 {} 指向的节点不存在", rule.value),
            }
        }
        TargetKind::Direct | TargetKind::Reject | TargetKind::Default => {}
    }
    Ok(())
}

pub fn validate_for_connect(state: &StoredState) -> Result<()> {
    crate::tun::validate_network_invariants(state, &[])?;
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
    wildcard_lan: bool,
    lan_allowed_ips: &[String],
    dns_enhanced: bool,
    ipv6_enabled: bool,
    default_outbound_interface: Option<&str>,
    preferences: &crate::dns::DnsPreferences,
    tun_preferences: &crate::tun::TunPreferences,
    dns_outbound_aliases: &std::collections::BTreeMap<String, String>,
    intranet_plan: &crate::intranet::IntranetPlan,
) -> Result<Mapping> {
    let mut root = Mapping::new();
    insert_num(&mut root, "mixed-port", proxy_port);
    insert_str(
        &mut root,
        "bind-address",
        if wildcard_lan { "0.0.0.0" } else { "127.0.0.1" },
    );
    insert_bool(&mut root, "allow-lan", wildcard_lan);
    if !lan_allowed_ips.is_empty() {
        root.insert(
            Value::String("lan-allowed-ips".into()),
            Value::Sequence(
                lan_allowed_ips
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
    }
    insert_str(&mut root, "mode", "rule");
    insert_str(&mut root, "log-level", "warning");
    insert_bool(&mut root, "ipv6", ipv6_enabled);
    insert_bool(&mut root, "unified-delay", true);
    insert_bool(&mut root, "tcp-concurrent", true);
    insert_str(&mut root, "find-process-mode", "off");
    let pinned_interface = default_outbound_interface
        .map(str::trim)
        .filter(|iface| !iface.is_empty());
    if let Some(iface) = pinned_interface {
        insert_str(&mut root, "interface-name", iface);
    }

    let mut profile = Mapping::new();
    insert_bool(&mut profile, "store-selected", false);
    insert_bool(&mut profile, "store-fake-ip", dns_enhanced);
    root.insert(Value::String("profile".into()), Value::Mapping(profile));

    // TUN captures port 53 for every process. Even when the user turned off
    // "smart DNS", the kernel must answer those hijacked queries; in that mode
    // it behaves as a transparent pass-through to the system resolver instead
    // of disabling DNS (which used to leave TUN machines without working DNS).
    let tun_dns_passthrough = enable_tun && !dns_enhanced;
    let dns_active = dns_enhanced || tun_dns_passthrough;
    let mut dns = Mapping::new();
    insert_bool(&mut dns, "enable", dns_active);
    insert_bool(&mut dns, "ipv6", ipv6_enabled && dns_active);
    if dns_enhanced {
        insert_str(&mut dns, "enhanced-mode", "fake-ip");
        insert_str(&mut dns, "fake-ip-range", &preferences.effective_fake_ip_range());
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
        // Intranet patterns are merged by the shared plan below.
        dns.insert(Value::String("fake-ip-filter".into()), Value::Sequence(Vec::new()));
    } else if tun_dns_passthrough {
        insert_str(&mut dns, "enhanced-mode", "redir-host");
        let system = strings(&["system"]);
        dns.insert(Value::String("nameserver".into()), system.clone());
        dns.insert(Value::String("proxy-server-nameserver".into()), system);
    }
    if dns_enhanced {
        preferences.apply_to(&mut root, &mut dns, dns_outbound_aliases)?;
        // Explicit user policies were applied first; automatic intranet rules
        // only fill gaps and never override them.
        intranet_plan.apply_dns(&mut dns);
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
    insert_bool(&mut tun, "auto-detect-interface", pinned_interface.is_none());
    insert_bool(&mut tun, "strict-route", false);
    let tun_preferences = tun_preferences
        .clone()
        .normalized_with_fake_ip(preferences.effective_fake_ip_net())?;
    insert_num(&mut tun, "mtu", tun_preferences.mtu);
    let excluded_route_list: Vec<String> = if enable_tun {
        crate::intranet::merged_route_exclusions(
            &tun_preferences.excluded_routes,
            intranet_plan,
            &preferences.effective_fake_ip_net(),
        )
    } else {
        tun_preferences.excluded_routes.clone()
    };
    if !excluded_route_list.is_empty() {
        tun.insert(
            Value::String("route-exclude-address".into()),
            Value::Sequence(excluded_route_list.into_iter().map(Value::String).collect()),
        );
    }
    if !tun_preferences.exclude_interfaces.is_empty() {
        tun.insert(
            Value::String("exclude-interface".into()),
            Value::Sequence(
                tun_preferences
                    .exclude_interfaces
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ),
        );
    }
    if !tun_preferences.include_interfaces.is_empty() {
        tun.insert(
            Value::String("include-interface".into()),
            Value::Sequence(
                tun_preferences
                    .include_interfaces
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ),
        );
    }
    if dns_active {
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
            outbound_interface: None,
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
            outbound_interface: None,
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
            outbound_interface: None,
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
            outbound_interface: None,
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
            outbound_interface: None,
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
        // Global mode still honours the shared intranet direct policy: company
        // LAN names must not be sent to the proxy. The user's ordinary rules
        // remain ignored and the default exit is still the catch-all.
        assert_eq!(rules.last().copied(), Some("MATCH,PIN-CURRENT"));
        assert!(rules.contains(&"DOMAIN-SUFFIX,local,DIRECT"));
        assert!(!rules.iter().any(|rule| rule.contains("example.com")));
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
            outbound_interface: None,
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
            outbound_interface: None,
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
            outbound_interface: None,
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
            outbound_interface: None,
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
            outbound_interface: None,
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
            outbound_interface: None,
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
        // TUN always hijacks port 53. With smart DNS switched off the built-in
        // resolver transparently follows the system resolver instead of being
        // disabled (which used to leave TUN sessions with broken DNS).
        assert_eq!(document["dns"]["enable"].as_bool(), Some(true));
        assert_eq!(document["dns"]["enhanced-mode"].as_str(), Some("redir-host"));
        assert_eq!(document["dns"]["nameserver"][0].as_str(), Some("system"));
        assert_eq!(
            document["dns"]["proxy-server-nameserver"][0].as_str(),
            Some("system")
        );
        assert!(document["tun"]["dns-hijack"].as_sequence().is_some());
        assert!(document["dns"].get("fake-ip-range").is_none());

        // Outside TUN the switch keeps its original meaning: mihomo DNS off.
        state.ipv6_enabled = true;
        let proxy_mode = build_runtime_config(&state, 17890, false, Path::new(".")).unwrap();
        let proxy_doc = parsed(&proxy_mode);
        assert_eq!(proxy_doc["dns"]["enable"].as_bool(), Some(false));
        assert!(proxy_doc["dns"].get("nameserver").is_none());
    }

    fn strings_at(value: &Value) -> Vec<String> {
        value
            .as_sequence()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn policy_servers<'a>(doc: &'a Value, field: &str, key: &str) -> Vec<&'a str> {
        doc["dns"][field]
            .as_mapping()
            .and_then(|map| map.get(Value::String(key.into())))
            .and_then(Value::as_sequence)
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    }

    #[test]
    fn tun_zero_config_bypasses_lan_and_resolves_intranet_dns_without_overriding_user_policy() {
        let mut state = state_with_nodes();
        state.system_proxy_bypass = crate::system_proxy::SystemProxyBypassPreferences {
            use_defaults: true,
            custom_entries: vec![
                "*.partner.example".into(),
                "nas.legacy.example".into(),
                "*.vendor.example".into(),
                "203.0.113.0/24".into(),
                "198.51.100.7".into(),
            ],
        };
        // An explicit advanced policy for the same company namespace must win
        // over the automatic "use the system resolver" default.
        state
            .dns
            .policies
            .insert("+.vendor.example".into(), vec!["10.0.0.53".into()]);
        state.rules.push(crate::models::RouteRule {
            id: "company-via-proxy".into(),
            match_type: MatchType::DomainSuffix,
            value: "corp.example.com".into(),
            target: RuleTarget {
                kind: TargetKind::Default,
                value: None,
            },
            outbound_interface: None,
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        });
        let system = crate::system_dns::SystemDnsInfo::from_parts(
            ["192.168.5.1", "8.8.8.8"],
            ["corp.example.com", "office.example", "lan"],
        );
        let (doc, _, _, _) = build_runtime_document_with_lan_ips_inner(
            &state,
            17890,
            true,
            None,
            Path::new("."),
            None,
            &system,
        )
        .unwrap();

        // 1. OS-level route exclusions: LAN / loopback / link-local / CGNAT /
        // multicast, the machine's public resolver, and explicit user CIDRs.
        let routes = strings_at(&doc["tun"]["route-exclude-address"]);
        for expected in [
            "10.0.0.0/8",
            "172.16.0.0/12",
            "192.168.0.0/16",
            "127.0.0.0/8",
            "169.254.0.0/16",
            "100.64.0.0/10",
            "224.0.0.0/4",
            "240.0.0.0/4",
            "::1/128",
            "fc00::/7",
            "fe80::/10",
            "ff00::/8",
            "8.8.8.8/32",
            "203.0.113.0/24",
            "198.51.100.7/32",
        ] {
            assert!(routes.contains(&expected.to_string()), "missing route {expected}: {routes:?}");
        }
        assert!(!routes.iter().any(|route| route.contains("198.18.")));
        assert!(!routes.contains(&"192.168.5.1/32".to_string()), "covered by 192.168.0.0/16");

        // 2. DNS: private namespaces use the system resolver, while ordinary
        // public sites keep the encrypted fake-IP resolver.
        assert_eq!(doc["dns"]["enhanced-mode"].as_str(), Some("fake-ip"));
        assert_eq!(doc["dns"]["nameserver"][0].as_str(), Some("https://dns.alidns.com/dns-query"));
        for key in [
            "+.lan",
            "+.local",
            "+.home.arpa",
            "+.internal",
            "+.localhost",
            "+.in-addr.arpa",
            "+.ip6.arpa",
            "+.corp.example.com",
            "+.office.example",
            "+.partner.example",
            "nas.legacy.example",
        ] {
            assert_eq!(policy_servers(&doc, "nameserver-policy", key), ["system"], "{key}");
            assert_eq!(
                policy_servers(&doc, "proxy-server-nameserver-policy", key),
                ["system"],
                "proxy server namespace {key}"
            );
        }
        assert_eq!(
            policy_servers(&doc, "nameserver-policy", "+.vendor.example"),
            ["10.0.0.53"],
            "explicit per-domain policy must win"
        );
        assert_eq!(
            policy_servers(&doc, "proxy-server-nameserver-policy", "+.vendor.example"),
            ["10.0.0.53"]
        );
        let filters = strings_at(&doc["dns"]["fake-ip-filter"]);
        for expected in [
            "+.lan",
            "+.local",
            "+.home.arpa",
            "+.internal",
            "+.in-addr.arpa",
            "+.ip6.arpa",
            "+.localhost",
            "localhost.ptlogin2.qq.com",
            "+.msftconnecttest.com",
            "+.msftncsi.com",
            "+.vendor.example",
        ] {
            assert!(filters.contains(&expected.to_string()), "missing fake-ip filter {expected}");
        }
        // Company domains that keep fake-IP still resolve to the real address
        // when mihomo dials them DIRECT via nameserver-policy.
        for domain in ["+.corp.example.com", "+.office.example", "+.partner.example", "nas.legacy.example"] {
            assert!(!filters.contains(&domain.to_string()), "{domain} should keep fake-IP mapping");
        }

        // 3. DIRECT rules precede every user rule and the catch-all.
        let rules = strings_at(&doc["rules"]);
        for expected in [
            "DOMAIN-SUFFIX,lan,DIRECT",
            "DOMAIN-SUFFIX,local,DIRECT",
            "DOMAIN-SUFFIX,internal,DIRECT",
            "DOMAIN-SUFFIX,corp.example.com,DIRECT",
            "DOMAIN-SUFFIX,office.example,DIRECT",
            "DOMAIN-SUFFIX,partner.example,DIRECT",
            "DOMAIN,nas.legacy.example,DIRECT",
        ] {
            assert!(rules.iter().any(|rule| rule == expected), "missing rule {expected}: {rules:?}");
        }
        let intranet_idx = rules
            .iter()
            .position(|rule| rule == "DOMAIN-SUFFIX,corp.example.com,DIRECT")
            .unwrap();
        let user_idx = rules
            .iter()
            .position(|rule| rule == "DOMAIN-SUFFIX,corp.example.com,PIN-CURRENT")
            .unwrap();
        assert!(intranet_idx < user_idx, "intranet bypass must win over user rules");
        assert_eq!(rules.last().map(String::as_str), Some("MATCH,PIN-CURRENT"));
        assert!(!rules.iter().any(|rule| rule.contains("in-addr.arpa")));
    }

    #[test]
    fn disabling_automatic_intranet_defaults_leaves_only_explicit_entries() {
        let mut state = state_with_nodes();
        state.system_proxy_bypass = crate::system_proxy::SystemProxyBypassPreferences {
            use_defaults: false,
            custom_entries: vec![
                "*.partner.example".into(),
                "nas.legacy.example".into(),
                "203.0.113.0/24".into(),
            ],
        };
        let system = crate::system_dns::SystemDnsInfo::from_parts(
            ["8.8.8.8"],
            ["corp.example.com", "lan", "office.example"],
        );
        let (doc, _, _, _) = build_runtime_document_with_lan_ips_inner(
            &state,
            17890,
            true,
            None,
            Path::new("."),
            None,
            &system,
        )
        .unwrap();
        assert_eq!(
            strings_at(&doc["tun"]["route-exclude-address"]),
            vec!["203.0.113.0/24"]
        );
        let policy = doc["dns"]["nameserver-policy"].as_mapping().unwrap();
        let mut keys: Vec<&str> = policy.keys().filter_map(Value::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["+.partner.example", "nas.legacy.example"]);
        let filters = strings_at(&doc["dns"]["fake-ip-filter"]);
        assert_eq!(
            filters,
            crate::intranet::AUTO_FAKE_IP_NOISE_FILTERS,
            "only connectivity-check noise remains; LAN and company namespaces are manual"
        );
        assert_eq!(
            strings_at(&doc["rules"]),
            [
                "DOMAIN-SUFFIX,partner.example,DIRECT",
                "DOMAIN,nas.legacy.example,DIRECT",
                "MATCH,PIN-CURRENT",
            ]
        );
    }

    #[test]
    fn unenhanced_tun_dns_follows_system_while_custom_fake_pool_carves_out_exclusions() {
        let mut state = state_with_nodes();
        state.dns_enhanced = false;
        let system = crate::system_dns::SystemDnsInfo::from_parts(["192.168.5.1"], ["corp.example.com"]);
        let (doc, _, _, _) = build_runtime_document_with_lan_ips_inner(
            &state,
            17890,
            true,
            None,
            Path::new("."),
            None,
            &system,
        )
        .unwrap();
        assert_eq!(doc["dns"]["enable"].as_bool(), Some(true));
        assert_eq!(doc["dns"]["enhanced-mode"].as_str(), Some("redir-host"));
        assert_eq!(strings_at(&doc["dns"]["nameserver"]), ["system"]);
        assert!(doc["dns"].get("fake-ip-filter").is_none());
        assert!(doc["tun"]["dns-hijack"].as_sequence().is_some());
        assert!(strings_at(&doc["tun"]["route-exclude-address"]).contains(&"10.0.0.0/8".to_string()));

        let system = crate::system_dns::SystemDnsInfo::from_parts(["10.18.0.10"], ["lan"]);
        let fake = "10.18.0.0/16".parse().unwrap();
        let plan = crate::intranet::build_plan(&state.system_proxy_bypass, &system, &fake);
        let merged = crate::intranet::merged_route_exclusions(&[], &plan, &fake);
        assert!(!merged.iter().any(|route| route.starts_with("10.")), "custom fake pool must stay inside TUN: {merged:?}");
        assert!(merged.contains(&"172.16.0.0/12".to_string()));
        assert!(merged.contains(&"224.0.0.0/4".to_string()));
    }

    #[test]
    fn bundled_mihomo_accepts_generated_intranet_routes_dns_policies_and_rules() {
        let core = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        if !core.is_file() {
            return;
        }
        let mut state = state_with_nodes();
        state.system_proxy_bypass = crate::system_proxy::SystemProxyBypassPreferences {
            use_defaults: true,
            custom_entries: vec![
                "*.partner.example".into(),
                "nas.legacy.example".into(),
                "203.0.113.0/24".into(),
                "198.51.100.7".into(),
            ],
        };
        state.dns.direct_nameserver = vec!["system".into()];
        state.dns.direct_nameserver_follow_policy = true;
        let system = crate::system_dns::SystemDnsInfo::from_parts(
            ["192.168.5.1", "8.8.8.8"],
            ["corp.example.com", "office.example"],
        );
        let (doc, _, _, _) = build_runtime_document_with_lan_ips_inner(
            &state,
            17890,
            true,
            None,
            Path::new("."),
            None,
            &system,
        )
        .unwrap();
        let dir = crate::test_support::TestDir::new();
        let file = dir.path().join("intranet-tun.yaml");
        std::fs::write(&file, serde_yaml::to_string(&doc).unwrap()).unwrap();
        let output = std::process::Command::new(&core)
            .arg("-t")
            .arg("-d")
            .arg(dir.path())
            .arg("-f")
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "mihomo rejected generated intranet config: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );

        // With smart DNS disabled, TUN still hijacks port 53 but transparently
        // forwards queries to the system resolver in redir-host mode.
        state.dns_enhanced = false;
        let (passthrough, _, _, _) = build_runtime_document_with_lan_ips_inner(
            &state,
            17890,
            true,
            None,
            Path::new("."),
            None,
            &system,
        )
        .unwrap();
        let file = dir.path().join("intranet-tun-system-dns.yaml");
        std::fs::write(&file, serde_yaml::to_string(&passthrough).unwrap()).unwrap();
        let output = std::process::Command::new(&core)
            .arg("-t")
            .arg("-d")
            .arg(dir.path())
            .arg("-f")
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "mihomo rejected TUN system-DNS passthrough config: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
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
            outbound_interface: None,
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
                    state.tun = crate::tun::TunPreferences { mtu: 1400, excluded_routes: vec!["10.0.0.0/8".into(), "fd00::/64".into()], ..Default::default() };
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
            outbound_interface: None,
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
            outbound_interface: None,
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
            outbound_interface: None,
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
            outbound_interface: None,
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

    #[test]
    fn multi_nic_and_direct_node_config_generation_and_mihomo_validation() {
        let mut state = state_with_nodes();
        state.default_exit_mode = DefaultExitMode::Auto;
        state.default_outbound_interface = Some("以太网".into());
        let direct_node = ManagedNode {
            id: "corp-nic".into(),
            name: "办公有线网卡".into(),
            protocol: "direct".into(),
            server: String::new(),
            port: 0,
            subscription_id: None,
            manual: true,
            proxy: serde_yaml::from_str("name: 办公有线网卡\ntype: direct\ninterface-name: 以太网").unwrap(),
            geo: None,
            latency_ms: None,
            checked_at: None,
            probe_error: None,
        };
        state.nodes.push(direct_node);
        state.rules.push(crate::models::RouteRule {
            id: "r-direct-nic".into(),
            match_type: crate::models::MatchType::DomainSuffix,
            value: "corp.example".into(),
            target: RuleTarget {
                kind: crate::models::TargetKind::Node,
                value: Some("corp-nic".into()),
            },
            outbound_interface: None,
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        });
        state.dns.fake_ip_range = Some("198.19.0.1/16".into());
        state.dns.policies.insert("+.corp.example".into(), vec!["198.18.0.2".into()]);
        state.dns.policy_outbounds.insert("+.corp.example".into(), "corp-nic".into());

        assert!(!nodes_for_auto(&state).iter().any(|n| n.id == "corp-nic"));

        let built = build_runtime_config(&state, 17890, true, Path::new(".")).unwrap();
        let doc = parsed(&built);
        assert_eq!(doc["interface-name"].as_str(), Some("以太网"));
        assert_eq!(doc["tun"]["auto-detect-interface"].as_bool(), Some(false));
        assert_eq!(doc["dns"]["fake-ip-range"].as_str(), Some("198.19.0.1/16"));
        assert_eq!(
            doc["dns"]["nameserver-policy"]["+.corp.example"][0].as_str(),
            Some("198.18.0.2#DNS-OUT-1")
        );
        assert_eq!(group_proxies(&doc, "DNS-OUT-1"), vec!["办公有线网卡"]);
        assert_eq!(group_proxies(&doc, "NODE-r-direct-nic"), vec!["办公有线网卡"]);
        assert!(!group_proxies(&doc, "PIN-CURRENT").contains(&"办公有线网卡"));

        // Direct-only mode still emits referenced direct proxies + DNS-OUT groups.
        let mut direct_only_state = state.clone();
        direct_only_state.direct_only = true;
        let direct_built =
            build_runtime_config(&direct_only_state, 17890, false, Path::new(".")).unwrap();
        let direct_doc = parsed(&direct_built);
        assert_eq!(group_proxies(&direct_doc, "DNS-OUT-1"), vec!["办公有线网卡"]);

        let core = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        if core.is_file() {
            let dir = crate::test_support::TestDir::new();
            let file = dir.path().join("multi-nic-test.yaml");
            std::fs::write(&file, &built.yaml).unwrap();
            let output = std::process::Command::new(&core)
                .arg("-t")
                .arg("-d")
                .arg(dir.path())
                .arg("-f")
                .arg(&file)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "mihomo -t failed: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    #[test]
    fn orthogonal_rule_outbound_interface_covers_direct_region_default_node_and_chain_and_validates_with_mihomo() {
        let mut state = state_with_nodes();
        state.default_exit_mode = DefaultExitMode::Region;
        state.selected_region = Some("US".into());
        // Add a chained proxy (ChainedExit -> EntryHop) to test recursive NIC cloning onto entry hop.
        let mut entry = node("entry1", "EntryHop", "SG", 40);
        entry.proxy["interface-name"] = Value::String("en0".into());
        let mut exit = node("exit1", "ChainedExit", "GB", 55);
        exit.proxy["dialer-proxy"] = Value::String("EntryHop".into());
        state.nodes.push(entry);
        state.nodes.push(exit);

        state.rules = vec![
            crate::models::RouteRule {
                id: "r-direct-nic".into(),
                match_type: MatchType::DomainSuffix,
                value: "lan-direct.example".into(),
                target: RuleTarget {
                    kind: TargetKind::Direct,
                    value: None,
                },
                outbound_interface: Some("en5".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-region-nic".into(),
                match_type: MatchType::DomainSuffix,
                value: "us-via-nic.example".into(),
                target: RuleTarget::region("US"),
                outbound_interface: Some("en5".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-default-nic".into(),
                match_type: MatchType::DomainSuffix,
                value: "default-via-nic.example".into(),
                target: RuleTarget {
                    kind: TargetKind::Default,
                    value: None,
                },
                outbound_interface: Some("en5".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-chain-nic".into(),
                match_type: MatchType::DomainSuffix,
                value: "chain-via-nic.example".into(),
                target: RuleTarget {
                    kind: TargetKind::Node,
                    value: Some("exit1".into()),
                },
                outbound_interface: Some("en5".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
        ];

        // Reject rule with outbound_interface is rejected by validate() and cleared by normalize().
        let bad_reject = crate::models::RouteRule {
            id: "r-bad-reject".into(),
            match_type: MatchType::Domain,
            value: "ads.example".into(),
            target: RuleTarget {
                kind: TargetKind::Reject,
                value: None,
            },
            outbound_interface: Some("en5".into()),
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        };
        assert!(bad_reject.validate().is_err());

        let built = build_runtime_config(&state, 17890, false, Path::new(".")).unwrap();
        let doc = parsed(&built);
        let tag = nic_tag("en5");

        // 1. Direct + en5 -> RULE-NIC-r-direct-nic -> [NIC-DIRECT-<tag>]
        let direct_proxy_name = nic_direct_proxy_name("en5");
        assert_eq!(
            group_proxies(&doc, "RULE-NIC-r-direct-nic"),
            vec![direct_proxy_name.as_str()]
        );
        let proxies = doc["proxies"].as_sequence().unwrap();
        let find_proxy = |name: &str| {
            proxies
                .iter()
                .find(|p| p["name"].as_str() == Some(name))
                .expect(name)
        };
        assert_eq!(find_proxy(&direct_proxy_name)["type"].as_str(), Some("direct"));
        assert_eq!(
            find_proxy(&direct_proxy_name)["interface-name"].as_str(),
            Some("en5")
        );

        // 2. Region US + en5 -> REGION-US-NIC-<tag> uses cloned US proxies with interface-name: en5
        let us_group = format!("REGION-US-NIC-{tag}");
        let us_proxies = group_proxies(&doc, &us_group);
        assert_eq!(us_proxies.len(), 3);
        for pname in &us_proxies {
            assert_eq!(find_proxy(pname)["interface-name"].as_str(), Some("en5"));
        }

        // 3. Default + en5 -> PIN-CURRENT-NIC-<tag> reuses the exact same cloned proxies (no duplicates)
        let def_group = format!("PIN-CURRENT-NIC-{tag}");
        assert_eq!(group_proxies(&doc, &def_group), us_proxies);
        let all_proxy_names: Vec<&str> = proxies
            .iter()
            .filter_map(|p| p["name"].as_str())
            .collect();
        let unique_proxy_names: std::collections::HashSet<&str> =
            all_proxy_names.iter().copied().collect();
        assert_eq!(
            all_proxy_names.len(),
            unique_proxy_names.len(),
            "synthesized NIC proxies must be deduplicated"
        );

        // 4. Chained Node + en5 -> cloned exit dials cloned entry, and entry has interface-name: en5
        let cloned_exit_name = nic_cloned_proxy_name("exit1", "en5");
        let cloned_entry_name = nic_cloned_proxy_name("entry1", "en5");
        assert_eq!(
            group_proxies(&doc, "NODE-r-chain-nic"),
            vec![cloned_exit_name.as_str()]
        );
        let cloned_exit = find_proxy(&cloned_exit_name);
        let cloned_entry = find_proxy(&cloned_entry_name);
        assert_eq!(
            cloned_exit["dialer-proxy"].as_str(),
            Some(cloned_entry_name.as_str())
        );
        assert!(cloned_exit.get("interface-name").is_none());
        assert_eq!(cloned_entry["interface-name"].as_str(), Some("en5"));

        // 5. Real Mihomo binary accepts the generated YAML cleanly
        let core = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        if core.is_file() {
            let dir = crate::test_support::TestDir::new();
            let file = dir.path().join("orthogonal-rule-nic-test.yaml");
            std::fs::write(&file, &built.yaml).unwrap();
            let output = std::process::Command::new(&core)
                .arg("-t")
                .arg("-d")
                .arg(dir.path())
                .arg("-f")
                .arg(&file)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "mihomo -t failed for orthogonal rule NIC config: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn cloned_loopback_proxy_uses_loopback_interface_on_unix() {
        let mut state = crate::test_support::config();
        state.direct_only = false;
        state.default_exit_mode = DefaultExitMode::Auto;
        state.selected_region = None;
        let expected_loopback = crate::network_interfaces::loopback_interface_name();
        let dummy_geo = || {
            Some(crate::models::GeoInfo {
                ip: "198.51.100.10".into(),
                country_code: "US".into(),
                country: "United States".into(),
                city: None,
                region: None,
                asn: None,
                organization: None,
                source: "fixture".into(),
                checked_at: chrono::Utc::now(),
            })
        };
        let loopback_node = ManagedNode {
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
            geo: dummy_geo(),
            latency_ms: None,
            checked_at: None,
            probe_error: None,
        };
        state.nodes[0].geo = dummy_geo();
        let remote_id = state.nodes[0].id.clone();
        state.nodes.push(loopback_node);
        state.rules = vec![
            RouteRule {
                id: "r-loop-nic".into(),
                match_type: MatchType::DomainSuffix,
                value: "loop.example".into(),
                target: RuleTarget {
                    kind: TargetKind::Node,
                    value: Some("loop1".into()),
                },
                outbound_interface: Some("en5".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "r-remote-nic".into(),
                match_type: MatchType::DomainSuffix,
                value: "remote.example".into(),
                target: RuleTarget {
                    kind: TargetKind::Node,
                    value: Some(remote_id.clone()),
                },
                outbound_interface: Some("en5".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
        ];

        let built = build_runtime_config(&state, 17890, false, Path::new(".")).unwrap();
        let doc = parsed(&built);
        let proxies = doc["proxies"].as_sequence().unwrap();
        let find_proxy = |name: &str| {
            proxies
                .iter()
                .find(|p| p["name"].as_str() == Some(name))
                .unwrap_or_else(|| panic!("missing proxy {name}"))
        };

        let cloned_loop = find_proxy(&nic_cloned_proxy_name("loop1", "en5"));
        assert_eq!(
            cloned_loop["interface-name"].as_str(),
            Some(expected_loopback)
        );
        let cloned_remote = find_proxy(&nic_cloned_proxy_name(&remote_id, "en5"));
        assert_eq!(cloned_remote["interface-name"].as_str(), Some("en5"));
    }

    #[test]
    fn rule_nic_index_display_chain_formats_synthetic_names_and_fallbacks() {
        let mut state = crate::test_support::config();
        let node_id = state.nodes[0].id.clone();
        let node_name = state.nodes[0].name.clone();
        state.rules = vec![RouteRule {
            id: "r-direct-en5".into(),
            match_type: MatchType::DomainSuffix,
            value: "lan.example".into(),
            target: RuleTarget {
                kind: TargetKind::Direct,
                value: None,
            },
            outbound_interface: Some("en5".into()),
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        }];
        let index = RuleNicIndex::new(&state);
        let en5_tag = nic_tag("en5");
        let stale_tag = nic_tag("en9");

        assert_eq!(
            index.display_chain(&format!("NIC-DIRECT-{en5_tag}"), &state),
            "DIRECT (en5)"
        );
        assert_eq!(
            index.display_chain(&format!("NIC-DIRECT-{stale_tag}"), &state),
            "DIRECT (规则网卡)"
        );
        assert_eq!(
            index.display_chain(&format!("NIC-NODE-{en5_tag}-{node_id}"), &state),
            format!("{node_name} (en5)")
        );
        assert_eq!(
            index.display_chain(&format!("NIC-NODE-{stale_tag}-{node_id}"), &state),
            format!("{node_name} (规则网卡)")
        );
        assert_eq!(
            index.display_chain(&format!("NIC-NODE-{en5_tag}-removed-id"), &state),
            "规则网卡节点 (en5)"
        );
        assert_eq!(
            index.display_chain(&format!("NIC-NODE-{stale_tag}-removed-id"), &state),
            "规则网卡节点"
        );
        assert_eq!(
            index.display_chain("RULE-NIC-r-direct-en5", &state),
            "规则指定网卡 (en5)"
        );
        assert_eq!(
            index.display_chain("RULE-NIC-removed-rule", &state),
            "规则指定网卡"
        );
        assert_eq!(
            index.display_chain(&format!("PIN-CURRENT-NIC-{en5_tag}"), &state),
            "PIN-CURRENT (en5)"
        );
        assert_eq!(
            index.display_chain(&format!("PIN-CURRENT-NIC-{stale_tag}"), &state),
            "PIN-CURRENT (规则网卡)"
        );
        assert_eq!(
            index.display_chain(&format!("REGION-US-NIC-{en5_tag}"), &state),
            "REGION-US (en5)"
        );
        assert_eq!(
            index.display_chain(&format!("REGION-JP-NIC-{stale_tag}"), &state),
            "REGION-JP (规则网卡)"
        );
        assert_eq!(index.display_chain("DIRECT", &state), "DIRECT");
        assert_eq!(index.display_chain("PIN-CURRENT", &state), "PIN-CURRENT");
    }

    #[test]
    fn per_nic_lan_config_keeps_loopback_and_emits_mixed_listeners_and_allowed_ips() {
        let mut state = crate::test_support::config();
        state.direct_only = true;
        state.allow_lan = true;
        state.lan_listen_interfaces = vec!["en0".into()];
        state.lan_allowed_ips = vec!["192.168.5.0/24".into()];
        let (doc, _, _, _) = build_runtime_document_with_lan_ips(
            &state,
            17890,
            false,
            Some((17891, "secret", 17892)),
            Path::new("/tmp"),
            &["192.168.5.122".into()],
        )
        .unwrap();
        assert_eq!(doc["bind-address"].as_str(), Some("127.0.0.1"));
        assert_eq!(doc["allow-lan"].as_bool(), Some(false));
        let allowed = doc["lan-allowed-ips"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        assert_eq!(allowed, vec!["127.0.0.0/8", "::1/128", "192.168.5.0/24"]);
        let listeners = doc["listeners"].as_sequence().unwrap();
        let lan_listener = listeners
            .iter()
            .find(|item| item["name"].as_str() == Some("vela-lan-0"))
            .expect("expected vela-lan-0 listener");
        assert_eq!(lan_listener["type"].as_str(), Some("mixed"));
        assert_eq!(lan_listener["listen"].as_str(), Some("192.168.5.122"));
        assert_eq!(lan_listener["port"].as_u64(), Some(17890));
        assert!(lan_listener.get("proxy").is_none());

        // Portable backup clears device-local LAN interface & allowlist settings
        let portable = crate::backup::portable_config(&state, false);
        assert!(portable.lan_listen_interfaces.is_empty());
        assert!(portable.lan_allowed_ips.is_empty());
        let device_backup = crate::backup::portable_config(&state, true);
        assert_eq!(device_backup.lan_listen_interfaces, vec!["en0"]);
        assert_eq!(device_backup.lan_allowed_ips, vec!["192.168.5.0/24"]);
    }

    #[tokio::test]
    #[ignore = "requires prepared Mihomo"]
    async fn live_mihomo_per_nic_lan_listeners_and_clean_restart_leave_no_leaked_socket() {
        use crate::core::{ProbeCore, ProbePorts};
        let binary = std::env::var_os("VELA_TEST_CORE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/bin")
                    .join(crate::core_manager::binary_name())
            });
        if !binary.is_file() {
            panic!("Mihomo binary missing at {}", binary.display());
        }
        let lan_ip = crate::core::lan_ipv4().expect("need an active LAN IPv4 interface");
        let dir = crate::test_support::TestDir::new();
        let mut state = crate::test_support::config();
        state.direct_only = true;
        state.allow_lan = true;
        state.lan_listen_interfaces = vec!["lan-fixture".into()];
        state.lan_allowed_ips = vec!["203.0.113.0/24".into()];

        // 1. Start in per-NIC listener mode on BOTH 127.0.0.1 and lan_ip at the same port,
        //    with lan-allowed-ips containing an unrelated subnet (127.0.0.0/8 auto-injected).
        let ports = ProbePorts::allocate().unwrap();
        let exit_port = crate::core::allocate_local_port(ports.proxy_port).unwrap();
        let (doc, _, _, _) = build_runtime_document_with_lan_ips(
            &state,
            ports.proxy_port,
            false,
            Some((ports.controller_port, &ports.secret, exit_port)),
            dir.path(),
            std::slice::from_ref(&lan_ip),
        )
        .unwrap();
        let yaml = serde_yaml::to_string(&doc).unwrap();
        let core = ProbeCore::start(&binary, dir.path(), &yaml, ports).await.unwrap();
        let proxy_port = core.proxy_port;
        let expected_both = vec!["127.0.0.1".into(), lan_ip.clone()];
        let check_res = crate::core::verify_proxy_listeners(proxy_port, &expected_both, &[]).await;
        // Note: lan_ip is NOT in 203.0.113.0/24, so SOCKS5 handshake on lan_ip should be rejected by lan-allowed-ips
        // while 127.0.0.1 MUST succeed because 127.0.0.0/8 was auto-injected!
        assert!(
            crate::core::verify_proxy_listeners(proxy_port, &["127.0.0.1".into()], &[]).await.is_ok(),
            "127.0.0.1 must stay allowed when lan-allowed-ips is set"
        );
        assert!(check_res.is_err(), "lan_ip outside lan-allowed-ips must not pass SOCKS5 auth");
        assert!(
            crate::core::verify_proxy_listeners_with_acl(
                proxy_port,
                &expected_both,
                &[],
                &state.lan_allowed_ips,
            )
            .await
            .is_ok(),
            "ACL-aware verifier must accept TCP-bound lan_ip excluded by lan-allowed-ips"
        );
        core.stop().await;

        // 2. Now allow lan_ip's /32 and verify BOTH 127.0.0.1 and lan_ip accept SOCKS5 on the same port.
        state.lan_allowed_ips = vec![format!("{lan_ip}/32")];
        let ports2 = ProbePorts::allocate().unwrap();
        let exit_port2 = crate::core::allocate_local_port(ports2.proxy_port).unwrap();
        let (doc2, _, _, _) = build_runtime_document_with_lan_ips(
            &state,
            ports2.proxy_port,
            false,
            Some((ports2.controller_port, &ports2.secret, exit_port2)),
            dir.path(),
            std::slice::from_ref(&lan_ip),
        )
        .unwrap();
        let yaml2 = serde_yaml::to_string(&doc2).unwrap();
        let core2 = ProbeCore::start(&binary, dir.path(), &yaml2, ports2).await.unwrap();
        let proxy_port2 = core2.proxy_port;
        crate::core::verify_proxy_listeners(proxy_port2, &expected_both, &[])
            .await
            .expect("both 127.0.0.1 and allowed lan_ip should accept SOCKS5");
        core2.stop().await;

        // 3. Restart in local-only mode on the same port and verify negative probe sees lan_ip closed!
        state.allow_lan = false;
        state.lan_listen_interfaces.clear();
        state.lan_allowed_ips.clear();
        let ports3 = ProbePorts {
            proxy_port: proxy_port2,
            controller_port: crate::core::allocate_local_port(proxy_port2).unwrap(),
            secret: "local-only".into(),
        };
        let exit_port3 = crate::core::allocate_local_port(ports3.proxy_port).unwrap();
        let (doc3, _, _, _) = build_runtime_document_with_lan_ips(
            &state,
            ports3.proxy_port,
            false,
            Some((ports3.controller_port, &ports3.secret, exit_port3)),
            dir.path(),
            &[],
        )
        .unwrap();
        let yaml3 = serde_yaml::to_string(&doc3).unwrap();
        let core3 = ProbeCore::start(&binary, dir.path(), &yaml3, ports3).await.unwrap();
        crate::core::verify_proxy_listeners(
            proxy_port2,
            &["127.0.0.1".into()],
            std::slice::from_ref(&lan_ip),
        )
        .await
        .expect("after clean restart to local-only, lan_ip must be closed");
        core3.stop().await;
    }

    #[test]
    fn runtime_config_applies_non_direct_node_overrides_and_emits_source_inbound_rules_without_no_resolve() {
        let dir = crate::test_support::TestDir::new();
        let mut state = crate::test_support::config();
        state.direct_only = false;
        state.global_proxy = false;
        state.nodes[0].geo = Some(
            serde_json::from_value(serde_json::json!({
                "ip": "203.0.113.1",
                "countryCode": "US",
                "country": "US",
                "source": "fixture",
                "checkedAt": chrono::Utc::now()
            }))
            .unwrap(),
        );
        state.selected_region = Some("US".into());
        state.nodes[0].proxy["interface-name"] = Value::String("en-remote".into());
        state.rules = vec![
            RouteRule {
                id: "r-src".into(),
                match_type: MatchType::SrcIpCidr,
                value: "192.168.10.0/24".into(),
                target: crate::models::RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: Some("en-rule-remote".into()),
                enabled: true,
                no_resolve: Some(true),
                subscription_id: None,
            },
            RouteRule {
                id: "r-src6".into(),
                match_type: MatchType::SrcIpCidr,
                value: "fd00::/64".into(),
                target: crate::models::RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: Some(true),
                subscription_id: None,
            },
            RouteRule {
                id: "r-in-name".into(),
                match_type: MatchType::InName,
                value: "vela-lan-0".into(),
                target: crate::models::RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "r-in-port".into(),
                match_type: MatchType::InPort,
                value: "7890".into(),
                target: crate::models::RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
        ];

        // 1. Remap non-direct node interface & rule interface locally.
        state
            .direct_interface_overrides
            .insert(state.nodes[0].id.clone(), "en5".into());
        state
            .rule_interface_overrides
            .insert("r-src".into(), "en6".into());
        let (doc, _, _, _) =
            build_runtime_document(&state, 17890, false, dir.path()).unwrap();
        let node_iface = doc["proxies"][0]["interface-name"].as_str();
        assert_eq!(node_iface, Some("en5"));
        let rules: Vec<&str> = doc["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(rules.contains(&"SRC-IP-CIDR,192.168.10.0/24,RULE-NIC-r-src"), "{rules:?}");
        assert!(rules.contains(&"SRC-IP-CIDR,fd00::/64,DIRECT"), "{rules:?}");
        assert!(rules.contains(&"IN-NAME,vela-lan-0,DIRECT"), "{rules:?}");
        assert!(rules.contains(&"IN-PORT,7890,DIRECT"), "{rules:?}");
        assert!(rules.iter().all(|r| !r.contains("no-resolve")), "{rules:?}");
        let en6_tag = nic_tag("en6");
        assert!(
            doc["proxies"]
                .as_sequence()
                .unwrap()
                .iter()
                .any(|p| p["name"].as_str() == Some(&format!("NIC-DIRECT-{en6_tag}"))
                    && p["interface-name"].as_str() == Some("en6")),
            "rule override must generate NIC-DIRECT proxy for en6"
        );

        // 2. Override non-direct node and rule with __default__: strips synced interface-name and uses DIRECT.
        state.direct_interface_overrides.insert(
            state.nodes[0].id.clone(),
            crate::models::INTERFACE_OVERRIDE_DEFAULT.into(),
        );
        state.rule_interface_overrides.insert(
            "r-src".into(),
            crate::models::INTERFACE_OVERRIDE_DEFAULT.into(),
        );
        let (doc2, _, _, _) =
            build_runtime_document(&state, 17891, false, dir.path()).unwrap();
        assert!(doc2["proxies"][0].get("interface-name").is_none());
        let rules2: Vec<&str> = doc2["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(rules2.contains(&"SRC-IP-CIDR,192.168.10.0/24,DIRECT"), "{rules2:?}");
    }

    #[tokio::test]
    #[ignore = "requires prepared Mihomo"]
    async fn live_mihomo_routes_src_ip_in_name_in_port_and_rule_overrides() {
        use crate::core::{ProbeCore, ProbePorts};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let binary = std::env::var_os("VELA_TEST_CORE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/bin")
                    .join(crate::core_manager::binary_name())
            });
        assert!(binary.is_file(), "missing test mihomo binary at {}", binary.display());
        let dir = crate::test_support::TestDir::new();
        let ports = ProbePorts::allocate().unwrap();
        let proxy_port = ports.proxy_port;
        let controller_port = ports.controller_port;
        let secret = ports.secret.clone();
        let lan_listener_port = crate::core::allocate_local_port(proxy_port).unwrap();
        let exit_port = crate::core::allocate_local_port(lan_listener_port).unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { break };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let body = b"ok";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.write_all(body).await;
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                });
            }
        });

        let mut state = crate::test_support::config();
        state.direct_only = false;
        state.global_proxy = false;
        state.allow_lan = true;
        state.lan_listen_interfaces = vec!["lo0".into()];
        state.nodes[0].geo = Some(
            serde_json::from_value(serde_json::json!({
                "ip": "203.0.113.1",
                "countryCode": "US",
                "country": "US",
                "source": "fixture",
                "checkedAt": chrono::Utc::now()
            }))
            .unwrap(),
        );
        state.selected_region = Some("US".into());
        state.rules = vec![
            RouteRule {
                id: "r-in-name".into(),
                match_type: MatchType::InName,
                value: "vela-lan-0".into(),
                target: crate::models::RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: Some("missing-sync-nic".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "r-in-port".into(),
                match_type: MatchType::InPort,
                value: proxy_port.to_string(),
                target: crate::models::RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "r-src".into(),
                match_type: MatchType::SrcIpCidr,
                value: "127.0.0.1/32".into(),
                target: crate::models::RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "r-src6".into(),
                match_type: MatchType::SrcIpCidr,
                value: "::1/128".into(),
                target: crate::models::RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
        ];
        // Override synced missing NIC to follow default on this machine.
        state.rule_interface_overrides.insert(
            "r-in-name".into(),
            crate::models::INTERFACE_OVERRIDE_DEFAULT.into(),
        );

        let (mut doc, _, _, _) = build_runtime_document_with_lan_ips(
            &state,
            proxy_port,
            false,
            Some((controller_port, &secret, exit_port)),
            dir.path(),
            &["127.0.0.1".into()],
        )
        .unwrap();
        // Bind vela-lan-0 to a separate port so both IN-NAME and IN-PORT are exercised cleanly.
        if let Some(listeners) = doc["listeners"].as_sequence_mut() {
            for item in listeners {
                if item["name"].as_str() == Some("vela-lan-0") {
                    item["port"] = Value::Number(serde_yaml::Number::from(lan_listener_port));
                }
            }
        }
        let yaml = serde_yaml::to_string(&doc).unwrap();
        let core = ProbeCore::start(&binary, dir.path(), &yaml, ports).await.unwrap();
        let controller = crate::mihomo_api::ControllerInfo {
            port: controller_port,
            secret: secret.clone(),
        };
        let client_http = reqwest::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::http(format!("http://127.0.0.1:{lan_listener_port}")).unwrap())
            .build()
            .unwrap();
        let resp = client_http
            .get(format!("http://127.0.0.1:{target_port}/"))
            .send()
            .await
            .expect("request via vela-lan-0 should succeed");
        assert!(resp.status().is_success());

        let api_client = crate::mihomo_api::client().unwrap();
        let conns = crate::mihomo_api::connections(&api_client, &controller)
            .await
            .unwrap();
        let matched = conns
            .connections
            .iter()
            .find(|c| c.metadata.destination_port == target_port.to_string())
            .expect("expected live connection matching vela-lan-0");
        assert_eq!(matched.metadata.inbound_name, "vela-lan-0");
        assert_eq!(matched.metadata.inbound_port, lan_listener_port.to_string());
        assert_eq!(matched.metadata.source_ip, "127.0.0.1");
        assert_eq!(matched.rule_payload, "vela-lan-0");

        let client_main = reqwest::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::http(format!("http://127.0.0.1:{proxy_port}")).unwrap())
            .build()
            .unwrap();
        let resp2 = client_main
            .get(format!("http://127.0.0.1:{target_port}/"))
            .send()
            .await
            .expect("request via main mixed-port should succeed");
        assert!(resp2.status().is_success());
        let conns2 = crate::mihomo_api::connections(&api_client, &controller)
            .await
            .unwrap();
        assert!(
            conns2
                .connections
                .iter()
                .any(|c| c.rule_payload == proxy_port.to_string()),
            "expected IN-PORT match in {:?}",
            conns2.connections
        );

        core.stop().await;
        server.abort();
    }

    #[ignore = "requires prepared Mihomo"]
    #[tokio::test]
    async fn live_mihomo_accepts_direct_nameserver_and_tun_interface_filters() {
        let binary = std::env::var_os("VELA_TEST_CORE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/bin")
                    .join(crate::core_manager::binary_name())
            });
        assert!(binary.is_file(), "missing test mihomo binary at {}", binary.display());
        let dir = crate::test_support::TestDir::new();
        let mut state = crate::test_support::config();
        state.direct_only = true;
        state.dns_enhanced = true;
        state.dns.direct_nameserver = vec!["223.5.5.5".into(), "system".into()];
        state.dns.direct_nameserver_follow_policy = true;
        state.tun.exclude_interfaces = vec!["en5".into()];

        let config_ex = build_runtime_config(&state, 0, false, dir.path()).unwrap();
        crate::core::validate_config(&binary, dir.path(), &config_ex.yaml)
            .await
            .expect("mihomo -t must accept direct-nameserver, follow-policy, and exclude-interface");

        state.tun.exclude_interfaces.clear();
        state.tun.include_interfaces = vec!["en0".into()];
        let config_in = build_runtime_config(&state, 0, false, dir.path()).unwrap();
        crate::core::validate_config(&binary, dir.path(), &config_in.yaml)
            .await
            .expect("mihomo -t must accept include-interface");
    }
}
