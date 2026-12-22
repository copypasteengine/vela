use std::sync::atomic::Ordering;
use crate::app::{join_host_port, process_name};
use crate::mihomo_api::{self, ConnectionsResponse, ControllerEvent, ControllerInfo};
use crate::models::{
    ClosedConnectionView, ConnectionsSnapshot, KernelLogEntry, KernelStatus, KernelTraffic,
    LeadConnectionView, LiveConnectionView, TrafficRankingItem,
};
use crate::state::AppInner;
use crate::sync_util::MutexExt;
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::sleep;

const MAX_CLOSED_CONNECTIONS: usize = 300;
const MAX_RANKING_KEYS: usize = 1000;
const TOP_RANKING_LIMIT: usize = 30;

#[derive(Default, Clone)]
struct TrafficAccum {
    label: String,
    upload: u64,
    download: u64,
    connection_count: u64,
}

#[derive(Default)]
pub(crate) struct SessionConnectionTracker {
    previous_active: HashMap<String, LiveConnectionView>,
    recent_closed: VecDeque<ClosedConnectionView>,
    closed_processes: HashMap<String, TrafficAccum>,
    closed_hosts: HashMap<String, TrafficAccum>,
    closed_interfaces: HashMap<String, TrafficAccum>,
}

impl SessionConnectionTracker {
    pub(crate) fn ingest(&mut self, current: &[LiveConnectionView], now: DateTime<Utc>) {
        let current_ids: HashSet<&str> = current.iter().map(|c| c.id.as_str()).collect();
        let mut disappeared: Vec<LiveConnectionView> = Vec::new();
        self.previous_active.retain(|id, conn| {
            if current_ids.contains(id.as_str()) {
                true
            } else {
                disappeared.push(conn.clone());
                false
            }
        });
        // Sort newest-started last so the most recent disappeared item ends up at front.
        disappeared.sort_by_key(|c| c.started_at);
        for conn in disappeared {
            if let Some((key, label)) = process_bucket(&conn) {
                add_accum(&mut self.closed_processes, key, label, conn.upload, conn.download);
            }
            if let Some((key, label)) = host_bucket(&conn) {
                add_accum(&mut self.closed_hosts, key, label, conn.upload, conn.download);
            }
            if let Some((key, label)) = interface_bucket(&conn) {
                add_accum(
                    &mut self.closed_interfaces,
                    key,
                    label,
                    conn.upload,
                    conn.download,
                );
            }
            self.recent_closed.push_front(ClosedConnectionView {
                connection: conn,
                closed_at: now,
            });
            while self.recent_closed.len() > MAX_CLOSED_CONNECTIONS {
                self.recent_closed.pop_back();
            }
        }
        for conn in current {
            self.previous_active.insert(conn.id.clone(), conn.clone());
        }
    }

    pub(crate) fn clear_active(&mut self) {
        self.previous_active.clear();
    }

    pub(crate) fn build_insights(
        &self,
        active: &[LiveConnectionView],
    ) -> (
        Vec<ClosedConnectionView>,
        Vec<TrafficRankingItem>,
        Vec<TrafficRankingItem>,
        Vec<TrafficRankingItem>,
    ) {
        let recent_closed = self.recent_closed.iter().cloned().collect();
        let process_stats = merge_ranking(&self.closed_processes, active, process_bucket);
        let host_stats = merge_ranking(&self.closed_hosts, active, host_bucket);
        let interface_stats = merge_ranking(&self.closed_interfaces, active, interface_bucket);
        (recent_closed, process_stats, host_stats, interface_stats)
    }
}

fn interface_bucket(conn: &LiveConnectionView) -> Option<(String, String)> {
    let label = conn
        .outbound_interface
        .as_deref()
        .filter(|s| !s.chars().any(char::is_control))
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some((label.to_ascii_lowercase(), label.to_string()))
}

fn process_bucket(conn: &LiveConnectionView) -> Option<(String, String)> {
    let label = conn
        .process
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("未知进程");
    Some((label.to_ascii_lowercase(), label.to_string()))
}

fn host_bucket(conn: &LiveConnectionView) -> Option<(String, String)> {
    let label = if !conn.host.trim().is_empty() {
        conn.host.trim()
    } else if !conn.destination_ip.trim().is_empty() {
        conn.destination_ip.trim()
    } else {
        return None;
    };
    Some((label.to_ascii_lowercase(), label.to_string()))
}

fn add_accum(
    map: &mut HashMap<String, TrafficAccum>,
    key: String,
    label: String,
    upload: u64,
    download: u64,
) {
    if !map.contains_key(&key) && map.len() >= MAX_RANKING_KEYS {
        if let Some(evict_key) = map
            .iter()
            .min_by_key(|(_, acc)| acc.upload.saturating_add(acc.download))
            .map(|(k, _)| k.clone())
        {
            map.remove(&evict_key);
        }
    }
    let entry = map.entry(key).or_insert_with(|| TrafficAccum {
        label: label.clone(),
        ..Default::default()
    });
    if entry.label.is_empty() {
        entry.label = label;
    }
    entry.upload = entry.upload.saturating_add(upload);
    entry.download = entry.download.saturating_add(download);
    entry.connection_count = entry.connection_count.saturating_add(1);
}

fn merge_ranking(
    closed: &HashMap<String, TrafficAccum>,
    active: &[LiveConnectionView],
    extractor: fn(&LiveConnectionView) -> Option<(String, String)>,
) -> Vec<TrafficRankingItem> {
    let mut combined: HashMap<String, TrafficRankingItem> = closed
        .iter()
        .map(|(key, acc)| {
            (
                key.clone(),
                TrafficRankingItem {
                    key: key.clone(),
                    label: acc.label.clone(),
                    upload: acc.upload,
                    download: acc.download,
                    total: acc.upload.saturating_add(acc.download),
                    connection_count: acc.connection_count,
                    active_count: 0,
                },
            )
        })
        .collect();
    for conn in active {
        if let Some((key, label)) = extractor(conn) {
            let item = combined.entry(key.clone()).or_insert_with(|| TrafficRankingItem {
                key,
                label: label.clone(),
                upload: 0,
                download: 0,
                total: 0,
                connection_count: 0,
                active_count: 0,
            });
            item.upload = item.upload.saturating_add(conn.upload);
            item.download = item.download.saturating_add(conn.download);
            item.total = item.upload.saturating_add(item.download);
            item.connection_count = item.connection_count.saturating_add(1);
            item.active_count = item.active_count.saturating_add(1);
        }
    }
    let mut items: Vec<TrafficRankingItem> = combined.into_values().collect();
    items.sort_by(|a, b| {
        b.total
            .cmp(&a.total)
            .then_with(|| b.connection_count.cmp(&a.connection_count))
            .then_with(|| a.label.cmp(&b.label))
    });
    items.truncate(TOP_RANKING_LIMIT);
    items
}

#[cfg(test)]
pub fn enrich_connections(
    snapshot: ConnectionsResponse,
    nodes: &[crate::models::ManagedNode],
    session_id: DateTime<Utc>,
) -> ConnectionsSnapshot {
    let state = crate::models::StoredState {
        nodes: nodes.to_vec(),
        ..Default::default()
    };
    enrich_connections_with_context(snapshot, &state, None, false, session_id)
}

pub fn enrich_connections_with_context(
    snapshot: ConnectionsResponse,
    state: &crate::models::StoredState,
    os_outbound: Option<&str>,
    enable_tun: bool,
    session_id: DateTime<Utc>,
) -> ConnectionsSnapshot {
    let node_lookup = state
        .nodes
        .iter()
        .map(|node| {
            let geo = node.geo.as_ref().map(|geo| {
                (
                    geo.country_code.to_ascii_uppercase(),
                    geo.ip.clone(),
                    if node.probe_error.is_none() {
                        node.checked_at.unwrap_or(geo.checked_at)
                    } else {
                        geo.checked_at
                    },
                )
            });
            (node.name.clone(), (node, geo))
        })
        .collect::<HashMap<_, _>>();
    let rule_nic_index = crate::config::RuleNicIndex::new(state);
    let connections = snapshot
        .connections
        .into_iter()
        .filter(|connection| {
            !connection.metadata.inbound_name.starts_with("PIN-PROBE-")
                && connection.metadata.inbound_name != "vela-exit-check"
        })
        .map(|connection| {
            let metadata = connection.metadata;
            let mut matched_rule_nic = false;
            let mut rule_direct_hit = false;
            let mut rule_iface_override: Option<String> = None;
            let mut matched = connection.chains.iter().find_map(|name| {
                node_lookup
                    .get(name.as_str())
                    .map(|(node, geo)| (name.clone(), *node, geo.clone()))
            });
            for chain in &connection.chains {
                if let Some(resolved) = rule_nic_index.resolve(chain, state) {
                    match resolved {
                        crate::config::ResolvedRuntimeProxy::RuleDirect { iface } => {
                            matched_rule_nic = true;
                            rule_direct_hit = true;
                            if let Some(iface) = iface {
                                rule_iface_override = Some(iface.to_string());
                            }
                            break;
                        }
                        crate::config::ResolvedRuntimeProxy::RuleClonedNode { node, iface } => {
                            matched_rule_nic = true;
                            if let Some(node) = node {
                                if matched.is_none() {
                                    let geo = node_lookup
                                        .get(node.name.as_str())
                                        .and_then(|(_, geo)| geo.clone());
                                    matched = Some((node.name.clone(), node, geo));
                                }
                            }
                            if let Some(iface) = iface {
                                rule_iface_override = Some(iface.to_string());
                            }
                            break;
                        }
                    }
                }
            }
            let exit_node = matched.as_ref().map(|(name, _, _)| name.clone());
            let matched_node = matched.as_ref().map(|(_, node, _)| *node);
            let geo = matched.and_then(|(_, _, geo)| geo);
            let direct = exit_node.is_none()
                && (rule_direct_hit
                    || connection
                        .chains
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case("DIRECT")));
            let reject = exit_node.is_none()
                && !rule_direct_hit
                && connection.chains.iter().any(|name| {
                    name.eq_ignore_ascii_case("REJECT") || name.eq_ignore_ascii_case("REJECT-DROP")
                });
            let is_direct_node = matched_node.is_some_and(|node| node.is_direct());
            let outbound = if reject {
                crate::network_interfaces::OutboundInterfaceResolution {
                    interface: None,
                    source: "none",
                }
            } else if matched_rule_nic {
                let is_loopback_proxy = cfg!(any(target_os = "macos", target_os = "linux"))
                    && matched_node.is_some_and(|node| {
                        if node.is_direct() {
                            return false;
                        }
                        let (entry, _) = crate::network_interfaces::resolve_entry_hop(node, state);
                        !entry.is_direct() && crate::network_interfaces::is_loopback_node(entry)
                    });
                if is_loopback_proxy {
                    crate::network_interfaces::OutboundInterfaceResolution {
                        interface: Some(
                            crate::network_interfaces::loopback_interface_name().to_string(),
                        ),
                        source: "loopback",
                    }
                } else {
                    crate::network_interfaces::OutboundInterfaceResolution {
                        interface: rule_iface_override,
                        source: "rule",
                    }
                }
            } else {
                crate::network_interfaces::resolve_outbound_interface(
                    matched_node,
                    direct,
                    reject,
                    state,
                    os_outbound,
                    enable_tun,
                )
            };
            let host = [
                metadata.host.as_str(),
                metadata.sniff_host.as_str(),
                metadata.destination_ip.as_str(),
                metadata.remote_destination.as_str(),
            ]
            .into_iter()
            .find(|value| !value.trim().is_empty())
            .unwrap_or_default()
            .to_string();
            LiveConnectionView {
                id: connection.id,
                host,
                destination_ip: metadata.destination_ip,
                destination_port: metadata.destination_port.clone(),
                network: metadata.network,
                inbound: if metadata.inbound_name.is_empty() {
                    metadata.kind
                } else {
                    metadata.inbound_name.clone()
                },
                inbound_name: (!metadata.inbound_name.trim().is_empty())
                    .then_some(metadata.inbound_name),
                inbound_ip: (!metadata.inbound_ip.trim().is_empty())
                    .then_some(metadata.inbound_ip),
                inbound_port: (!metadata.inbound_port.trim().is_empty())
                    .then_some(metadata.inbound_port),
                inbound_user: (!metadata.inbound_user.trim().is_empty())
                    .then_some(metadata.inbound_user),
                source: join_host_port(&metadata.source_ip, &metadata.source_port),
                source_ip: (!metadata.source_ip.trim().is_empty())
                    .then_some(metadata.source_ip),
                process: process_name(&metadata.process, &metadata.process_path),
                process_path: (!metadata.process_path.is_empty()).then_some(metadata.process_path),
                rule: connection.rule,
                rule_payload: connection.rule_payload,
                chains: connection
                    .chains
                    .iter()
                    .map(|hop| rule_nic_index.display_chain(hop, state))
                    .collect(),
                exit_kind: if is_direct_node || direct {
                    "direct".into()
                } else if exit_node.is_some() {
                    "proxy".into()
                } else if reject {
                    "reject".into()
                } else {
                    "unknown".into()
                },
                exit_node: exit_node.or_else(|| {
                    direct
                        .then(|| "DIRECT".to_string())
                        .or_else(|| reject.then(|| "REJECT".to_string()))
                }),
                outbound_interface: outbound.interface,
                outbound_interface_source: (outbound.source != "none")
                    .then(|| outbound.source.to_string()),
                country_code: geo.as_ref().map(|item| item.0.clone()),
                last_verified_ip: geo.as_ref().map(|item| item.1.clone()),
                last_verified_at: geo.as_ref().map(|item| item.2),
                started_at: chrono::DateTime::parse_from_rfc3339(&connection.start)
                    .ok()
                    .map(|value| value.with_timezone(&Utc)),
                upload: connection.upload,
                download: connection.download,
            }
        })
        .collect::<Vec<_>>();
    let active_count = connections.len();
    let lead_connection = pick_lead_connection(&connections);
    ConnectionsSnapshot {
        connected: true,
        session_id: Some(session_id),
        updated_at: Utc::now(),
        upload_total: snapshot.upload_total,
        download_total: snapshot.download_total,
        memory_bytes: None,
        active_count,
        lead_connection,
        connections,
        recent_closed: Vec::new(),
        process_stats: Vec::new(),
        host_stats: Vec::new(),
        interface_stats: Vec::new(),
    }
}

fn pick_lead_connection(connections: &[LiveConnectionView]) -> Option<LeadConnectionView> {
    let lead = connections
        .iter()
        .max_by_key(|c| {
            let proxy_priority = u8::from(c.exit_kind == "proxy");
            let total_bytes = c.upload.saturating_add(c.download);
            (proxy_priority, total_bytes, c.started_at)
        })?;
    Some(LeadConnectionView {
        process: lead.process.clone(),
        host: lead.host.clone(),
        exit_node: lead.exit_node.clone(),
        country_code: lead.country_code.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ManagedNode;

    #[test]
    fn proxy_routes_do_not_depend_on_cached_geolocation() {
        let node: ManagedNode = serde_json::from_value(serde_json::json!({
            "id": "test", "name": "Unverified node", "type": "ss",
            "server": "example.com", "port": 443, "manual": true,
            "proxy": {}, "geo": null,
        }))
        .unwrap();
        let raw: ConnectionsResponse = serde_json::from_value(serde_json::json!({
            "uploadTotal": 12, "downloadTotal": 42, "memory": 123456,
            "connections": [
                {"id": "proxy", "chains": ["Unverified node", "PIN-CURRENT"], "metadata": {"sniffHost": "example.org"}},
                {"id": "direct", "chains": ["DIRECT"]},
                {"id": "reject", "chains": ["REJECT"]},
                {"id": "unknown", "chains": []},
                {"id": "probe", "chains": ["Unverified node"], "metadata": {"inboundName":"PIN-PROBE-0"}},
                {"id": "exit-check", "chains": ["Unverified node"], "metadata": {"inboundName":"vela-exit-check"}}
            ]
        })).unwrap();
        let session = Utc::now();
        let snapshot = enrich_connections(raw, &[node], session);
        assert_eq!(snapshot.session_id, Some(session));
        // Memory is supplied by /memory, never by the unreliable connections field.
        assert_eq!(snapshot.memory_bytes, None);
        assert_eq!(snapshot.upload_total, 12);
        assert_eq!(snapshot.download_total, 42);
        let rows = snapshot.connections;
        assert_eq!(
            rows.len(),
            4,
            "private maintenance requests are not user connections"
        );
        assert_eq!(rows[0].exit_kind, "proxy");
        assert_eq!(rows[0].exit_node.as_deref(), Some("Unverified node"));
        assert_eq!(rows[0].country_code, None);
        assert_eq!(rows[0].host, "example.org");
        assert_eq!(rows[1].exit_kind, "direct");
        assert_eq!(rows[2].exit_kind, "reject");
        assert_eq!(rows[3].exit_kind, "unknown");
    }

    #[test]
    fn connection_tracker_records_closed_ring_buffer_and_cumulative_rankings() {
        let mut tracker = SessionConnectionTracker::default();
        let t0 = Utc::now();
        let make = |id: &str, host: &str, proc: &str, up: u64, down: u64| LiveConnectionView {
            id: id.into(),
            host: host.into(),
            destination_ip: "1.1.1.1".into(),
            destination_port: "443".into(),
            network: "tcp".into(),
            inbound: "mixed".into(),
            inbound_name: None,
            inbound_ip: None,
            inbound_port: None,
            inbound_user: None,
            source: "127.0.0.1:50000".into(),
            source_ip: Some("127.0.0.1".into()),
            process: Some(proc.into()),
            process_path: None,
            rule: "DomainSuffix".into(),
            rule_payload: host.into(),
            chains: vec!["Node A".into()],
            exit_kind: "proxy".into(),
            exit_node: Some("Node A".into()),
            outbound_interface: None,
            outbound_interface_source: None,
            country_code: Some("JP".into()),
            last_verified_ip: None,
            last_verified_at: None,
            started_at: Some(t0),
            upload: up,
            download: down,
        };

        let frame1 = vec![
            make("c1", "api.openai.com", "Cursor", 100, 900),
            make("c2", "youtube.com", "Chrome", 200, 4800),
        ];
        tracker.ingest(&frame1, t0);

        // c1 closes, c2 stays active with higher download, c3 opens for Cursor
        let frame2 = vec![
            make("c2", "youtube.com", "Chrome", 300, 7700),
            make("c3", "chatgpt.com", "Cursor", 50, 450),
        ];
        let t1 = t0 + chrono::Duration::seconds(2);
        tracker.ingest(&frame2, t1);

        let (closed, procs, hosts, _ifaces) = tracker.build_insights(&frame2);
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].connection.id, "c1");
        assert_eq!(closed[0].closed_at, t1);

        // Chrome: 8000 total (active); Cursor: 1000 closed + 500 active = 1500 total across 2 conns
        assert_eq!(procs[0].label, "Chrome");
        assert_eq!(procs[0].total, 8000);
        assert_eq!(procs[0].active_count, 1);
        assert_eq!(procs[1].label, "Cursor");
        assert_eq!(procs[1].total, 1500);
        assert_eq!(procs[1].connection_count, 2);
        assert_eq!(procs[1].active_count, 1);

        assert_eq!(hosts[0].label, "youtube.com");
        assert_eq!(hosts[1].label, "api.openai.com");
        assert_eq!(hosts[1].total, 1000);

        // Bounded ring buffer caps cleanly at MAX_CLOSED_CONNECTIONS (300)
        for i in 0..350 {
            let conn = vec![make(&format!("burst-{i}"), "burst.example", "curl", 10, 20)];
            tracker.ingest(&conn, t1);
            tracker.ingest(&[], t1);
        }
        let (closed_after, _, _, _) = tracker.build_insights(&[]);
        assert_eq!(closed_after.len(), MAX_CLOSED_CONNECTIONS);
    }

    #[test]
    fn enriches_outbound_interface_across_direct_proxy_chain_global_and_os_default() {
        let direct_node: crate::models::ManagedNode = serde_json::from_value(serde_json::json!({
            "id": "d1", "name": "Office LAN", "type": "direct",
            "server": "", "port": 0, "manual": true,
            "proxy": {"name": "Office LAN", "type": "direct", "interface-name": "en5"},
            "geo": null
        }))
        .unwrap();
        let entry_node: crate::models::ManagedNode = serde_json::from_value(serde_json::json!({
            "id": "e1", "name": "Entry Node", "type": "ss",
            "server": "entry.example", "port": 443, "manual": true,
            "proxy": {"name": "Entry Node", "type": "ss", "server": "entry.example", "port": 443, "interface-name": "en6"},
            "geo": null
        }))
        .unwrap();
        let exit_node: crate::models::ManagedNode = serde_json::from_value(serde_json::json!({
            "id": "p1", "name": "Chained Exit", "type": "ss",
            "server": "exit.example", "port": 443, "manual": true,
            "proxy": {"name": "Chained Exit", "type": "ss", "server": "exit.example", "port": 443, "dialer-proxy": "Entry Node"},
            "geo": null
        }))
        .unwrap();
        let plain_proxy: crate::models::ManagedNode = serde_json::from_value(serde_json::json!({
            "id": "p2", "name": "Plain Exit", "type": "ss",
            "server": "plain.example", "port": 443, "manual": true,
            "proxy": {"name": "Plain Exit", "type": "ss", "server": "plain.example", "port": 443},
            "geo": null
        }))
        .unwrap();
        let loopback_proxy: crate::models::ManagedNode = serde_json::from_value(serde_json::json!({
            "id": "p3", "name": "Local Proxy", "type": "socks5",
            "server": "127.0.0.1", "port": 1080, "manual": true,
            "proxy": {"name": "Local Proxy", "type": "socks5", "server": "127.0.0.1", "port": 1080},
            "geo": null
        }))
        .unwrap();
        let mut state = crate::models::StoredState {
            nodes: vec![direct_node, entry_node, exit_node, plain_proxy, loopback_proxy],
            default_outbound_interface: Some("en7".into()),
            ..Default::default()
        };
        let raw: ConnectionsResponse = serde_json::from_value(serde_json::json!({
            "uploadTotal": 0, "downloadTotal": 0,
            "connections": [
                {"id": "c-direct-node", "chains": ["Office LAN", "RULE-d1"]},
                {"id": "c-chain", "chains": ["Chained Exit", "Entry Node"]},
                {"id": "c-proxy", "chains": ["Plain Exit", "AUTO"]},
                {"id": "c-loopback", "chains": ["Local Proxy", "DIRECT"]},
                {"id": "c-reject", "chains": ["REJECT"]}
            ]
        }))
        .unwrap();

        let with_global =
            enrich_connections_with_context(raw.clone(), &state, Some("en0"), true, Utc::now());
        let find = |id: &str| {
            with_global
                .connections
                .iter()
                .find(|c| c.id == id)
                .unwrap()
                .clone()
        };
        let c_dir = find("c-direct-node");
        assert_eq!(c_dir.exit_kind, "direct");
        assert_eq!(c_dir.exit_node.as_deref(), Some("Office LAN"));
        assert_eq!(c_dir.outbound_interface.as_deref(), Some("en5"));
        assert_eq!(c_dir.outbound_interface_source.as_deref(), Some("node"));

        let c_chain = find("c-chain");
        assert_eq!(c_chain.outbound_interface.as_deref(), Some("en6"));
        assert_eq!(c_chain.outbound_interface_source.as_deref(), Some("chain_entry"));

        let c_proxy = find("c-proxy");
        assert_eq!(c_proxy.outbound_interface.as_deref(), Some("en7"));
        assert_eq!(c_proxy.outbound_interface_source.as_deref(), Some("global"));

        let c_loop = find("c-loopback");
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        assert_eq!(c_loop.outbound_interface_source.as_deref(), Some("loopback"));
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        assert_eq!(c_loop.outbound_interface_source.as_deref(), Some("global"));

        let c_rej = find("c-reject");
        assert_eq!(c_rej.outbound_interface, None);
        assert_eq!(c_rej.outbound_interface_source, None);

        state.default_outbound_interface = None;
        let without_global =
            enrich_connections_with_context(raw, &state, Some("en0"), true, Utc::now());
        let c_os = without_global
            .connections
            .iter()
            .find(|c| c.id == "c-proxy")
            .unwrap();
        assert_eq!(c_os.outbound_interface.as_deref(), Some("en0"));
        assert_eq!(c_os.outbound_interface_source.as_deref(), Some("os_default"));
    }

    #[test]
    fn enriches_orthogonal_rule_outbound_interface_for_direct_region_and_chained_node() {
        let mut state = crate::models::StoredState::default();
        let entry: crate::models::ManagedNode = serde_json::from_value(serde_json::json!({
            "id": "e1", "name": "Entry Node", "type": "ss",
            "server": "entry.example", "port": 443, "manual": true,
            "proxy": {"name": "Entry Node", "type": "ss", "server": "entry.example", "port": 443},
            "geo": null
        }))
        .unwrap();
        let exit: crate::models::ManagedNode = serde_json::from_value(serde_json::json!({
            "id": "p1", "name": "Los Angeles", "type": "ss",
            "server": "la.example", "port": 443, "manual": true,
            "proxy": {"name": "Los Angeles", "type": "ss", "server": "la.example", "port": 443, "dialer-proxy": "Entry Node"},
            "geo": {"ip": "203.0.113.5", "countryCode": "US", "country": "US", "source": "test", "checkedAt": Utc::now()}
        }))
        .unwrap();
        state.nodes = vec![entry, exit];
        state.default_outbound_interface = Some("en0".into());
        state.rules = vec![
            crate::models::RouteRule {
                id: "r-dir".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "lan.example".into(),
                target: crate::models::RuleTarget {
                    kind: crate::models::TargetKind::Direct,
                    value: None,
                },
                outbound_interface: Some("en5".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-proxy".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "us.example".into(),
                target: crate::models::RuleTarget::region("US"),
                outbound_interface: Some("en6".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
        ];

        let direct_proxy = crate::config::nic_direct_proxy_name("en5");
        let cloned_exit = crate::config::nic_cloned_proxy_name("p1", "en6");
        let cloned_entry = crate::config::nic_cloned_proxy_name("e1", "en6");
        let raw: ConnectionsResponse = serde_json::from_value(serde_json::json!({
            "uploadTotal": 0, "downloadTotal": 0,
            "connections": [
                {"id": "c-rule-direct", "chains": [direct_proxy, "RULE-NIC-r-dir"]},
                {"id": "c-rule-proxy", "chains": [cloned_exit, cloned_entry, format!("REGION-US-NIC-{}", crate::config::nic_tag("en6"))]}
            ]
        }))
        .unwrap();

        let enriched =
            enrich_connections_with_context(raw, &state, Some("en0"), false, Utc::now());
        let c_dir = enriched
            .connections
            .iter()
            .find(|c| c.id == "c-rule-direct")
            .unwrap();
        assert_eq!(c_dir.exit_kind, "direct");
        assert_eq!(c_dir.exit_node.as_deref(), Some("DIRECT"));
        assert_eq!(c_dir.outbound_interface.as_deref(), Some("en5"));
        assert_eq!(c_dir.outbound_interface_source.as_deref(), Some("rule"));

        let c_proxy = enriched
            .connections
            .iter()
            .find(|c| c.id == "c-rule-proxy")
            .unwrap();
        assert_eq!(c_proxy.exit_kind, "proxy");
        assert_eq!(c_proxy.exit_node.as_deref(), Some("Los Angeles"));
        assert_eq!(c_proxy.country_code.as_deref(), Some("US"));
        assert_eq!(c_proxy.outbound_interface.as_deref(), Some("en6"));
        assert_eq!(c_proxy.outbound_interface_source.as_deref(), Some("rule"));
    }
}

impl AppInner {
    pub fn set_telemetry_demand(&self, mode: u16) -> anyhow::Result<()> {
        use tauri::Manager;
        let mode = if self.app_handle.as_ref().and_then(|app| app.get_webview_window("main")).is_some_and(|window| !window.is_visible().unwrap_or(false)) { 0 } else { mode };
        anyhow::ensure!(mode <= 2, "无效的实时数据订阅");
        let prev = self.telemetry_demand.swap(mode, Ordering::SeqCst);
        if prev != mode {
            if mode == 0 || (prev == 1 && mode == 2) {
                self.kernel_status.lock_recover().connections = None;
            }
            self.telemetry_notify.notify_one();
        }
        Ok(())
    }

    pub(crate) fn start_controller_monitor(
        self: &Arc<Self>,
        controller: ControllerInfo,
        session_id: DateTime<Utc>,
    ) {
        if let Some(previous) = self.controller_monitor.lock_recover().take() {
            previous.abort();
        }
        *self.kernel_status.lock_recover() = KernelStatus::default();
        self.kernel_logs.lock_recover().clear();
        let inner = Arc::clone(self);
        let monitor = tokio::spawn(async move {
            let (sender, mut receiver) = tokio::sync::mpsc::channel(16);
            // Streams live inside this task: aborting it drops the sockets and retries.
            let traffic = async {
                loop {
                    let _ = mihomo_api::stream_traffic(controller.clone(), sender.clone()).await;
                    sleep(Duration::from_secs(1)).await;
                }
            };
            let connections = async {
                loop {
                    let changed = inner.telemetry_notify.notified();
                    let mode = inner.telemetry_demand.load(Ordering::SeqCst);
                    if mode == 0 {
                        changed.await;
                        continue;
                    }
                    // Overview (mode 1) uses a low-frequency 2.5s cadence purely to derive
                    // accurate active_count, lead_connection, and session rankings on the backend
                    // without serializing full connection lists over IPC.
                    let interval_ms = if mode == 1 { 2500 } else { 1000 };
                    tokio::select! {
                        _ = changed => continue,
                        _ = mihomo_api::stream_connections_interval(controller.clone(), sender.clone(), interval_ms) => {},
                    }
                    tokio::select! { _ = sleep(Duration::from_secs(1)) => {}, _ = inner.telemetry_notify.notified() => {} }
                }
            };
            let memory = async {
                loop {
                    let _ = mihomo_api::stream_memory(controller.clone(), sender.clone()).await;
                    sleep(Duration::from_secs(1)).await;
                }
            };
            let logs = async {
                loop {
                    let changed = inner.log_notify.notified();
                    if !inner.log_demand.load(Ordering::SeqCst) {
                        changed.await;
                        continue;
                    }
                    tokio::select! {
                        _ = changed => continue,
                        _ = mihomo_api::stream_logs(controller.clone(), "info", sender.clone()) => {},
                    }
                    tokio::select! {
                        _ = sleep(Duration::from_secs(1)) => {},
                        _ = inner.log_notify.notified() => {}
                    }
                }
            };
            let consume = async {
                let mut memory_sample: Option<(u64, Instant)> = None;
                let mut tracker = SessionConnectionTracker::default();
                let mut latest_totals: (u64, u64) = (0, 0);
                let mut last_persisted_totals: (u64, u64) = (0, 0);
                let mut saw_traffic_totals = false;
                let mut persisted_conn_watermarks: HashMap<String, (u64, u64)> = HashMap::new();
                let mut latest_active_count: Option<(usize, Instant)> = None;
                let mut latest_lead: Option<LeadConnectionView> = None;
                while let Some(event) = receiver.recv().await {
                    match event {
                        ControllerEvent::Memory(sample) => {
                            memory_sample =
                                (sample.inuse > 0).then(|| (sample.inuse, Instant::now()));
                        }
                        ControllerEvent::Traffic(sample) => {
                            if inner.runtime_controller.lock_recover().as_ref() != Some(&controller) {
                                break;
                            }
                            let updated_at = Utc::now();
                            // Keep lock scope minimal so slow operations never stall telemetry ticks.
                            {
                                let mut connection = inner.connection.lock().await;
                                if !connection.connected {
                                    break;
                                }
                                connection.upload_bps = Some(sample.up);
                                connection.download_bps = Some(sample.down);
                                connection.traffic_checked_at = Some(updated_at);
                            }
                            if inner.runtime_controller.lock_recover().as_ref() != Some(&controller) {
                                break;
                            }
                            let (delta_up, delta_down) = if let Some((up_total, down_total)) =
                                sample.upload_total.zip(sample.download_total)
                            {
                                saw_traffic_totals = true;
                                latest_totals.0 = latest_totals.0.max(up_total);
                                latest_totals.1 = latest_totals.1.max(down_total);
                                let du = latest_totals.0.saturating_sub(last_persisted_totals.0);
                                let dd = latest_totals.1.saturating_sub(last_persisted_totals.1);
                                last_persisted_totals = latest_totals;
                                (du, dd)
                            } else if !saw_traffic_totals
                                && inner.telemetry_demand.load(Ordering::SeqCst) == 0
                            {
                                last_persisted_totals.0 =
                                    last_persisted_totals.0.saturating_add(sample.up);
                                last_persisted_totals.1 =
                                    last_persisted_totals.1.saturating_add(sample.down);
                                (sample.up, sample.down)
                            } else {
                                (0, 0)
                            };
                            if delta_up > 0 || delta_down > 0 {
                                let day =
                                    crate::telemetry_store::local_day_key(chrono::Local::now());
                                inner.telemetry_store.record_traffic_delta(
                                    &day,
                                    "total",
                                    "all",
                                    "total",
                                    delta_up,
                                    delta_down,
                                    0,
                                );
                            }
                            let traffic = KernelTraffic {
                                session_id,
                                updated_at,
                                upload_bps: sample.up,
                                download_bps: sample.down,
                            };
                            {
                                // Traffic sampling belongs to the connection, independent of
                                // which page requests the connection list.
                                let mut status = inner.kernel_status.lock_recover();
                                status.history.retain(|point| {
                                    point.session_id == session_id
                                        && updated_at
                                            .signed_duration_since(point.updated_at)
                                            .num_milliseconds()
                                            < 60_000
                                });
                                status.history.push(traffic.clone());
                                let excess = status.history.len().saturating_sub(60);
                                status.history.drain(..excess);
                                status.traffic = Some(traffic.clone());
                            }
                            let demand = inner.telemetry_demand.load(Ordering::SeqCst);
                            if demand == 0 {
                                latest_active_count = None;
                                latest_lead = None;
                                tracker.clear_active();
                                continue;
                            }
                            inner.emit("kernel-traffic", &traffic);
                            let fresh_active = latest_active_count
                                .filter(|(_, at)| at.elapsed() < Duration::from_secs(7))
                                .map(|(count, _)| count);
                            if fresh_active.is_none() {
                                latest_active_count = None;
                                latest_lead = None;
                            }
                            if demand == 1
                                && (sample.upload_total.is_some() || fresh_active.is_some())
                            {
                                let snapshot = ConnectionsSnapshot {
                                    connected: true,
                                    session_id: Some(session_id),
                                    updated_at,
                                    upload_total: latest_totals.0,
                                    download_total: latest_totals.1,
                                    memory_bytes: memory_sample
                                        .filter(|(_, at)| at.elapsed() < Duration::from_millis(4500))
                                        .map(|(bytes, _)| bytes),
                                    active_count: fresh_active.unwrap_or(0),
                                    lead_connection: latest_lead.clone(),
                                    connections: Vec::new(),
                                    recent_closed: Vec::new(),
                                    process_stats: Vec::new(),
                                    host_stats: Vec::new(),
                                    interface_stats: Vec::new(),
                                };
                                if inner.runtime_controller.lock_recover().as_ref()
                                    != Some(&controller)
                                {
                                    break;
                                }
                                if inner.telemetry_demand.load(Ordering::SeqCst) == 1 {
                                    inner.kernel_status.lock_recover().connections =
                                        Some(snapshot.clone());
                                    inner.emit("kernel-connections", &snapshot);
                                }
                            }
                        }
                        ControllerEvent::Connections(raw) => {
                            let demand = inner.telemetry_demand.load(Ordering::SeqCst);
                            if demand == 0 {
                                latest_active_count = None;
                                latest_lead = None;
                                tracker.clear_active();
                                continue;
                            }
                            let (mut snapshot, node_meta_by_name, sub_name_by_id) = {
                                let data = inner.data.read().await;
                                let os_outbound = inner.cached_os_outbound_interface();
                                let enable_tun =
                                    data.connection_mode == crate::models::ConnectionMode::Tun;
                                let node_meta_by_name = data
                                    .nodes
                                    .iter()
                                    .map(|node| {
                                        (
                                            node.name.clone(),
                                            (node.id.clone(), node.subscription_id.clone()),
                                        )
                                    })
                                    .collect::<HashMap<_, _>>();
                                let sub_name_by_id = data
                                    .subscriptions
                                    .iter()
                                    .map(|sub| (sub.id.clone(), sub.name.clone()))
                                    .collect::<HashMap<_, _>>();
                                (
                                    enrich_connections_with_context(
                                        raw,
                                        &data,
                                        os_outbound.as_deref(),
                                        enable_tun,
                                        session_id,
                                    ),
                                    node_meta_by_name,
                                    sub_name_by_id,
                                )
                            };
                            let current_demand = inner.telemetry_demand.load(Ordering::SeqCst);
                            if current_demand == 0 {
                                latest_active_count = None;
                                latest_lead = None;
                                tracker.clear_active();
                                continue;
                            }
                            latest_totals.0 = latest_totals.0.max(snapshot.upload_total);
                            latest_totals.1 = latest_totals.1.max(snapshot.download_total);
                            snapshot.upload_total = latest_totals.0;
                            snapshot.download_total = latest_totals.1;
                            let day = crate::telemetry_store::local_day_key(chrono::Local::now());
                            let total_du = latest_totals.0.saturating_sub(last_persisted_totals.0);
                            let total_dd = latest_totals.1.saturating_sub(last_persisted_totals.1);
                            if total_du > 0 || total_dd > 0 {
                                last_persisted_totals.0 =
                                    last_persisted_totals.0.max(latest_totals.0);
                                last_persisted_totals.1 =
                                    last_persisted_totals.1.max(latest_totals.1);
                                inner.telemetry_store.record_traffic_delta(
                                    &day,
                                    "total",
                                    "all",
                                    "total",
                                    total_du,
                                    total_dd,
                                    0,
                                );
                            }
                            if persisted_conn_watermarks.len() > 4096 {
                                persisted_conn_watermarks.clear();
                            }
                            let mut active_ids = HashSet::with_capacity(snapshot.connections.len());
                            for conn in &snapshot.connections {
                                active_ids.insert(conn.id.clone());
                                let prev = persisted_conn_watermarks.get(&conn.id).copied();
                                let is_new = prev.is_none();
                                let (prev_up, prev_down) = prev.unwrap_or((0, 0));
                                let delta_up = conn.upload.saturating_sub(prev_up);
                                let delta_down = conn.download.saturating_sub(prev_down);
                                persisted_conn_watermarks.insert(
                                    conn.id.clone(),
                                    (prev_up.max(conn.upload), prev_down.max(conn.download)),
                                );
                                if !is_new && delta_up == 0 && delta_down == 0 {
                                    continue;
                                }
                                let conn_inc = u64::from(is_new);
                                if let Some((key, label)) = process_bucket(conn) {
                                    inner.telemetry_store.record_traffic_delta(
                                        &day,
                                        "process",
                                        &key,
                                        &label,
                                        delta_up,
                                        delta_down,
                                        conn_inc,
                                    );
                                }
                                if let Some((key, label)) = host_bucket(conn) {
                                    inner.telemetry_store.record_traffic_delta(
                                        &day,
                                        "host",
                                        &key,
                                        &label,
                                        delta_up,
                                        delta_down,
                                        conn_inc,
                                    );
                                }
                                if let Some((key, label)) = interface_bucket(conn) {
                                    inner.telemetry_store.record_traffic_delta(
                                        &day,
                                        "interface",
                                        &key,
                                        &label,
                                        delta_up,
                                        delta_down,
                                        conn_inc,
                                    );
                                }
                                if conn.exit_kind == "proxy" {
                                    if let Some(exit_name) = conn.exit_node.as_deref() {
                                        if let Some((node_id, sub_id)) =
                                            node_meta_by_name.get(exit_name)
                                        {
                                            inner.telemetry_store.record_traffic_delta(
                                                &day,
                                                "node",
                                                node_id,
                                                exit_name,
                                                delta_up,
                                                delta_down,
                                                conn_inc,
                                            );
                                            if let Some(sub_id) = sub_id.as_deref() {
                                                let sub_label = sub_name_by_id
                                                    .get(sub_id)
                                                    .map(String::as_str)
                                                    .unwrap_or(sub_id);
                                                inner.telemetry_store.record_traffic_delta(
                                                    &day,
                                                    "subscription",
                                                    sub_id,
                                                    sub_label,
                                                    delta_up,
                                                    delta_down,
                                                    conn_inc,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                            persisted_conn_watermarks.retain(|id, _| active_ids.contains(id));
                            latest_active_count = Some((snapshot.active_count, Instant::now()));
                            latest_lead = snapshot.lead_connection.clone();
                            // Feed session tracker while Overview or Connections is visible so
                            // closed history & rankings are warm immediately upon opening Connections.
                            tracker.ingest(&snapshot.connections, snapshot.updated_at);
                            if current_demand >= 2 {
                                let (recent_closed, process_stats, host_stats, interface_stats) =
                                    tracker.build_insights(&snapshot.connections);
                                snapshot.recent_closed = recent_closed;
                                snapshot.process_stats = process_stats;
                                snapshot.host_stats = host_stats;
                                snapshot.interface_stats = interface_stats;
                            } else {
                                // Overview never needs the full per-connection rows over IPC.
                                snapshot.connections.clear();
                            }
                            snapshot.memory_bytes = memory_sample
                                .filter(|(_, received_at)| {
                                    received_at.elapsed() < Duration::from_millis(4500)
                                })
                                .map(|(bytes, _)| bytes);
                            if inner.runtime_controller.lock_recover().as_ref() != Some(&controller) {
                                break;
                            }
                            if inner.telemetry_demand.load(Ordering::SeqCst) == 0 {
                                latest_active_count = None;
                                latest_lead = None;
                                tracker.clear_active();
                                continue;
                            }
                            inner.kernel_status.lock_recover().connections =
                                Some(snapshot.clone());
                            inner.emit("kernel-connections", &snapshot);
                        }
                        ControllerEvent::Log(sample) => {
                            if !inner.log_demand.load(Ordering::SeqCst) {
                                continue;
                            }
                            let current = inner.runtime_controller.lock_recover();
                            if current.as_ref() != Some(&controller) {
                                break;
                            }
                            let entry = KernelLogEntry {
                                timestamp: Utc::now(),
                                level: if sample.level.is_empty() {
                                    "info".into()
                                } else {
                                    sample.level
                                },
                                payload: sample.payload,
                            };
                            {
                                let mut logs = inner.kernel_logs.lock_recover();
                                while logs.len() >= 500 {
                                    logs.pop_front();
                                }
                                logs.push_back(entry.clone());
                            }
                            inner.emit("kernel-log", &entry);
                        }
                    }
                }
            };
            tokio::select! {
                _ = traffic => {},
                _ = connections => {},
                _ = memory => {},
                _ = logs => {},
                _ = consume => {},
            }
        });
        *self.controller_monitor.lock_recover() = Some(monitor);
    }
}

#[cfg(test)]
mod demand_tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use std::sync::atomic::AtomicUsize;
    use tokio_tungstenite::{accept_hdr_async, tungstenite::{Message, handshake::server::{Request, Response}}};

    #[tokio::test]
    async fn detailed_stream_stops_when_hidden_and_resumes_without_stale_rows() {
        check_demand(false).await;
    }

    #[tokio::test]
    async fn overview_uses_lightweight_totals_without_requesting_connection_details() {
        check_demand(true).await;
    }

    async fn check_demand(traffic_totals: bool) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let controller = ControllerInfo { port: listener.local_addr().unwrap().port(), secret: "fixture".into() };
        let active = Arc::new(AtomicUsize::new(0)); let intervals = Arc::new(std::sync::Mutex::new(Vec::new()));
        let server = tokio::spawn({ let active = active.clone(); let intervals = intervals.clone(); async move {
            loop {
                let (socket, _) = listener.accept().await.unwrap(); let active = active.clone(); let intervals = intervals.clone();
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut socket = socket;
                    let mut header = [0u8; 4096];
                    let size = socket.peek(&mut header).await.unwrap();
                    let request = String::from_utf8_lossy(&header[..size]);
                    if request.starts_with("GET /traffic") || request.starts_with("GET /memory") {
                        let body = if request.starts_with("GET /traffic") {
                            if traffic_totals { b"{\"up\":1,\"down\":2,\"upTotal\":0,\"downTotal\":0}\n".as_slice() }
                            else { b"{\"up\":1,\"down\":2}\n".as_slice() }
                        } else { b"{\"inuse\":1024}\n".as_slice() };
                        let _ = socket.read(&mut header).await;
                        if socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n").await.is_err() { return; }
                        loop { if socket.write_all(body).await.is_err() { return; } sleep(Duration::from_millis(50)).await; }
                    }
                    let path = Arc::new(std::sync::Mutex::new(String::new())); let route = path.clone();
                    let socket = accept_hdr_async(socket, move |request: &Request, response: Response| { *route.lock().unwrap() = request.uri().to_string(); Ok(response) }).await;
                    let Ok(mut socket) = socket else { return; };
                    let path = path.lock().unwrap().clone(); let connections = path.starts_with("/connections");
                    if connections { active.fetch_add(1, Ordering::SeqCst); intervals.lock().unwrap().push(path.clone()); }
                    let body = if connections { r#"{"uploadTotal":10,"downloadTotal":20,"connections":[{"id":"00000000-0000-0000-0000-000000000001","chains":["DIRECT"],"metadata":{"host":"example.test"}}]}"# }
                        else if path.starts_with("/memory") { r#"{"inuse":1024}"# } else { r#"{"up":1,"down":2}"# };
                    loop {
                        tokio::select! {
                            _ = sleep(Duration::from_millis(50)) => { if socket.send(Message::Text(body.into())).await.is_err() { break; } },
                            frame = socket.next() => if !matches!(frame, Some(Ok(Message::Ping(_) | Message::Pong(_)))) { break; },
                        }
                    }
                    if connections { active.fetch_sub(1, Ordering::SeqCst); }
                });
            }
        }});
        let dir = crate::test_support::TestDir::new(); let app = crate::test_support::app(dir.path(), Default::default());
        let session = Utc::now(); app.connection.lock().await.connected = true;
        *app.runtime_controller.lock().unwrap() = Some(controller.clone());
        app.start_controller_monitor(controller, session);
        if traffic_totals {
            app.set_telemetry_demand(1).unwrap();
            tokio::time::timeout(Duration::from_secs(3), async {
                while !app.kernel_status.lock().unwrap().connections.as_ref().is_some_and(|c| {
                    c.memory_bytes == Some(1024) && c.active_count == 1 && c.lead_connection.is_some()
                }) {
                    sleep(Duration::from_millis(10)).await;
                }
            }).await.unwrap();
            let summary = app.kernel_status.lock().unwrap().connections.clone().unwrap();
            assert_eq!((summary.upload_total, summary.download_total), (10, 20), "monotonic totals align with connections");
            assert_eq!(summary.active_count, 1, "overview must report real active connection count");
            assert_eq!(summary.lead_connection.as_ref().map(|c| c.host.as_str()), Some("example.test"));
            assert!(summary.connections.is_empty(), "overview must never ship full connection rows over IPC");
            assert!(intervals.lock().unwrap().iter().any(|p| p.contains("interval=2500")));
        }
        app.set_telemetry_demand(2).unwrap();
        tokio::time::timeout(Duration::from_secs(3), async { while !app.kernel_status.lock().unwrap().connections.as_ref().is_some_and(|c| c.connections.len() == 1) { sleep(Duration::from_millis(10)).await; } }).await.unwrap();
        app.set_telemetry_demand(1).unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let ok = app.kernel_status.lock().unwrap().connections.as_ref().is_some_and(|c| c.connections.is_empty() && c.active_count == 1);
                let expected_stream = intervals.lock().unwrap().iter().any(|p| p.contains("interval=2500"));
                if ok && expected_stream { break; }
                sleep(Duration::from_millis(10)).await;
            }
        }).await.unwrap();
        app.set_telemetry_demand(0).unwrap();
        tokio::time::timeout(Duration::from_secs(3), async { while active.load(Ordering::SeqCst) != 0 { sleep(Duration::from_millis(10)).await; } }).await.unwrap();
        assert!(app.kernel_status.lock().unwrap().connections.is_none());
        assert!(app.kernel_status.lock().unwrap().traffic.is_some());
        let recorded = app.kernel_status.lock().unwrap().history.last().unwrap().updated_at;
        tokio::time::timeout(Duration::from_secs(3), async {
            while app.kernel_status.lock().unwrap().history.last().is_none_or(|point| point.updated_at <= recorded) { sleep(Duration::from_millis(10)).await; }
        }).await.unwrap();
        assert!(app.kernel_status.lock().unwrap().history.iter().any(|point| point.updated_at == recorded), "hiding or switching pages must keep traffic history while sampling continues");
        app.set_telemetry_demand(2).unwrap();
        tokio::time::timeout(Duration::from_secs(3), async { while !app.kernel_status.lock().unwrap().connections.as_ref().is_some_and(|c| c.connections.len() == 1) { sleep(Duration::from_millis(10)).await; } }).await.unwrap();
        assert_eq!(intervals.lock().unwrap().iter().filter(|p| p.contains("interval=1000")).count(), 2);
        assert!(app.kernel_status.lock().unwrap().history.len() <= 60);
        app.controller_monitor.lock().unwrap().take().unwrap().abort(); server.abort();
    }

    #[test]
    fn stale_rule_nic_connection_does_not_misattribute_to_global_or_os_default() {
        let mut state = crate::test_support::config();
        state.default_outbound_interface = Some("en0".into());
        // Rule NIC was removed/cleared after connection opened.
        state.rules.clear();
        let old_tag = crate::config::nic_tag("en5");
        let snapshot = ConnectionsResponse {
            download_total: 10,
            upload_total: 5,
            connections: vec![crate::mihomo_api::RawConnection {
                id: "stale-direct".into(),
                metadata: crate::mihomo_api::ConnectionMetadata {
                    network: "tcp".into(),
                    kind: "HTTP".into(),
                    host: "lan.example".into(),
                    destination_port: "80".into(),
                    ..Default::default()
                },
                chains: vec![
                    format!("NIC-DIRECT-{old_tag}"),
                    "RULE-NIC-old-rule".into(),
                ],
                rule: "DomainSuffix".into(),
                rule_payload: "lan.example".into(),
                ..Default::default()
            }],
        };
        let enriched = enrich_connections_with_context(
            snapshot,
            &state,
            Some("en0"),
            false,
            Utc::now(),
        );
        let conn = &enriched.connections[0];
        assert_eq!(conn.exit_kind, "direct");
        assert_eq!(conn.outbound_interface, None);
        assert_eq!(conn.outbound_interface_source.as_deref(), Some("rule"));
        assert_eq!(conn.chains, vec!["DIRECT (规则网卡)", "规则指定网卡"]);
        assert!(conn.chains.iter().all(|hop| !hop.contains(&old_tag)));
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn rule_nic_loopback_proxy_connection_reports_loopback_on_unix() {
        let mut state = crate::test_support::config();
        state.nodes.push(crate::models::ManagedNode {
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
        state.rules.push(crate::models::RouteRule {
            id: "r-loop".into(),
            match_type: crate::models::MatchType::DomainSuffix,
            value: "loop.example".into(),
            target: crate::models::RuleTarget {
                kind: crate::models::TargetKind::Node,
                value: Some("loop1".into()),
            },
            outbound_interface: Some("en5".into()),
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        });
        let tag = crate::config::nic_tag("en5");
        let snapshot = ConnectionsResponse {
            connections: vec![crate::mihomo_api::RawConnection {
                id: "loop-conn".into(),
                metadata: crate::mihomo_api::ConnectionMetadata {
                    network: "tcp".into(),
                    kind: "HTTP".into(),
                    host: "loop.example".into(),
                    destination_port: "443".into(),
                    ..Default::default()
                },
                chains: vec![format!("NIC-NODE-{tag}-loop1"), "NODE-r-loop".into()],
                rule: "DomainSuffix".into(),
                rule_payload: "loop.example".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let enriched = enrich_connections_with_context(
            snapshot,
            &state,
            Some("en0"),
            false,
            Utc::now(),
        );
        let conn = &enriched.connections[0];
        assert_eq!(
            conn.outbound_interface.as_deref(),
            Some(crate::network_interfaces::loopback_interface_name())
        );
        assert_eq!(conn.outbound_interface_source.as_deref(), Some("loopback"));
        assert_eq!(conn.chains[0], "Local Proxy (en5)");
    }

    #[test]
    fn session_tracker_aggregates_interface_stats_across_closed_and_active() {
        let mut tracker = SessionConnectionTracker::default();
        let make = |id: &str, iface: Option<&str>, up: u64, down: u64| LiveConnectionView {
            id: id.into(),
            inbound: "Mixed".into(),
            inbound_name: None,
            inbound_ip: None,
            inbound_port: None,
            inbound_user: None,
            source: "127.0.0.1:1000".into(),
            source_ip: Some("127.0.0.1".into()),
            network: "tcp".into(),
            host: "example.com".into(),
            destination_ip: "93.184.216.34".into(),
            destination_port: "443".into(),
            process: Some("curl".into()),
            process_path: None,
            rule: "Match".into(),
            rule_payload: String::new(),
            exit_kind: "direct".into(),
            exit_node: None,
            outbound_interface: iface.map(String::from),
            outbound_interface_source: None,
            country_code: None,
            last_verified_ip: None,
            last_verified_at: None,
            chains: vec![],
            upload: up,
            download: down,
            started_at: Some(Utc::now()),
        };
        let t0 = Utc::now();
        tracker.ingest(&[make("c1", Some("en5"), 100, 200)], t0);
        let active = vec![make("c2", Some("en5"), 300, 400), make("c3", Some("en0"), 50, 50)];
        tracker.ingest(&active, t0 + chrono::Duration::seconds(1));
        let (_, _, _, ifaces) = tracker.build_insights(&active);
        assert_eq!(ifaces.len(), 2);
        assert_eq!(ifaces[0].label, "en5");
        assert_eq!(ifaces[0].total, 1000);
        assert_eq!(ifaces[0].connection_count, 2);
        assert_eq!(ifaces[0].active_count, 1);
        assert_eq!(ifaces[1].label, "en0");
        assert_eq!(ifaces[1].total, 100);
    }
}
