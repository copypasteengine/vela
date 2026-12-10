use super::*;
use crate::test_support::{self, TestDir};
use std::sync::atomic::AtomicBool;

#[tokio::test]
async fn chain_exit_selection_pins_and_selects_in_one_persisted_change() {
    let dir = TestDir::new();
    let mut data = test_support::config();
    data.direct_only = true;
    data.default_exit_mode = DefaultExitMode::Auto;
    data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({
        "ip":"203.0.113.2", "countryCode":"JP", "country":"Japan", "source":"fixture", "checkedAt": Utc::now()
    })).unwrap());
    let id = data.nodes[0].id.clone();
    let app = test_support::app(dir.path(), data);
    let result = app.use_node_exit(id.clone()).await.unwrap();
    assert_eq!(result.snapshot.selected_region.as_deref(), Some("JP"));
    assert!(!result.snapshot.direct_only);
    assert!(result.snapshot.nodes.iter().find(|node| node.id == id).unwrap().selected);
    let saved: StoredState = serde_json::from_slice(&std::fs::read(dir.path().join("state.json")).unwrap()).unwrap();
    assert_eq!(saved.region_pins.get("JP"), Some(&id));
    assert_eq!(saved.default_exit_mode, DefaultExitMode::Region);
}

#[tokio::test]
async fn chain_exit_selection_rejects_missing_or_unverified_nodes_without_changes() {
    let dir = TestDir::new();
    let data = test_support::config();
    let id = data.nodes[0].id.clone();
    let app = test_support::app(dir.path(), data);
    app.persist().await.unwrap();
    let before = std::fs::read(dir.path().join("state.json")).unwrap();
    assert!(app.use_node_exit("missing".into()).await.is_err());
    assert!(app.use_node_exit(id.clone()).await.unwrap_err().to_string().contains("核验"));
    {
        let mut data = app.data.write().await;
        data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({
            "ip":"203.0.113.2", "countryCode":"JP", "country":"Japan", "source":"fixture", "checkedAt": Utc::now()
        })).unwrap());
        data.nodes[0].probe_error = Some("latest verification failed".into());
    }
    assert!(app.use_node_exit(id).await.unwrap_err().to_string().contains("核验失败"));
    let data = app.data.read().await;
    assert!(data.region_pins.is_empty());
    assert_eq!(data.selected_region.as_deref(), Some("US"));
    assert_eq!(std::fs::read(dir.path().join("state.json")).unwrap(), before);
}

#[tokio::test]
async fn chain_exit_selection_requires_available_dependencies_even_while_disconnected() {
    let dir = TestDir::new();
    let mut data = test_support::config();
    data.direct_only = true;
    let mut entry = data.nodes[0].clone();
    entry.id = "entry".into();
    entry.name = "Entry".into();
    entry.proxy["name"] = "Entry".into();
    entry.manual = false;
    entry.subscription_id = Some("unavailable-source".into());
    data.nodes[0].proxy["dialer-proxy"] = "Entry".into();
    data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({
        "ip":"203.0.113.2", "countryCode":"JP", "country":"Japan", "source":"fixture", "checkedAt": Utc::now()
    })).unwrap());
    let id = data.nodes[0].id.clone();
    data.nodes.push(entry);
    let app = test_support::app(dir.path(), data);
    assert!(app.use_node_exit(id).await.unwrap_err().to_string().contains("来源已停用"));
    let data = app.data.read().await;
    assert!(data.direct_only);
    assert!(data.region_pins.is_empty());
}

#[tokio::test]
async fn network_diagnostics_checks_active_port_until_reconnected() {
    let dir = TestDir::new();
    let mut config = test_support::config();
    config.proxy_port = 7891;
    let app = test_support::app(dir.path(), config);
    for (connected, port, expected) in [
        (true, Some(7890), 7890),
        (false, Some(7890), 7891),
        (false, None, 7891),
        (true, Some(7891), 7891),
    ] {
        {
            let mut connection = app.connection.lock().await;
            connection.connected = connected;
            connection.proxy_port = port;
        }
        assert_eq!(app.network_diagnostic_target().await.3, expected);
    }
}

#[tokio::test]
async fn failed_preference_saves_roll_back_and_do_not_leak_into_next_save() {
    let dir = TestDir::new();
    let mut config = test_support::config();
    config.silent_start = false;
    config.core_auto_check = false;
    config.core_auto_update = false;
    let app = test_support::app(dir.path(), config);
    // Deterministic storage failure on all platforms, without chmod assumptions.
    std::fs::create_dir(dir.path().join("state.json")).unwrap();
    assert!(app.set_silent_start(true).await.is_err());
    assert!(app.set_core_update_preferences(false, true).await.is_err());
    {
        let data = app.data.read().await;
        assert!(!data.silent_start);
        assert!(!data.core_auto_check);
        assert!(!data.core_auto_update);
    }
    std::fs::remove_dir(dir.path().join("state.json")).unwrap();
    app.persist().await.unwrap();
    let stored = crate::storage::load_state(dir.path()).await.unwrap();
    assert!(!stored.silent_start && !stored.core_auto_check && !stored.core_auto_update);
    app.set_silent_start(true).await.unwrap();
    app.set_core_update_preferences(false, true).await.unwrap();
    let stored = crate::storage::load_state(dir.path()).await.unwrap();
    assert!(stored.silent_start && stored.core_auto_check && stored.core_auto_update);
}

#[tokio::test]
async fn slow_core_download_does_not_lock_settings_and_exit_cancels_it() {
    let requested = Arc::new(AtomicBool::new(false));
    let seen = requested.clone();
    let server = test_support::HttpFixture::new(move |_| {
        seen.store(true, Ordering::SeqCst);
        // Keep the download genuinely waiting for bytes; no external network.
        b"HTTP/1.1 200 OK\r\nContent-Length: 99999\r\nConnection: keep-alive\r\n\r\n".to_vec()
    }).await;
    let dir = TestDir::new();
    let app = test_support::app(dir.path(), test_support::config());
    let destination = crate::core_manager::ensure_user_core_dir(dir.path()).unwrap()
        .join(crate::core_manager::binary_name());
    std::fs::write(&destination, b"previous core must remain untouched").unwrap();
    let release = crate::core_manager::CoreRelease {
        version: "v999.0.0".into(), asset_name: "mihomo.gz".into(),
        download_url: server.url(), digest: None,
    };
    let update = app.install_core_update_with(async { Ok(release) });
    let exit = async {
        tokio::time::timeout(Duration::from_secs(3), async {
            while !requested.load(Ordering::SeqCst) { sleep(Duration::from_millis(10)).await; }
        }).await.expect("download did not start");
        tokio::time::timeout(Duration::from_secs(1), app.set_silent_start(true))
            .await.expect("download blocked configuration writes").unwrap();
        app.shutting_down.store(true, Ordering::SeqCst);
        let _guard = tokio::time::timeout(Duration::from_millis(300), app.config_apply.lock())
            .await.expect("exit cannot acquire configuration lock");
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(update, exit)
    }).await.expect("exit waited for network timeout");
    assert!(result.unwrap_err().to_string().contains("取消"));
    assert!(!app.core_install_running.load(Ordering::SeqCst));
    assert_eq!(std::fs::read(destination).unwrap(), b"previous core must remain untouched");
}

#[tokio::test]
async fn cancelled_core_update_releases_its_busy_flag() {
    let dir = TestDir::new();
    let app = test_support::app(dir.path(), test_support::config());
    let worker = app.clone();
    let task = tokio::spawn(async move {
        worker.install_core_update_with(std::future::pending()).await
    });
    tokio::time::timeout(Duration::from_secs(1), async {
        while !app.core_install_running.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    }).await.unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(!app.core_install_running.load(Ordering::SeqCst));
    assert!(app.config_apply.try_lock().is_ok());
}

#[cfg(unix)]
#[tokio::test]
async fn connection_or_scan_started_during_download_prevents_core_replacement() {
    let archive = test_support::core_update_archive();
    let server = test_support::HttpFixture::new(move |_| {
        test_support::http_response("200 OK", "", &archive)
    }).await;
    for mode in ["connecting", "connected", "scanning"] {
        let dir = TestDir::new();
        let app = test_support::app(dir.path(), test_support::config());
        let directory = crate::core_manager::ensure_user_core_dir(dir.path()).unwrap();
        let destination = directory.join(crate::core_manager::binary_name());
        std::fs::write(&destination, b"previous core").unwrap();
        let release = async {
            // This runs after the initial disconnected check, while download
            // preparation owns no config lock. Model a concurrent user action.
            let _guard = app.config_apply.lock().await;
            match mode {
                "connecting" => app.connection.lock().await.starting = true,
                "connected" => app.connection.lock().await.connected = true,
                _ => app.scan.lock().await.running = true,
            }
            Ok(crate::core_manager::CoreRelease {
                version: "v999.0.0".into(), asset_name: "mihomo.gz".into(),
                download_url: server.url(), digest: None,
            })
        };
        assert!(app.install_core_update_with(release).await.is_err(), "{mode}");
        assert_eq!(std::fs::read(&destination).unwrap(), b"previous core", "{mode}");
        assert!(!app.core_install_running.load(Ordering::SeqCst));
        assert!(std::fs::read_dir(&directory).unwrap().all(|entry| {
            !entry.unwrap().file_name().to_string_lossy().ends_with(".tmp")
        }));
    }
}

#[tokio::test]
async fn probe_active_exit_delay_updates_node_latency_and_invalidates_catalogue() {
    let server = test_support::HttpFixture::new(|req| {
        let first_line = req.lines().next().unwrap_or_default();
        let body = if first_line.contains("/proxies/PIN%2DCURRENT") {
            r#"{"now":"Test","all":["Test"]}"#
        } else if first_line.contains("/proxies/Test/delay") {
            r#"{"delay":73}"#
        } else if first_line.contains("/proxies/Test") {
            r#"{"history":[{"delay":40}]}"#
        } else {
            "{}"
        };
        test_support::http_response("200 OK", "Content-Type: application/json\r\n", body.as_bytes())
    })
    .await;

    let dir = TestDir::new();
    let mut config = test_support::config();
    config.direct_only = false;
    config.selected_region = Some("US".into());
    config.nodes[0].latency_ms = Some(40);
    config.nodes[0].geo = Some(
        serde_json::from_value(serde_json::json!({
            "ip": "203.0.113.10",
            "countryCode": "US",
            "country": "United States",
            "source": "fixture",
            "checkedAt": Utc::now()
        }))
        .unwrap(),
    );

    let app = test_support::app(dir.path(), config);
    app.connection.lock().await.connected = true;
    *app.runtime_controller.lock_recover() = Some(ControllerInfo {
        port: server.port,
        secret: "test-secret".into(),
    });

    let before_rev = app.snapshot().await.catalogue_revision;
    let probe = app.probe_active_exit_delay().await.unwrap();
    assert_eq!(probe.active_node.as_deref(), Some("Test"));
    assert_eq!(probe.delay_ms, Some(73));
    assert_eq!(app.data.read().await.nodes[0].latency_ms, Some(73));

    let after_first_rev = match app.snapshot_update(Some(before_rev)).await {
        crate::models::SnapshotUpdate::Full(snap) => {
            assert!(snap.catalogue_revision > before_rev);
            assert_eq!(snap.nodes[0].latency_ms, Some(73));
            assert_eq!(snap.regions[0].best_latency_ms, Some(73));
            snap.catalogue_revision
        }
        crate::models::SnapshotUpdate::Live(_) => {
            panic!("expected full snapshot update after active exit delay changed");
        }
    };

    let probe_again = app.probe_active_exit_delay().await.unwrap();
    assert_eq!(probe_again.delay_ms, Some(73));
    assert_eq!(app.snapshot().await.catalogue_revision, after_first_rev);
    assert!(matches!(
        app.snapshot_update(Some(after_first_rev)).await,
        crate::models::SnapshotUpdate::Live(_)
    ));

    server.stop().await;
}

#[tokio::test]
async fn strategy_exits_syncs_runtime_delay_and_respects_scan_and_error_guards() {
    let server = test_support::HttpFixture::new(|req| {
        let first_line = req.lines().next().unwrap_or_default();
        let body = if first_line.contains("/proxies/PIN%2DCURRENT") {
            r#"{"now":"Test","all":["Test"]}"#
        } else if first_line.contains("/proxies/Test") {
            r#"{"history":[{"delay":91}]}"#
        } else {
            "{}"
        };
        test_support::http_response("200 OK", "Content-Type: application/json\r\n", body.as_bytes())
    })
    .await;

    let dir = TestDir::new();
    let mut config = test_support::config();
    config.direct_only = false;
    config.selected_region = Some("US".into());
    config.nodes[0].latency_ms = Some(40);
    config.nodes[0].geo = Some(
        serde_json::from_value(serde_json::json!({
            "ip": "203.0.113.10",
            "countryCode": "US",
            "country": "United States",
            "source": "fixture",
            "checkedAt": Utc::now()
        }))
        .unwrap(),
    );

    let app = test_support::app(dir.path(), config);
    app.connection.lock().await.connected = true;
    *app.runtime_controller.lock_recover() = Some(ControllerInfo {
        port: server.port,
        secret: "test-secret".into(),
    });

    let rev_initial = app.snapshot().await.catalogue_revision;
    app.scan.lock().await.running = true;
    let during_scan = app.strategy_exits(Some(vec![])).await.unwrap();
    assert_eq!(during_scan.default_exit.delay_ms, Some(91));
    assert_eq!(app.data.read().await.nodes[0].latency_ms, Some(40));
    assert_eq!(app.snapshot().await.catalogue_revision, rev_initial);
    app.scan.lock().await.running = false;

    app.data.write().await.nodes[0].probe_error = Some("failed".into());
    let _ = app.strategy_exits(Some(vec![])).await.unwrap();
    assert_eq!(app.data.read().await.nodes[0].latency_ms, Some(40));
    assert_eq!(app.snapshot().await.catalogue_revision, rev_initial);
    app.data.write().await.nodes[0].probe_error = None;

    let exits = app.strategy_exits(Some(vec![])).await.unwrap();
    assert_eq!(exits.default_exit.delay_ms, Some(91));
    assert_eq!(app.data.read().await.nodes[0].latency_ms, Some(91));
    match app.snapshot_update(Some(rev_initial)).await {
        crate::models::SnapshotUpdate::Full(snap) => {
            assert!(snap.catalogue_revision > rev_initial);
            assert_eq!(snap.regions[0].best_latency_ms, Some(91));
        }
        crate::models::SnapshotUpdate::Live(_) => {
            panic!("expected full snapshot update after strategy_exits synced delay");
        }
    }

    server.stop().await;
}
