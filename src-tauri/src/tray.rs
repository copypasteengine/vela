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
    models::{RegionPinInput, SelectRegionInput},
    state::{AppInner, AppState},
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
use tauri::{AppHandle, Emitter, Manager, tray::TrayIconBuilder};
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
    app.state::<TrayState>().notice.lock().unwrap().take()
}
fn notice(app: &AppHandle, page: Option<Page>, message: Option<String>, error: bool) {
    let state = app.state::<TrayState>();
    let mut pending = state.notice.lock().unwrap();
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
    let _ = app.emit("pinroute://tray", ());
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
        .show_menu_on_left_click(true)
        .tooltip("PinRoute");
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
        .build(app)?;
    start_route_updates(app.clone());
    let app = app.clone();
    // Native popup loops can defer main-thread menu setters until dismissal
    // (notably on Windows). Keep those waits off Tokio's network workers.
    tauri::async_runtime::spawn_blocking(move || {
        tauri::async_runtime::block_on(async move {
            let inner = app.state::<AppState>().inner.clone();
            let mut cache = data::SnapshotCache::new(&inner).await;
            let mut menu = menu;
            let mut entries = entries;
            let mut tooltip = String::new();
            let mut icon = icons::Status::Disconnected;
            let mut previous_key = None;
            let mut catalogue_at = Instant::now();
            loop {
                if inner.shutting_down.load(Ordering::SeqCst) {
                    break;
                }
                let state = app.state::<TrayState>();
                let (snapshot, changed) = cache.refresh(&inner).await;
                let (feedback, failed) = {
                    let mut value = state.feedback.lock().unwrap();
                    if value
                        .as_ref()
                        .is_some_and(|v| v.until.is_some_and(|until| until <= Instant::now()))
                    {
                        *value = None;
                    }
                    (
                        value.as_ref().map(|v| v.message.clone()),
                        value.as_ref().is_some_and(|v| v.error),
                    )
                };
                let busy = state.operations.lock().unwrap().busy();
                let key = (
                    busy,
                    snapshot.scan.running,
                    snapshot.scan.background,
                    snapshot.connection.connected,
                    snapshot.connection.starting,
                    snapshot.connection.helper_installed,
                    snapshot.connection.helper_outdated,
                );
                if changed
                    || previous_key != Some(key)
                    || catalogue_at.elapsed() >= Duration::from_secs(30)
                {
                    entries = model::menu(snapshot, busy, feedback.as_deref(), chrono::Utc::now());
                    catalogue_at = Instant::now();
                    previous_key = Some(key);
                }
                let route = state.route.lock().unwrap().clone();
                let active =
                    route.current(snapshot, inner.exit_check_revision.load(Ordering::SeqCst));
                model::update_live(
                    &mut entries,
                    snapshot,
                    busy,
                    feedback.as_deref(),
                    active,
                    chrono::Utc::now(),
                );
                let next_icon = icons::status(snapshot, busy, failed, active);
                if next_icon != icon {
                    if tray
                        .set_icon_with_as_template(
                            Some(icons::image(next_icon)),
                            cfg!(target_os = "macos"),
                        )
                        .is_ok()
                    {
                        icon = next_icon;
                    }
                }
                if next_icon == icons::Status::Warning {
                    if let Some(details) = entries.iter_mut().find(|e| e.id == "details") {
                        details.text = "连接详情 · 有提示".into();
                    }
                }
                let allow_structure = !platform::menu_tracking(&app);
                match menu.update(&app, &entries, allow_structure) {
                    Ok(()) => {
                        *state.bindings.lock().unwrap() = menu.bindings();
                    }
                    Err(error) => eprintln!("更新托盘菜单失败：{error}"),
                }
                let next_tooltip = model::tooltip(&entries);
                if tooltip != next_tooltip && tray.set_tooltip(Some(&next_tooltip)).is_ok() {
                    tooltip = next_tooltip;
                }
                tokio::select! {
                    _ = state.wake.notified() => {}, _ = inner.tray_notify.notified() => {},
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
            }
        })
    });
    Ok(())
}

fn handle_event(app: &AppHandle, id: &str) {
    let state = app.state::<TrayState>();
    let binding = state.bindings.lock().unwrap().get(id).cloned();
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
            let feedback = state.feedback.lock().unwrap();
            let detail = feedback.as_ref().filter(|_| id == "activity");
            notice(
                app,
                Some(page),
                detail.map(|f| f.message.clone()),
                detail.is_some_and(|f| f.error),
            );
        }
        Action::Quit => app.exit(0),
        Action::CopyExit => {
            let inner = app.state::<AppState>().inner.clone();
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                use tauri_plugin_clipboard_manager::ClipboardExt;
                let snapshot = inner.snapshot().await;
                let result = model::measured_exit(&snapshot)
                    .ok_or_else(|| anyhow::anyhow!("暂无可复制的实测出口"))
                    .and_then(|geo| {
                        app.clipboard()
                            .write_text(geo.ip.clone())
                            .map_err(Into::into)
                    })
                    .map(|_| "已复制最近实测出口 IP".to_string());
                feedback(&app, result);
            });
        }
        action => {
            let Some(id) = state.operations.lock().unwrap().begin(&action) else {
                return;
            };
            *state.feedback.lock().unwrap() = None;
            state.wake.notify_one();
            let inner = app.state::<AppState>().inner.clone();
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let result = execute(&inner, action).await;
                let state = app.state::<TrayState>();
                if state.operations.lock().unwrap().finish(id) {
                    feedback(&app, result);
                }
                state.wake.notify_one();
            });
        }
    }
}
async fn execute(inner: &Arc<AppInner>, action: Action) -> Result<String> {
    let result = match action {
        Action::Connect => inner.connect().await?,
        Action::Disconnect => inner.disconnect().await?,
        Action::Verify => {
            inner.refresh_network_exit().await?;
            return Ok("出口核验已完成".into());
        }
        Action::RecheckRegion(code) => return queue_verification(inner, Some(code), None).await,
        Action::RecheckNode(id) => return queue_verification(inner, None, Some(id)).await,
        Action::Region(code) => inner.select_region(SelectRegionInput { code }).await?,
        Action::Pin(region, node_id) => {
            inner
                .set_region_pin(RegionPinInput { region, node_id })
                .await?
        }
        Action::Policy(policy) => inner.set_routing_policy(policy).await?,
        Action::Fallback(fallback) => inner.set_fallback(fallback).await?,
        Action::Mode(mode) => inner.set_connection_mode(mode).await?,
        Action::Refresh(id) => inner.refresh_subscription(id).await?,
        Action::Show(_) | Action::Quit | Action::CopyExit => anyhow::bail!("无效的后台托盘操作"),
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
}
pub fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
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
    *state.feedback.lock().unwrap() = Some(Feedback {
        message: message.clone(),
        error,
        until: (!error).then(|| Instant::now() + Duration::from_secs(5)),
    });
    state.wake.notify_one();
    // The menu retains errors for review. Background failures do not steal focus.
    notice(app, None, Some(message), error);
}
async fn queue_verification(
    inner: &Arc<AppInner>,
    region: Option<String>,
    node_id: Option<String>,
) -> Result<String> {
    let ids = {
        let data = inner.data.read().await;
        data.nodes
            .iter()
            .filter(|node| {
                data.node_available(node)
                    && (node_id.as_deref() == Some(&node.id)
                        || region.as_ref().is_some_and(|code| {
                            node.geo
                                .as_ref()
                                .is_some_and(|g| g.country_code.eq_ignore_ascii_case(code))
                                || data.region_pins.get(code) == Some(&node.id)
                        }))
            })
            .map(|node| node.id.clone())
            .collect::<Vec<_>>()
    };
    anyhow::ensure!(!ids.is_empty(), "没有可复核的节点，请检查节点来源是否启用");
    {
        let mut queue = inner.verification_queue.lock().await;
        for id in ids.iter().rev() {
            queue.retain(|existing| existing != id);
            queue.push_front(id.clone());
        }
    }
    inner.maintenance_notify.notify_one();
    inner.tray_notify.notify_one();
    inner.start_queued_verification().await?;
    Ok(format!(
        "已安排 {} 个节点重新核验，进度可在托盘查看",
        ids.len()
    ))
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
            let controller = inner.runtime_controller.lock().unwrap().clone();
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
                                    Some("默认代理地区暂无可用线路，相关流量已阻断".into())
                                } else if node.is_none() {
                                    Some("内核尚未选出默认线路".into())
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
            if inner.runtime_controller.lock().unwrap().as_ref() == controller.as_ref()
                && inner.exit_check_revision.load(Ordering::SeqCst) == revision
            {
                *app.state::<TrayState>().route.lock().unwrap() = route;
                app.state::<TrayState>().wake.notify_one();
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}
