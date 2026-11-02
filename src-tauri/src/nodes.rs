use crate::models::{GeoInfo, ManagedNode};
use crate::subscription::ParsedProxy;
use chrono::{DateTime, Utc};
use serde_yaml::{Mapping, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub fn validate_dependencies<'a>(
    nodes: impl IntoIterator<Item = &'a ManagedNode>,
) -> anyhow::Result<()> {
    let nodes = nodes
        .into_iter()
        .map(|node| (node.name.as_str(), node))
        .collect::<HashMap<_, _>>();
    for name in nodes.keys() {
        let mut visited = HashSet::new();
        let mut current = *name;
        while let Some(node) = nodes.get(current) {
            anyhow::ensure!(visited.insert(current), "前置代理存在循环：{name}");
            let Some(target) = node.proxy["dialer-proxy"]
                .as_str()
                .filter(|v| !v.is_empty())
            else {
                break;
            };
            if target == "DIRECT" {
                break;
            }
            anyhow::ensure!(
                nodes.contains_key(target),
                "节点「{}」的前置代理「{target}」不存在或来源已停用",
                node.name
            );
            current = target;
        }
    }
    Ok(())
}

pub fn probe_nodes(
    state: &crate::models::StoredState,
    requested: &HashSet<&str>,
) -> anyhow::Result<Vec<ManagedNode>> {
    let mut names = state
        .nodes
        .iter()
        .filter(|node| requested.contains(node.id.as_str()))
        .map(|node| node.name.clone())
        .collect::<HashSet<_>>();
    loop {
        let before = names.len();
        for node in state
            .nodes
            .iter()
            .filter(|node| names.contains(&node.name))
            .cloned()
            .collect::<Vec<_>>()
        {
            if let Some(dialer) = node.proxy["dialer-proxy"]
                .as_str()
                .filter(|name| *name != "DIRECT" && !name.is_empty())
            {
                let dependency = state
                    .nodes
                    .iter()
                    .find(|node| node.name == dialer && state.node_available(node))
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "节点「{}」的前置代理「{dialer}」不存在或来源已停用",
                            node.name
                        )
                    })?;
                names.insert(dependency.name.clone());
            }
        }
        if names.len() == before {
            break;
        }
    }
    let nodes = state
        .nodes
        .iter()
        .filter(|node| names.contains(&node.name))
        .cloned()
        .collect::<Vec<_>>();
    validate_dependencies(&nodes)?;
    Ok(nodes)
}

pub fn build_subscription_nodes(
    subscription_id: &str,
    previous: &[ManagedNode],
    other_nodes: &[ManagedNode],
    parsed: Vec<ParsedProxy>,
) -> Vec<ManagedNode> {
    let mut used_names: HashSet<String> =
        other_nodes.iter().map(|node| node.name.clone()).collect();
    let mut previous_by_fingerprint: HashMap<String, Vec<&ManagedNode>> = HashMap::new();
    for node in previous {
        previous_by_fingerprint
            .entry(node_fingerprint(node))
            .or_default()
            .push(node);
    }
    let mut seen_counts: HashMap<String, usize> = HashMap::new();
    let mut nodes = Vec::with_capacity(parsed.len());
    for parsed_node in parsed {
        let fingerprint = parsed_node.fingerprint();
        let occurrence = seen_counts.entry(fingerprint.clone()).or_insert(0);
        let prior = previous_by_fingerprint
            .get_mut(&fingerprint)
            .and_then(|items| {
                if items.is_empty() {
                    None
                } else {
                    Some(items.remove(0))
                }
            });
        let stable_source = format!("{}|{}|{}", subscription_id, fingerprint, *occurrence);
        *occurrence += 1;
        let id = prior
            .map(|node| node.id.clone())
            .unwrap_or_else(|| stable_id("sub", &stable_source));
        let desired_name = clean_name(&parsed_node.name, &parsed_node.server);
        let name = unique_name(&desired_name, &mut used_names);
        let proxy = rename_proxy(parsed_node.proxy, &name);
        let verified =
            prior.filter(|node| connection_signature(&node.proxy) == connection_signature(&proxy));
        let (geo, latency_ms, checked_at) = verified
            .map(|node| (node.geo.clone(), node.latency_ms, node.checked_at))
            .unwrap_or((None, None, None));
        nodes.push(ManagedNode {
            id,
            name,
            protocol: parsed_node.protocol,
            server: parsed_node.server,
            port: parsed_node.port,
            subscription_id: Some(subscription_id.to_string()),
            manual: false,
            proxy,
            geo,
            latency_ms,
            checked_at,
            probe_error: verified.and_then(|node| node.probe_error.clone()),
        });
    }
    nodes
}

pub fn build_manual_node(
    parsed: ParsedProxy,
    existing: &[ManagedNode],
    name_override: Option<&str>,
) -> ManagedNode {
    let mut used_names: HashSet<String> = existing.iter().map(|node| node.name.clone()).collect();
    let desired = name_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&parsed.name);
    let name = unique_name(&clean_name(desired, &parsed.server), &mut used_names);
    let fingerprint = parsed.fingerprint();
    ManagedNode {
        id: stable_id("manual", &format!("{fingerprint}|{}", Uuid::new_v4())),
        name: name.clone(),
        protocol: parsed.protocol,
        server: parsed.server,
        port: parsed.port,
        subscription_id: None,
        manual: true,
        proxy: rename_proxy(parsed.proxy, &name),
        geo: None,
        latency_ms: None,
        checked_at: None,
        probe_error: None,
    }
}

pub fn apply_geo(
    node: &mut ManagedNode,
    geo: Option<GeoInfo>,
    latency_ms: Option<u32>,
    checked: DateTime<Utc>,
) {
    node.geo = geo;
    node.latency_ms = latency_ms;
    node.checked_at = Some(checked);
}

pub fn node_fingerprint(node: &ManagedNode) -> String {
    format!(
        "{}|{}|{}|{}",
        node.protocol,
        node.server,
        node.port,
        strip_name_suffix(&node.name)
    )
}

pub fn stable_id(prefix: &str, value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    let token = digest[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("{prefix}-{token}")
}

fn clean_name(name: &str, fallback: &str) -> String {
    let mut cleaned: String = name
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(96)
        .collect();
    if cleaned.is_empty() {
        cleaned = fallback.to_string();
    }
    if matches!(
        cleaned.to_ascii_uppercase().as_str(),
        "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "GLOBAL" | "PIN-CURRENT"
    ) {
        cleaned.push_str(" · 节点");
    }
    cleaned
}

fn unique_name(base: &str, used: &mut HashSet<String>) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    for index in 2..=9999 {
        let candidate = format!("{base} ({index})");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    let fallback = format!("{base} ({})", Uuid::new_v4());
    used.insert(fallback.clone());
    fallback
}

fn rename_proxy(mut proxy: Value, name: &str) -> Value {
    if let Value::Mapping(mapping) = &mut proxy {
        mapping.insert(
            Value::String("name".into()),
            Value::String(name.to_string()),
        );
        ensure_mapping_name(mapping, "type", "unknown");
    }
    proxy
}

fn ensure_mapping_name(mapping: &mut Mapping, key: &str, value: &str) {
    if mapping
        .get(Value::String(key.into()))
        .and_then(Value::as_str)
        .is_none()
    {
        mapping.insert(Value::String(key.into()), Value::String(value.to_string()));
    }
}

fn strip_name_suffix(name: &str) -> &str {
    let Some(index) = name.rfind(" (") else {
        return name;
    };
    let suffix = &name[index + 2..];
    if suffix.ends_with(')')
        && suffix[..suffix.len() - 1]
            .chars()
            .all(|ch| ch.is_ascii_digit())
    {
        &name[..index]
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_proxy_is_renamed() {
        let parsed = ParsedProxy {
            name: "DIRECT".into(),
            protocol: "ss".into(),
            server: "example.com".into(),
            port: 443,
            proxy: Value::Mapping(Mapping::new()),
        };
        let node = build_manual_node(parsed, &[], None);
        assert_ne!(node.name, "DIRECT");
        let Value::Mapping(proxy) = node.proxy else {
            panic!("expected mapping");
        };
        assert_eq!(
            proxy
                .get(Value::String("name".into()))
                .and_then(Value::as_str),
            Some(node.name.as_str())
        );
    }
}

// Stable identity survives refresh; verification belongs to the exact dial configuration.
pub fn connection_signature(proxy: &Value) -> String {
    let mut value = serde_json::to_value(proxy).unwrap_or_default();
    if let Some(map) = value.as_object_mut() {
        map.remove("name");
    }
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&value).unwrap_or_default())
    )
}

#[cfg(test)]
mod dependency_tests {
    use super::*;
    #[test]
    fn missing_and_circular_dialers_are_rejected_before_runtime_application() {
        let first = crate::test_support::config().nodes.remove(0);
        let mut second = first.clone();
        second.id = "second".into();
        second.name = "Second".into();
        second.proxy["name"] = "Second".into();
        let mut first = first;
        first.proxy["dialer-proxy"] = "Second".into();
        validate_dependencies([&first, &second]).unwrap();
        assert!(validate_dependencies([&first]).is_err());
        second.proxy["dialer-proxy"] = first.name.clone().into();
        assert!(
            validate_dependencies([&first, &second])
                .unwrap_err()
                .to_string()
                .contains("循环")
        );
        second.proxy["dialer-proxy"] = "DIRECT".into();
        validate_dependencies([&first, &second]).unwrap();
    }

    #[test]
    fn scanning_one_node_keeps_its_entire_dialer_chain_but_does_not_scan_dependencies() {
        let mut state = crate::test_support::config();
        let mut second = state.nodes[0].clone();
        second.id = "dialer".into();
        second.name = "Dialer".into();
        second.proxy["name"] = "Dialer".into();
        state.nodes[0].proxy["dialer-proxy"] = "Dialer".into();
        state.nodes.push(second);
        let requested = HashSet::from([state.nodes[0].id.as_str()]);
        let selected = probe_nodes(&state, &requested).unwrap();
        assert_eq!(selected.len(), 2);
        assert_eq!(
            selected
                .iter()
                .filter(|node| requested.contains(node.id.as_str()))
                .count(),
            1
        );
        state.nodes[1].proxy["dialer-proxy"] = "Missing".into();
        assert!(probe_nodes(&state, &HashSet::from([state.nodes[0].id.as_str()])).is_err());
    }
}
