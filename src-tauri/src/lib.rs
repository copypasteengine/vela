mod app;
mod commands;
mod config;
mod core;
mod core_manager;
#[cfg(target_os = "macos")]
mod dock_icon;
mod geo;
mod helper;
mod launch;
mod local_core;
mod manual;
mod mihomo_api;
mod models;
mod nodes;
mod state;
mod storage;
mod subscription;
mod system_proxy;
mod tray;

use pinroute_ipc::HelperCommand;
use state::AppState;
use std::time::Duration;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            crate::tray::show_main_window(app);
        }))
        .setup(|app| {
            let state = AppState::new(app.handle())?;
            let _ = crate::launch::refresh_autostart_path();
            let silent_start = tauri::async_runtime::block_on(async {
                state.inner.data.read().await.silent_start
            });
            let hide_on_start = (crate::launch::launched_by_autostart() && silent_start)
                || std::env::args_os().any(|arg| arg == "--silent");
            let inner = state.inner.clone();
            inner.start_direct_exit_monitor();
            inner.start_core_update_monitor();
            app.manage(state);
            #[cfg(target_os = "macos")]
            crate::dock_icon::apply();
            crate::tray::setup(app.handle())?;
            if hide_on_start {
                crate::tray::hide_main_window(app.handle());
            } else {
                crate::tray::show_main_window(app.handle());
            }
            tauri::async_runtime::spawn(async move {
                if let Ok(status) = crate::helper::status(&inner.helper_token).await {
                    if status.running {
                        let _ = crate::helper::request_async(
                            inner.helper_token.clone(),
                            HelperCommand::Stop,
                            Duration::from_secs(5),
                        )
                        .await;
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                crate::tray::hide_main_window(window.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::get_strategy_exits,
            commands::get_rules,
            commands::get_connections,
            commands::get_launch_settings,
            commands::set_autostart,
            commands::set_silent_start,
            commands::quit_app,
            commands::add_subscription,
            commands::refresh_subscription,
            commands::delete_subscription,
            commands::set_subscription_rule_import,
            commands::add_manual_node,
            commands::add_manual_links,
            commands::delete_manual_node,
            commands::set_routing_policy,
            commands::set_fallback,
            commands::select_region,
            commands::set_region_pin,
            commands::save_rule,
            commands::delete_rule,
            commands::reorder_rule,
            commands::set_connection_mode,
            commands::set_allow_lan,
            commands::set_dns_enhanced,
            commands::set_ipv6_enabled,
            commands::set_theme,
            commands::check_core_update,
            commands::install_core_update,
            commands::recheck_core,
            commands::set_core_update_preferences,
            commands::open_core_dir,
            commands::open_core_releases,
            commands::refresh_direct_exit,
            commands::start_scan,
            commands::cancel_scan,
            commands::connect,
            commands::disconnect,
            commands::check_helper,
            commands::install_helper,
            commands::uninstall_helper,
            commands::helper_logs,
        ])
        .build(tauri::generate_context!())
        .expect("error while building PinRoute")
        .run(|app_handle, event| match event {
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => crate::tray::show_main_window(app_handle),
            tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit => {
                let state = app_handle.state::<AppState>();
                let _ = crate::system_proxy::restore(&state.inner.data_dir);
                if let Some(core) = state.inner.local_core.lock().unwrap().take() {
                    let _ = core.stop();
                }
                let _ = crate::helper::helper_request(
                    &state.inner.helper_token,
                    HelperCommand::Stop,
                    Duration::from_secs(4),
                );
            }
            _ => {}
        });
}
