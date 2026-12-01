use crate::{
    app, config,
    models::{DefaultExitMode, SubscriptionInput},
    subscription, test_support,
};
use std::collections::HashMap;

#[tokio::test]
async fn new_subscription_uses_the_connected_proxy() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let hits = Arc::new(AtomicUsize::new(0));
    let observed = hits.clone();
    let proxy = test_support::HttpFixture::new(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
        // Stop at parsing: the test exercises the production download entry
        // without starting a real system-proxy connection or background scan.
        test_support::http_response("200 OK", "", b"invalid subscription")
    })
    .await;
    let unavailable = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!(
        "http://127.0.0.1:{}/subscription",
        unavailable.local_addr().unwrap().port()
    );
    drop(unavailable);
    let dir = test_support::TestDir::new();
    let inner = test_support::app(dir.path(), test_support::config());
    {
        let mut connection = inner.connection.lock().await;
        connection.connected = true;
        connection.proxy_port = Some(proxy.port);
    }
    assert!(
        inner
            .add_subscription(SubscriptionInput {
                name: None,
                url: Some(url),
                content: None,
                import_rules: Some(false),
                auto_update: None,
                fetch_mode: None,
                node_filter: None,
            })
            .await
            .is_err()
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "new subscriptions must use the connected proxy"
    );
    assert!(inner.data.read().await.subscriptions.is_empty());
}

fn converted_rule(raw: &str) -> Vec<String> {
    let bundle =
        subscription::parse_subscription_bundle(&format!("proxies: []\nrules:\n - {raw}\n"))
            .unwrap();
    let (mut rules, rejected) = app::build_imported_rules("test", &bundle.rules, &HashMap::new());
    assert_eq!(rejected, 0);
    for rule in &mut rules {
        rule.subscription_id = None;
    }
    let dir = test_support::TestDir::new();
    let mut data = test_support::config();
    data.default_exit_mode = DefaultExitMode::Auto;
    data.rules = rules;
    data.geoip.enabled = true;
    data.geoip_unavailable = false;
    let output = config::build_runtime_config_with_controller(
        &data,
        17899,
        false,
        17900,
        "synthetic",
        17901,
        dir.path(),
    )
    .unwrap();
    let value: serde_yaml::Value = serde_yaml::from_str(&output.yaml).unwrap();
    value["rules"]
        .as_sequence()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn imported_cidr_should_preserve_resolution() {
    let raw = "IP-CIDR,203.0.113.0/24,DIRECT";
    let rules = converted_rule(raw);
    assert!(
        rules.iter().any(|v| v == raw),
        "CIDR resolution changed: {rules:?}"
    );
}

#[test]
fn imported_geoip_should_preserve_no_resolve() {
    let raw = "GEOIP,US,DIRECT,no-resolve";
    let rules = converted_rule(raw);
    assert!(
        rules.iter().any(|v| v == raw),
        "GEOIP resolution changed: {rules:?}"
    );
}

#[tokio::test]
async fn failed_persist_and_rollback_should_mark_runtime_uncertain() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let request_calls = calls.clone();
    let controller = test_support::HttpFixture::new(move |request| {
        assert!(
            request.starts_with("PUT /configs"),
            "unexpected request: {request}"
        );
        let count = request_calls.fetch_add(1, Ordering::SeqCst);
        if count == 0 {
            test_support::http_response("204 No Content", "", b"")
        } else {
            test_support::http_response("500 Internal Server Error", "", b"rollback rejected")
        }
    })
    .await;
    let dir = test_support::TestDir::new();
    let mut data = test_support::config();
    data.default_exit_mode = DefaultExitMode::Auto;
    data.fallback = crate::models::DefaultFallback::Direct;
    let inner = test_support::app(dir.path(), data);
    inner.connection.lock().await.connected = true;
    inner.runtime_proxy_port.store(17899, Ordering::SeqCst);
    inner.runtime_exit_probe_port.store(17901, Ordering::SeqCst);
    *inner.runtime_controller.lock().unwrap() = Some(crate::mihomo_api::ControllerInfo {
        port: controller.port,
        secret: "synthetic".into(),
    });
    // Force the primary state-file commit to fail after the runtime accepts the change.
    std::fs::create_dir(dir.path().join("state.json")).unwrap();
    let result = inner
        .transact_routing_data(|next| {
            next.fallback = crate::models::DefaultFallback::Proxy;
            Ok(())
        })
        .await;
    assert!(result.is_err());
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "both apply and rollback must have run"
    );
    assert_eq!(
        inner.data.read().await.fallback,
        crate::models::DefaultFallback::Direct
    );
    let connection = inner.connection.lock().await;
    assert!(
        !connection.connected
            && connection
                .error
                .as_deref()
                .is_some_and(|e| e.contains("回滚失败")),
        "runtime accepted Proxy, disk failed, runtime rollback failed, but UI still reports a healthy connected Direct configuration; error: {:?}",
        result.err()
    );
}

#[tokio::test]
async fn old_rule_options_survive_migration_editing_and_subscription_refresh() {
    use crate::models::{MatchType, RouteRule};
    let legacy: RouteRule = serde_json::from_value(serde_json::json!({
        "id":"legacy", "matchType":"ipCidr", "value":"203.0.113.0/24",
        "target":{"kind":"direct"}, "enabled":false
    }))
    .unwrap();
    assert!(
        legacy.no_resolve(),
        "old CIDR rules must keep their previous behavior"
    );
    let mut geo = legacy.clone();
    geo.match_type = MatchType::GeoIp;
    geo.value = "US".into();
    assert!(!geo.no_resolve());
    let bundle = subscription::parse_subscription_bundle("proxies: []\nrules:\n - IP-CIDR,203.0.113.0/24,DIRECT\n - IP-CIDR,203.0.113.0/24,DIRECT,no-resolve\n - IP-CIDR,203.0.113.0/24,DIRECT\n").unwrap();
    assert_eq!(
        bundle.rules.len(),
        2,
        "distinct DNS semantics must not be deduplicated"
    );
    let (rules, invalid) = app::build_imported_rules("sub", &bundle.rules, &HashMap::new());
    assert_eq!(invalid, 0);
    assert_ne!(rules[0].id, rules[1].id);
    let disabled = HashMap::from([(rules[0].id.clone(), false), (rules[1].id.clone(), true)]);
    let (refreshed, _) = app::build_imported_rules("sub", &bundle.rules, &disabled);
    assert!(!refreshed[0].enabled && refreshed[1].enabled);
    // Prior versions used the no-resolve ID for both variants. A refresh must
    // carry the user's disabled choice across the semantic migration.
    let (migrated, _) = app::build_imported_rules(
        "sub",
        &bundle.rules[..1],
        &HashMap::from([(rules[1].id.clone(), false)]),
    );
    assert!(!migrated[0].enabled);

    let dir = test_support::TestDir::new();
    let mut data = test_support::config();
    let mut explicit = legacy;
    explicit.no_resolve = Some(false);
    data.rules.push(explicit);
    let inner = test_support::app(dir.path(), data);
    inner.save_rule(Some("legacy".into()), serde_json::from_value(serde_json::json!({
        "matchType":"ipCidr", "value":"203.0.113.0/24", "target":{"kind":"direct"}, "enabled":true
    })).unwrap()).await.unwrap();
    assert!(
        !inner.data.read().await.rules[0].no_resolve(),
        "older callers must not reset the DNS option"
    );
}

#[tokio::test]
async fn live_polling_omits_large_catalogues_and_invalidates_after_changes() {
    use crate::models::SnapshotUpdate;
    let dir = test_support::TestDir::new();
    let mut data = test_support::config();
    let node = data.nodes[0].clone();
    data.nodes = (0..1000)
        .map(|i| {
            let mut n = node.clone();
            n.id = format!("node-{i}");
            n.name = n.id.clone();
            n
        })
        .collect();
    data.rules = (0..20_000)
        .map(|i| {
            serde_json::from_value(serde_json::json!({
                "id":format!("rule-{i}"), "matchType":"domain", "value":format!("site-{i}.example"),
                "target":{"kind":"direct"}, "enabled":true
            }))
            .unwrap()
        })
        .collect();
    let inner = test_support::app(dir.path(), data);
    let SnapshotUpdate::Full(first) = inner.snapshot_update(None).await else {
        panic!("first update must be full")
    };
    assert_eq!(first.nodes.len(), 1000);
    assert_eq!(first.rule_count, 20_000);
    inner.connection.lock().await.starting = true;
    let update = inner.snapshot_update(Some(first.catalogue_revision)).await;
    let json = serde_json::to_vec(&update).unwrap();
    let SnapshotUpdate::Live(live) = update else {
        panic!("unchanged catalogue must use a live update")
    };
    assert!(live.connection.starting);
    assert!(live.revision > first.revision);
    assert!(json.len() < 5000);
    let full_size = serde_json::to_vec(&first).unwrap().len();
    assert!(
        full_size > json.len() * 50,
        "full={full_size}, live={}",
        json.len()
    );
    println!(
        "1000 nodes + 20000 rules: full {full_size} bytes, live {} bytes",
        json.len()
    );
    inner.data.write().await.rules[0].enabled = false;
    inner.persist().await.unwrap();
    let SnapshotUpdate::Full(next) = inner.snapshot_update(Some(first.catalogue_revision)).await
    else {
        panic!("persisted changes must invalidate the catalogue")
    };
    assert!(next.catalogue_revision > first.catalogue_revision);
    assert_ne!(next.rules_revision, first.rules_revision);
}

#[tokio::test]
async fn cancel_prevents_a_queued_connect_from_starting() {
    let dir = test_support::TestDir::new();
    let inner = test_support::app(dir.path(), test_support::config());
    let guard = inner.config_apply.lock().await;
    // Poll the production future once while the config lock is held. This
    // deterministically captures its generation before the cancellation.
    let mut connect = std::pin::pin!(inner.connect());
    assert!(matches!(
        futures_util::poll!(&mut connect),
        std::task::Poll::Pending
    ));
    inner.request_connection_cancel();
    drop(guard);
    assert!(connect.await.unwrap_err().to_string().contains("取消"));
    assert!(inner.local_core.lock().unwrap().is_none());
    assert!(!inner.connection.lock().await.starting);
}

#[tokio::test]
async fn failed_background_verification_keeps_history_without_refreshing_latency() {
    use crate::{geo::ProbeResult, nodes::apply_geo};
    let dir = test_support::TestDir::new();
    let mut data = test_support::config();
    let yesterday = chrono::Utc::now() - chrono::Duration::days(1);
    let geo = serde_json::from_value(serde_json::json!({"ip":"203.0.113.1", "countryCode":"US", "country":"US", "source":"fixture", "checkedAt":yesterday})).unwrap();
    apply_geo(&mut data.nodes[0], Some(geo), Some(40), yesterday);
    let node = data.nodes[0].clone();
    let app = test_support::app(dir.path(), data);
    app.apply_probe_result(&node, ProbeResult { geo: None, latency_ms: Some(999), error: Some("fixture failure".into()) }, true).await;
    let snapshot = app.snapshot().await;
    let failed = &snapshot.nodes[0];
    assert_eq!(failed.latency_ms, None);
    assert_eq!(failed.geo.as_ref().unwrap().checked_at, yesterday);
    assert!(failed.checked_at.unwrap() > yesterday);
    assert!(failed.probe_error.is_some());
    // Mask latency persisted by releases that retained it after failed probes.
    app.data.write().await.nodes[0].latency_ms = Some(40);
    assert_eq!(app.snapshot().await.nodes[0].latency_ms, None);
    let mut recovered = node.geo.clone().unwrap(); recovered.checked_at = chrono::Utc::now();
    app.apply_probe_result(&node, ProbeResult { geo: Some(recovered), latency_ms: Some(21), error: None }, true).await;
    let snapshot = app.snapshot().await;
    assert_eq!(snapshot.nodes[0].latency_ms, Some(21));
    assert!(snapshot.nodes[0].probe_error.is_none());
    assert!(snapshot.nodes[0].geo.as_ref().unwrap().checked_at > yesterday);
}
