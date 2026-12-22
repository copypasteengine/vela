mod data;
mod icons;
mod model;
mod native;
mod operations;
mod platform;
#[cfg(feature = "tray-smoke")]
pub(crate) mod smoke;
#[cfg(test)]
mod tests;

use crate::{
    models::{DefaultExitMode, RegionPinInput, SelectRegionInput},
    state::{AppInner, AppState},
    sync_util::MutexExt,
};
use anyhow::Result;
use model::{Action, Page};
use native::{Binding, NativeMenu};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Emitter, Manager,
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tokio::sync::Notify;

struct TrayState {
    operations: Mutex<operations::Operations>,
    route: Mutex<data::ActiveRoute>,
    wake: Notify,
    bindings: Mutex<HashMap<String, Binding>>,
    feedback: Mutex<Option<Feedback>>,
    notice: Mutex<Option<TrayNotice>>,
    next_notice: AtomicU64,
}
struct Feedback {
    message: String,
    error: bool,
    until: Option<Instant>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrayNotice {
    id: u64,
    page: Option<Page>,
    message: Option<String>,
    error: bool,
}

// The event only wakes the webview. A pending notice survives startup and
// hidden windows, so navigation or an error cannot be lost before JS listens.
#[tauri::command]
pub(crate) fn take_tray_notice(app: AppHandle) -> Option<TrayNotice> {
    app.state::<TrayState>().notice.lock_recover().take()
}
fn notice(app: &AppHandle, page: Option<Page>, message: Option<String>, error: bool) {
    let state = app.state::<TrayState>();
    let mut pending = state.notice.lock_recover();
    let id = state.next_notice.fetch_add(1, Ordering::SeqCst);
    let previous = pending.take();
    let previous_page = previous.as_ref().and_then(|notice| notice.page);
    let (message, error) = if message.is_some() {
        (message, error)
    } else {
        previous
            .map(|notice| (notice.message, notice.error))
            .unwrap_or((None, false))
    };
    *pending = Some(TrayNotice {
        id,
        page: page.or(previous_page),
        message,
        error,
    });
    drop(pending);
    let _ = app.emit("vela://tray", ());
}

fn show_menu_on_left_click(is_windows: bool) -> bool {
    !is_windows
}

fn should_show_window_on_tray_event(is_windows: bool, event: &TrayIconEvent) -> bool {
    is_windows
        && matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        )
}

pub fn setup(app: &AppHandle) -> Result<()> {
    let snapshot = tauri::async_runtime::block_on(app.state::<AppState>().inner.snapshot());
    let entries = model::menu(&snapshot, false, None, chrono::Utc::now());
    let menu = NativeMenu::new(app, &entries)?;
    #[cfg(feature = "tray-smoke")]
    if smoke::directory().is_some() {
        app.manage(smoke::MenuHandle(menu.menu.clone()));
    }
    app.manage(TrayState {
        operations: Mutex::new(operations::Operations::default()),
        route: Mutex::new(data::ActiveRoute::default()),
        wake: Notify::new(),
        bindings: Mutex::new(menu.bindings()),
        feedback: Mutex::new(None),
        notice: Mutex::new(None),
        next_notice: AtomicU64::new(1),
    });
    let mut builder = TrayIconBuilder::with_id("main")
        .menu(&menu.menu)
        .show_menu_on_left_click(show_menu_on_left_click(cfg!(target_os = "windows")))
        .tooltip("Vela");
    #[cfg(target_os = "macos")]
    {
        builder = builder
            .icon(icons::image(icons::Status::Disconnected))
            .icon_as_template(true);
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder = builder.icon(icons::image(icons::Status::Disconnected));
    }
    let tray = builder
        .on_menu_event(|app, event| handle_event(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            if should_show_window_on_tray_event(cfg!(target_os = "windows"), &event) {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    start_route_updates(app.clone());
    struct Presentation {
        entries: Vec<model::Entry>,
        icon: icons::Status,
        tooltip: String,
    }
    let pending = Arc::new(Mutex::new(None::<Presentation>));
    let native_pending = pending.clone();
    let native_app = app.clone();
    let native_inner = app.state::<AppState>().inner.clone();
    let mut native_menu = menu;
    let mut icon = icons::Status::Disconnected;
    let mut tooltip = String::new();
    platform::start_menu_updates(move || {
        if native_inner.shutting_down.load(Ordering::SeqCst) {
            return false;
        }
        let Some(next) = native_pending.lock_recover().take() else {
            return true;
        };
        if next.icon != icon
            && tray
                .set_icon_with_as_template(Some(icons::image(next.icon)), cfg!(target_os = "macos"))
                .is_ok()
        {
            icon = next.icon;
        }
        match native_menu.update(&native_app, &next.entries, !platform::tracking_on_main()) {
            Ok(()) => {
                *native_app.state::<TrayState>().bindings.lock_recover() = native_menu.bindings()
            }
            Err(error) => eprintln!("更新托盘菜单失败：{error}"),
        }
        if tooltip != next.tooltip && tray.set_tooltip(Some(&next.tooltip)).is_ok() {
            tooltip = next.tooltip;
        }
        true
    })?;
    let app = app.clone();
    // Compute the latest presentation off the UI thread. Coalesce pending
    // snapshots; native timers apply only changed properties during popup loops.
    tauri::async_runtime::spawn(async move {
        let inner = app.state::<AppState>().inner.clone();
        let mut cache = data::SnapshotCache::new(&inner).await;
        let mut entries = entries;
        let mut previous_key = None;
        let mut catalogue_at = Instant::now();
        loop {
            if inner.shutting_down.load(Ordering::SeqCst) {
                break;
            }
            let state = app.state::<TrayState>();
            let (snapshot, changed) = cache.refresh(&inner).await;
            let (feedback, failed) = {
                let mut value = state.feedback.lock_recover();
                if value
                    .as_ref()
                    .is_some_and(|v| v.until.is_some_and(|until| until <= Instant::now()))
                {
                    *value = None;
                }
                (
                    value
                        .as_ref()
                        .filter(|v| v.error)
                        .map(|v| v.message.clone()),
                    value.as_ref().is_some_and(|v| v.error),
                )
            };
            let busy = state.operations.lock_recover().busy();
            let key = (
                busy,
                snapshot.scan.running,
                snapshot.scan.background,
                snapshot.connection.connected,
                snapshot.connection.starting,
                snapshot.connection.helper_installed,
                snapshot.connection.helper_outdated,
                snapshot.connection_mode,
                snapshot.proxy_port,
                snapshot.connection.proxy_port,
                snapshot.default_outbound_interface.clone(),
            );
            if changed
                || previous_key.as_ref() != Some(&key)
                || catalogue_at.elapsed() >= Duration::from_secs(30)
            {
                entries = model::menu(snapshot, busy, feedback.as_deref(), chrono::Utc::now());
                catalogue_at = Instant::now();
                previous_key = Some(key);
            }
            let route = state.route.lock_recover().clone();
            let active = route.current(snapshot, inner.exit_check_revision.load(Ordering::SeqCst));
            model::update_live(
                &mut entries,
                snapshot,
                busy,
                feedback.as_deref(),
                active,
                chrono::Utc::now(),
            );
            *pending.lock_recover() = Some(Presentation {
                entries: entries.clone(),
                icon: icons::status(snapshot, busy, failed, active),
                tooltip: model::tooltip(snapshot, active),
            });
            tokio::select! {
                _ = state.wake.notified() => {}, _ = inner.tray_notify.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
        }
    });
    Ok(())
}

fn handle_event(app: &AppHandle, id: &str) {
    let state = app.state::<TrayState>();
    let binding = state.bindings.lock_recover().get(id).cloned();
    let Some(binding) = binding else {
        return;
    };
    // Native check items toggle before emitting the event. Restore the committed
    // value immediately; the next snapshot checks the newly committed choice.
    if let Some((item, checked)) = binding.check {
        let _ = item.set_checked(checked);
    }
    if !binding.enabled {
        return;
    }
    match binding.action {
        Action::Show(page) => {
            show_main_window(app);
            let feedback = state.feedback.lock_recover();
            let detail = feedback.as_ref().filter(|_| id == "status");
            notice(
                app,
                Some(page),
                detail.map(|f| f.message.clone()),
                detail.is_some_and(|f| f.error),
            );
        }
        Action::CopyTerminalProxy => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let snapshot = app.state::<AppState>().inner.snapshot().await;
                let command = model::terminal_proxy_command(&snapshot);
                let result = app
                    .clipboard()
                    .write_text(command)
                    .map(|_| "终端代理命令已复制".to_string())
                    .map_err(|error| anyhow::anyhow!("写入剪贴板失败：{error}"));
                feedback(&app, result);
            });
        }
        Action::Quit => app.exit(0),
        action => {
            queue_action(app, action);
        }
    }
}
fn queue_action(app: &AppHandle, action: Action) {
    let state = app.state::<TrayState>();
    let operation = state.operations.lock_recover().begin(&action);
    let Some(id) = operation else {
        notice(app, None, Some("正在执行上一项操作，请稍候".into()), false);
        return;
    };
    *state.feedback.lock_recover() = None;
    state.wake.notify_one();
    let inner = app.state::<AppState>().inner.clone();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = execute(&inner, action).await;
        let state = app.state::<TrayState>();
        if state.operations.lock_recover().finish(id) { feedback(&app, result); }
        state.wake.notify_one();
    });
}
pub(crate) fn handle_shortcut(app: &AppHandle, action: crate::shortcuts::Action) {
    if app.try_state::<TrayState>().is_none() { return; }
    if action == crate::shortcuts::Action::Show { show_main_window(app); return; }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let inner = &app.state::<AppState>().inner;
        if inner.shutting_down.load(Ordering::SeqCst) { return; }
        let action = match action {
            crate::shortcuts::Action::Connection => {
                let connection = inner.connection.lock().await;
                if connection.starting { Action::CancelConnect }
                else if connection.connected { Action::Disconnect }
                else { Action::Connect }
            }
            crate::shortcuts::Action::Policy => {
                use crate::models::RoutingPolicy;
                let snapshot = inner.snapshot().await;
                let policy = if snapshot.direct_only { RoutingPolicy::Direct } else if snapshot.global_proxy { RoutingPolicy::Global } else { RoutingPolicy::Split };
                Action::Policy(match policy { RoutingPolicy::Split => RoutingPolicy::Global, RoutingPolicy::Global => RoutingPolicy::Direct, RoutingPolicy::Direct => RoutingPolicy::Split })
            }
            crate::shortcuts::Action::Show => return,
        };
        queue_action(&app, action);
    });
}
async fn execute(inner: &Arc<AppInner>, action: Action) -> Result<String> {
    let result = match action {
        Action::Connect => inner.connect().await?,
        Action::Disconnect | Action::CancelConnect => inner.disconnect().await?,
        Action::AutoExit => inner.set_default_exit_mode(DefaultExitMode::Auto).await?,
        Action::Region(code) => inner.select_region(SelectRegionInput { code }).await?,
        Action::Pin(region, node_id) => {
            inner
                .set_region_pin(RegionPinInput { region, node_id })
                .await?
        }
        Action::Policy(policy) => inner.set_routing_policy(policy).await?,
        Action::ConnectionMode(mode) => inner.set_connection_mode(mode).await?,
        Action::ClearDefaultOutboundInterface => inner.set_default_outbound_interface(None).await?,
        Action::Show(_) | Action::Quit | Action::CopyTerminalProxy => {
            anyhow::bail!("无效的后台托盘操作")
        }
    };
    Ok(result.message.unwrap_or_else(|| "设置已更新".into()))
}

pub fn show_main_window(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    let _ = app.emit("vela://visibility", true);
}
pub fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    if let Some(state) = app.try_state::<AppState>() {
        let _ = state.inner.set_telemetry_demand(0);
        state.inner.set_log_demand(false);
    }
    let _ = app.emit("vela://visibility", false);
    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
}

fn feedback(app: &AppHandle, result: Result<String>) {
    let (message, error) = match result {
        Ok(message) => (message, false),
        Err(error) => (format!("操作失败：{error}"), true),
    };
    let state = app.state::<TrayState>();
    *state.feedback.lock_recover() = Some(Feedback {
        message: message.clone(),
        error,
        until: (!error).then(|| Instant::now() + Duration::from_secs(5)),
    });
    state.wake.notify_one();
    // The menu retains errors for review. Background failures do not steal focus.
    notice(app, None, Some(message), error);
}
fn start_route_updates(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let inner = app.state::<AppState>().inner.clone();
        loop {
            if inner.shutting_down.load(Ordering::SeqCst) {
                break;
            }
            let connection = inner.connection.lock().await.clone();
            let revision = inner.exit_check_revision.load(Ordering::SeqCst);
            let controller = inner.runtime_controller.lock_recover().clone();
            let mut route = data::ActiveRoute::default();
            if connection.connected {
                if let Some(controller) = &controller {
                    let result = async {
                        let client = crate::mihomo_api::client()?;
                        let response = client
                            .get(format!(
                                "http://127.0.0.1:{}/proxies/PIN-CURRENT",
                                controller.port
                            ))
                            .bearer_auth(&controller.secret)
                            .send()
                            .await?
                            .error_for_status()?;
                        let value: crate::mihomo_api::ProxyInfo = response.json().await?;
                        Ok::<_, anyhow::Error>(value.now)
                    }
                    .await;
                    if let Ok(node) = result {
                        route = data::ActiveRoute {
                            view: Some(crate::models::StrategyExitView {
                                rule_id: None,
                                group_name: Some("PIN-CURRENT".into()),
                                error: if node.as_deref() == Some("REJECT") {
                                    Some("默认代理地区暂无可用节点，相关流量已阻断".into())
                                } else if node.is_none() {
                                    Some("内核尚未选出默认节点".into())
                                } else {
                                    None
                                },
                                active_node: node,
                                country_code: None,
                                last_verified_ip: None,
                                last_verified_at: None,
                                delay_ms: None,
                            }),
                            session: connection.started_at,
                            revision,
                            updated: Some(Instant::now()),
                        };
                    }
                }
            }
            if inner.runtime_controller.lock_recover().as_ref() == controller.as_ref()
                && inner.exit_check_revision.load(Ordering::SeqCst) == revision
            {
                *app.state::<TrayState>().route.lock_recover() = route;
                app.state::<TrayState>().wake.notify_one();
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}
