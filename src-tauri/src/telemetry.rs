use crate::app::{join_host_port, process_name};
use crate::mihomo_api::{self, ConnectionsResponse, ControllerEvent, ControllerInfo};
use crate::models::{
    ConnectionsSnapshot, KernelStatus, KernelTraffic, LiveConnectionView, ManagedNode,
};
use crate::state::AppInner;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::sleep;

pub fn enrich_connections(
    snapshot: ConnectionsResponse,
    nodes: &[ManagedNode],
    session_id: DateTime<Utc>,
) -> ConnectionsSnapshot {
    let node_geos = nodes
        .iter()
        .map(|node| {
            (
                node.name.clone(),
                node.geo.as_ref().map(|geo| {
                    (
                        geo.country_code.to_ascii_uppercase(),
                        geo.ip.clone(),
                        if node.probe_error.is_none() {
                            node.checked_at.unwrap_or(geo.checked_at)
                        } else {
                            geo.checked_at
                        },
                    )
                }),
            )
        })
        .collect::<HashMap<_, _>>();
    let connections = snapshot
        .connections
        .into_iter()
        .filter(|connection| {
            !connection.metadata.inbound_name.starts_with("PIN-PROBE-")
                && connection.metadata.inbound_name != "pinroute-exit-check"
        })
        .map(|connection| {
            let metadata = connection.metadata;
            let exit_node = connection
                .chains
                .iter()
                .find(|name| node_geos.contains_key(name.as_str()))
                .cloned();
            let direct = exit_node.is_none()
                && connection
                    .chains
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case("DIRECT"));
            let reject = exit_node.is_none()
                && connection
                    .chains
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case("REJECT"));
            let geo = exit_node
                .as_deref()
                .and_then(|name| node_geos.get(name))
                .and_then(|geo| geo.clone());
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
                    metadata.inbound_name
                },
                source: join_host_port(&metadata.source_ip, &metadata.source_port),
                process: process_name(&metadata.process, &metadata.process_path),
                process_path: (!metadata.process_path.is_empty()).then_some(metadata.process_path),
                rule: connection.rule,
                rule_payload: connection.rule_payload,
                chains: connection.chains,
                exit_kind: if exit_node.is_some() {
                    "proxy".into()
                } else if direct {
                    "direct".into()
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
        .collect();
    ConnectionsSnapshot {
        connected: true,
        session_id: Some(session_id),
        updated_at: Utc::now(),
        upload_total: snapshot.upload_total,
        download_total: snapshot.download_total,
        memory_bytes: None,
        connections,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                {"id": "exit-check", "chains": ["Unverified node"], "metadata": {"inboundName":"pinroute-exit-check"}}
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
}

impl AppInner {
    pub(crate) fn start_controller_monitor(
        self: &Arc<Self>,
        controller: ControllerInfo,
        session_id: DateTime<Utc>,
    ) {
        if let Some(previous) = self.controller_monitor.lock().unwrap().take() {
            previous.abort();
        }
        *self.kernel_status.lock().unwrap() = KernelStatus::default();
        let inner = Arc::clone(self);
        let monitor = tokio::spawn(async move {
            let (sender, mut receiver) = tokio::sync::mpsc::channel(8);
            // Streams live inside this task: aborting it drops the sockets and retries.
            let traffic = async {
                loop {
                    let _ = mihomo_api::stream_traffic(controller.clone(), sender.clone()).await;
                    sleep(Duration::from_secs(1)).await;
                }
            };
            let connections = async {
                loop {
                    let _ =
                        mihomo_api::stream_connections(controller.clone(), sender.clone()).await;
                    sleep(Duration::from_secs(1)).await;
                }
            };
            let memory = async {
                loop {
                    let _ = mihomo_api::stream_memory(controller.clone(), sender.clone()).await;
                    sleep(Duration::from_secs(1)).await;
                }
            };
            let consume = async {
                let mut memory_sample: Option<(u64, Instant)> = None;
                while let Some(event) = receiver.recv().await {
                    match event {
                        ControllerEvent::Memory(sample) => {
                            memory_sample =
                                (sample.inuse > 0).then(|| (sample.inuse, Instant::now()));
                        }
                        ControllerEvent::Traffic(sample) => {
                            let mut connection = inner.connection.lock().await;
                            let current = inner.runtime_controller.lock().unwrap();
                            if current.as_ref() != Some(&controller) || !connection.connected {
                                break;
                            }
                            let updated_at = Utc::now();
                            connection.upload_bps = Some(sample.up);
                            connection.download_bps = Some(sample.down);
                            connection.traffic_checked_at = Some(updated_at);
                            let traffic = KernelTraffic {
                                session_id,
                                updated_at,
                                upload_bps: sample.up,
                                download_bps: sample.down,
                            };
                            inner.kernel_status.lock().unwrap().traffic = Some(traffic.clone());
                            inner.emit("kernel-traffic", &traffic);
                        }
                        ControllerEvent::Connections(raw) => {
                            let mut snapshot = {
                                let data = inner.data.read().await;
                                enrich_connections(raw, &data.nodes, session_id)
                            };
                            snapshot.memory_bytes = memory_sample
                                .filter(|(_, received_at)| {
                                    received_at.elapsed() < Duration::from_millis(4500)
                                })
                                .map(|(bytes, _)| bytes);
                            let current = inner.runtime_controller.lock().unwrap();
                            if current.as_ref() != Some(&controller) {
                                break;
                            }
                            inner.kernel_status.lock().unwrap().connections =
                                Some(snapshot.clone());
                            inner.emit("kernel-connections", &snapshot);
                        }
                    }
                }
            };
            tokio::select! {
                _ = traffic => {},
                _ = connections => {},
                _ = memory => {},
                _ = consume => {},
            }
        });
        *self.controller_monitor.lock().unwrap() = Some(monitor);
    }
}
