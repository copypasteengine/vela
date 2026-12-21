use super::*;
use crate::{
    models::{ManagedNode, StoredState, SubscriptionSource},
    nodes,
};
use chrono::Utc;
use std::{
    collections::HashSet,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use crate::test_support::{HttpFixture, TestDir, http_response};
use std::sync::{Mutex, atomic::AtomicUsize};

fn source(url: String) -> SubscriptionSource {
    serde_json::from_value(serde_json::json!({"id":"source", "name":"fixture", "url":url, "createdAt":Utc::now(), "updatedAt":null, "nodeCount":0, "lastError":null, "importRules":true})).unwrap()
}
fn yaml(password: &str, rule: &str) -> String {
    format!(
        "proxies:\n  - {{name: Stable, type: ss, server: stable.vendor.example, port: 443, cipher: aes-128-gcm, password: {password}}}\nrules:\n  - DOMAIN,{rule},DIRECT\n  - GEOIP,CN,DIRECT\n"
    )
}
#[tokio::test]
async fn per_source_auto_update_persists_skips_background_and_keeps_manual_refresh() {
    let hits = Arc::new(AtomicUsize::new(0));
    let calls = hits.clone();
    let server = HttpFixture::new(move |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        http_response("200 OK", "", yaml("secret", "example.test").as_bytes())
    }).await;
    let dir = TestDir::new();
    let mut state = crate::test_support::config();
    let source = source(server.url());
    assert!(source.auto_update, "legacy subscriptions retain scheduled updates");
    assert!(subscription_due(&source, &state.maintenance, Utc::now()));
    state.subscriptions.push(source.clone());
    let app = crate::test_support::app(dir.path(), state);
    let result = app.set_subscription_auto_update(source.id.clone(), false).await.unwrap();
    assert!(!result.snapshot.subscriptions[0].auto_update);
    assert!(app.data.read().await.subscriptions[0].enabled);
    let stored: StoredState = serde_json::from_slice(&std::fs::read(dir.path().join("state.json")).unwrap()).unwrap();
    assert!(!stored.subscriptions[0].auto_update);
    assert!(!subscription_due(&stored.subscriptions[0], &stored.maintenance, Utc::now()));
    assert!(app.refresh_subscription_impl(source.id.clone(), true).await.is_err());
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    let preview = app.preview_subscription(source.id.clone()).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 1, "manual refresh still downloads");
    app.discard_subscription_preview(preview.token).await;
    app.set_subscription_auto_update(source.id.clone(), true).await.unwrap();
    let data = app.data.read().await;
    assert!(subscription_due(&data.subscriptions[0], &data.maintenance, Utc::now()));
    drop(data);
    assert!(app.set_subscription_auto_update("missing".into(), false).await.is_err());
}

#[tokio::test]
async fn inline_subscription_cannot_enable_auto_update() {
    let dir = TestDir::new();
    let mut state = crate::test_support::config();
    let mut source = source("https://example.test".into());
    source.url = None;
    source.content = Some(yaml("secret", "example.test"));
    state.subscriptions.push(source.clone());
    let app = crate::test_support::app(dir.path(), state);
    assert!(app.set_subscription_auto_update(source.id.clone(), true).await.is_err());
    assert!(!subscription_due(&source, &app.data.read().await.maintenance, Utc::now()));
}
#[tokio::test]
async fn http_error_document_preserves_subscription_nodes_pins_and_rules() {
    let server = HttpFixture::new(|_| {
        http_response("200 OK", "Content-Type: application/json\r\n", br#"{"error":"subscription expired"}"#)
    }).await;
    let dir = TestDir::new();
    let mut state = crate::test_support::config();
    state.maintenance.verification_enabled = false;
    let source = source(server.url());
    // Keep an independent manual node: the all-empty core validator must
    // not be the only thing that protects an existing source from errors.
    let mut node = state.nodes[0].clone();
    node.id = "subscribed-node".into();
    node.name = "Feed node".into();
    node.proxy["name"] = node.name.clone().into();
    node.subscription_id = Some(source.id.clone());
    node.manual = false;
    state.nodes.push(node.clone());
    state.subscriptions.push(source.clone());
    state.region_pins.insert("US".into(), node.id.clone());
    state.rules.push(serde_json::from_value(serde_json::json!({
        "id":"local-rule", "matchType":"domain", "value":"local.example", "enabled":true,
        "target":{"kind":"node","value":node.id}
    })).unwrap());
    state.rules.push(serde_json::from_value(serde_json::json!({
        "id":"source-rule", "matchType":"domain", "value":"feed.example", "enabled":true,
        "subscriptionId":source.id, "target":{"kind":"direct"}
    })).unwrap());
    let before = serde_json::to_value(&state).unwrap();
    let app = crate::test_support::app(dir.path(), state);
    let error = app.refresh_source(&source, true).await.unwrap_err();
    assert!(error.to_string().contains("原有订阅已保留"), "{error:#}");
    assert_eq!(serde_json::to_value(&*app.data.read().await).unwrap(), before);
}

#[test]
fn scheduling_bounds_retries_and_distinguishes_ip_checks_from_country_cache() {
    let now = Utc::now();
    let mut s = source("https://example.test".into());
    let prefs = MaintenancePreferences::default();
    assert!(subscription_due(&s, &prefs, now));
    s.refresh.checked_at = Some(now - chrono::Duration::hours(5));
    assert!(!subscription_due(&s, &prefs, now));
    s.refresh.failures = 2;
    s.refresh.checked_at = Some(now - chrono::Duration::minutes(29));
    assert!(!subscription_due(&s, &prefs, now));
    assert!(subscription_due(
        &s,
        &prefs,
        now + chrono::Duration::minutes(2)
    ));
    s.enabled = false;
    assert!(!subscription_due(&s, &prefs, now));
    let mut node = crate::test_support::config().nodes.remove(0);
    node.checked_at = Some(now);
    assert!(!verification_due(&node, 60, now));
    assert!(verification_due(
        &node,
        60,
        now + chrono::Duration::hours(1)
    ));
    node.probe_error = Some("offline".into());
    assert!(!verification_due(
        &node,
        60,
        now + chrono::Duration::minutes(14)
    ));
    assert!(verification_due(
        &node,
        60,
        now + chrono::Duration::minutes(15)
    ));
}

#[tokio::test]
#[ignore = "requires the prepared Mihomo core and local HTTP server"]
async fn real_http_refresh_reuses_304_but_invalidates_same_endpoint_credentials_and_preserves_rules()
 {
    let count = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (calls, headers) = (count.clone(), requests.clone());
    let server = HttpFixture::new(move |request| {
        headers.lock().unwrap().push(request);
        match calls.fetch_add(1, Ordering::SeqCst) {
            0 => http_response(
                "200 OK",
                "ETag: \"v1\"\r\n",
                yaml("old", "old.example").as_bytes(),
            ),
            1 => http_response(
                "304 Not Modified",
                "subscription-userinfo: upload=3; download=7; total=100\r\n",
                b"",
            ),
            _ => http_response(
                "200 OK",
                "ETag: \"v2\"\r\n",
                yaml("new", "old.example").as_bytes(),
            ),
        }
    })
    .await;
    let dir = TestDir::new();
    let mut state = StoredState::default();
    state.subscriptions.push(source(server.url()));
    let app = crate::test_support::app(dir.path(), state);
    let get_source = || async { app.data.read().await.subscriptions[0].clone() };
    app.refresh_source(&get_source().await, true).await.unwrap();
    let node_id = app.data.read().await.nodes[0].id.clone();
    {
        let mut data = app.data.write().await;
        data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.1", "countryCode":"US", "country":"US", "source":"fixture", "checkedAt":Utc::now()})).unwrap());
        data.nodes[0].checked_at = Some(Utc::now());
        data.rules[0].enabled = false;
    }
    let before = app.data.read().await.clone();
    let note = app.refresh_source(&get_source().await, true).await.unwrap();
    assert_eq!(note, "订阅内容未变化");
    let after = app.data.read().await.clone();
    assert_eq!(
        before.nodes[0].geo.as_ref().unwrap().ip,
        after.nodes[0].geo.as_ref().unwrap().ip
    );
    assert_eq!(
        crate::backup::config_hash(&before, dir.path()),
        crate::backup::config_hash(&after, dir.path())
    );
    assert_eq!(
        after.subscriptions[0]
            .usage
            .as_ref()
            .unwrap()
            .download_bytes,
        7
    );
    assert!(
        requests.lock().unwrap()[1]
            .to_ascii_lowercase()
            .contains("if-none-match: \"v1\"")
    );
    app.refresh_source(&get_source().await, true).await.unwrap();
    let after = app.data.read().await;
    assert_eq!(after.nodes[0].id, node_id);
    assert_eq!(after.nodes[0].proxy["password"].as_str(), Some("new"));
    assert!(after.nodes[0].geo.is_none() && after.nodes[0].checked_at.is_none());
    assert!(!after.rules[0].enabled);
    assert_eq!(after.rules.len(), 2);
}

#[tokio::test]
async fn subscription_preview_expiry_releases_state_and_cancels_replaced_timers() {
    let dir = TestDir::new();
    let app = crate::test_support::app(dir.path(), StoredState::default());
    let pending = |token: &str| PendingSubscription::new(
        SubscriptionPreview {
            capacity: None, token: token.into(), source_name: "expiry".into(),
            added: vec![], removed: vec![], changed: vec![], filtered: vec![],
            rules_before: 0, rules_after: 0, rule_note: None, note: String::new(),
            sources: vec![],
        },
        vec![0; 1024], StoredState::default(), source("https://example.com/".into()),
    );
    let timer = || async {
        app.pending_subscription.lock().await.as_ref().unwrap().expiry_task.as_ref().unwrap().clone()
    };
    app.store_subscription_preview(pending("old")).await;
    let old_timer = timer().await;
    app.store_subscription_preview(pending("new")).await;
    tokio::time::timeout(Duration::from_secs(1), async {
        while !old_timer.is_finished() { tokio::task::yield_now().await; }
    }).await.unwrap();
    app.discard_subscription_preview("old".into()).await;
    assert_eq!(app.pending_subscription.lock().await.as_ref().unwrap().view.token, "new");
    let new_timer = timer().await;
    app.discard_subscription_preview("new".into()).await;
    tokio::time::timeout(Duration::from_secs(1), async {
        while !new_timer.is_finished() { tokio::task::yield_now().await; }
    }).await.unwrap();
    assert!(app.pending_subscription.lock().await.is_none());

    let mut expired = pending("expired");
    expired.created -= SUBSCRIPTION_PREVIEW_TTL;
    app.store_subscription_preview(expired).await;
    tokio::time::timeout(Duration::from_secs(1), async {
        while app.pending_subscription.lock().await.is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.unwrap();

    app.store_subscription_preview(pending("shutdown")).await;
    let last_timer = timer().await;
    let weak = Arc::downgrade(&app);
    drop(app);
    assert!(weak.upgrade().is_none(), "expiry must not retain the application");
    tokio::time::timeout(Duration::from_secs(1), async {
        while !last_timer.is_finished() { tokio::task::yield_now().await; }
    }).await.unwrap();
}

#[tokio::test]
async fn subscription_preview_is_immutable_and_rejects_stale_configuration() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let server = HttpFixture::new(move |_| {
        let version = count.fetch_add(1, Ordering::SeqCst);
        http_response("200 OK", "", yaml(&format!("password-{version}"), "preview.example").as_bytes())
    }).await;
    let dir = TestDir::new(); let mut state = StoredState::default(); state.direct_only = true;
    let mut subscription = source(server.url()); subscription.enabled = false;
    state.subscriptions.push(subscription);
    let app = crate::test_support::app(dir.path(), state);
    let preview = app.preview_subscription("source".into()).await.unwrap();
    assert_eq!(preview.added, ["Stable"]); assert_eq!(preview.rules_after, 2);
    assert!(app.data.read().await.nodes.is_empty());
    app.apply_subscription_preview(preview.token.clone()).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1, "confirmation must not download a different candidate");
    assert_eq!(app.data.read().await.nodes[0].proxy["password"].as_str(), Some("password-0"));
    assert!(app.apply_subscription_preview(preview.token).await.is_err());
    let preview = app.preview_subscription("source".into()).await.unwrap();
    assert_eq!(preview.changed, ["Stable"]);
    app.data.write().await.rules[0].enabled = false;
    assert!(app.apply_subscription_preview(preview.token.clone()).await.unwrap_err().to_string().contains("配置在预览后已变化"));
    assert_eq!(app.data.read().await.nodes[0].proxy["password"].as_str(), Some("password-0"));
    app.discard_subscription_preview(preview.token).await;
    assert!(app.pending_subscription.lock().await.is_none());
    let preview = app.preview_subscription("source".into()).await.unwrap();
    app.pending_subscription.lock().await.as_mut().unwrap().created -= Duration::from_secs(301);
    assert!(app.apply_subscription_preview(preview.token).await.unwrap_err().to_string().contains("过期"));
}

#[tokio::test]
async fn refresh_does_not_restore_a_source_deleted_during_download() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let url = format!(
        "http://127.0.0.1:{}/sub",
        listener.local_addr().unwrap().port()
    );
    let (received, wait_received) = tokio::sync::oneshot::channel();
    let (release, wait_release) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            header.push(socket.read_u8().await.unwrap());
        }
        received.send(()).unwrap();
        wait_release.await.unwrap();
        socket
            .write_all(&http_response(
                "200 OK",
                "",
                yaml("old", "old.example").as_bytes(),
            ))
            .await
            .unwrap();
    });
    let dir = TestDir::new();
    let mut data = StoredState::default();
    let original = source(url);
    data.subscriptions.push(original.clone());
    let app = crate::test_support::app(dir.path(), data);
    let refreshing = app.clone();
    let task = tokio::spawn(async move { refreshing.refresh_source(&original, false).await });
    tokio::time::timeout(Duration::from_secs(5), wait_received)
        .await
        .unwrap()
        .unwrap();
    app.delete_subscription("source".into()).await.unwrap();
    release.send(()).unwrap();
    assert!(
        task.await
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("订阅已删除")
    );
    server.await.unwrap();
    let data = app.data.read().await;
    assert!(data.subscriptions.is_empty() && data.nodes.is_empty() && data.rules.is_empty());
    assert!(
        crate::storage::load_state(dir.path())
            .await
            .unwrap()
            .subscriptions
            .is_empty()
    );
}

#[tokio::test]
#[ignore = "requires the prepared Mihomo core and local probe ports"]
async fn user_region_selection_preempts_background_scan_and_preserves_unfinished_queue() {
    let dir = TestDir::new();
    let mut data = crate::test_support::config();
    data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.1","countryCode":"US","country":"US","source":"fixture","checkedAt":Utc::now()})).unwrap());
    let id = data.nodes[0].id.clone();
    let app = crate::test_support::app(dir.path(), data);
    assert!(
        app.start_scan_mode(Some(vec![id.clone()]), true)
            .await
            .unwrap()
    );
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        app.select_region(crate::models::SelectRegionInput { code: "US".into() }),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!result.snapshot.scan.running);
    assert_eq!(result.snapshot.selected_region.as_deref(), Some("US"));
    assert!(
        app.verification_queue.lock().await.contains(&id),
        "cancelled background work must resume later"
    );
    assert!(
        app.data.read().await.nodes[0].probe_error.is_none(),
        "user interruption must not mark a node failed"
    );
}

#[tokio::test]
async fn background_scan_defers_live_tun_without_disconnect_and_keeps_queue() {
    let dir = TestDir::new();
    let mut data = crate::test_support::config();
    data.connection_mode = crate::models::ConnectionMode::Tun;
    let id = data.nodes[0].id.clone();
    let app = crate::test_support::app(dir.path(), data);
    app.connection.lock().await.connected = true;
    app.verification_queue.lock().await.push_back(id.clone());
    assert_eq!(app.start_queued_verification().await.unwrap(), 0);
    assert!(app.connection.lock().await.connected);
    assert!(!app.scan.lock().await.running);
    assert_eq!(app.verification_queue.lock().await.front(), Some(&id));
}

#[tokio::test]
async fn active_checks_obey_preferences_and_do_not_requeue_inflight_work() {
    let now = Utc::now();
    let mut data = crate::test_support::config();
    data.nodes[0].name = "Used".into();
    data.nodes[0].checked_at = Some(now - chrono::Duration::minutes(2));
    let mut idle = data.nodes[0].clone();
    idle.id = "idle".into();
    idle.name = "Idle".into();
    idle.checked_at = Some(now - chrono::Duration::hours(2));
    data.nodes.push(idle);
    let proxies = serde_json::from_value(serde_json::json!({"proxies":{
        "PIN-CURRENT":{"now":"Used"}, "REGION-JP":{"now":"Idle"},
        "Used":{"type":"Http"}, "Idle":{"type":"Http"}
    }}))
    .unwrap();
    assert!(active_verification_targets(&data, &proxies, &HashSet::new(), now).is_empty());
    data.nodes[0].checked_at = Some(now - chrono::Duration::hours(2));
    assert_eq!(
        active_verification_targets(&data, &proxies, &HashSet::new(), now),
        vec![data.nodes[0].id.clone()]
    );
    assert_eq!(
        active_verification_targets(&data, &proxies, &HashSet::from(["Idle".into()]), now)
            .len(),
        2
    );
    data.maintenance.verification_enabled = false;
    assert!(
        active_verification_targets(&data, &proxies, &HashSet::from(["Idle".into()]), now)
            .is_empty()
    );
    data.maintenance.verification_enabled = true;
    let dir = TestDir::new();
    let app = crate::test_support::app(dir.path(), data);
    app.scan.lock().await.running = true;
    app.schedule_active_verification(&proxies).await;
    assert!(app.verification_queue.lock().await.is_empty());
    app.scan.lock().await.running = false;
    app.cancel_scan().await.unwrap();
    app.verification_queue.lock().await.push_back("idle".into());
    assert_eq!(app.start_queued_verification().await.unwrap(), 0);
    assert_eq!(app.verification_queue.lock().await.len(), 1);
}

#[tokio::test]
async fn disconnect_cancels_live_scans_without_automatic_reconnect() {
    for background in [false, true] {
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), crate::test_support::config());
        {
            let mut scan = app.scan.lock().await;
            scan.running = true;
            scan.background = background;
        }
        app.scan_resume_connection.store(true, Ordering::SeqCst);
        let worker = app.clone();
        let finish = tokio::spawn(async move {
            while !worker.scan_cancel.load(Ordering::SeqCst) {
                tokio::task::yield_now().await;
            }
            assert!(!worker.scan_resume_connection.load(Ordering::SeqCst));
            let _config = worker.config_apply.lock().await;
            worker.scan.lock().await.running = false;
        });
        tokio::time::timeout(Duration::from_secs(2), app.disconnect())
            .await
            .unwrap()
            .unwrap();
        finish.await.unwrap();
        assert!(!app.connection.lock().await.connected);
        assert!(app.data.read().await.nodes[0].probe_error.is_none());
    }
}

#[tokio::test]
#[ignore = "requires the prepared Mihomo core and local proxy sockets"]
async fn real_mihomo_quarantine_uses_same_country_then_rejects_instead_of_crossing_regions() {
    use crate::core::{ProbeCore, ProbePorts, ProbeRoute};
    let dir = TestDir::new();
    let mut fixtures = Vec::new();
    let foreign_calls = Arc::new(AtomicUsize::new(0));
    let mut data = StoredState::default();
    for (i, country) in ["US", "US", "JP"].into_iter().enumerate() {
        let count = foreign_calls.clone();
        let fixture = HttpFixture::new(move |request| {
            if i == 0 && request.lines().next().unwrap().contains("/stream") {
                return b"HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: keep-alive\r\n\r\nstream-start".to_vec();
            }
            if i == 2 {
                count.fetch_add(1, Ordering::SeqCst);
            }
            http_response("200 OK", "", format!("exit-{country}-{i}").as_bytes())
        })
        .await;
        let proxy = serde_yaml::from_str(&format!(
            "name: Node-{i}\ntype: http\nserver: 127.0.0.1\nport: {}\n",
            fixture.port
        ))
        .unwrap();
        let mut node = nodes::build_manual_node(
            crate::manual::parsed_from_config(proxy).unwrap(),
            &data.nodes,
            None,
        );
        node.geo = Some(serde_json::from_value(serde_json::json!({"ip":format!("203.0.113.{}",i+1),"countryCode":country,"country":country,"source":"fixture","checkedAt":Utc::now()})).unwrap());
        node.checked_at = Some(Utc::now());
        node.latency_ms = Some(if i == 2 { 1 } else { 10 + i as u32 });
        data.nodes.push(node);
        fixtures.push(fixture);
    }
    data.selected_region = Some("US".into());
    data.fallback = crate::models::DefaultFallback::Proxy;
    let app = crate::test_support::app(dir.path(), data.clone());
    let ports = ProbePorts::allocate().unwrap();
    let exit_port = crate::core::allocate_local_port(ports.proxy_port).unwrap();
    let controller = crate::mihomo_api::ControllerInfo {
        port: ports.controller_port,
        secret: ports.secret.clone(),
    };
    let mut config = crate::config::build_runtime_config_with_controller(
        &data,
        ports.proxy_port,
        false,
        controller.port,
        &controller.secret,
        exit_port,
        &app.runtime_dir,
    )
    .unwrap();
    let routes = ProbeRoute::allocate(
        &controller,
        &[ports.proxy_port, controller.port, exit_port],
        4,
    )
    .unwrap();
    config.yaml = ProbeRoute::attach(&config.yaml, &routes).unwrap();
    let core = ProbeCore::start(
        &app.core_path().unwrap(),
        &app.runtime_dir,
        &config.yaml,
        ports,
    )
    .await
    .unwrap();
    app.runtime_proxy_port
        .store(core.proxy_port, Ordering::SeqCst);
    app.runtime_exit_probe_port
        .store(exit_port, Ordering::SeqCst);
    *app.runtime_controller.lock().unwrap() = Some(controller.clone());
    *app.runtime_probe_routes.lock().unwrap() = routes.clone();
    {
        let mut c = app.connection.lock().await;
        c.connected = true;
        c.proxy_port = Some(core.proxy_port);
    }
    let client = core.proxied_client().unwrap();
    assert_eq!(
        client
            .get("http://marker.example/")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "exit-US-0"
    );
    let mut stream = client
        .get("http://marker.example/stream")
        .send()
        .await
        .unwrap();
    assert_eq!(
        stream.chunk().await.unwrap().unwrap().as_ref(),
        b"stream-start"
    );
    // An IP rotation within the verified country must not close an active stream.
    let mut rotated = data.nodes[0].geo.clone().unwrap();
    rotated.ip = "198.51.100.42".into();
    app.apply_probe_result(
        &data.nodes[0],
        crate::geo::ProbeResult {
            geo: Some(rotated),
            latency_ms: Some(12),
            error: None,
        },
        true,
    )
    .await;
    assert!(
        tokio::time::timeout(Duration::from_millis(100), stream.chunk())
            .await
            .is_err()
    );
    assert!(app.connection.lock().await.routing_warning.is_none());
    assert_eq!(
        app.data.read().await.nodes[0].geo.as_ref().unwrap().ip,
        "198.51.100.42"
    );
    // Keep distinct private lanes selected across the following quarantine reload.
    for (i, route) in routes.iter().enumerate() {
        route.select_global(&data.nodes[i % 2].name).await.unwrap();
    }
    app.quarantine_node(&data.nodes[0].id, "fixture changed exit")
        .await;
    let ended = tokio::time::timeout(Duration::from_secs(2), stream.chunk())
        .await
        .expect("quarantine must close the already-established stream");
    assert!(ended.is_err() || ended.unwrap().is_none());
    let connection = app.connection.lock().await.clone();
    assert!(connection.connected, "{:?}", connection.error);
    assert_eq!(
        client
            .get("http://marker.example/")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "exit-US-1"
    );
    for (i, route) in routes.iter().enumerate() {
        let marker = route
            .proxied_client()
            .unwrap()
            .get("http://marker.example/")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(
            marker,
            format!("exit-US-{}", i % 2),
            "reload changed probe lane {i}"
        );
    }
    // Probe infrastructure failure preserves the known healthy serving route.
    app.runtime_probe_routes.lock().unwrap().clear();
    let core_path = app.core_path().unwrap();
    app.core.write().unwrap().path = Some(dir.path().join("missing-probe-binary"));
    let checked_before = app.data.read().await.nodes[1].checked_at;
    app.verification_queue
        .lock()
        .await
        .push_back(data.nodes[1].id.clone());
    assert!(app.start_queued_verification().await.unwrap() > 0);
    tokio::time::timeout(Duration::from_secs(10), async {
        while app.scan.lock().await.running {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let failed = app.data.read().await.nodes[1].clone();
    assert!(failed.probe_error.is_none());
    assert_eq!(failed.checked_at, checked_before);
    assert!(
        app.verification_queue
            .lock()
            .await
            .contains(&data.nodes[1].id)
    );
    assert_eq!(
        app.start_queued_verification().await.unwrap(),
        0,
        "setup failure must back off"
    );
    assert!(app.connection.lock().await.routing_warning.is_none());
    assert_eq!(
        client
            .get("http://marker.example/")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "exit-US-1"
    );
    app.core.write().unwrap().path = Some(core_path);
    // An actual failed node probe still blocks when the final US route is gone.
    app.apply_probe_result(
        &failed,
        crate::geo::ProbeResult {
            geo: None,
            latency_ms: None,
            error: Some("fixture unreachable".into()),
        },
        true,
    )
    .await;
    assert!(app.connection.lock().await.connected);
    assert!(
        app.connection
            .lock()
            .await
            .routing_warning
            .as_deref()
            .unwrap()
            .contains("US")
    );
    let result = client.get("http://marker.example/").send().await;
    assert!(result.is_err() || !result.unwrap().status().is_success());
    assert_eq!(
        foreign_calls.load(Ordering::SeqCst),
        0,
        "a faster JP node must never replace a US exit"
    );
    let proxies =
        crate::mihomo_api::proxies(&crate::mihomo_api::client().unwrap(), &controller)
            .await
            .unwrap();
    assert_eq!(proxies.group_exit("PIN-CURRENT").unwrap().node, "REJECT");
    // Fixed-node routing also blocks instead of silently becoming automatic.
    let mut pinned = data.clone();
    pinned.block_unavailable_regions = true;
    pinned
        .region_pins
        .insert("US".into(), pinned.nodes[0].id.clone());
    pinned.nodes[0].probe_error = Some("unverified".into());
    let yaml = crate::config::build_runtime_config_with_controller(
        &pinned,
        core.proxy_port,
        false,
        controller.port,
        &controller.secret,
        exit_port,
        &app.runtime_dir,
    )
    .unwrap()
    .yaml;
    let yaml: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
    assert_eq!(
        yaml["proxy-groups"][0]["proxies"][0].as_str(),
        Some("REJECT")
    );
    // Recovery reinstates actual routing and clears only the resolved warning.
    app.apply_probe_result(
        &failed,
        crate::geo::ProbeResult {
            geo: failed.geo.clone(),
            latency_ms: Some(11),
            error: None,
        },
        true,
    )
    .await;
    app.reload_runtime_config().await.unwrap();
    app.refresh_routing_warning().await;
    assert!(app.connection.lock().await.routing_warning.is_none());
    assert_eq!(
        client
            .get("http://marker.example/")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "exit-US-1"
    );
    // Another eligible US candidate does not override the user's fixed-node intent.
    app.data
        .write()
        .await
        .region_pins
        .insert("US".into(), data.nodes[0].id.clone());
    app.refresh_routing_warning().await;
    assert!(app.connection.lock().await.routing_warning.is_some());
    app.data.write().await.direct_only = true;
    app.refresh_routing_warning().await;
    assert!(app.connection.lock().await.routing_warning.is_none());
    core.stop().await;
}

#[tokio::test]
#[ignore = "requires the prepared Mihomo core and local proxy sockets"]
async fn real_mihomo_failed_dials_trigger_same_region_failover() {
    failed_dial_failover(false).await;
}

#[tokio::test]
#[ignore = "requires the prepared Mihomo core and local proxy sockets"]
async fn auto_country_change_keeps_default_stream_but_closes_region_stream() {
    use crate::core::{ProbeCore, ProbePorts};
    use crate::models::{DefaultExitMode, DefaultFallback, MatchType, RouteRule, RuleTarget};
    let fixture = HttpFixture::new(|request| {
        if request.lines().next().unwrap().contains("/stream") {
            b"HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: keep-alive\r\n\r\nstream-start".to_vec()
        } else { http_response("200 OK", "", b"available-exit") }
    }).await;
    let mut data = StoredState::default();
    let proxy = serde_yaml::from_str(&format!(
        "name: Rotating\ntype: http\nserver: 127.0.0.1\nport: {}\n",
        fixture.port
    ))
    .unwrap();
    let mut node =
        nodes::build_manual_node(crate::manual::parsed_from_config(proxy).unwrap(), &[], None);
    node.geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.1","countryCode":"US","country":"US","source":"fixture","checkedAt":Utc::now()})).unwrap());
    data.nodes.push(node.clone());
    data.default_exit_mode = DefaultExitMode::Auto;
    data.fallback = DefaultFallback::Proxy;
    data.rules.push(RouteRule {
        no_resolve: None,
        id: "us-rule".into(),
        match_type: MatchType::Domain,
        value: "region.example".into(),
        target: RuleTarget::region("US"),
        outbound_interface: None,
        enabled: true,
        subscription_id: None,
    });
    let dir = TestDir::new();
    let app = crate::test_support::app(dir.path(), data.clone());
    let ports = ProbePorts::allocate().unwrap();
    let exit_port = crate::core::allocate_local_port(ports.proxy_port).unwrap();
    let controller = crate::mihomo_api::ControllerInfo {
        port: ports.controller_port,
        secret: ports.secret.clone(),
    };
    let config = crate::config::build_runtime_config_with_controller(
        &data,
        ports.proxy_port,
        false,
        controller.port,
        &controller.secret,
        exit_port,
        &app.runtime_dir,
    )
    .unwrap();
    let core = ProbeCore::start(
        &app.core_path().unwrap(),
        &app.runtime_dir,
        &config.yaml,
        ports,
    )
    .await
    .unwrap();
    app.runtime_proxy_port
        .store(core.proxy_port, Ordering::SeqCst);
    app.runtime_exit_probe_port
        .store(exit_port, Ordering::SeqCst);
    *app.runtime_controller.lock().unwrap() = Some(controller);
    {
        let mut c = app.connection.lock().await;
        c.connected = true;
        c.proxy_port = Some(core.proxy_port);
    }
    let client = core.proxied_client().unwrap();
    let mut unrestricted = client
        .get("http://default.example/stream")
        .send()
        .await
        .unwrap();
    let mut restricted = client
        .get("http://region.example/stream")
        .send()
        .await
        .unwrap();
    assert_eq!(
        unrestricted.chunk().await.unwrap().unwrap().as_ref(),
        b"stream-start"
    );
    assert_eq!(
        restricted.chunk().await.unwrap().unwrap().as_ref(),
        b"stream-start"
    );
    let mut changed = node.geo.clone().unwrap();
    changed.country_code = "JP".into();
    app.apply_probe_result(
        &node,
        crate::geo::ProbeResult {
            geo: Some(changed),
            latency_ms: Some(10),
            error: None,
        },
        true,
    )
    .await;
    app.reload_runtime_config().await.unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(2), restricted.chunk())
        .await
        .expect("country-constrained stream must close");
    assert!(ended.is_err() || ended.unwrap().is_none());
    assert!(
        tokio::time::timeout(Duration::from_millis(200), unrestricted.chunk())
            .await
            .is_err(),
        "unrestricted traffic must survive geography changes"
    );
    assert!(app.connection.lock().await.connected);
    assert_eq!(
        client
            .get("http://default.example/")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "available-exit"
    );
    let blocked = client.get("http://region.example/").send().await;
    assert!(
        blocked.is_err() || !blocked.unwrap().status().is_success(),
        "US rule must not use the now-JP exit"
    );
    core.stop().await;
}

#[tokio::test]
#[ignore = "requires the prepared Mihomo core and local proxy sockets"]
async fn real_mihomo_auto_default_can_fail_over_across_countries() {
    failed_dial_failover(true).await;
}

async fn failed_dial_failover(auto: bool) {
    use crate::core::{ProbeCore, ProbePorts};
    let first = HttpFixture::new(|_| http_response("200 OK", "", b"first-US")).await;
    let second = HttpFixture::new(|_| http_response("200 OK", "", b"second-exit")).await;
    let dir = TestDir::new();
    let mut data = StoredState::default();
    for (name, port) in [("First", first.port), ("Second", second.port)] {
        let proxy = serde_yaml::from_str(&format!(
            "name: {name}\ntype: http\nserver: 127.0.0.1\nport: {port}\n"
        ))
        .unwrap();
        let mut node = nodes::build_manual_node(
            crate::manual::parsed_from_config(proxy).unwrap(),
            &data.nodes,
            None,
        );
        node.geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.1","countryCode":"US","country":"US","source":"fixture","checkedAt":Utc::now()})).unwrap());
        data.nodes.push(node);
    }
    if auto {
        data.default_exit_mode = crate::models::DefaultExitMode::Auto;
        data.nodes[1].geo.as_mut().unwrap().country_code = "JP".into();
    }
    data.selected_region = Some("US".into());
    data.fallback = crate::models::DefaultFallback::Proxy;
    let ports = ProbePorts::allocate().unwrap();
    let exit_port = crate::core::allocate_local_port(ports.proxy_port).unwrap();
    let controller = crate::mihomo_api::ControllerInfo {
        port: ports.controller_port,
        secret: ports.secret.clone(),
    };
    let config = crate::config::build_runtime_config_with_controller(
        &data,
        ports.proxy_port,
        false,
        controller.port,
        &controller.secret,
        exit_port,
        dir.path(),
    )
    .unwrap();
    let mut yaml: serde_yaml::Value = serde_yaml::from_str(&config.yaml).unwrap();
    yaml["proxy-groups"][0]["url"] = "http://health.example/".into();
    // A long timer proves this switch comes from the dial failure, not a scheduled test.
    yaml["proxy-groups"][0]["interval"] = 3600.into();
    yaml["proxy-groups"][0]["lazy"] = false.into();
    let core_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("resources/bin")
        .join(crate::core_manager::binary_name());
    let core = ProbeCore::start(
        &core_path,
        dir.path(),
        &serde_yaml::to_string(&yaml).unwrap(),
        ports,
    )
    .await
    .unwrap();
    let api = crate::mihomo_api::client().unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    api.put(format!(
        "http://127.0.0.1:{}/proxies/PIN-CURRENT",
        controller.port
    ))
    .bearer_auth(&controller.secret)
    .json(&serde_json::json!({"name":"First"}))
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap();
    let client = core.proxied_client().unwrap();
    assert_eq!(
        client
            .get("http://marker.example/")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "first-US"
    );
    first.stop().await;
    let started = std::time::Instant::now();
    // The core recognizes an immediate refusal by its OS error text; other
    // errors enter its failure counter. Exercise client reconnection on all
    // platforms instead of assuming one request triggers every error path.
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let Ok(response) = client.get("http://marker.example/").send().await {
                if response.status().is_success() {
                    assert_eq!(response.text().await.unwrap(), "second-exit");
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("failed dials must trigger kernel failover without waiting for the hourly timer");
    assert_eq!(
        crate::mihomo_api::proxies(&api, &controller)
            .await
            .unwrap()
            .group_exit("PIN-CURRENT")
            .unwrap()
            .node,
        "Second"
    );
    assert_eq!(
        client
            .get("http://marker.example/")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "second-exit"
    );
    eprintln!(
        "failover (all-node auto={auto}) after failed dials: {:?}",
        started.elapsed()
    );
    core.stop().await;
}

#[tokio::test]
async fn node_filter_excludes_info_and_custom_nodes_and_re_evaluates_after_filter_change() {
    let content = "\
proxies:
  - {name: '剩余流量：100 GB', type: ss, server: info1.example, port: 443, cipher: aes-128-gcm, password: p1}
  - {name: 'JP 01', type: ss, server: jp1.example, port: 443, cipher: aes-128-gcm, password: p2}
  - {name: 'US Test 02', type: ss, server: us2.example, port: 443, cipher: aes-128-gcm, password: p3}
";
    let server = HttpFixture::new(move |_| http_response("200 OK", "ETag: \"v1\"\r\n", content.as_bytes())).await;
    let dir = TestDir::new();
    let mut src = source(server.url());
    src.node_filter = crate::models::NodeFilter {
        exclude_info_nodes: true,
        exclude_pattern: None,
    };
    let mut state = crate::test_support::config();
    state.subscriptions.push(src.clone());
    let app = crate::test_support::app(dir.path(), state);

    let p1 = app.preview_subscription(src.id.clone()).await.unwrap();
    assert_eq!(p1.filtered, vec!["剩余流量：100 GB"]);
    assert_eq!(p1.added, vec!["JP 01", "US Test 02"]);
    app.apply_subscription_preview(p1.token).await.unwrap();

    app.set_subscription_node_filter(
        src.id.clone(),
        crate::models::NodeFilter {
            exclude_info_nodes: true,
            exclude_pattern: Some("Test".into()),
        },
    )
    .await
    .unwrap();
    let p2 = app.preview_subscription(src.id.clone()).await.unwrap();
    assert_eq!(p2.filtered, vec!["剩余流量：100 GB", "US Test 02"]);
    assert_eq!(p2.removed, vec!["US Test 02"]);
    app.apply_subscription_preview(p2.token).await.unwrap();
    let data = app.data.read().await;
    assert!(data.nodes.iter().any(|n| n.name == "JP 01"));
    assert!(!data.nodes.iter().any(|n| n.name == "US Test 02"));
}

#[tokio::test]
async fn preview_all_subscriptions_aggregates_updates_and_isolates_partial_failures() {
    let yaml_ok = "\
proxies:
  - {name: '官网：example.com', type: ss, server: info.example, port: 443, cipher: aes-128-gcm, password: p1}
  - {name: 'SG 01', type: ss, server: sg1.example, port: 443, cipher: aes-128-gcm, password: p2}
";
    let s1_srv = HttpFixture::new(move |_| http_response("200 OK", "", yaml_ok.as_bytes())).await;
    let s2_srv = HttpFixture::new(|_| http_response("500 Internal Server Error", "", b"boom")).await;
    let dir = TestDir::new();
    let mut s1 = source(s1_srv.url());
    s1.id = "s1".into();
    s1.name = "Alpha".into();
    s1.node_filter.exclude_info_nodes = true;
    let mut s2 = source(s2_srv.url());
    s2.id = "s2".into();
    s2.name = "Beta".into();

    let mut state = crate::test_support::config();
    state.subscriptions = vec![s1, s2];
    let old_s2_node = ManagedNode {
        id: "old-s2".into(),
        name: "Keep Existing".into(),
        protocol: "ss".into(),
        server: "keep.example".into(),
        port: 443,
        subscription_id: Some("s2".into()),
        manual: false,
        proxy: serde_yaml::from_str("name: Keep Existing\ntype: ss\nserver: keep.example\nport: 443\ncipher: aes-128-gcm\npassword: p\n").unwrap(),
        geo: None,
        latency_ms: None,
        checked_at: None,
        probe_error: None,
    };
    state.nodes.push(old_s2_node);
    let app = crate::test_support::app(dir.path(), state);

    let batch = app.preview_all_subscriptions().await.unwrap();
    assert_eq!(batch.sources.len(), 2);
    assert_eq!(batch.sources[0].status, "updated");
    assert_eq!(batch.sources[0].added, vec!["SG 01"]);
    assert_eq!(batch.sources[0].filtered, vec!["官网：example.com"]);
    assert_eq!(batch.sources[1].status, "failed");
    assert!(batch.sources[1].error.as_deref().is_some_and(|e| e.contains("500")));

    app.apply_subscription_preview(batch.token).await.unwrap();
    let data = app.data.read().await;
    assert!(data.nodes.iter().any(|n| n.name == "SG 01"));
    assert!(!data.nodes.iter().any(|n| n.name == "官网：example.com"));
    assert!(data.nodes.iter().any(|n| n.id == "old-s2"));
    assert!(data.subscriptions[1].last_error.is_some());
}

#[tokio::test]
async fn refresh_replaces_stale_wrongly_mapped_subrules_and_bypasses_old_p2_cache() {
    use crate::models::{MatchType, RouteRule, RuleTarget, TargetKind};
    use sha2::{Digest, Sha256};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let yaml = r#"proxies:
  - {name: '节点A', type: ss, server: node-a.example.com, port: 443, cipher: aes-128-gcm, password: secret}
proxy-groups:
  - name: 🚀 节点选择
    type: select
    proxies: [节点A, DIRECT]
  - name: 🎯 全球直连
    type: select
    proxies: [DIRECT, 🚀 节点选择]
  - name: 🛑 全球拦截
    type: select
    proxies: [REJECT, DIRECT]
rules:
  - DOMAIN-SUFFIX,localhost,🎯 全球直连
  - IP-CIDR,127.0.0.0/8,🎯 全球直连,no-resolve
  - DOMAIN-SUFFIX,flurry.com,🛑 全球拦截
  - DOMAIN-SUFFIX,cn,🎯 全球直连
  - DOMAIN-SUFFIX,baidu.com,🎯 全球直连
  - DOMAIN-SUFFIX,telegram.org,🚀 节点选择
  - GEOIP,CN,🎯 全球直连
"#;

    let saw_conditional = Arc::new(AtomicBool::new(false));
    let saw_conditional_clone = saw_conditional.clone();
    let server = HttpFixture::new(move |req| {
        if req.contains("if-none-match:") || req.contains("If-None-Match:") {
            saw_conditional_clone.store(true, Ordering::SeqCst);
            return http_response("304 Not Modified", "", b"");
        }
        http_response("200 OK", "ETag: \"v1\"\r\n", yaml.as_bytes())
    })
    .await;

    let dir = TestDir::new();
    let mut src = source(server.url());
    src.id = "sub-acl".into();
    src.import_rules = true;
    // Simulate a subscription persisted under the previous p2 parse epoch with
    // identical upstream bytes and an active ETag.
    src.refresh = RefreshMetadata {
        etag: Some("\"v1\"".into()),
        content_hash: Some(format!("p2:{:x}", Sha256::digest(yaml.as_bytes()))),
        fetched_at: Some(Utc::now()),
        ..Default::default()
    };

    let mut state = crate::test_support::config();
    state.subscriptions.push(src.clone());
    // Seed a local rule (must be untouched) + legacy wrongly mapped Default subrules.
    state.rules = vec![
        RouteRule {
            id: "local-keep".into(),
            match_type: MatchType::DomainSuffix,
            value: "my-local.example".into(),
            target: RuleTarget {
                kind: TargetKind::Direct,
                value: None,
            },
            outbound_interface: None,
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        },
        RouteRule {
            id: "subrule-stale-127".into(),
            match_type: MatchType::IpCidr,
            value: "127.0.0.0/8".into(),
            target: RuleTarget {
                kind: TargetKind::Default,
                value: None,
            },
            outbound_interface: None,
            enabled: true,
            no_resolve: Some(true),
            subscription_id: Some("sub-acl".into()),
        },
        RouteRule {
            id: "subrule-stale-baidu".into(),
            match_type: MatchType::DomainSuffix,
            value: "baidu.com".into(),
            target: RuleTarget {
                kind: TargetKind::Default,
                value: None,
            },
            outbound_interface: None,
            enabled: true,
            no_resolve: None,
            subscription_id: Some("sub-acl".into()),
        },
        RouteRule {
            id: "subrule-stale-flurry".into(),
            match_type: MatchType::DomainSuffix,
            value: "flurry.com".into(),
            target: RuleTarget {
                kind: TargetKind::Default,
                value: None,
            },
            outbound_interface: None,
            enabled: true,
            no_resolve: None,
            subscription_id: Some("sub-acl".into()),
        },
        RouteRule {
            id: "subrule-stale-geoip".into(),
            match_type: MatchType::GeoIp,
            value: "CN".into(),
            target: RuleTarget {
                kind: TargetKind::Default,
                value: None,
            },
            outbound_interface: None,
            enabled: true,
            no_resolve: None,
            subscription_id: Some("sub-acl".into()),
        },
    ];
    let app = crate::test_support::app(dir.path(), state);

    let preview = app.preview_subscription(src.id.clone()).await.unwrap();
    assert!(!saw_conditional.load(Ordering::SeqCst), "p2 cache must not send If-None-Match under p3");
    assert_eq!(preview.rules_after, 7);
    app.apply_subscription_preview(preview.token).await.unwrap();

    let data = app.data.read().await;
    assert!(data.rules.iter().any(|r| r.id == "local-keep"));
    for stale_id in [
        "subrule-stale-127",
        "subrule-stale-baidu",
        "subrule-stale-flurry",
        "subrule-stale-geoip",
    ] {
        assert!(
            !data.rules.iter().any(|r| r.id == stale_id),
            "stale rule {stale_id} must be removed on refresh"
        );
    }
    let sub_rules: Vec<(&str, TargetKind)> = data
        .rules
        .iter()
        .filter(|r| r.subscription_id.as_deref() == Some("sub-acl"))
        .map(|r| (r.value.as_str(), r.target.kind))
        .collect();
    assert_eq!(
        sub_rules,
        vec![
            ("localhost", TargetKind::Direct),
            ("127.0.0.0/8", TargetKind::Direct),
            ("flurry.com", TargetKind::Reject),
            ("cn", TargetKind::Direct),
            ("baidu.com", TargetKind::Direct),
            ("telegram.org", TargetKind::Default),
            ("CN", TargetKind::Direct),
        ]
    );
    let updated_src = data.subscriptions.iter().find(|s| s.id == "sub-acl").unwrap();
    assert!(updated_src
        .refresh
        .content_hash
        .as_deref()
        .is_some_and(|h| h.starts_with("p3:")));
    assert!(updated_src
        .rule_import_note
        .as_deref()
        .is_some_and(|n| n.contains("直连 5 条") && n.contains("拦截 1 条") && n.contains("默认出口 1 条")));
}
