use std::sync::atomic::{AtomicBool, Ordering};
use crate::app::{join_host_port, process_name};
use crate::mihomo_api::{self, ConnectionsResponse, ControllerEvent, ControllerInfo};
use crate::models::{
    ConnectionsSnapshot, KernelLogEntry, KernelStatus, KernelTraffic, LiveConnectionView,
    ManagedNode,
};
use crate::state::AppInner;
use crate::sync_util::MutexExt;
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
                && connection.metadata.inbound_name != "vela-exit-check"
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
            let (sender, mut receiver) = tokio::sync::mpsc::channel(8);
            // Current cores include cumulative counters in /traffic. Only older
            // cores without those fields need a connection snapshot for overview.
            let overview_needs_connections = AtomicBool::new(false);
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
                    if mode == 0 || (mode == 1 && !overview_needs_connections.load(Ordering::SeqCst)) {
                        changed.await;
                        continue;
                    }
                    tokio::select! {
                        _ = changed => continue,
                        _ = mihomo_api::stream_connections_interval(controller.clone(), sender.clone(), if mode == 1 { 3000 } else { 1000 }) => {},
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
                while let Some(event) = receiver.recv().await {
                    match event {
                        ControllerEvent::Memory(sample) => {
                            memory_sample =
                                (sample.inuse > 0).then(|| (sample.inuse, Instant::now()));
                        }
                        ControllerEvent::Traffic(sample) => {
                            let totals = sample.upload_total.zip(sample.download_total);
                            if overview_needs_connections.swap(totals.is_none(), Ordering::SeqCst) != totals.is_none()
                                && inner.telemetry_demand.load(Ordering::SeqCst) == 1
                            {
                                inner.telemetry_notify.notify_one();
                            }
                            let mut connection = inner.connection.lock().await;
                            let current = inner.runtime_controller.lock_recover();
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
                            {
                                // Traffic sampling belongs to the connection, independent of
                                // which page requests the more expensive connection list.
                                let mut status = inner.kernel_status.lock_recover();
                                status.history.retain(|point| point.session_id == session_id && updated_at.signed_duration_since(point.updated_at).num_milliseconds() < 60_000);
                                status.history.push(traffic.clone());
                                let excess = status.history.len().saturating_sub(60);
                                status.history.drain(..excess);
                                status.traffic = Some(traffic.clone());
                            }
                            if inner.telemetry_demand.load(Ordering::SeqCst) != 0 { inner.emit("kernel-traffic", &traffic); }
                            if inner.telemetry_demand.load(Ordering::SeqCst) == 1 {
                                if let Some((upload_total, download_total)) = totals {
                                    let snapshot = ConnectionsSnapshot {
                                        connected: true,
                                        session_id: Some(session_id),
                                        updated_at,
                                        upload_total,
                                        download_total,
                                        memory_bytes: memory_sample
                                            .filter(|(_, at)| at.elapsed() < Duration::from_millis(4500))
                                            .map(|(bytes, _)| bytes),
                                        connections: Vec::new(),
                                    };
                                    inner.kernel_status.lock_recover().connections = Some(snapshot.clone());
                                    inner.emit("kernel-connections", &snapshot);
                                }
                            }
                        }
                        ControllerEvent::Connections(mut raw) => {
                            match inner.telemetry_demand.load(Ordering::SeqCst) {
                                0 => continue,
                                1 if !overview_needs_connections.load(Ordering::SeqCst) => continue,
                                1 => raw.connections.clear(),
                                _ => {},
                            }
                            let mut snapshot = {
                                let data = inner.data.read().await;
                                enrich_connections(raw, &data.nodes, session_id)
                            };
                            snapshot.memory_bytes = memory_sample
                                .filter(|(_, received_at)| {
                                    received_at.elapsed() < Duration::from_millis(4500)
                                })
                                .map(|(bytes, _)| bytes);
                            let current = inner.runtime_controller.lock_recover();
                            if current.as_ref() != Some(&controller) {
                                break;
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
                while !app.kernel_status.lock().unwrap().connections.as_ref().is_some_and(|c| c.memory_bytes == Some(1024)) {
                    sleep(Duration::from_millis(10)).await;
                }
            }).await.unwrap();
            let summary = app.kernel_status.lock().unwrap().connections.clone().unwrap();
            assert_eq!((summary.upload_total, summary.download_total), (0, 0), "zero counters are valid totals");
            assert!(summary.connections.is_empty());
            assert!(intervals.lock().unwrap().is_empty(), "overview must never start a detailed stream on a core with totals");
        }
        app.set_telemetry_demand(2).unwrap();
        tokio::time::timeout(Duration::from_secs(3), async { while !app.kernel_status.lock().unwrap().connections.as_ref().is_some_and(|c| c.connections.len() == 1) { sleep(Duration::from_millis(10)).await; } }).await.unwrap();
        app.set_telemetry_demand(1).unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let empty = app.kernel_status.lock().unwrap().connections.as_ref().is_some_and(|c| c.connections.is_empty());
                let expected_stream = if traffic_totals { active.load(Ordering::SeqCst) == 0 }
                    else { intervals.lock().unwrap().iter().any(|p| p.contains("interval=3000")) };
                if empty && expected_stream { break; }
                sleep(Duration::from_millis(10)).await;
            }
        }).await.unwrap();
        if traffic_totals { assert!(intervals.lock().unwrap().iter().all(|p| p.contains("interval=1000"))); }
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
}
