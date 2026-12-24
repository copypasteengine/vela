#![cfg_attr(not(test), allow(dead_code))]
use crate::{manual::parsed_from_config, models::StoredState, nodes::build_manual_node};
use std::path::{Path, PathBuf};

pub struct TestDir(PathBuf);
impl TestDir {
    pub fn new() -> Self {
        let path = std::env::temp_dir().join(format!("vela-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Loopback HTTP origin or proxy fixture. Child requests are aborted with the server.
pub struct HttpFixture {
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
}
impl HttpFixture {
    pub async fn new(handler: impl Fn(String) -> Vec<u8> + Send + Sync + 'static) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let handler = std::sync::Arc::new(handler);
        let task = tokio::spawn(async move {
            let mut tasks = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    socket = listener.accept() => {
                        let (mut socket, _) = socket.unwrap(); let handler = handler.clone();
                        tasks.spawn(async move {
                            loop {
                                let mut header = Vec::new();
                                while !header.ends_with(b"\r\n\r\n") {
                                    let Ok(byte) = socket.read_u8().await else { return; };
                                    if header.is_empty() && !byte.is_ascii_alphabetic() { return; }
                                    header.push(byte); if header.len() > 16384 { return; }
                                }
                                if header.starts_with(b"CONNECT ") {
                                    if socket.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.is_err() { return; }
                                    continue;
                                }
                                // Drain buffered request bodies before replying/closing. On
                                // Windows, closing with an unread PUT body resets TCP and
                                // can discard the intended HTTP error response.
                                let header_text = String::from_utf8(header).unwrap();
                                let length = header_text.lines().find_map(|line| {
                                    let (key, value) = line.split_once(':')?;
                                    key.eq_ignore_ascii_case("content-length").then(|| value.trim().parse::<usize>().ok()).flatten()
                                }).unwrap_or(0);
                                if length > 12 * 1024 * 1024 { return; }
                                let mut body = vec![0; length];
                                if socket.read_exact(&mut body).await.is_err() { return; }
                                let response = handler(header_text);
                                if socket.write_all(&response).await.is_err() { return; }
                                // Streaming fixtures keep the socket open so tests can
                                // verify that the core closes an established connection.
                                if !response.windows(b"Connection: keep-alive\r\n".len()).any(|v| v == b"Connection: keep-alive\r\n") { break; }
                            }
                        });
                    }
                    _ = tasks.join_next(), if !tasks.is_empty() => {}
                }
            }
        });
        Self { port, task }
    }
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/subscription", self.port)
    }
    pub async fn stop(mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }
}
impl Drop for HttpFixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub fn http_response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(body);
    response
}

pub fn config() -> StoredState {
    let proxy = serde_yaml::from_str("name: Test\ntype: ss\nserver: example.com\nport: 443\ncipher: aes-128-gcm\npassword: test-secret\n").unwrap();
    let node = build_manual_node(parsed_from_config(proxy).unwrap(), &[], None);
    StoredState {
        nodes: vec![node],
        selected_region: Some("US".into()),
        ..Default::default()
    }
}

/// Synthetic executable for exercising the real update download/unpack/check
/// pipeline on Unix without fetching or replacing a user's installed core.
#[cfg(unix)]
pub fn core_update_archive() -> Vec<u8> {
    use std::io::Write;
    let mut binary = b"#!/bin/sh\necho 'Mihomo Meta v999.0.0 test fixture'\nexit 0\n#".to_vec();
    binary.resize(1_000_001, b' ');
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(&binary).unwrap();
    gzip.finish().unwrap()
}

// A complete, synthetic MMDB: one search node, every address resolves to US.
// Generated here so tests do not depend on a downloaded database or user data.
pub fn country_database() -> Vec<u8> {
    fn text(out: &mut Vec<u8>, value: &str) {
        assert!(value.len() < 29);
        out.push(0x40 | value.len() as u8);
        out.extend_from_slice(value.as_bytes());
    }
    fn num(out: &mut Vec<u8>, value: u32) {
        out.push(0xc4);
        out.extend_from_slice(&value.to_be_bytes());
    }
    let mut bytes = vec![0, 0, 17, 0, 0, 17];
    bytes.extend_from_slice(&[0; 16]);
    bytes.push(0xe1);
    text(&mut bytes, "country");
    bytes.push(0xe1);
    text(&mut bytes, "iso_code");
    text(&mut bytes, "US");
    bytes.extend_from_slice(b"\xab\xcd\xefMaxMind.com");
    bytes.push(0xe9);
    for (key, value) in [
        ("binary_format_major_version", 2),
        ("binary_format_minor_version", 0),
        ("build_epoch", 1_700_000_000),
        ("ip_version", 4),
        ("node_count", 1),
        ("record_size", 24),
    ] {
        text(&mut bytes, key);
        num(&mut bytes, value);
    }
    text(&mut bytes, "database_type");
    text(&mut bytes, "GeoIP2-Country");
    text(&mut bytes, "description");
    bytes.push(0xe1);
    text(&mut bytes, "en");
    text(&mut bytes, "Vela test");
    text(&mut bytes, "languages");
    bytes.extend_from_slice(&[1, 4]);
    text(&mut bytes, "en");
    bytes
}

// Backend integration fixture: real files, locks, crypto, HTTP and Mihomo;
// only GUI event delivery and the OS credential store are replaced.
pub fn app(dir: &Path, data: StoredState) -> std::sync::Arc<crate::state::AppInner> {
    use crate::models::{ConnectionState, KernelStatus, ScanState};
    use crate::state::{AppInner, CoreRuntime};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicU16, AtomicU64},
    };
    use tokio::sync::{Mutex, RwLock};
    let data_dir = dir.to_owned();
    let resource_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources");
    let runtime_dir = data_dir.join("runtime");
    std::fs::create_dir_all(&runtime_dir).unwrap();
    let core_resolution = crate::core_manager::CoreResolution {
        path: Some(
            resource_dir
                .join("bin")
                .join(crate::core_manager::binary_name()),
        ),
        version: None,
        source: "fixture".into(),
        warning: None,
    };
    let startup_warning = None;
    let sync_settings = Default::default();
    let core_user_dir = data_dir.join("core");
    let telemetry_store = Arc::new(crate::telemetry_store::TelemetryStore::open(&data_dir));
    let helper_token = "synthetic-helper-token-not-used".into();
    Arc::new(AppInner {
        #[cfg(test)] network_fixture: Some(crate::network_diagnostics::NetworkDiagnostics { checked_at: chrono::Utc::now(), platform: "fixture".into(), issues: vec![], outbound_interface: None, external_tun: false, port_conflict: false }),
        network_events: Default::default(),
        app_handle: None,
        subscription_job: Default::default(),
        sync_credentials: Arc::new({
            #[cfg(test)] { crate::sync_credentials::SyncCredentials::fixture() }
            #[cfg(not(test))] { crate::sync_credentials::SyncCredentials::default() }
        }),
        data_dir,
        resource_dir,
        runtime_dir,
        data: RwLock::new(data),
        snapshot_revision: AtomicU64::new(0),
        tray_revision: AtomicU64::new(0),
        tray_notify: tokio::sync::Notify::new(),
        scan: Mutex::new(ScanState::default()),
        connection: Mutex::new(ConnectionState {
            warning: startup_warning,
            ..ConnectionState::default()
        }),
        config_apply: Mutex::new(()),
        subscription_refresh: Mutex::new(()),
        verification_queue: Mutex::new(Default::default()),
        verification_retry_after: Mutex::new(None),
        maintenance_notify: tokio::sync::Notify::new(),
        shutting_down: AtomicBool::new(false),
        exit_ready: AtomicBool::new(false),
        storage_write: Mutex::new(()),
        geo_status: Mutex::new(Default::default()),
        geo_cancel: AtomicBool::new(false),
        pending_restore: Mutex::new(None),
        pending_connection_close: Mutex::new(Default::default()),
        pending_subscription: Mutex::new(None),
        sync_settings: Mutex::new(sync_settings),
        sync_status: Mutex::new(Default::default()),
        sync_operation: Mutex::new(()),
        sync_notify: tokio::sync::Notify::new(),
        local_core: std::sync::Mutex::new(None),
        runtime_controller: std::sync::Mutex::new(None),
        runtime_readiness: std::sync::Mutex::new(None),
        runtime_probe_routes: std::sync::Mutex::new(Vec::new()),
        geo_uploaded: std::sync::Mutex::new(None),
        controller_monitor: std::sync::Mutex::new(None),
        telemetry_demand: AtomicU16::new(0),
        telemetry_notify: tokio::sync::Notify::new(),
        telemetry_store,
        kernel_status: std::sync::Mutex::new(KernelStatus::default()),
        direct_exit: std::sync::Mutex::new(None),
        helper_token,
        core: std::sync::RwLock::new(CoreRuntime {
            path: core_resolution.path,
            version: core_resolution.version,
            source: core_resolution.source,
            latest_version: None,
            checked_at: None,
            error: core_resolution.warning,
        }),
        core_user_dir,
        core_check_running: AtomicBool::new(false),
        core_install_running: AtomicBool::new(false),
        scan_cancel: AtomicBool::new(false),
        heartbeat_revision: AtomicU64::new(0),
        connect_revision: AtomicU64::new(0),
        delay_test_running: AtomicBool::new(false),
        exit_check_lock: Mutex::new(()),
        exit_check_revision: AtomicU64::new(0),
        node_probe_lock: Mutex::new(()),
        node_probe_cancel: AtomicBool::new(false),
        node_probe_cancel_notify: tokio::sync::Notify::new(),
        scan_resume_connection: AtomicBool::new(false),
        runtime_proxy_port: AtomicU16::new(0),
        runtime_exit_probe_port: AtomicU16::new(0),
        log_demand: AtomicBool::new(false),
        log_notify: tokio::sync::Notify::new(),
        kernel_logs: std::sync::Mutex::new(std::collections::VecDeque::new()),
        lan_ip_cache: std::sync::Mutex::new(None),
        os_outbound_interface: std::sync::Mutex::new(None),
        network_interfaces_cache: std::sync::Mutex::new(None),
        cached_rules_revision: std::sync::Mutex::new(None),
    })
}

/// A test-only HTTP transport lets Chrome exercise the production Rust state
/// and React build together without changing the user's Tauri data directory.
#[tokio::test]
#[ignore = "started by scripts/verify-audit-fixes.mjs"]
async fn browser_backend() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(port_file) = std::env::var_os("VELA_BROWSER_FIXTURE_PORT") else {
        return;
    };
    let dir = TestDir::new();
    let mut data = StoredState::default();
    data.direct_only = true;
    data.rules = (0..120)
        .map(|i| {
            serde_json::from_value(serde_json::json!({
                "id":format!("rule-{i}"), "matchType":"domain", "value":format!("old-{i}.example"),
                "target":{"kind":"direct"}, "enabled":true,
            }))
            .unwrap()
        })
        .collect();
    let mut app = app(dir.path(), data);
    std::sync::Arc::get_mut(&mut app).unwrap().sync_credentials = std::sync::Arc::new(Default::default());
    app.persist().await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::fs::write(port_file, listener.local_addr().unwrap().port().to_string()).unwrap();
    let mut connection_count = 0;
    let fixture_connections = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let fixture_closed = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashSet::<String>::new()));
    let controller = HttpFixture::new({ let count = fixture_connections.clone(); let closed = fixture_closed.clone(); move |request| {
        let line = request.lines().next().unwrap_or("");
        if line.starts_with("GET /connections ") {
            let closed = closed.lock().unwrap();
            let connections: Vec<_> = (0..count.load(std::sync::atomic::Ordering::SeqCst)).filter(|i| !closed.contains(&uuid::Uuid::from_u128(u128::from(*i) + 1).to_string())).map(|i| serde_json::json!({
                "id":uuid::Uuid::from_u128(u128::from(i) + 1).to_string(), "chains":["DIRECT"], "rule":"Match", "start":chrono::Utc::now(),
                "metadata":{"host":format!("fixture-{i}.example"),"destinationIP":"203.0.113.1","destinationPort":"443", "process":"Fixture", "processPath":"/fixture/app", "network":"tcp"}
            })).collect();
            http_response("200 OK", "", &serde_json::to_vec(&serde_json::json!({"uploadTotal":0,"downloadTotal":0,"connections":connections})).unwrap())
        } else if let Some(path) = line.strip_prefix("DELETE /connections/") { closed.lock().unwrap().insert(path.split(' ').next().unwrap().into()); http_response("204 No Content", "", b"") }
        else { http_response("200 OK", "", b"{}") }
    }}).await;
    'requests: loop {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            // Browsers may close speculative or cancelled requests during navigation.
            // Losing one transport must not stop the test backend for every page.
            let Ok(byte) = socket.read_u8().await else { continue 'requests; };
            header.push(byte);
            assert!(header.len() < 16384);
        }
        let header = String::from_utf8(header).unwrap().to_ascii_lowercase();
        let count = header
            .lines()
            .find_map(|l| {
                l.strip_prefix("content-length:")
                    .map(|v| v.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        assert!(count < 16384);
        let mut bytes = vec![0; count];
        if socket.read_exact(&mut bytes).await.is_err() { continue; }
        if !header.starts_with("options ") {
            let request: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let command = request["command"].as_str().unwrap();
            if matches!(command, "preview_new_subscription" | "preview_subscription" | "preview_all_subscriptions") {
                let app = app.clone();
                tokio::spawn(async move {
                    let id=request["args"]["operationId"].as_str().map(str::to_owned).unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                    let result=if request["command"] == "preview_new_subscription" {
                        app.subscription_job.run(id, app.preview_new_subscription(serde_json::from_value(request["args"]["input"].clone()).unwrap())).await
                    } else if request["command"] == "preview_all_subscriptions" {
                        app.subscription_job.run(id, app.preview_all_subscriptions()).await
                    } else {
                        app.subscription_job.run(id, app.preview_subscription(request["args"]["subscriptionId"].as_str().unwrap().into())).await
                    };
                    let value=match result {Ok(v)=>serde_json::to_value(v).unwrap(),Err(e)=>serde_json::json!({"fixtureError":e.to_string()})};
                    let body=serde_json::to_string(&value).unwrap();
                    let _=socket.write_all(format!("HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await;
                });
                continue;
            }
        }
        let mut shutdown = false;
        let body = if header.starts_with("options ") {
            "null".into()
        } else {
            let request: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let value = match request["command"].as_str().unwrap() {
                "get_shortcuts" => serde_json::json!({"preferences":{"show":"","connection":"","policy":""},"available":false,"activeCount":0,"error":null}),
                "get_operation" => serde_json::to_value(app.subscription_job.status()).unwrap(),
                "cancel_operation" => serde_json::json!(app.subscription_job.cancel(request["args"]["id"].as_str().unwrap())),
                "get_rule_resource_edit" => match app.rule_resource_edit(request["args"]["id"].as_str().unwrap().into()).await {Ok(v)=>serde_json::to_value(v).unwrap(),Err(e)=>serde_json::json!({"fixtureError":e.to_string()})},
                "save_rule_resource" => match app.save_rule_resource(Some(request["args"]["id"].as_str().unwrap().into()),Some(request["args"]["revision"].as_str().unwrap().into()),serde_json::from_value(request["args"]["input"].clone()).unwrap()).await {Ok(v)=>serde_json::to_value(v).unwrap(),Err(e)=>serde_json::json!({"fixtureError":e.to_string()})},
                "clean_rule_resources" => match app.clean_rule_resources(serde_json::from_value(request["args"]["ids"].clone()).unwrap(),request["args"]["cache"].as_bool().unwrap()).await {Ok(v)=>serde_json::to_value(v).unwrap(),Err(e)=>serde_json::json!({"fixtureError":e.to_string()})},
                "get_rule_resources" => serde_json::to_value(app.rule_resources().await).unwrap(),
                "delete_rule_resource" => match app.delete_rule_resource(request["args"]["id"].as_str().unwrap().into()).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":error.to_string()}) },
                "fixture_telemetry" => serde_json::json!(app.telemetry_demand.load(std::sync::atomic::Ordering::SeqCst)),
                "fixture_closed" => serde_json::json!(*fixture_closed.lock().unwrap()),
                "add_rule_resource" => match app.add_rule_resource(serde_json::from_value(request["args"]["input"].clone()).unwrap()).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":error.to_string()}) },
                "preview_new_subscription" => match app.preview_new_subscription(serde_json::from_value(request["args"]["input"].clone()).unwrap()).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":error.to_string()}) },
                "preview_close_connections" => match app.preview_close_connections(serde_json::from_value(request["args"]["scope"].clone()).unwrap(), serde_json::from_value(request["args"]["session"].clone()).unwrap()).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":error.to_string()}) },
                "apply_close_connections" => match app.apply_close_connections(request["args"]["token"].as_str().unwrap().into()).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":error.to_string()}) },
                "get_snapshot" => serde_json::to_value(app.snapshot().await).unwrap(),
                "get_strategy_exits" => match app.strategy_exits(serde_json::from_value(request["args"]["ruleIds"].clone()).unwrap()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "get_snapshot_update" => serde_json::to_value(app.snapshot_update(request["args"]["catalogueRevision"].as_u64()).await).unwrap(),
                "check_helper" => serde_json::json!({"snapshot":app.snapshot().await}),
                "set_telemetry_demand" => { app.set_telemetry_demand(request["args"]["mode"].as_u64().unwrap() as u16).unwrap(); serde_json::Value::Null },
                "get_kernel_status" => {
                    let session = app.connection.lock().await.started_at;
                    let now = chrono::Utc::now();
                    let connections = (0..connection_count).map(|i| serde_json::json!({
                        "id":uuid::Uuid::from_u128(u128::from(i) + 1).to_string(), "host":format!("fixture-{i}.example"), "destinationIp":"203.0.113.1",
                        "destinationPort":"443", "network":"tcp", "inbound":"HTTP", "source":"127.0.0.1:1234",
                        "process":"Fixture", "processPath":"/fixture/app", "rule":"Match", "rulePayload":"", "chains":["DIRECT"],
                        "exitKind":"direct", "exitNode":null, "countryCode":null, "lastVerifiedIp":null, "lastVerifiedAt":null,
                        "startedAt":now - chrono::Duration::seconds(i as i64), "upload":10, "download":20,
                    })).collect::<Vec<_>>();
                    let recent_closed = if session.is_some() && connection_count > 0 {
                        vec![
                            serde_json::json!({
                                "id": "closed-fixture-1",
                                "host": "api.openai.com",
                                "destinationIp": "104.18.7.192",
                                "destinationPort": "443",
                                "network": "tcp",
                                "inbound": "HTTP",
                                "source": "127.0.0.1:52010",
                                "process": "Cursor",
                                "processPath": "/Applications/Cursor.app/Contents/MacOS/Cursor",
                                "rule": "DomainSuffix",
                                "rulePayload": "openai.com",
                                "chains": ["US-Node", "PROXY"],
                                "exitKind": "proxy",
                                "exitNode": "Node 000",
                                "countryCode": "US",
                                "lastVerifiedIp": "203.0.113.1",
                                "lastVerifiedAt": now,
                                "startedAt": now - chrono::Duration::seconds(95),
                                "closedAt": now - chrono::Duration::seconds(12),
                                "upload": 420_000,
                                "download": 3_840_000,
                            }),
                            serde_json::json!({
                                "id": "closed-fixture-2",
                                "host": "github.com",
                                "destinationIp": "140.82.121.4",
                                "destinationPort": "443",
                                "network": "tcp",
                                "inbound": "HTTP",
                                "source": "127.0.0.1:52014",
                                "process": "git-remote-https",
                                "processPath": "/usr/bin/git-remote-https",
                                "rule": "DomainSuffix",
                                "rulePayload": "github.com",
                                "chains": ["DIRECT"],
                                "exitKind": "direct",
                                "exitNode": null,
                                "countryCode": null,
                                "lastVerifiedIp": null,
                                "lastVerifiedAt": null,
                                "startedAt": now - chrono::Duration::seconds(140),
                                "closedAt": now - chrono::Duration::seconds(28),
                                "upload": 180_000,
                                "download": 1_240_000,
                            }),
                        ]
                    } else {
                        Vec::new()
                    };
                    let process_stats = if session.is_some() && connection_count > 0 {
                        vec![
                            serde_json::json!({"key":"Cursor","label":"Cursor","upload":420_000,"download":3_840_000,"total":4_260_000,"connectionCount":8,"activeCount":2}),
                            serde_json::json!({"key":"git-remote-https","label":"git-remote-https","upload":180_000,"download":1_240_000,"total":1_420_000,"connectionCount":3,"activeCount":0}),
                            serde_json::json!({"key":"Fixture","label":"Fixture","upload":4050,"download":8100,"total":12_150,"connectionCount":connection_count,"activeCount":connection_count}),
                        ]
                    } else {
                        Vec::new()
                    };
                    let host_stats = if session.is_some() && connection_count > 0 {
                        vec![
                            serde_json::json!({"key":"api.openai.com","label":"api.openai.com","upload":420_000,"download":3_840_000,"total":4_260_000,"connectionCount":8,"activeCount":2}),
                            serde_json::json!({"key":"github.com","label":"github.com","upload":180_000,"download":1_240_000,"total":1_420_000,"connectionCount":3,"activeCount":0}),
                        ]
                    } else {
                        Vec::new()
                    };
                    let traffic_status = app.kernel_status.lock().unwrap().clone();
                    let lead_connection = if session.is_some() && connection_count > 0 {
                        Some(serde_json::json!({
                            "process": "Cursor",
                            "host": "api.openai.com",
                            "exitNode": "Node 000",
                            "countryCode": "US"
                        }))
                    } else {
                        None
                    };
                    serde_json::json!({"traffic":traffic_status.traffic, "history":traffic_status.history, "connections": {"sessionId":session, "connected":session.is_some(),
                        "updatedAt":now, "activeCount":connection_count, "leadConnection":lead_connection, "connections":connections, "recentClosed":recent_closed, "processStats":process_stats, "hostStats":host_stats, "uploadTotal":604_050, "downloadTotal":5_088_100, "memoryBytes":18_432_000}})
                }
                "set_tun_preferences" => match app.set_tun_preferences(serde_json::from_value(request["args"]["preferences"].clone()).unwrap()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "cloud_history" => match app.cloud_history(serde_json::from_value(request["args"]["provider"].clone()).unwrap()).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}), },
                "set_history_retention" => match app.set_history_retention(serde_json::from_value(request["args"]["provider"].clone()).unwrap(), request["args"]["keep"].as_u64().unwrap() as usize).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}), },
                "unprotect_cloud_version" => match app.unprotect_cloud_version(serde_json::from_value(request["args"]["provider"].clone()).unwrap(), request["args"]["revision"].as_str().unwrap().into()).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}), },
                "protect_cloud_version" => match app.protect_cloud_version(serde_json::from_value(request["args"]["provider"].clone()).unwrap(), request["args"]["revision"].as_str().unwrap().into()).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}), },
                "preview_cloud_version" => match app.preview_cloud_version(serde_json::from_value(request["args"]["provider"].clone()).unwrap(), request["args"]["revision"].as_str().unwrap().into()).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}), },
                "check_sync" => match app.check_sync(serde_json::from_value(request["args"]["provider"].clone()).unwrap()).await { Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}), },
                "set_allow_lan" => match app.set_allow_lan(request["args"]["allow"].as_bool().unwrap()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "set_lan_preferences" => match app.set_lan_preferences(
                    request["args"]["allowLan"].as_bool().unwrap_or(false),
                    serde_json::from_value(request["args"]["listenInterfaces"].clone()).unwrap_or_default(),
                    serde_json::from_value(request["args"]["allowedIps"].clone()).unwrap_or_default(),
                ).await {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "cleanup_stale_system_proxy" => match app.cleanup_stale_system_proxy().await {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "set_dns_preferences" => match app.set_dns_preferences(
                    serde_json::from_value(request["args"]["preferences"].clone()).unwrap(),
                ).await {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "test_dns" => match Box::pin(app.test_dns(
                    serde_json::from_value(request["args"]["preferences"].clone()).unwrap(),
                    request["args"]["domain"].as_str().map(str::to_owned),
                    serde_json::from_value(request["args"]["recordType"].clone()).unwrap_or_default(),
                )).await {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "configure_sync" => match app.configure_sync(serde_json::from_value(request["args"]["input"].clone()).unwrap()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "test_webdav" => match app.test_webdav(serde_json::from_value(request["args"]["input"].clone()).unwrap()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "preview_subscription" => match app.preview_subscription(request["args"]["subscriptionId"].as_str().unwrap().into()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "set_subscription_node_filter" => match app.set_subscription_node_filter(
                    request["args"]["subscriptionId"].as_str().unwrap().into(),
                    serde_json::from_value(request["args"]["filter"].clone()).unwrap(),
                ).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "apply_subscription_preview" => match app.apply_subscription_preview(request["args"]["token"].as_str().unwrap().into()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "discard_subscription_preview" => { app.discard_subscription_preview(request["args"]["token"].as_str().unwrap().into()).await; serde_json::Value::Null },
                "get_network_diagnostics" => match app.network_diagnostics().await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "helper_logs" => serde_json::json!(["— 连接与网络事件 —", "[2026-11-03T10:00:00+08:00] 连接测试 info", "— 系统代理内核 —", "time=\"2026-11-03T10:01:00+08:00\" level=error msg=\"DNS timeout\""]),
                "sync_now" => match app.sync_now(serde_json::from_value(request["args"]["provider"].clone()).unwrap(), None, None).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "fixture_subscription" => {
                    app.data.write().await.subscriptions.push(serde_json::from_value(serde_json::json!({
                        "id":"fixture-preview", "name":"Preview fixture", "url":null, "content":"proxies:\n - {name: Preview node, type: ss, server: example.com, port: 443, cipher: aes-128-gcm, password: test}\nrules:\n - DOMAIN,preview.example,DIRECT\n - UNSUPPORTED,remote,Proxy\n - MATCH,Proxy\n", "createdAt":chrono::Utc::now(), "nodeCount":0, "lastError":null, "enabled":false, "importRules":true
                    })).unwrap());
                    app.invalidate_catalogue(); serde_json::Value::Null
                },
                "fixture_report" => app.diagnostic_report().await,
                "get_sync_status" => serde_json::to_value(app.sync_status().await).unwrap(),
                "save_rule" => match app.save_rule(request["args"]["ruleId"].as_str().map(str::to_owned), serde_json::from_value(request["args"]["input"].clone()).unwrap()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":error.to_string()})
                },
                "move_rule" => match app.move_rule(
                    request["args"]["ruleId"].as_str().unwrap().into(),
                    request["args"]["targetRuleId"].as_str().map(str::to_owned),
                    request["args"]["toTop"].as_bool().unwrap_or(false),
                ).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":error.to_string()})
                },
                "test_rule_match" => match Box::pin(app.test_rule_match(serde_json::from_value(request["args"]["input"].clone()).unwrap())).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":error.to_string()})
                },
                "set_node_interface_override" => match Box::pin(app.set_node_interface_override(
                    request["args"]["nodeId"].as_str().unwrap_or_default().into(),
                    request["args"].get("interfaceName").and_then(serde_json::Value::as_str).map(str::to_owned),
                )).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")})
                },
                "set_rule_interface_override" => match Box::pin(app.set_rule_interface_override(
                    request["args"]["ruleId"].as_str().unwrap_or_default().into(),
                    request["args"].get("interfaceName").and_then(serde_json::Value::as_str).map(str::to_owned),
                )).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")})
                },
                "batch_update_rules" => match app.batch_update_rules(serde_json::from_value(request["args"]["input"].clone()).unwrap()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")})
                },
                "list_rule_presets" => serde_json::to_value(app.list_rule_presets().await).unwrap(),
                "apply_rule_preset" => match app.apply_rule_preset(
                    request["args"]["presetId"].as_str().unwrap().into(),
                    request["args"].get("target").and_then(|v| if v.is_null() { None } else { serde_json::from_value(v.clone()).ok() }),
                    request["args"].get("outboundInterface").and_then(serde_json::Value::as_str).map(str::to_owned),
                ).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")})
                },
                "set_routing_strategy_preferences" => match app.set_routing_strategy_preferences(serde_json::from_value(request["args"]["preferences"].clone()).unwrap()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")})
                },
                "get_launch_settings" => {
                    let data = app.data.read().await;
                    serde_json::json!({
                        "autostartEnabled": false,
                        "silentStart": data.silent_start,
                        "autoConnect": data.auto_connect,
                    })
                }
                "set_auto_connect" => match app.set_auto_connect(request["args"]["enabled"].as_bool().unwrap_or(false)).await {
                    Ok(()) => {
                        let data = app.data.read().await;
                        serde_json::json!({
                            "autostartEnabled": false,
                            "silentStart": data.silent_start,
                            "autoConnect": data.auto_connect,
                        })
                    }
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "set_system_proxy_bypass" => match app.set_system_proxy_bypass(serde_json::from_value(request["args"]["preferences"].clone()).unwrap()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "set_subscription_fetch_mode" => match app.set_subscription_fetch_mode(
                    request["args"]["subscriptionId"].as_str().unwrap().into(),
                    serde_json::from_value(request["args"]["mode"].clone()).unwrap(),
                ).await {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "get_geo_status" => serde_json::to_value(app.geo_status().await).unwrap(),
                "set_theme" => serde_json::to_value(
                    app.set_theme(
                        serde_json::from_value(request["args"]["theme"].clone()).unwrap(),
                    )
                    .await
                    .unwrap(),
                )
                .unwrap(),
                "disconnect" => serde_json::to_value(app.disconnect().await.unwrap()).unwrap(),
                "get_node_config" => match app.get_node_config(request["args"]["nodeId"].as_str().unwrap().into()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "save_node_config" => match app.save_node_config(request["args"]["nodeId"].as_str().map(str::to_owned), serde_yaml::to_value(&request["args"]["value"]).unwrap()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "use_node_exit" => match app.use_node_exit(request["args"]["nodeId"].as_str().unwrap().into()).await {
                    Ok(result) => serde_json::to_value(result).unwrap(), Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "fixture_chain_verified" => {
                    if app.scan.lock().await.running { app.cancel_scan().await.unwrap(); }
                    while app.scan.lock().await.running { tokio::time::sleep(std::time::Duration::from_millis(20)).await; }
                    let mut data = app.data.write().await;
                    let node = data.nodes.iter_mut().find(|node| node.id == request["args"]["nodeId"].as_str().unwrap()).unwrap();
                    node.geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.2","countryCode":"US","country":"US","source":"fixture","checkedAt":chrono::Utc::now()})).unwrap());
                    node.checked_at = Some(chrono::Utc::now());
                    node.probe_error = None;
                    app.invalidate_catalogue();
                    serde_json::Value::Null
                },
                "fixture_nodes" => {
                    let mut data = app.data.write().await;
                    data.nodes = config().nodes;
                    data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.1","countryCode":"US","country":"US","source":"fixture","checkedAt":chrono::Utc::now()})).unwrap());
                    if request["args"]["failed"].as_bool() == Some(true) {
                        data.nodes[0].geo.as_mut().unwrap().checked_at = chrono::Utc::now() - chrono::Duration::days(1);
                        data.nodes[0].latency_ms = Some(40); // legacy persisted latency
                        data.nodes[0].probe_error = Some("fixture background failure".into());
                        data.nodes[0].checked_at = Some(chrono::Utc::now());
                    }
                    let node = data.nodes[0].clone();
                    data.nodes = (0..request["args"]["count"].as_u64().unwrap_or(1)).map(|i| {
                        let mut node = node.clone(); node.id = format!("fixture-node-{i}"); node.name = format!("Node {i:03}"); node.proxy["name"] = serde_yaml::Value::String(node.name.clone()); node
                    }).collect();
                    if request["args"]["chain"].as_bool() == Some(true) {
                        // Connection attempts fail on loopback; no public proxy or DNS traffic.
                        for node in &mut data.nodes {
                            node.server = "127.0.0.1".into();
                            node.port = 9;
                            node.proxy["server"] = "127.0.0.1".into();
                            node.proxy["port"] = 9.into();
                        }
                        data.subscriptions.push(serde_json::from_value(serde_json::json!({
                            "id":"chain-source", "name":"链路测试订阅", "url":null, "content":"proxies: []", "createdAt":chrono::Utc::now(), "nodeCount":1, "enabled":true, "importRules":false
                        })).unwrap());
                        data.nodes[1].manual = false;
                        data.nodes[1].subscription_id = Some("chain-source".into());
                    }
                    data.selected_region = Some("US".into());
                    if request["args"]["resetChain"].as_bool() == Some(true) {
                        data.direct_only = true;
                        data.region_pins.clear();
                        data.subscriptions.retain(|source| source.id != "chain-source");
                    }
                    app.invalidate_catalogue();
                    serde_json::Value::Null
                }
                "set_default_exit_mode" => serde_json::to_value(
                    app.set_default_exit_mode(
                        serde_json::from_value(request["args"]["mode"].clone()).unwrap(),
                    )
                    .await
                    .unwrap(),
                )
                .unwrap(),
                "select_region" => serde_json::to_value(
                    app.select_region(
                        serde_json::from_value(request["args"]["input"].clone()).unwrap(),
                    )
                    .await
                    .unwrap(),
                )
                .unwrap(),
                "fixture_traffic" => {
                    let session = app.connection.lock().await.started_at.unwrap();
                    let count = request["args"]["count"].as_u64().unwrap_or(10).min(60);
                    let now = chrono::Utc::now();
                    let history = (0..count).map(|i| crate::models::KernelTraffic { session_id: session, updated_at: now - chrono::Duration::seconds((count - i) as i64), upload_bps: (i + 1) * 1024, download_bps: (i + 1) * 4096 }).collect::<Vec<_>>();
                    let mut status = app.kernel_status.lock().unwrap();
                    status.traffic = history.last().cloned(); status.history = history;
                    serde_json::Value::Null
                }
                "fixture_connection" => {
                    *app.kernel_status.lock().unwrap() = Default::default();
                    let mut connection = app.connection.lock().await;
                    connection.connected = request["args"]["connected"].as_bool().unwrap_or(false);
                    connection.starting = request["args"]["starting"].as_bool().unwrap_or(false);
                    connection_count = request["args"]["count"].as_u64().unwrap_or(0);
                    fixture_connections.store(connection_count, std::sync::atomic::Ordering::SeqCst); fixture_closed.lock().unwrap().clear();
                    *app.runtime_controller.lock().unwrap() = connection.connected.then(|| crate::mihomo_api::ControllerInfo { port: controller.port, secret: "fixture".into() });
                    connection.started_at = connection.connected.then(chrono::Utc::now);
                    connection.proxy_port = connection.connected.then(|| request["args"]["proxyPort"].as_u64().unwrap_or(7890) as u16);
                    connection.routing_warning =
                        request["args"]["warning"].as_str().map(str::to_owned);
                    connection.warning =
                        request["args"]["connectionWarning"].as_str().map(str::to_owned);
                    if connection.connected && connection_count > 0 {
                        let day = crate::telemetry_store::local_day_key(chrono::Local::now());
                        app.telemetry_store.record_traffic_delta(
                            &day,
                            "total",
                            "all",
                            "total",
                            604_050,
                            5_088_100,
                            0,
                        );
                        app.telemetry_store.record_traffic_delta(
                            &day,
                            "process",
                            "cursor",
                            "Cursor",
                            420_000,
                            3_600_000,
                            3,
                        );
                        app.telemetry_store.record_traffic_delta(
                            &day,
                            "host",
                            "api.openai.com",
                            "api.openai.com",
                            310_000,
                            2_400_000,
                            2,
                        );
                    }
                    serde_json::Value::Null
                }
                "set_maintenance_preferences" => serde_json::to_value(
                    app.set_maintenance_preferences(
                        serde_json::from_value(request["args"]["preferences"].clone()).unwrap(),
                    )
                    .await
                    .unwrap(),
                )
                .unwrap(),
                "get_rules" => serde_json::to_value(
                    app.rules(serde_json::from_value(request["args"]["query"].clone()).unwrap())
                        .await,
                )
                .unwrap(),
                "fixture_update_rules" => {
                    let prefix = request["args"]["prefix"].as_str().unwrap().to_owned();
                    app.transact_routing_data(|data| {
                        for (i, rule) in data.rules.iter_mut().enumerate() {
                            rule.value = format!("{prefix}-{i}.example");
                        }
                        Ok(())
                    })
                    .await
                    .unwrap();
                    serde_json::to_value(app.snapshot().await).unwrap()
                }
                "fixture_background_scan" => {
                    let mut scan = app.scan.lock().await;
                    scan.running = request["args"]["running"].as_bool().unwrap_or(false);
                    scan.background = request["args"]["background"].as_bool().unwrap_or(true);
                    scan.total = 12;
                    scan.done = if scan.running { 3 } else { 12 };
                    scan.message = Some(
                        if scan.running {
                            "正在核验线路"
                        } else {
                            "检测完成：成功 12 个，失败 0 个"
                        }
                        .into(),
                    );
                    serde_json::Value::Null
                }
                "test_node_delays" => {
                    let message = "测速完成".to_string();
                    serde_json::to_value(crate::models::ActionResult {
                        snapshot: app.snapshot().await,
                        message: Some(message),
                    })
                    .unwrap()
                }
                "export_node_share_link" => match app
                    .export_node_share_link(request["args"]["nodeId"].as_str().unwrap().into())
                    .await
                {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "get_lan_addresses" => {
                    serde_json::to_value(app.lan_addresses().await).unwrap()
                }
                "get_system_dns_info" => serde_json::to_value(crate::system_dns::discover()).unwrap(),
                "list_network_interfaces" => match app
                    .list_network_interfaces(request["args"]["refresh"].as_bool().unwrap_or(false))
                    .await
                {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "set_default_outbound_interface" => match app
                    .set_default_outbound_interface(
                        request["args"]["interfaceName"].as_str().map(str::to_string),
                    )
                    .await
                {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "delete_manual_node" => match app
                    .delete_manual_node(
                        request["args"]["nodeId"].as_str().unwrap_or_default().into(),
                    )
                    .await
                {
                    Ok(result) => serde_json::to_value(result).unwrap(),
                    Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                },
                "cancel_node_probe" => {
                    app.cancel_node_probe();
                    serde_json::Value::Null
                }
                "probe_active_exit_delay" => {
                    let (connected, direct_only, node) = {
                        let data = app.data.read().await;
                        let connected = app.connection.lock().await.connected;
                        (connected, data.direct_only, data.nodes.first().cloned())
                    };
                    if connected && !direct_only {
                        if let Some(ref node) = node {
                            app.sync_runtime_node_latencies(&[(&node.name, 58)]).await;
                        }
                    }
                    serde_json::to_value(crate::node_probe::ActiveExitDelayResult {
                        active_node: (connected && !direct_only).then(|| node.as_ref().map(|n| n.name.clone()).unwrap_or_else(|| "Node 000".into())),
                        country_code: (connected && !direct_only).then(|| node.as_ref().and_then(|n| n.geo.as_ref().map(|g| g.country_code.clone())).unwrap_or_else(|| "US".into())),
                        delay_ms: (connected && !direct_only).then_some(58),
                        checked_at: chrono::Utc::now(),
                        error: None,
                        consecutive_failures: 0,
                    })
                    .unwrap()
                }
                "probe_chain_latency" => {
                    let req: crate::node_probe::ChainProbeRequest =
                        serde_json::from_value(request["args"]["request"].clone()).unwrap();
                    let target_url = crate::node_probe::normalize_probe_url(
                        req.target_url.as_deref(),
                        "https://www.gstatic.com/generate_204",
                    )
                    .unwrap_or_else(|_| "https://www.gstatic.com/generate_204".into());
                    serde_json::to_value(crate::node_probe::ChainProbeResult {
                        entry_id: req.entry_id,
                        exit_id: req.exit_id,
                        entry_ms: Some(32),
                        hop_tcp_ms: Some(114),
                        hop_tcp_note: None,
                        chain_ms: Some(158),
                        target_url,
                        tested_at: chrono::Utc::now(),
                        error: None,
                    })
                    .unwrap()
                }
                "probe_chain_candidates" => {
                    let req: crate::node_probe::ChainCandidatesProbeRequest =
                        serde_json::from_value(request["args"]["request"].clone()).unwrap();
                    let results = req
                        .candidate_ids
                        .iter()
                        .enumerate()
                        .map(|(i, id)| crate::node_probe::ChainCandidateLatency {
                            node_id: id.clone(),
                            chain_ms: Some(118 + (i as u32) * 24),
                            error: None,
                        })
                        .collect();
                    serde_json::to_value(crate::node_probe::ChainCandidatesProbeResult {
                        fixed_slot: req.fixed_slot,
                        fixed_node_id: req.fixed_node_id,
                        target_url: "https://www.gstatic.com/generate_204".into(),
                        tested_at: chrono::Utc::now(),
                        results,
                    })
                    .unwrap()
                }
                "probe_target_routes" => {
                    let req: crate::node_probe::TargetRouteProbeRequest =
                        serde_json::from_value(request["args"]["request"].clone()).unwrap();
                    match crate::node_probe::normalize_probe_url(
                        Some(&req.target_url),
                        "https://www.gstatic.com/generate_204",
                    ) {
                        Ok(target_url) => {
                            let data = app.data.read().await;
                            let nodes: Vec<crate::node_probe::TargetNodeLatency> = data
                                .nodes
                                .iter()
                                .take(6)
                                .enumerate()
                                .map(|(i, n)| crate::node_probe::TargetNodeLatency {
                                    node_id: n.id.clone(),
                                    node_name: n.name.clone(),
                                    region_code: n.geo.as_ref().map(|g| g.country_code.clone()),
                                    delay_ms: Some(64 + (i as u32) * 18),
                                    error: None,
                                })
                                .collect();
                            let regions = crate::node_probe::aggregate_target_regions(&nodes);
                            serde_json::to_value(crate::node_probe::TargetRouteProbeResult {
                                target_url,
                                tested_at: chrono::Utc::now(),
                                direct_ms: Some(142),
                                direct_error: None,
                                regions,
                                nodes,
                            })
                            .unwrap()
                        }
                        Err(error) => serde_json::json!({"fixtureError":format!("{error:#}")}),
                    }
                }
                "test_node_speed" => {
                    let node_id = request["args"]["nodeId"].as_str().unwrap().to_string();
                    let node_name = app
                        .data
                        .read()
                        .await
                        .node(&node_id)
                        .map(|n| n.name.clone())
                        .unwrap_or_else(|| "Fixture Node".into());
                    let result = crate::node_probe::NodeSpeedResult {
                        node_id,
                        node_name,
                        download_mbps: Some(84.5),
                        bytes_read: 10_000_000,
                        elapsed_ms: 947,
                        tested_at: chrono::Utc::now(),
                        source: "Cloudflare 10 MB".into(),
                        cancelled: false,
                        error: None,
                    };
                    app.telemetry_store.record_speed(&result);
                    app.telemetry_store.record_sample(
                        &result.node_id,
                        crate::telemetry_store::SampleKind::Speed,
                        true,
                        None,
                        None,
                    );
                    app.invalidate_catalogue();
                    serde_json::to_value(result).unwrap()
                }
                "test_node_unlock" => {
                    let node_id = request["args"]["nodeId"].as_str().unwrap().to_string();
                    let node_name = app
                        .data
                        .read()
                        .await
                        .node(&node_id)
                        .map(|n| n.name.clone())
                        .unwrap_or_else(|| "Fixture Node".into());
                    let result = crate::node_probe::NodeUnlockResult {
                        node_id,
                        node_name,
                        checked_at: chrono::Utc::now(),
                        services: vec![
                            crate::node_probe::ServiceUnlockItem {
                                service: "chatgpt".into(),
                                label: "ChatGPT".into(),
                                status: crate::node_probe::ServiceUnlockStatus::Unlocked,
                                region: Some("US".into()),
                                detail: "可访问（区域 US）".into(),
                                latency_ms: Some(110),
                            },
                            crate::node_probe::ServiceUnlockItem {
                                service: "claude".into(),
                                label: "Claude".into(),
                                status: crate::node_probe::ServiceUnlockStatus::Unlocked,
                                region: Some("US".into()),
                                detail: "可访问（区域 US）".into(),
                                latency_ms: Some(125),
                            },
                            crate::node_probe::ServiceUnlockItem {
                                service: "gemini".into(),
                                label: "Gemini".into(),
                                status: crate::node_probe::ServiceUnlockStatus::Unlocked,
                                region: None,
                                detail: "可访问（HTTP 200）".into(),
                                latency_ms: Some(98),
                            },
                            crate::node_probe::ServiceUnlockItem {
                                service: "netflix".into(),
                                label: "Netflix".into(),
                                status: crate::node_probe::ServiceUnlockStatus::OriginalsOnly,
                                region: Some("US".into()),
                                detail: "仅解锁 Netflix 自制剧".into(),
                                latency_ms: Some(140),
                            },
                            crate::node_probe::ServiceUnlockItem {
                                service: "youtube".into(),
                                label: "YouTube".into(),
                                status: crate::node_probe::ServiceUnlockStatus::Unlocked,
                                region: Some("US".into()),
                                detail: "完整可用（区域 US）".into(),
                                latency_ms: Some(82),
                            },
                        ],
                    };
                    app.telemetry_store.record_unlock(&result);
                    app.invalidate_catalogue();
                    serde_json::to_value(result).unwrap()
                }
                "get_node_health_timeline" => {
                    let node_id = request["args"]["nodeId"].as_str().unwrap_or_default().to_string();
                    let hours = request["args"]["hours"].as_u64().unwrap_or(24) as u32;
                    let store = app.telemetry_store.clone();
                    let timeline = tokio::task::spawn_blocking(move || {
                        store.node_health_timeline(&node_id, hours)
                    })
                    .await
                    .unwrap()
                    .unwrap_or_default();
                    serde_json::to_value(timeline).unwrap()
                }
                "get_traffic_history" => {
                    let days = request["args"]["days"].as_u64().unwrap_or(7) as u32;
                    let store = app.telemetry_store.clone();
                    let report = tokio::task::spawn_blocking(move || store.traffic_history(days))
                        .await
                        .unwrap()
                        .unwrap();
                    serde_json::to_value(report).unwrap()
                }
                "get_telemetry_storage_stats" => {
                    let store = app.telemetry_store.clone();
                    let stats = tokio::task::spawn_blocking(move || store.storage_stats())
                        .await
                        .unwrap()
                        .unwrap();
                    serde_json::to_value(stats).unwrap()
                }
                "set_telemetry_retention_days" => {
                    let days = request["args"]["days"].as_u64().unwrap_or(90) as u16;
                    let store = app.telemetry_store.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        store.set_retention_days(days)?;
                        store.storage_stats()
                    })
                    .await
                    .unwrap();
                    match res {
                        Ok(stats) => serde_json::to_value(stats).unwrap(),
                        Err(error) => serde_json::json!({"fixtureError": format!("{error:#}")}),
                    }
                }
                "clear_telemetry_history" => {
                    let store = app.telemetry_store.clone();
                    let stats = tokio::task::spawn_blocking(move || {
                        store.clear_all()?;
                        store.storage_stats()
                    })
                    .await
                    .unwrap()
                    .unwrap();
                    app.invalidate_catalogue();
                    serde_json::to_value(stats).unwrap()
                }
                "set_log_demand" => {
                    app.set_log_demand(request["args"]["enabled"].as_bool().unwrap_or(false));
                    serde_json::Value::Null
                }
                "get_kernel_logs" => serde_json::to_value(app.kernel_logs()).unwrap(),
                "fixture_shutdown" => {
                    shutdown = true;
                    serde_json::Value::Null
                }
                other => panic!("unexpected browser command: {other}"),
            };
            serde_json::to_string(&value).unwrap()
        };
        let _ = socket.write_all(format!("HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
        if shutdown {
            break;
        }
    }
}
