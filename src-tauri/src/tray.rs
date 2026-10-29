use crate::models::{AppSnapshot, RouteMode};
use crate::state::AppState;
use anyhow::Result;
use std::time::Duration;
#[cfg(target_os = "macos")]
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Manager, Wry};

struct TrayState {
    tray: TrayIcon,
    status: MenuItem<Wry>,
    detail: MenuItem<Wry>,
    toggle: MenuItem<Wry>,
}

pub fn setup(app: &AppHandle) -> Result<()> {
    let status = MenuItem::with_id(
        app,
        "status",
        "SwanRoute · 正在读取状态",
        false,
        None::<&str>,
    )?;
    let detail = MenuItem::with_id(app, "detail", "直连", false, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "连接", true, None::<&str>)?;
    let show = MenuItem::with_id(app, "show", "打开主窗口", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出 SwanRoute", true, None::<&str>)?;
    let separator_one = PredefinedMenuItem::separator(app)?;
    let separator_two = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &detail,
            &separator_one,
            &toggle,
            &show,
            &separator_two,
            &quit,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("main")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .tooltip("SwanRoute");
    #[cfg(target_os = "macos")]
    {
        builder = builder.icon(tray_template_icon()).icon_as_template(true);
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let tray = builder
        .on_menu_event(|app, event| match event.id().as_ref() {
            "toggle" => {
                let _ = app.state::<TrayState>().toggle.set_enabled(false);
                let app = app.clone();
                let inner = app.state::<AppState>().inner.clone();
                tauri::async_runtime::spawn(async move {
                    let connected = inner.connection.lock().await.connected;
                    let result = if connected {
                        inner.disconnect().await.map(|_| ())
                    } else {
                        inner.connect().await.map(|_| ())
                    };
                    if result.is_err() {
                        show_main_window(&app);
                    }
                });
            }
            "show" => show_main_window(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;

    app.manage(TrayState {
        tray,
        status,
        detail,
        toggle,
    });
    start_status_updates(app.clone());
    Ok(())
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

fn start_status_updates(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut previous = String::new();
        loop {
            let snapshot = {
                let state = app.state::<AppState>();
                state.inner.snapshot().await
            };
            let info = tray_text(&snapshot);
            let signature = format!(
                "{}|{}|{}|{}",
                info.status, info.detail, info.toggle, info.enabled
            );
            if signature != previous {
                previous = signature;
                let state = app.state::<TrayState>();
                let _ = state.status.set_text(&info.status);
                let _ = state.detail.set_text(&info.detail);
                let _ = state.toggle.set_text(&info.toggle);
                let _ = state.toggle.set_enabled(info.enabled);
                let _ = state
                    .tray
                    .set_tooltip(Some(format!("{}\n{}", info.status, info.detail)));
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

struct TrayText {
    status: String,
    detail: String,
    toggle: String,
    enabled: bool,
}

fn tray_text(snapshot: &AppSnapshot) -> TrayText {
    let connection = &snapshot.connection;
    let transport = if snapshot.connection_mode == crate::models::ConnectionMode::Tun {
        "TUN"
    } else {
        "系统代理"
    };
    if connection.starting {
        return TrayText {
            status: "SwanRoute · 正在连接".into(),
            detail: "正在核验出口".into(),
            toggle: "正在连接".into(),
            enabled: false,
        };
    }
    if connection.connected {
        let route = active_route(snapshot);
        let detail = format!(
            "{} · {} · ↑ {}  ↓ {}",
            route,
            transport,
            format_rate(connection.upload_bps),
            format_rate(connection.download_bps)
        );
        return TrayText {
            status: if connection.error.is_some() {
                "SwanRoute · 连接异常".into()
            } else {
                "SwanRoute · 已连接".into()
            },
            detail,
            toggle: "断开连接".into(),
            enabled: !snapshot.scan.running,
        };
    }
    TrayText {
        status: "SwanRoute · 已断开".into(),
        detail: format!("直连 · {} · 托盘常驻", transport),
        toggle: if snapshot.scan.running {
            "正在测速".into()
        } else {
            "连接".into()
        },
        enabled: !snapshot.scan.running,
    }
}

fn active_route(snapshot: &AppSnapshot) -> String {
    if snapshot.mode == RouteMode::RuleDirect {
        return snapshot
            .direct_exit
            .as_ref()
            .map(|exit| exit.country_code.to_ascii_uppercase())
            .unwrap_or_else(|| "直连".into());
    }
    snapshot
        .connection
        .exit_country
        .as_deref()
        .map(str::to_ascii_uppercase)
        .or_else(|| selected_route(snapshot))
        .unwrap_or_else(|| "未知出口".into())
}

fn selected_route(snapshot: &AppSnapshot) -> Option<String> {
    snapshot
        .selected_region
        .as_deref()
        .map(str::to_ascii_uppercase)
        .or_else(|| {
            snapshot
                .selected_node_id
                .as_deref()
                .and_then(|id| snapshot.nodes.iter().find(|node| node.id == id))
                .and_then(|node| node.geo.as_ref())
                .map(|geo| geo.country_code.to_ascii_uppercase())
        })
}

fn format_rate(value: Option<u64>) -> String {
    let Some(value) = value else {
        return "—".into();
    };
    if value < 1024 {
        format!("{value} B/s")
    } else if value < 1024 * 1024 {
        format!("{:.1} KB/s", value as f64 / 1024.0)
    } else {
        format!("{:.1} MB/s", value as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(target_os = "macos")]
fn tray_template_icon() -> Image<'static> {
    tauri::include_image!("./icons/tray-template.png")
}
