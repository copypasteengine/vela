//! Opt-in, isolated desktop fixture. Commands can open/inspect menus and change
//! fixture data, but never dispatch menu actions: automation must click the OS UI.
use crate::state::AppState;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
#[cfg(windows)]
use tauri::menu::ContextMenu;
use tauri::{
    Manager,
    menu::{Menu, MenuItemKind, Submenu},
};

pub struct MenuHandle(pub Menu<tauri::Wry>);
#[cfg(windows)]
struct ThemeObservation {
    hwnd: usize,
    system_theme: String,
}
#[cfg(windows)]
type Popup = Box<dyn FnOnce() -> tauri::Result<()> + Send>;
#[cfg(windows)]
struct PendingPopup(std::sync::Mutex<Option<Popup>>);
#[cfg(target_os = "macos")]
static DISMISS_MENU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn directory() -> Option<PathBuf> {
    std::env::var_os("VELA_TRAY_SMOKE_DIR").map(PathBuf::from)
}
pub fn full_ui() -> bool {
    std::env::var("VELA_NATIVE_UI").as_deref() == Ok("1")
}
pub fn setup(app: &tauri::AppHandle, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(target_os = "linux")]
    {
        // GTK's nested popup loop processes GLib sources, while Tauri's outer
        // event queue waits for dismissal. Inspect widgets inside that loop.
        let rows_dir = dir.to_owned();
        gtk::glib::timeout_add_local(Duration::from_millis(100), move || {
            let _ = write(&rows_dir, "native-rows.json", &json!(gtk_rows()));
            gtk::glib::ControlFlow::Continue
        });
    }
    for status in [
        super::icons::Status::Disconnected,
        super::icons::Status::Connected,
        super::icons::Status::Working,
        super::icons::Status::Warning,
    ] {
        let image = super::icons::image(status);
        std::fs::write(dir.join(format!("icon-{status:?}.rgba")), image.rgba())?;
        write(
            dir,
            "icon-size.json",
            &json!([image.width(), image.height()]),
        )?;
    }
    let mut data = crate::test_support::config();
    let geo: crate::models::GeoInfo = serde_json::from_value(json!({
        "ip":"203.0.113.1", "countryCode":"US", "country":"United States",
        "source":"native menu fixture", "checkedAt":chrono::Utc::now()
    }))?;
    data.nodes[0].geo = Some(geo.clone());
    data.nodes[0].latency_ms = Some(42);
    if !dir.join("state.json").exists() {
        data.theme = crate::models::ThemePreference::Dark;
        tauri::async_runtime::block_on(crate::storage::save_state(dir, &data))?;
    }
    // Exercise the same persisted-config/native-theme startup path as the
    // production app. On restart, preserve the configuration saved by commands.
    let data = AppState::load_config(app, dir)?;
    let main = app.get_webview_window("main").context("missing main window")?;
    write(dir, "startup-theme.json", &json!({
        "preference":data.theme,
        "theme":format!("{:?}", main.theme()?).to_lowercase(),
        "visible":main.is_visible()?,
    }))?;
    let mut inner = crate::test_support::app(dir, data);
    Arc::get_mut(&mut inner).unwrap().app_handle = Some(app.clone());
    Arc::get_mut(&mut inner).unwrap().sync_credentials = Arc::new(
        crate::sync_credentials::SyncCredentials::isolated_native_test(format!("app.vela.native-test.{}", dir.file_name().unwrap_or_default().to_string_lossy()))
    );
    *inner.direct_exit.lock().unwrap() = Some(geo);
    tauri::async_runtime::block_on(inner.persist())?;
    app.manage(AppState {
        inner: inner.clone(),
    });
    #[cfg(windows)]
    {
        app.manage(PendingPopup(Default::default()));
        let popup_app = app.clone();
        let popup_dir = dir.to_owned();
        super::platform::start_menu_updates(move || {
            let popup = popup_app.state::<PendingPopup>().0.lock().unwrap().take();
            if let Some(popup) = popup {
                if let Err(error) = popup() {
                    let _ = std::fs::write(popup_dir.join("fatal.txt"), error.to_string());
                    popup_app.exit(1);
                    return false;
                }
            }
            !popup_app.state::<AppState>().inner.shutting_down.load(std::sync::atomic::Ordering::SeqCst)
        })?;
    }
    let _host = tauri::WebviewWindowBuilder::new(
        app,
        "tray-test-host",
        tauri::WebviewUrl::External("about:blank".parse()?),
    )
    .title("Vela native menu fixture")
    .inner_size(320., 100.)
    .position(30., 30.)
    .build()?;
    if full_ui() { _host.hide()?; }
    #[cfg(windows)]
    app.manage(ThemeObservation {
        hwnd: main.hwnd()?.0 as usize,
        system_theme: format!("{:?}", _host.theme()?).to_lowercase(),
    });
    super::setup(app)?;
    crate::shortcuts::setup(app);
    super::show_main_window(app);
    let observer_app = app.clone();
    let observer_dir = dir.to_owned();
    // Retain the Tauri menu in app state and resolve its stable native pointer
    // before tracking starts; Muda borrows its platform wrapper during popup.
    #[cfg(target_os = "macos")]
    let observed_ns_menu = {
        fn menu_ptr(menu: &impl tauri::menu::ContextMenu) -> usize {
            menu.inner_context().ns_menu() as usize
        }
        menu_ptr(&app.state::<MenuHandle>().0)
    };
    super::platform::start_menu_updates(move || {
        if observer_app
            .state::<AppState>()
            .inner
            .shutting_down
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return false;
        }
        if let Err(error) = observe_on_main(
            &observer_app,
            &observer_dir,
            #[cfg(target_os = "macos")]
            observed_ns_menu,
        ) {
            let _ = std::fs::write(observer_dir.join("fatal.txt"), format!("{error:#}"));
            observer_app.exit(1);
            return false;
        }
        true
    })?;
    let app = app.clone();
    let dir = dir.to_owned();
    tauri::async_runtime::spawn(async move {
        let result = serve(&app, &dir).await;
        if let Err(error) = result {
            let _ = std::fs::write(dir.join("fatal.txt"), format!("{error:#}"));
            app.exit(1);
        }
    });
    Ok(())
}
fn write(dir: &Path, name: &str, value: &Value) -> Result<()> {
    let path = dir.join(name);
    let temp = dir.join(format!("{name}.tmp"));
    std::fs::write(&temp, serde_json::to_vec_pretty(value)?)?;
    // On Windows, a concurrent reader polling the destination file can leave it
    // briefly delete-pending (os error 5 / PermissionDenied); retry briefly.
    for attempt in 0..8 {
        let _ = std::fs::remove_file(&path);
        match std::fs::rename(&temp, &path) {
            Ok(()) => return Ok(()),
            Err(err) if attempt < 7 && err.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}
fn items(handles: Vec<MenuItemKind<tauri::Wry>>) -> Result<Vec<Value>> {
    handles
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let mut value = json!({"id": item.id().as_ref(), "index":index});
            match item {
                MenuItemKind::MenuItem(v) => {
                    value["text"] = json!(v.text()?);
                    value["enabled"] = json!(v.is_enabled()?);
                }
                MenuItemKind::Check(v) => {
                    value["text"] = json!(v.text()?);
                    value["enabled"] = json!(v.is_enabled()?);
                    value["checked"] = json!(v.is_checked()?);
                }
                MenuItemKind::Submenu(v) => {
                    value["text"] = json!(v.text()?);
                    value["enabled"] = json!(v.is_enabled()?);
                    value["children"] = json!(items(v.items()?)?);
                    #[cfg(windows)]
                    {
                        value["hmenu"] = json!(v.hpopupmenu()?);
                    }
                }
                _ => {}
            }
            Ok(value)
        })
        .collect()
}
fn submenu(menu: &Menu<tauri::Wry>, id: &str) -> Result<Submenu<tauri::Wry>> {
    fn find(items: Vec<MenuItemKind<tauri::Wry>>, id: &str) -> Result<Option<Submenu<tauri::Wry>>> {
        for item in items {
            if let MenuItemKind::Submenu(sub) = item {
                if sub.id().as_ref() == id {
                    return Ok(Some(sub));
                }
                if let Some(found) = find(sub.items()?, id)? {
                    return Ok(Some(found));
                }
            }
        }
        Ok(None)
    }
    find(menu.items()?, id)?.context("unknown submenu")
}
async fn serve(app: &tauri::AppHandle, dir: &Path) -> Result<()> {
    let inner = app.state::<AppState>().inner.clone();
    let menu = app.state::<MenuHandle>().0.clone();
    let mut last = 0;
    loop {
        if inner
            .shutting_down
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Ok(());
        }
        if let Ok(bytes) = std::fs::read(dir.join("request.json")) {
            let request: Value = serde_json::from_slice(&bytes)?;
            let id = request["id"].as_u64().context("request id")?;
            if id > last {
                last = id;
                match request["command"].as_str().unwrap_or_default() {
                    "open-core-directory" => {
                        let directory = match request["kind"].as_str().unwrap_or_default() {
                            "current" => {
                                let directory = inner.current_core_dir()?;
                                inner.open_current_core_dir()?;
                                directory
                            }
                            "custom" => {
                                inner.open_core_dir()?;
                                inner.core_user_dir.clone()
                            }
                            "unicode" => {
                                let data_dir = dir.join("目录 with spaces");
                                crate::core_manager::open_core_dir(&data_dir)?;
                                crate::core_manager::user_core_dir(&data_dir)
                            }
                            _ => anyhow::bail!("unknown core directory fixture"),
                        };
                        write(dir, "opened-directory.json", &json!({"path":directory}))?;
                    }
                    "shortcuts-save" => {
                        let result = crate::shortcuts::set_shortcuts(app.clone(), serde_json::from_value(request["preferences"].clone())?).await;
                        write(dir, "shortcuts-result.json", &match result { Ok(status) => json!({"status":status}), Err(error) => json!({"error":error}) })?;
                    }
                    "shortcuts-status" => write(dir, "shortcuts-status.json", &serde_json::to_value(crate::shortcuts::get_shortcuts(app.clone()))?)?,
                    "shortcuts-occupy" => {
                        use tauri_plugin_global_shortcut::GlobalShortcutExt;
                        let handle = app.clone();
                        tokio::task::spawn_blocking(move || handle.global_shortcut().register("Ctrl+Alt+Shift+F11")).await??;
                    }
                    "network-diagnostics" => write(dir, "network-diagnostics.json", &serde_json::to_value(inner.network_diagnostics().await?)?)?,
                    "exit-for-restart" => {
                        // Theme restart checks use the normal application exit
                        // path. Tray Quit is still exercised by pointer input
                        // separately, after starting a real core and proxy.
                        write(dir, "ack.json", &json!({"id":id}))?;
                        app.exit(0);
                        return Ok(());
                    }
                    "theme" => {
                        inner.set_theme(serde_json::from_value(request["theme"].clone())?).await?;
                    }
                    "popup" => {
                        let host = app.get_webview_window("tray-test-host").unwrap();
                        host.show()?;
                        host.set_focus()?;
                        let group = request["group"].as_str().unwrap_or("");
                        let sub = if group.is_empty() {
                            None
                        } else {
                            Some(submenu(&menu, group)?)
                        };
                        let root = menu.clone();
                        let popup = move || {
                            let pos = tauri::LogicalPosition::new(10., 10.);
                            if let Some(sub) = sub {
                                host.popup_menu_at(&sub, pos)
                            } else {
                                host.popup_menu_at(&root, pos)
                            }
                        };
                        // A Windows popup must start outside Tauri's user-event
                        // dispatch, just like a real tray callback. Holding that
                        // dispatch open inside TrackPopupMenu can keep queued
                        // events pending and starve low-priority WM_TIMER work.
                        #[cfg(windows)]
                        {
                            *app.state::<PendingPopup>().0.lock().unwrap() = Some(Box::new(popup));
                        }
                        #[cfg(not(windows))]
                        tauri::async_runtime::spawn_blocking(popup);
                    }
                    #[cfg(target_os = "macos")]
                    "dismiss-menu" => DISMISS_MENU.store(true, std::sync::atomic::Ordering::SeqCst),
                    "close" => app.get_webview_window("main").unwrap().close()?,
                    "minimize" => app.get_webview_window("main").unwrap().minimize()?,
                    "catalogue" => {
                        let mut data = inner.data.write().await;
                        let mut node = data.nodes[0].clone();
                        node.id = "native-added-node".into();
                        node.name = "Native added node".into();
                        node.probe_error = None;
                        data.nodes.push(node);
                        drop(data);
                        inner.persist().await?;
                    }
                    "start-core" => {
                        let controller = crate::core::allocate_local_port(0)?;
                        let proxy = crate::core::allocate_local_port(controller)?;
                        let allow_lan = inner.data.read().await.allow_lan;
                        let yaml = if request["configured"].as_bool() == Some(true) {
                            // Profile the actual generated configuration in the native UI,
                            // while keeping OS proxy and privileged TUN takeover disabled.
                            let data = inner.data.read().await.clone();
                            let exit = loop {
                                let port = crate::core::allocate_local_port(proxy)?;
                                if port != controller { break port; }
                            };
                            let config = crate::config::build_runtime_config_with_controller(
                                &data, proxy, false, controller, "native-smoke-fixture", exit, &inner.runtime_dir,
                            )?;
                            inner.runtime_exit_probe_port.store(exit, std::sync::atomic::Ordering::SeqCst);
                            let routes = crate::core::ProbeRoute::allocate(
                                &crate::mihomo_api::ControllerInfo { port: controller, secret: "native-smoke-fixture".into() },
                                &[proxy, controller, exit], 4,
                            )?;
                            let yaml = crate::core::ProbeRoute::attach(&config.yaml, &routes)?;
                            *inner.runtime_probe_routes.lock().unwrap() = routes;
                            yaml
                        } else {
                            format!("mixed-port: {proxy}\nallow-lan: {allow_lan}\nexternal-controller: 127.0.0.1:{controller}\nsecret: native-smoke-fixture\nmode: direct\nrules: ['MATCH,DIRECT']\n")
                        };
                        let path = inner
                            .core
                            .read()
                            .unwrap()
                            .path
                            .clone()
                            .context("missing core")?;
                        let core =
                            crate::local_core::LocalCore::start(&path, &inner.runtime_dir, &yaml)?;
                        core.readiness.wait().await?;
                        write(dir, "core.json", &json!({"pid":core.pid(), "port":proxy}))?;
                        *inner.runtime_readiness.lock().unwrap() = Some(core.readiness.clone());
                        inner.runtime_proxy_port.store(proxy, std::sync::atomic::Ordering::SeqCst);
                        *inner.local_core.lock().unwrap() = Some(core);
                        if full_ui() {
                            // Exercise real traffic streams in the full native application,
                            // using only an explicitly addressed loopback proxy. No OS proxy.
                            let session = chrono::Utc::now();
                            let info = crate::mihomo_api::ControllerInfo { port: controller, secret: "native-smoke-fixture".into() };
                            *inner.runtime_controller.lock().unwrap() = Some(info.clone());
                            let mut connection = inner.connection.lock().await;
                            connection.connected = true;
                            connection.started_at = Some(session);
                            connection.proxy_port = Some(proxy);
                            drop(connection);
                            inner.start_controller_monitor(info, session);
                        }
                        #[cfg(any(target_os = "windows", target_os = "linux"))]
                        if std::env::var("VELA_TRAY_SMOKE_PROXY").as_deref() == Ok("1") {
                            anyhow::ensure!(
                                std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true"),
                                "native system-proxy fixture requires a disposable GitHub runner"
                            );
                            crate::system_proxy::apply(proxy, &inner.data_dir)?;
                            inner
                                .runtime_proxy_port
                                .store(proxy, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                    "quarantine" => {
                        inner.data.write().await.nodes[0].probe_error =
                            Some("native fixture: exit country changed".into());
                        inner.persist().await?;
                    }
                    "reject-pin" => {
                        // Simulate a probe result arriving between rendering and
                        // clicking. The backend must reject this stale choice.
                        let mut data = inner.data.write().await;
                        let node = data
                            .nodes
                            .iter_mut()
                            .find(|n| n.id == "native-added-node")
                            .unwrap();
                        node.probe_error =
                            Some("native fixture: result arrived before click".into());
                    }
                    "dump" => {}
                    "presentation" => {
                        let mode = request["mode"].as_str().unwrap_or("disconnected");
                        let mut connection = inner.connection.lock().await;
                        connection.connected = matches!(mode, "connected" | "warning");
                        connection.starting = mode == "working";
                        connection.error = (mode == "failed").then(|| "原生测试：连接失败".into());
                        connection.warning = (mode == "warning").then(|| {
                            "原生测试：这是很长的连接提示，包含节点域名、请求地址和重试原因。"
                                .repeat(20)
                        });
                        connection.exit_geo = inner.direct_exit.lock().unwrap().clone();
                        drop(connection);
                        inner.tray_notify.notify_one();
                    }
                    "long-feedback" => super::feedback(
                        app,
                        Err(anyhow::anyhow!(
                            "原生测试：订阅地址与节点说明非常长；".repeat(40)
                        )),
                    ),
                    command => anyhow::bail!("unknown fixture command: {command}"),
                }
                write(dir, "ack.json", &json!({"id":id}))?;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
fn observe_on_main(
    app: &tauri::AppHandle,
    dir: &Path,
    #[cfg(target_os = "macos")] observed_ns_menu: usize,
) -> Result<()> {
    let inner = app.state::<AppState>().inner.clone();
    let menu = app.state::<MenuHandle>().0.clone();
    let main = app
        .get_webview_window("main")
        .context("missing main window")?;
    let stage = |name: &str| write(dir, "observer-stage.json", &json!({"stage":name,"at":chrono::Utc::now()}));
    stage("read-backend")?;
    // Never retain backend locks across native calls: these may pump a nested
    // event loop while a routing task is waiting for UI work to finish.
    let data = match inner.data.try_read() { Ok(data) => data.clone(), Err(_) => return Ok(()) };
    let connection = match inner.connection.try_lock() { Ok(connection) => connection.clone(), Err(_) => return Ok(()) };
    stage("read-native-window-and-menu")?;
    let tracking = super::platform::tracking_on_main();
    let mut value = json!({
        "pid":std::process::id(),
        "observedAt":chrono::Utc::now(),
        "visible":main.is_visible()?, "minimized":main.is_minimized()?,
        "themePreference":data.theme,
        "items":items(menu.items()?)?,
        "directOnly":data.direct_only, "globalProxy":data.global_proxy,
        "defaultExitMode":data.default_exit_mode,
        "selectedRegionPin":data.selected_region.as_ref().and_then(|code| data.region_pins.get(code)),
        "connected":connection.connected, "starting":connection.starting,
        "menuTracking":tracking,
        "toggleAction":match app.state::<super::TrayState>().bindings.lock().unwrap().get("toggle").map(|binding| &binding.action) {
            Some(super::model::Action::Connect) => "connect",
            Some(super::model::Action::Disconnect) => "disconnect",
            _ => "unknown",
        },
    });
    stage("read-platform-presentation")?;
    #[cfg(windows)]
    {
        value["hmenu"] = json!(menu.hpopupmenu()?);
        // The external test reads live DWM state. Cache invariant handles and
        // the unmodified system-theme baseline outside native menu tracking.
        let theme = app.state::<ThemeObservation>();
        value["hwnd"] = json!(theme.hwnd);
        value["systemTheme"] = json!(theme.system_theme);
    }
    #[cfg(target_os = "linux")]
    {
        value["rows"] = json!(gtk_rows());
    }
    #[cfg(target_os = "macos")]
    {
        value["platform"] = json!("macos");
        value["nativePresentation"] = app
                .tray_by_id("main")
                .context("missing tray")?
                .with_inner_tray_icon(move |native| {
                    use sha2::Digest;
                    let item = native.ns_status_item().unwrap();
                    let mtm = objc2::MainThreadMarker::new().unwrap();
                    let image = item.button(mtm).and_then(|button| button.image()).unwrap();
                    // tray-icon attaches NSStatusItem.menu only while tracking.
                    // Inspect the retained Tauri menu on its owning thread.
                    let menu = unsafe { &*(observed_ns_menu as *const objc2_app_kit::NSMenu) };
                if DISMISS_MENU.swap(false, std::sync::atomic::Ordering::SeqCst) { menu.cancelTracking(); }
                    if !tracking { menu.update(); }
                    json!({"template":image.isTemplate(), "width":menu.size().width,
                        "height":menu.size().height, "minimumWidth":menu.minimumWidth(),
                        "imageHash":image.TIFFRepresentation().map(|data|format!("{:x}", sha2::Sha256::digest(data.to_vec())))})
                })?;
    }
    write(dir, "native-state.json", &value)?;
    stage("complete")?;
    Ok(())
}
#[cfg(target_os = "linux")]
fn gtk_rows() -> Vec<Value> {
    use gtk::prelude::*;
    fn label(widget: &gtk::Widget) -> Option<String> {
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            return Some(label.text().to_string());
        }
        widget
            .downcast_ref::<gtk::Container>()?
            .children()
            .iter()
            .find_map(label)
    }
    fn walk(widget: &gtk::Widget, rows: &mut Vec<Value>) {
        if !widget.is_visible() {
            return;
        }
        if let Some(item) = widget.downcast_ref::<gtk::MenuItem>() {
            if let Some(top) = widget.toplevel() {
                if let Some(window) = top.downcast_ref::<gtk::Window>() {
                    if let Some((x, y)) = widget.translate_coordinates(window, 0, 0) {
                        let (wx, wy) = window.position();
                        let a = widget.allocation();
                        // Submenu headings use a box containing a label and
                        // arrow, so GtkMenuItem.label() is None for those rows.
                        let text = item
                            .label()
                            .map(|s| s.to_string())
                            .or_else(|| label(widget));
                        rows.push(json!({"text":text,"x":wx+x,"y":wy+y,"width":a.width(),"height":a.height()}));
                    }
                }
            }
        }
        if let Some(container) = widget.downcast_ref::<gtk::Container>() {
            for child in container.children() {
                walk(&child, rows);
            }
        }
    }
    let mut rows = Vec::new();
    for window in gtk::Window::list_toplevels() {
        walk(&window, &mut rows);
    }
    rows
}
