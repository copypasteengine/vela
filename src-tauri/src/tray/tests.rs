use super::{
    execute,
    model::{self, Action, Entry},
};
use crate::{
    models::{DefaultFallback, RoutingPolicy},
    test_support::{TestDir, app, config},
};
use chrono::Utc;

fn entry<'a>(entries: &'a [Entry], id: &str) -> &'a Entry {
    fn find<'a>(entries: &'a [Entry], id: &str) -> Option<&'a Entry> {
        entries.iter().find_map(|entry| {
            if entry.id == id {
                Some(entry)
            } else {
                entry.children.as_deref().and_then(|v| find(v, id))
            }
        })
    }
    find(entries, id).unwrap_or_else(|| panic!("missing menu item: {id}"))
}
fn geo(code: &str) -> crate::models::GeoInfo {
    serde_json::from_value(serde_json::json!({"ip":"203.0.113.1", "countryCode":code, "country":code, "source":"fixture", "checkedAt": Utc::now()})).unwrap()
}
#[tokio::test]
async fn auto_exit_is_exclusive_persists_and_region_selection_restores_pins() {
    let dir = TestDir::new();
    let mut data = config();
    data.nodes[0].geo = Some(geo("US"));
    data.region_pins
        .insert("US".into(), data.nodes[0].id.clone());
    let inner = app(dir.path(), data);
    execute(&inner, Action::AutoExit).await.unwrap();
    let snapshot = inner.snapshot().await;
    let menu = model::menu(&snapshot, false, None, Utc::now());
    assert_eq!(menu.len(), 13);
    assert_eq!(entry(&menu, "exit-auto").checked, Some(true));
    assert_eq!(entry(&menu, "region:US").checked, Some(false));
    assert!(snapshot.selected_region_pin.is_none());
    assert!(entry(&menu, "lines-auto").text.contains("全部"));
    let saved: crate::models::StoredState =
        serde_json::from_slice(&std::fs::read(inner.data_dir.join("state.json")).unwrap()).unwrap();
    assert_eq!(
        saved.default_exit_mode,
        crate::models::DefaultExitMode::Auto
    );
    execute(&inner, Action::Region("US".into())).await.unwrap();
    let snapshot = inner.snapshot().await;
    assert_eq!(
        snapshot.default_exit_mode,
        crate::models::DefaultExitMode::Region
    );
    assert!(snapshot.selected_region_pin.is_some());
    let menu = model::menu(&snapshot, false, None, Utc::now());
    assert_eq!(entry(&menu, "exit-auto").checked, Some(false));
    assert_eq!(entry(&menu, "region:US").checked, Some(true));
}

#[tokio::test]
async fn scanning_keeps_disconnect_available_and_background_connect_can_preempt() {
    let dir = TestDir::new();
    let inner = app(dir.path(), Default::default());
    let mut s = inner.snapshot().await;
    s.core_available = true;
    s.scan.running = true;
    s.scan.background = true;
    let menu = model::menu(&s, false, None, Utc::now());
    assert!(entry(&menu, "toggle").enabled);
    assert_eq!(entry(&menu, "toggle").action, Some(Action::Connect));
    s.scan.background = false;
    assert!(!entry(&model::menu(&s, false, None, Utc::now()), "toggle").enabled);
    s.connection.connected = true;
    let menu = model::menu(&s, false, None, Utc::now());
    assert!(entry(&menu, "toggle").enabled);
    assert_eq!(entry(&menu, "toggle").action, Some(Action::Disconnect));
    assert!(!entry(&model::menu(&s, true, None, Utc::now()), "toggle").enabled);
}
#[tokio::test]
async fn selected_country_is_never_presented_as_a_measured_exit() {
    let dir = TestDir::new();
    let inner = app(dir.path(), config());
    let mut s = inner.snapshot().await;
    s.connection.connected = true;
    s.fallback = DefaultFallback::Direct;
    s.direct_exit = Some(geo("CN"));
    assert!(model::tooltip(&s, None).contains("尚未核验"));
    assert!(!model::tooltip(&s, None).contains("CN"));
    s.connection.exit_geo = Some(geo("US"));
    assert!(model::tooltip(&s, None).contains("US"));
    assert!(model::tooltip(&s, None).contains("刚刚"));
    s.connection.exit_error = Some("failed".into());
    assert!(model::tooltip(&s, None).contains("尚未核验"));
}
#[tokio::test]
async fn a_quarantined_pin_stays_visible_and_auto_selection_can_release_it() {
    let dir = TestDir::new();
    let mut data = config();
    let id = data.nodes[0].id.clone();
    data.nodes[0].geo = Some(geo("CA"));
    data.nodes[0].probe_error = Some("出口地区已变化".into());
    data.region_pins.insert("US".into(), id.clone());
    // A previous country may sort first in the node's legacy pinned_region.
    data.region_pins.insert("CA".into(), id.clone());
    let inner = app(dir.path(), data);
    let menu = model::menu(&inner.snapshot().await, false, None, Utc::now());
    assert_eq!(entry(&menu, "auto:US").checked, Some(false));
    assert!(entry(&menu, "auto:US").enabled);
    let pin = entry(&menu, &format!("pin:US:{id}"));
    assert_eq!(pin.checked, Some(true));
    assert!(!pin.enabled);
    assert!(pin.text.contains("固定但不可用"));
    assert!(!entry(&menu, "region:US").enabled);
    execute(&inner, Action::Pin("US".into(), None))
        .await
        .unwrap();
    assert!(!inner.data.read().await.region_pins.contains_key("US"));
    assert_eq!(
        entry(
            &model::menu(&inner.snapshot().await, false, None, Utc::now()),
            "auto:US"
        )
        .checked,
        Some(true)
    );
}
#[tokio::test]
async fn tray_actions_commit_real_settings_and_failed_pin_preserves_them() {
    let dir = TestDir::new();
    let mut data = config();
    data.nodes[0].geo = Some(geo("US"));
    let id = data.nodes[0].id.clone();
    let inner = app(dir.path(), data);
    execute(&inner, Action::Policy(RoutingPolicy::Direct))
        .await
        .unwrap();
    execute(&inner, Action::Pin("US".into(), Some(id.clone())))
        .await
        .unwrap();
    assert!(inner.data.read().await.direct_only);
    assert_eq!(inner.data.read().await.region_pins.get("US"), Some(&id));
    inner.data.write().await.nodes[0].probe_error = Some("核验失败".into());
    execute(&inner, Action::Pin("US".into(), None))
        .await
        .unwrap();
    assert!(
        execute(&inner, Action::Pin("US".into(), Some(id)))
            .await
            .is_err()
    );
    assert!(inner.data.read().await.region_pins.is_empty());
    let menu = model::menu(&inner.snapshot().await, false, None, Utc::now());
    assert_eq!(entry(&menu, "policy-direct").checked, Some(true));
}
#[test]
fn external_menu_labels_cannot_inject_mnemonics_or_extra_lines() {
    assert_eq!(model::label("A&B\n\t节点\u{202e}", 20), "A&&B 节点");
    assert_eq!(model::label("日本线路abcdef", 5), "日本线路a…");
}

#[test]
fn duplicate_tray_actions_and_stale_completions_are_ignored() {
    use super::operations::Operations;
    let mut operations = Operations::default();
    let first = operations.begin(&Action::Disconnect).unwrap();
    assert!(operations.begin(&Action::Disconnect).is_none());
    assert!(operations.finish(first));
    let second = operations.begin(&Action::Connect).unwrap();
    assert!(!operations.finish(first));
    assert!(operations.busy().any());
    assert!(operations.finish(second));
    assert!(!operations.busy().any());
}

#[tokio::test]
async fn direct_exit_warning_priority_and_stale_telemetry_are_truthful() {
    use super::{icons, operations::Busy};
    let dir = TestDir::new();
    let inner = app(dir.path(), config());
    let mut s = inner.snapshot().await;
    s.direct_exit = Some(geo("CN"));
    let mut menu = model::menu(&s, false, None, Utc::now());
    model::update_live(&mut menu, &s, Busy::default(), None, None, Utc::now());
    assert!(model::tooltip(&s, None).contains("CN"));
    s.connection.connected = true;
    s.connection.error = Some("连接已失效".into());
    s.connection.upload_bps = Some(123456);
    s.connection.traffic_checked_at = Some(Utc::now() - chrono::Duration::seconds(30));
    let route = crate::models::StrategyExitView {
        rule_id: None,
        group_name: None,
        active_node: Some("REJECT".into()),
        country_code: None,
        last_verified_ip: None,
        last_verified_at: None,
        delay_ms: None,
        error: Some("无可用线路".into()),
    };
    let busy = Busy::default();
    model::update_live(
        &mut menu,
        &s,
        busy,
        Some("更新成功"),
        Some(&route),
        Utc::now(),
    );
    assert!(entry(&menu, "status").text.contains("需要关注"));
    assert!(entry(&menu, "toggle").enabled);
    assert!(model::tooltip(&s, None).contains("尚未核验"));
    assert_eq!(
        icons::status(&s, busy, false, Some(&route)),
        icons::Status::Warning
    );
}

#[tokio::test]
async fn live_cache_avoids_catalogue_snapshots_and_persist_invalidates_it() {
    use super::data::SnapshotCache;
    use std::sync::atomic::Ordering;
    let dir = TestDir::new();
    let inner = app(dir.path(), config());
    let mut cache = SnapshotCache::new(&inner).await;
    let revision = inner.snapshot_revision.load(Ordering::SeqCst);
    inner.connection.lock().await.upload_bps = Some(456);
    for _ in 0..5 {
        let (s, changed) = cache.refresh(&inner).await;
        assert!(!changed);
        assert_eq!(s.connection.upload_bps, Some(456));
    }
    assert_eq!(revision, inner.snapshot_revision.load(Ordering::SeqCst));
    inner.data.write().await.nodes[0].name = "Updated catalogue".into();
    inner.persist().await.unwrap();
    let (s, changed) = cache.refresh(&inner).await;
    assert!(changed);
    assert_eq!(s.nodes[0].name, "Updated catalogue");
}

#[tokio::test]
async fn actual_route_is_rejected_after_session_revision_or_freshness_changes() {
    use super::data::ActiveRoute;
    let dir = TestDir::new();
    let inner = app(dir.path(), config());
    let mut s = inner.snapshot().await;
    s.connection.connected = true;
    s.connection.started_at = Some(Utc::now());
    let mut route = ActiveRoute {
        view: Some(crate::models::StrategyExitView {
            rule_id: None,
            group_name: None,
            active_node: Some("Current node".into()),
            country_code: None,
            last_verified_ip: None,
            last_verified_at: None,
            delay_ms: None,
            error: None,
        }),
        session: s.connection.started_at,
        revision: 2,
        updated: Some(std::time::Instant::now()),
    };
    assert!(route.current(&s, 2).is_some());
    assert!(route.current(&s, 3).is_none());
    route.session = None;
    assert!(route.current(&s, 2).is_none());
    route.session = s.connection.started_at;
    route.updated = Some(std::time::Instant::now() - std::time::Duration::from_secs(20));
    assert!(route.current(&s, 2).is_none());
}

#[tokio::test]
async fn a_pending_real_subscription_download_does_not_hold_disconnect() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = TestDir::new();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let (entered, received) = tokio::sync::oneshot::channel();
    let (release, wait_release) = tokio::sync::oneshot::channel();
    let origin = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut header = Vec::new();
        while !header.ends_with(b"\r\n\r\n") {
            header.push(socket.read_u8().await.unwrap());
        }
        entered.send(()).unwrap();
        wait_release.await.unwrap();
        let body = b"proxies:\n  - {name: Changed, type: ss, server: example.com, port: 443, cipher: aes-128-gcm, password: secret}\n";
        socket
            .write_all(&crate::test_support::http_response("200 OK", "", body))
            .await
            .unwrap();
    });
    let mut data = config();
    data.subscriptions.push(serde_json::from_value(serde_json::json!({
        "enabled":false,"id":"slow","name":"Slow fixture","url":format!("http://127.0.0.1:{port}/sub"),
        "createdAt":Utc::now(),"updatedAt":null,"nodeCount":0,"lastError":null
    })).unwrap());
    let inner = app(dir.path(), data);
    inner.connection.lock().await.connected = true;
    let worker = inner.clone();
    let download = tokio::spawn(async move { worker.refresh_subscription("slow".into()).await });
    tokio::time::timeout(std::time::Duration::from_secs(5), received)
        .await
        .unwrap()
        .unwrap();
    let disconnected = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        execute(&inner, Action::Disconnect),
    )
    .await;
    release.send(()).unwrap();
    disconnected
        .expect("download must not block disconnect")
        .unwrap();
    download.await.unwrap().unwrap();
    origin.await.unwrap();
    assert!(!inner.connection.lock().await.connected);
    assert!(
        inner.data.read().await.subscriptions[0]
            .updated_at
            .is_some()
    );
    assert!(
        inner
            .data
            .read()
            .await
            .nodes
            .iter()
            .any(|node| node.name == "Changed")
    );
    let persisted: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("state.json")).unwrap()).unwrap();
    assert!(
        persisted["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["name"] == "Changed")
    );
}

#[tokio::test]
async fn long_notices_and_ipv6_stay_out_of_the_compact_root_menu() {
    let dir = TestDir::new();
    let inner = app(dir.path(), config());
    let mut snapshot = inner.snapshot().await;
    snapshot.connection.connected = true;
    snapshot.connection.exit_geo = Some(geo("US"));
    snapshot.connection.exit_geo.as_mut().unwrap().ip =
        "2001:db8:ffff:ffff:ffff:ffff:ffff:ffff".into();
    snapshot.connection.warning = Some("域名和出口核验错误的详细信息".repeat(100));
    let mut menu = model::menu(&snapshot, false, Some(&"W".repeat(1000)), Utc::now());
    model::update_live(
        &mut menu,
        &snapshot,
        Default::default(),
        None,
        None,
        Utc::now(),
    );
    assert_eq!(menu.len(), 13);
    assert!(
        menu.iter()
            .filter_map(|e| e.children.as_ref())
            .flatten()
            .all(|e| e.children.is_none()),
        "tray choices must be at most one submenu deep"
    );
    assert!(
        menu.iter()
            .all(|entry| !entry.text.contains("2001:") && !entry.text.contains("详细信息"))
    );
    assert!(menu.iter().all(|entry| entry.text.chars().count() <= 20));
    assert!(model::tooltip(&snapshot, None).contains("2001:db8:ffff:ffff:ffff:ffff:ffff:ffff"));
    assert!(entry(&menu, "status").text.contains("需要关注"));
    let ids = menu.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
    snapshot.connection.connected = false;
    model::update_live(
        &mut menu,
        &snapshot,
        Default::default(),
        None,
        None,
        Utc::now(),
    );
    assert_eq!(ids, menu.iter().map(|e| e.id.clone()).collect::<Vec<_>>());
    assert_eq!(entry(&menu, "toggle").action, Some(Action::Connect));
}

#[tokio::test]
async fn cancel_connect_preempts_startup_and_ignores_its_late_completion() {
    let dir = TestDir::new();
    let inner = app(dir.path(), config());
    let mut snapshot = inner.snapshot().await;
    snapshot.connection.starting = true;
    let mut operations = super::operations::Operations::default();
    let start = operations.begin(&Action::Connect).unwrap();
    let menu = model::menu(&snapshot, operations.busy(), None, Utc::now());
    let toggle = entry(&menu, "toggle");
    assert!(toggle.enabled);
    assert_eq!(toggle.action, Some(Action::CancelConnect));
    let cancel = operations.begin(&Action::CancelConnect).unwrap();
    assert!(!operations.finish(start));
    assert!(operations.busy().disconnecting);
    assert!(operations.begin(&Action::CancelConnect).is_none());
    assert!(operations.finish(cancel));
    assert!(!operations.busy().any());
}

#[tokio::test]
async fn tray_mode_submenu_reflects_and_commits_connection_mode() {
    let dir = TestDir::new();
    let inner = app(dir.path(), config());
    let menu = model::menu(&inner.snapshot().await, false, None, Utc::now());
    assert_eq!(entry(&menu, "mode-system").checked, Some(true));
    assert_eq!(entry(&menu, "mode-tun").checked, Some(false));
    assert!(entry(&menu, "modes").text.contains("系统代理"));

    execute(&inner, Action::ConnectionMode(crate::models::ConnectionMode::Tun))
        .await
        .unwrap();
    let snapshot = inner.snapshot().await;
    assert_eq!(snapshot.connection_mode, crate::models::ConnectionMode::Tun);
    let menu = model::menu(&snapshot, false, None, Utc::now());
    assert_eq!(entry(&menu, "mode-system").checked, Some(false));
    assert_eq!(entry(&menu, "mode-tun").checked, Some(true));
    assert!(entry(&menu, "modes").text.contains("TUN"));
}

#[tokio::test]
async fn tray_terminal_proxy_command_tracks_platform_and_active_port() {
    let dir = TestDir::new();
    let mut data = config();
    data.proxy_port = 8899;
    let inner = app(dir.path(), data);
    let mut snapshot = inner.snapshot().await;
    let menu = model::menu(&snapshot, false, None, Utc::now());
    let copy_item = entry(&menu, "copy-terminal-proxy");
    assert!(copy_item.enabled);
    assert_eq!(copy_item.action, Some(Action::CopyTerminalProxy));

    snapshot.platform = "macos".into();
    assert!(model::terminal_proxy_command(&snapshot).contains("export http_proxy=\"http://127.0.0.1:8899\""));

    snapshot.connection.proxy_port = Some(9911);
    snapshot.platform = "windows".into();
    let win_cmd = model::terminal_proxy_command(&snapshot);
    assert!(win_cmd.contains("$env:http_proxy=\"http://127.0.0.1:9911\""));
    assert!(win_cmd.contains("$env:all_proxy=\"socks5h://127.0.0.1:9911\""));
}

#[test]
fn windows_tray_opens_window_on_left_click_and_keeps_menu_on_right_click() {
    use tauri::{
        PhysicalPosition, Rect,
        tray::{MouseButton, MouseButtonState, TrayIconEvent, TrayIconId},
    };

    assert!(!super::show_menu_on_left_click(true));
    assert!(super::show_menu_on_left_click(false));

    let click = |button: MouseButton, button_state: MouseButtonState| TrayIconEvent::Click {
        id: TrayIconId::new("main"),
        position: PhysicalPosition::new(0.0, 0.0),
        rect: Rect::default(),
        button,
        button_state,
    };

    assert!(super::should_show_window_on_tray_event(
        true,
        &click(MouseButton::Left, MouseButtonState::Up)
    ));
    assert!(!super::should_show_window_on_tray_event(
        true,
        &click(MouseButton::Left, MouseButtonState::Down)
    ));
    assert!(!super::should_show_window_on_tray_event(
        true,
        &click(MouseButton::Right, MouseButtonState::Up)
    ));
    assert!(!super::should_show_window_on_tray_event(
        true,
        &click(MouseButton::Middle, MouseButtonState::Up)
    ));
    assert!(!super::should_show_window_on_tray_event(
        true,
        &TrayIconEvent::DoubleClick {
            id: TrayIconId::new("main"),
            position: PhysicalPosition::new(0.0, 0.0),
            rect: Rect::default(),
            button: MouseButton::Left,
        }
    ));
    assert!(!super::should_show_window_on_tray_event(
        true,
        &TrayIconEvent::Enter {
            id: TrayIconId::new("main"),
            position: PhysicalPosition::new(0.0, 0.0),
            rect: Rect::default(),
        }
    ));
    assert!(!super::should_show_window_on_tray_event(
        false,
        &click(MouseButton::Left, MouseButtonState::Up)
    ));
}

#[tokio::test]
async fn tray_exposes_outbound_nic_inside_modes_submenu_and_clears_it() {
    let dir = TestDir::new();
    let mut data = config();
    data.default_outbound_interface = Some("en5".into());
    data.connection_mode = crate::models::ConnectionMode::Tun;
    let inner = app(dir.path(), data);
    let mut snapshot = inner.snapshot().await;
    let menu = model::menu(&snapshot, false, None, Utc::now());
    assert_eq!(menu.len(), 13);
    assert!(menu.iter().all(|e| e.text.chars().count() <= 20));
    assert!(
        menu.iter()
            .filter_map(|e| e.children.as_ref())
            .flatten()
            .all(|e| e.children.is_none() && e.text.chars().count() <= 20)
    );
    assert_eq!(entry(&menu, "outbound-nic").text, "出站网卡 · en5");
    assert!(entry(&menu, "clear-outbound-nic").enabled);
    assert!(model::tooltip(&snapshot, None).contains(" · 网卡 en5"));

    // Clear action is disabled while TUN is connected.
    snapshot.connection.connected = true;
    let menu_conn = model::menu(&snapshot, false, None, Utc::now());
    assert!(!entry(&menu_conn, "clear-outbound-nic").enabled);

    execute(&inner, Action::ClearDefaultOutboundInterface)
        .await
        .unwrap();
    let after = inner.snapshot().await;
    assert_eq!(after.default_outbound_interface, None);
    let menu_after = model::menu(&after, false, None, Utc::now());
    assert_eq!(entry(&menu_after, "outbound-nic").text, "出站网卡 · 跟随系统");
    assert!(!model::tooltip(&after, None).contains(" · 网卡 "));
}
