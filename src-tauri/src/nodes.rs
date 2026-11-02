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
    let mut by_name = HashMap::new();
    for node in nodes {
        anyhow::ensure!(
            by_name.insert(node.name.as_str(), node).is_none(),
            "节点名称重复：{}；请重试导入或调整节点名称",
            node.name
        );
    }
    let nodes = by_name;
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
    mut parsed: Vec<ParsedProxy>,
) -> anyhow::Result<Vec<ManagedNode>> {
    let names = assign_import_names(&mut parsed, other_nodes, None)?;
    let previous_by_id = previous
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect::<HashMap<_, _>>();
    let mut seen_counts: HashMap<String, usize> = HashMap::new();
    let mut nodes = Vec::with_capacity(parsed.len());
    for (parsed_node, name) in parsed.into_iter().zip(names) {
        let fingerprint = parsed_node.fingerprint();
        let occurrence = seen_counts.entry(fingerprint.clone()).or_insert(0);
        let stable_source = format!("{}|{}|{}", subscription_id, fingerprint, *occurrence);
        *occurrence += 1;
        let id = stable_id("sub", &stable_source);
        let prior = previous_by_id.get(id.as_str()).copied();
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
    Ok(nodes)
}

// Resolve names for the whole batch before rewriting references, including
// forward references. A collision must never bind a dialer to an older node.
fn assign_import_names(
    parsed: &mut [ParsedProxy],
    existing: &[ManagedNode],
    name_override: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    let mut used = existing.iter().map(|node| node.name.clone()).collect();
    let mut original_names: HashMap<String, Vec<String>> = HashMap::new();
    let names = parsed
        .iter()
        .map(|node| {
            let desired = name_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&node.name);
            let name = unique_name(&clean_name(desired, &node.server), &mut used);
            original_names
                .entry(node.name.clone())
                .or_default()
                .push(name.clone());
            name
        })
        .collect::<Vec<_>>();
    for node in parsed {
        let Some(target) = node.proxy["dialer-proxy"].as_str().map(str::to_owned) else {
            continue;
        };
        if target == "DIRECT" {
            continue;
        }
        if let Some(matches) = original_names.get(&target) {
            anyhow::ensure!(
                matches.len() == 1,
                "节点「{}」的前置代理「{target}」对应多个同名节点，请先为来源中的节点设置唯一名称",
                node.name
            );
            node.proxy["dialer-proxy"] = matches[0].clone().into();
        }
    }
    Ok(names)
}

pub fn build_manual_nodes(
    mut parsed: Vec<ParsedProxy>,
    existing: &[ManagedNode],
    name_override: Option<&str>,
) -> anyhow::Result<Vec<ManagedNode>> {
    let names = assign_import_names(&mut parsed, existing, name_override)?;
    Ok(parsed
        .into_iter()
        .zip(names)
        .map(|(parsed, name)| manual_node(parsed, name))
        .collect())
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
    manual_node(parsed, name)
}

fn manual_node(parsed: ParsedProxy, name: String) -> ManagedNode {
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
    let upper = cleaned.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "GLOBAL" | "PIN-CURRENT"
    ) {
        cleaned.push_str(" · 节点");
    } else if upper.starts_with("REGION-") || upper.starts_with("NODE-") {
        cleaned.insert_str(0, "节点 · ");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_names_cannot_collide_with_internal_groups() {
        for name in ["REGION-US", "region-us", "NODE-example", "node-example"] {
            let parsed =
                crate::subscription::parse_share_links(&format!("http://127.0.0.1:8000#{name}"))
                    .unwrap();
            let nodes = build_subscription_nodes("sub", &[], &[], parsed).unwrap();
            assert!(nodes[0].name.starts_with("节点 · "));
            assert_eq!(
                nodes[0].proxy["name"].as_str(),
                Some(nodes[0].name.as_str())
            );
        }
    }

    #[test]
    fn renamed_subscription_nodes_keep_their_own_forward_dialer_references() {
        let existing = build_manual_node(
            crate::subscription::parse_share_links("http://127.0.0.1:8000#Gateway")
                .unwrap()
                .remove(0),
            &[],
            None,
        );
        let parsed = crate::subscription::parse_subscription_bundle(
            "proxies:\n  - {name: Exit, type: http, server: 127.0.0.1, port: 8001, dialer-proxy: Gateway}\n  - {name: Gateway, type: http, server: 127.0.0.1, port: 8002}\n"
        ).unwrap().proxies;
        let nodes = build_subscription_nodes("sub", &[], &[existing], parsed).unwrap();
        assert_ne!(nodes[1].name, "Gateway");
        assert_eq!(
            nodes[0].proxy["dialer-proxy"].as_str(),
            Some(nodes[1].name.as_str())
        );
        validate_dependencies(&nodes).unwrap();
    }

    #[test]
    fn manual_batches_rewrite_dialers_and_reject_ambiguous_targets() {
        let parsed = crate::subscription::parse_subscription_bundle(
            "proxies:\n  - {name: Exit, type: http, server: 127.0.0.1, port: 8001, dialer-proxy: Gateway}\n  - {name: Gateway, type: http, server: 127.0.0.1, port: 8002}\n"
        ).unwrap().proxies;
        let nodes = build_manual_nodes(parsed.clone(), &[], Some("Imported")).unwrap();
        assert_eq!(
            nodes[0].proxy["dialer-proxy"].as_str(),
            Some(nodes[1].name.as_str())
        );
        validate_dependencies(&nodes).unwrap();
        let mut ambiguous = parsed;
        ambiguous.push(ambiguous[1].clone());
        assert!(
            build_manual_nodes(ambiguous.clone(), &[], None)
                .unwrap_err()
                .to_string()
                .contains("同名")
        );
        assert!(
            build_subscription_nodes("sub", &[], &[], ambiguous)
                .unwrap_err()
                .to_string()
                .contains("同名")
        );
        let mut duplicate = nodes[0].clone();
        duplicate.id = "duplicate".into();
        assert!(
            validate_dependencies([&nodes[0], &duplicate])
                .unwrap_err()
                .to_string()
                .contains("名称重复")
        );
    }

    #[test]
    fn subscription_refresh_does_not_confuse_real_numeric_suffixes_with_renamed_nodes() {
        let parsed = crate::subscription::parse_subscription_bundle(
            "proxies:\n  - {name: 'Gateway (2)', type: http, server: 127.0.0.1, port: 8001}\n  - {name: Gateway, type: http, server: 127.0.0.1, port: 8001}\n"
        ).unwrap().proxies;
        let first = build_subscription_nodes("sub", &[], &[], parsed.clone()).unwrap();
        let refreshed = build_subscription_nodes("sub", &first, &[], parsed).unwrap();
        assert_eq!(
            first.iter().map(|n| &n.id).collect::<Vec<_>>(),
            refreshed.iter().map(|n| &n.id).collect::<Vec<_>>()
        );
        assert_ne!(refreshed[0].id, refreshed[1].id);
    }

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

// A probe observes the complete dialer chain. Changing an upstream endpoint or
// credential invalidates every downstream result, including persisted caches.
pub fn verification_signatures(nodes: &[ManagedNode]) -> HashMap<String, String> {
    let by_name = nodes
        .iter()
        .map(|node| (node.name.as_str(), node))
        .collect::<HashMap<_, _>>();
    let mut signatures = HashMap::<&str, String>::new();
    for node in nodes {
        let mut path = Vec::new();
        let mut visited = HashSet::new();
        let mut name = node.name.as_str();
        let upstream = loop {
            if let Some(signature) = signatures.get(name) {
                break Some(signature.clone());
            }
            let Some(current) = by_name.get(name) else {
                break None;
            };
            if !visited.insert(name) {
                break None;
            }
            path.push(*current);
            match current.proxy["dialer-proxy"]
                .as_str()
                .filter(|v| !v.is_empty() && *v != "DIRECT")
            {
                Some(dialer) => name = dialer,
                None => break Some(String::new()),
            }
        };
        let Some(mut upstream) = upstream else {
            continue;
        };
        for current in path.into_iter().rev() {
            let own = connection_signature(&current.proxy);
            upstream = if upstream.is_empty() {
                own
            } else {
                stable_id("chain", &format!("{own}|{upstream}"))
            };
            signatures.insert(&current.name, upstream.clone());
        }
    }
    nodes
        .iter()
        .filter_map(|node| {
            signatures
                .get(node.name.as_str())
                .map(|signature| (node.id.clone(), signature.clone()))
        })
        .collect()
}

pub fn invalidate_changed_verification(previous: &[ManagedNode], next: &mut [ManagedNode]) {
    let old = verification_signatures(previous);
    let new = verification_signatures(next);
    for node in next {
        if new.get(&node.id).is_none() || old.get(&node.id) != new.get(&node.id) {
            node.geo = None;
            node.latency_ms = None;
            node.checked_at = None;
            node.probe_error = None;
        }
    }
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
