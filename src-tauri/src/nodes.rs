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
    let mut complete = HashSet::new();
    for name in nodes.keys() {
        let mut visited = HashSet::new();
        let mut current = *name;
        while let Some(node) = nodes.get(current) {
            if complete.contains(current) { break; }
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
                !node.is_direct(),
                "直连网卡节点「{}」不能设置前置代理（dialer-proxy）",
                node.name
            );
            anyhow::ensure!(
                nodes.contains_key(target),
                "节点「{}」的前置代理「{target}」不存在或来源已停用",
                node.name
            );
            current = target;
        }
        complete.extend(visited);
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
    if state.dns_enhanced {
        for node_id in state.dns.policy_outbounds.values() {
            if let Some(node) = state
                .node(node_id)
                .filter(|node| node.is_direct() && state.node_available(node))
            {
                names.insert(node.name.clone());
            }
        }
    }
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
    let previous_by_id = previous
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect::<HashMap<_, _>>();
    let mut seen_counts: HashMap<String, usize> = HashMap::new();
    let ids = parsed
        .iter()
        .map(|node| {
            let fingerprint = node.fingerprint();
            let occurrence = seen_counts.entry(fingerprint.clone()).or_insert(0);
            let stable_source = format!("{}|{}|{}", subscription_id, fingerprint, *occurrence);
            *occurrence += 1;
            stable_id("sub", &stable_source)
        })
        .collect::<Vec<_>>();
    // Reserve old names before assigning any new ones. In particular a removed
    // node's name must not be reused to silently satisfy an external dialer.
    let mut used = other_nodes
        .iter()
        .chain(previous)
        .map(|n| n.name.clone())
        .collect();
    let mut suffixes = HashMap::new();
    let names = parsed
        .iter()
        .zip(&ids)
        .map(|(node, id)| {
            previous_by_id.get(id.as_str()).map_or_else(
                || unique_name_from(&clean_name(&node.name, node.fallback_label()), &mut used, &mut suffixes),
                |prior| prior.name.clone(),
            )
        })
        .collect::<Vec<_>>();
    rewrite_import_dialers(&mut parsed, &names)?;
    let mut nodes = Vec::with_capacity(parsed.len());
    for ((parsed_node, name), id) in parsed.into_iter().zip(names).zip(ids) {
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
    let mut suffixes = HashMap::new();
    let names = parsed
        .iter()
        .map(|node| {
            let desired = name_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&node.name);
            unique_name_from(&clean_name(desired, node.fallback_label()), &mut used, &mut suffixes)
        })
        .collect::<Vec<_>>();
    rewrite_import_dialers(parsed, &names)?;
    Ok(names)
}

fn rewrite_import_dialers(parsed: &mut [ParsedProxy], names: &[String]) -> anyhow::Result<()> {
    let mut original_names: HashMap<String, Vec<String>> = HashMap::new();
    for (node, name) in parsed.iter().zip(names) {
        original_names
            .entry(node.name.clone())
            .or_default()
            .push(name.clone());
    }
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
    Ok(())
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
    let name = unique_name(&clean_name(desired, parsed.fallback_label()), &mut used_names);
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
    } else if upper.starts_with("REGION-")
        || upper.starts_with("NODE-")
        || upper.starts_with("NIC-DIRECT-")
        || upper.starts_with("NIC-NODE-")
        || upper.starts_with("RULE-NIC-")
        || upper.starts_with("PIN-CURRENT-NIC-")
    {
        cleaned.insert_str(0, "节点 · ");
    }
    cleaned
}

fn unique_name(base: &str, used: &mut HashSet<String>) -> String {
    unique_name_from(base, used, &mut HashMap::new())
}
fn unique_name_from(base: &str, used: &mut HashSet<String>, suffixes: &mut HashMap<String, usize>) -> String {
    if used.insert(base.to_string()) { return base.to_string(); }
    let index = suffixes.entry(base.to_string()).or_insert(2);
    loop {
        let candidate = format!("{base} ({index})"); *index += 1;
        if used.insert(candidate.clone()) { return candidate; }
    }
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

#[cfg(test)]
mod audit_additional {
    use super::*;
    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core"]
    async fn real_mihomo_chain_keeps_the_same_upstream_after_subscription_reordering() {
        use crate::core::{ProbeCore, ProbePorts};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        async fn upstream(body: &'static str) -> (u16, tokio::task::JoinHandle<()>) {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let task = tokio::spawn(async move {
                loop {
                    let (mut socket, _) = listener.accept().await.unwrap();
                    tokio::spawn(async move {
                        let mut connects = 0;
                        loop {
                            let mut header = Vec::new();
                            while !header.ends_with(b"\r\n\r\n") {
                                match socket.read_u8().await {
                                    Ok(byte) => header.push(byte),
                                    Err(_) => return,
                                }
                                if header.len() > 8192 {
                                    return;
                                }
                            }
                            if header.starts_with(b"CONNECT ") {
                                connects += 1;
                                if socket
                                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                                    .await
                                    .is_err()
                                {
                                    return;
                                }
                            } else {
                                let body = format!("{body}:{connects}");
                                let _ = socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                                return;
                            }
                        }
                    });
                }
            });
            (port, task)
        }
        let dir = crate::test_support::TestDir::new();
        let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        let (a_port, a_task) = upstream("A").await;
        let (b_port, b_task) = upstream("B").await;
        let source = |port| {
            crate::manual::parsed_from_config(
                serde_yaml::from_str(&format!(
                    "name: Gateway\ntype: http\nserver: 127.0.0.1\nport: {port}\n"
                ))
                .unwrap(),
            )
            .unwrap()
        };
        let before =
            build_subscription_nodes("source", &[], &[], vec![source(a_port), source(b_port)])
                .unwrap();
        let mut dependent = build_manual_node(parsed("Dependent", "127.0.0.1"), &before, None);
        dependent.port = 9;
        dependent.proxy["port"] = 9.into();
        dependent.proxy["dialer-proxy"] = before[0].name.clone().into();
        let after = build_subscription_nodes(
            "source",
            &before,
            &[dependent.clone()],
            vec![source(b_port), source(a_port)],
        )
        .unwrap();
        for mut nodes in [before, after] {
            nodes.push(dependent.clone());
            let state = crate::models::StoredState {
                nodes,
                ..Default::default()
            };
            let ports = ProbePorts::allocate().unwrap();
            let yaml = crate::config::build_probe_config(
                &state,
                ports.proxy_port,
                ports.controller_port,
                &ports.secret,
                dir.path(),
            )
            .unwrap();
            let running = ProbeCore::start(&core, dir.path(), &yaml, ports)
                .await
                .unwrap();
            running.select_global("Dependent").await.unwrap();
            let response = running
                .proxied_client()
                .unwrap()
                .get("http://127.0.0.1:9/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            running.stop().await;
            assert_eq!(
                response, "A:2",
                "two HTTP CONNECT layers must still use upstream A"
            );
        }
        a_task.abort();
        b_task.abort();
    }

    #[test]
    fn refresh_keeps_suffixes_and_does_not_rebind_a_removed_dialer() {
        let existing = build_manual_node(parsed("Gateway", "existing.example"), &[], None);
        let first = build_subscription_nodes(
            "source",
            &[],
            &[existing],
            vec![parsed("Gateway", "a.example")],
        )
        .unwrap();
        assert_eq!(first[0].name, "Gateway (2)");
        let mut dependent =
            build_manual_node(parsed("Dependent", "downstream.example"), &first, None);
        dependent.proxy["dialer-proxy"] = first[0].name.clone().into();
        let after = build_subscription_nodes(
            "source",
            &first,
            &[dependent.clone()],
            vec![parsed("Gateway", "a.example")],
        )
        .unwrap();
        assert_eq!(after[0].name, first[0].name);
        validate_dependencies(after.iter().chain([&dependent])).unwrap();
        let replaced = build_subscription_nodes(
            "source",
            &first,
            &[dependent.clone()],
            vec![parsed("Gateway", "b.example")],
        )
        .unwrap();
        assert!(validate_dependencies(replaced.iter().chain([&dependent])).is_err());
    }
    fn parsed(name: &str, server: &str) -> ParsedProxy {
        crate::manual::parsed_from_config(
            serde_yaml::from_str(&format!(
                "name: {name}\ntype: http\nserver: {server}\nport: 443\n"
            ))
            .unwrap(),
        )
        .unwrap()
    }
    #[test]
    fn audit_refresh_must_keep_external_dialer_bound_to_the_same_node() {
        let a = parsed("Gateway", "a.example");
        let b = parsed("Gateway", "b.example");
        let before =
            build_subscription_nodes("source", &[], &[], vec![a.clone(), b.clone()]).unwrap();
        let mut dependent =
            build_manual_node(parsed("Dependent", "downstream.example"), &before, None);
        dependent.proxy["dialer-proxy"] = before[0].name.clone().into();
        let after =
            build_subscription_nodes("source", &before, &[dependent.clone()], vec![b, a]).unwrap();
        validate_dependencies(after.iter().chain(std::iter::once(&dependent))).unwrap();
        let resolved = after
            .iter()
            .find(|n| Some(n.name.as_str()) == dependent.proxy["dialer-proxy"].as_str())
            .unwrap();
        assert_eq!(
            resolved.id, before[0].id,
            "same dialer name silently changed from {} to {}",
            before[0].server, resolved.server
        );
    }
}
