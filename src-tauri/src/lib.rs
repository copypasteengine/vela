mod app;
mod backup;
mod capacity;
mod commands;
mod config;
mod connection_actions;
mod core;
mod core_manager;
mod core_readiness;
mod diagnostics;
mod dns;
mod dns_probe;
#[cfg(target_os = "macos")]
mod dock_icon;
mod geo;
mod geodata;
mod helper;
mod http;
mod intranet;
mod launch;
mod local_core;
#[cfg(target_os = "macos")]
mod macos_registration;
mod maintenance;
mod manual;
mod mihomo_api;
mod models;
mod mrs;
mod network_diagnostics;
mod network_events;
mod network_interfaces;
#[cfg(test)]
mod network_preferences_tests;
mod node_files;
mod node_probe;
mod nodes;
mod operations;
mod process;
#[cfg(test)]
mod protocol_tests;
#[cfg(test)]
mod reliability_tests;
#[cfg(test)]
mod round2_tests;
mod rule_matcher;
mod rule_presets;
mod rule_resources;
mod shortcuts;
mod state;
mod storage;
mod subscription;
mod sync;
mod sync_credentials;
mod sync_util;
mod system_dns;
mod system_proxy;
mod telemetry;
pub mod telemetry_store;
#[cfg(any(test, feature = "tray-smoke"))]
mod test_support;
mod theme;
mod tray;
mod tun;
#[cfg(all(test, target_os = "windows"))]
mod windows_manifest_tests;

use state::AppState;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::Manager;
use vela_ipc::HelperCommand;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "macos")]
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new("--register-installation"))
    {
        // Installer entry point: do not initialize settings, proxy services, or UI.
        let force =
            std::env::args_os().nth(2).as_deref() != Some(std::ffi::OsStr::new("--if-needed"));
        match macos_registration::refresh(force) {
            Ok(result) => println!("{result}"),
            Err(error) => {
                eprintln!("{error:#}");
                std::process::exit(1);
            }
        }
        return;
    }
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    #[cfg(not(target_os = "macos"))]
    for window in &mut context.config_mut().app.windows {
        window.decorations = false;
        window.shadow = true;
    }
    #[cfg(feature = "tray-smoke")]
    if tray::smoke::directory().is_some() {
        context.config_mut().identifier = "app.vela.tray-smoke".into();
        if !tray::smoke::full_ui() {
            for window in &mut context.config_mut().app.windows {
                window.url = tauri::WebviewUrl::External("about:blank".parse().unwrap());
            }
        }
    }
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            crate::tray::show_main_window(app);
        }));
    if shortcuts::platform_available() {
        builder = builder.plugin(shortcuts::plugin());
    }
    builder
        .setup(|app| {
            #[cfg(feature = "tray-smoke")]
            if let Some(dir) = tray::smoke::directory() {
                return tray::smoke::setup(app.handle(), &dir).map_err(Into::into);
            }
            let state = AppState::new(app.handle())?;
            #[cfg(target_os = "macos")]
            crate::macos_registration::start();
            let _ = crate::launch::refresh_autostart_path();
            let (silent_start, auto_connect) = tauri::async_runtime::block_on(async {
                let data = state.inner.data.read().await;
                (data.silent_start, data.auto_connect)
            });
            let hide_on_start = (crate::launch::launched_by_autostart() && silent_start)
                || std::env::args_os().any(|arg| arg == "--silent");
            let inner = state.inner.clone();
            inner.start_direct_exit_monitor();
            inner.start_core_update_monitor();
            inner.start_geo_monitor();
            inner.start_sync_monitor();
            inner.start_maintenance_monitor();
            app.manage(state);
            crate::network_events::start(&inner);
            #[cfg(target_os = "macos")]
            crate::dock_icon::apply();
            crate::tray::setup(app.handle())?;
            crate::shortcuts::setup(app.handle());
            if hide_on_start {
                crate::tray::hide_main_window(app.handle());
            } else {
                crate::tray::show_main_window(app.handle());
            }
            tauri::async_runtime::spawn(async move {
                {
                    let _config = inner.config_apply.lock().await;
                    let connection = inner.connection.lock().await;
                    if connection.connected
                        || connection.starting
                        || inner.shutting_down.load(Ordering::SeqCst)
                    {
                        return;
                    }
                    drop(connection);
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
                }
                if auto_connect && !inner.shutting_down.load(Ordering::SeqCst) {
                    let should_connect = {
                        let data = inner.data.read().await;
                        let connection = inner.connection.lock().await;
                        data.auto_connect
                            && !connection.connected
                            && !connection.starting
                            && data.nodes.iter().any(|node| data.node_available(node))
                    };
                    if should_connect {
                        if let Err(error) = inner.connect().await {
                            if !inner.shutting_down.load(Ordering::SeqCst) {
                                let mut connection = inner.connection.lock().await;
                                connection.error = Some(format!("启动后自动连接失败：{error:#}"));
                            }
                        }
                        inner.invalidate_catalogue();
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            crate::shortcuts::window_event(window, event);
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                crate::tray::hide_main_window(window.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![
            tray::take_tray_notice,
            shortcuts::get_shortcuts,
            shortcuts::set_shortcuts,
            shortcuts::begin_shortcut_recording,
            shortcuts::end_shortcut_recording,
            commands::set_subscription_enabled,
            commands::get_node_config,
            commands::save_node_config,
            commands::use_node_exit,
            commands::get_geo_status,
            commands::get_rule_resources,
            commands::get_rule_resource_edit,
            commands::save_rule_resource,
            commands::clean_rule_resources,
            commands::add_rule_resource,
            commands::refresh_rule_resource,
            commands::delete_rule_resource,
            commands::open_geo_dir,
            commands::discard_restore,
            commands::set_geo_preferences,
            commands::download_geo,
            commands::cancel_geo,
            commands::import_geo,
            commands::export_backup,
            commands::preview_backup,
            commands::apply_restore,
            commands::get_snapshots,
            commands::preview_snapshot,
            commands::get_sync_status,
            commands::configure_sync,
            commands::test_webdav,
            commands::pick_icloud_dir,
            commands::check_sync,
            commands::sync_now,
            commands::rotate_sync_library,
            commands::cloud_history,
            commands::set_history_retention,
            commands::protect_cloud_version,
            commands::unprotect_cloud_version,
            commands::preview_cloud_version,
            commands::sync_recovery_key,
            commands::export_sync_recovery,
            commands::change_sync_key,
            commands::get_snapshot,
            commands::get_snapshot_update,
            commands::get_strategy_exits,
            commands::get_rules,
            commands::get_connections,
            commands::close_connection,
            commands::preview_close_connections,
            commands::apply_close_connections,
            commands::set_close_on_switch,
            commands::get_kernel_status,
            commands::set_telemetry_demand,
            commands::get_network_diagnostics,
            commands::get_system_dns_info,
            commands::get_launch_settings,
            commands::set_autostart,
            commands::set_silent_start,
            commands::set_auto_connect,
            commands::quit_app,
            commands::add_subscription,
            commands::preview_new_subscription,
            commands::get_operation,
            commands::cancel_operation,
            commands::refresh_subscription,
            commands::preview_subscription,
            commands::preview_all_subscriptions,
            commands::apply_subscription_preview,
            commands::discard_subscription_preview,
            commands::set_maintenance_preferences,
            commands::delete_subscription,
            commands::set_subscription_rule_import,
            commands::set_subscription_auto_update,
            commands::set_subscription_fetch_mode,
            commands::set_subscription_node_filter,
            commands::add_manual_node,
            commands::add_manual_links,
            commands::delete_manual_node,
            commands::set_routing_policy,
            commands::set_fallback,
            commands::select_region,
            commands::set_default_exit_mode,
            commands::set_region_pin,
            commands::save_rule,
            commands::delete_rule,
            commands::reorder_rule,
            commands::move_rule,
            commands::test_rule_match,
            commands::batch_update_rules,
            commands::list_rule_presets,
            commands::apply_rule_preset,
            commands::set_connection_mode,
            commands::set_system_proxy_bypass,
            commands::set_routing_strategy_preferences,
            commands::set_allow_lan,
            commands::set_lan_preferences,
            commands::cleanup_stale_system_proxy,
            commands::set_proxy_port,
            commands::set_dns_enhanced,
            commands::set_dns_preferences,
            commands::set_tun_preferences,
            commands::test_dns,
            commands::set_ipv6_enabled,
            commands::set_default_outbound_interface,
            commands::set_node_interface_override,
            commands::set_rule_interface_override,
            commands::list_network_interfaces,
            commands::set_theme,
            commands::check_core_update,
            commands::install_core_update,
            commands::recheck_core,
            commands::set_core_update_preferences,
            commands::open_core_dir,
            commands::open_current_core_dir,
            commands::open_core_releases,
            commands::refresh_network_exit,
            commands::start_scan,
            commands::cancel_scan,
            commands::test_node_delays,
            commands::test_node_speed,
            commands::test_node_unlock,
            commands::cancel_node_probe,
            commands::get_node_health_timeline,
            commands::get_traffic_history,
            commands::get_telemetry_storage_stats,
            commands::set_telemetry_retention_days,
            commands::clear_telemetry_history,
            commands::probe_active_exit_delay,
            commands::probe_chain_latency,
            commands::probe_chain_candidates,
            commands::probe_target_routes,
            commands::export_node_share_link,
            commands::get_lan_addresses,
            commands::set_log_demand,
            commands::get_kernel_logs,
            commands::connect,
            commands::disconnect,
            commands::check_helper,
            commands::install_helper,
            commands::uninstall_helper,
            commands::helper_logs,
            commands::export_diagnostics,
        ])
        .build(context)
        .expect("error while building Vela")
        .run(|app_handle, event| match event {
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => crate::tray::show_main_window(app_handle),
            tauri::RunEvent::ExitRequested { api, code, .. } => {
                let state = app_handle.state::<AppState>();
                if state.inner.exit_ready.load(Ordering::SeqCst) {
                    return;
                }
                api.prevent_exit();
                if state.inner.shutting_down.swap(true, Ordering::SeqCst) {
                    return;
                }
                let inner = state.inner.clone();
                let app = app_handle.clone();
                // Cancel pending scan resumption before waiting for a startup
                // to finish. connect_locked refuses new starts during exit.
                inner.scan_cancel.store(true, Ordering::SeqCst);
                inner.cancel_node_probe();
                inner.request_connection_cancel();
                inner.scan_resume_connection.store(false, Ordering::SeqCst);
                tauri::async_runtime::spawn(async move {
                    // Let a cancelled scan observe the stop flag and finish
                    // before its serving core is shut down. Otherwise probes
                    // interrupted by exit are persisted as node failures.
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
                    while inner.scan.lock().await.running {
                        if tokio::time::Instant::now() >= deadline {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    // Let any running ephemeral probe core finish stopping cleanly.
                    let _ = tokio::time::timeout(
                        Duration::from_secs(5),
                        inner.node_probe_lock.lock(),
                    )
                    .await;
                    {
                        let _config = inner.config_apply.lock().await;
                        let _ = inner.disconnect_locked().await;
                    }
                    let store = inner.telemetry_store.clone();
                    let _ = tokio::time::timeout(
                        Duration::from_secs(2),
                        tokio::task::spawn_blocking(move || store.shutdown()),
                    )
                    .await;
                    inner.exit_ready.store(true, Ordering::SeqCst);
                    app.exit(code.unwrap_or(0));
                });
            }
            tauri::RunEvent::Exit => {
                use crate::sync_util::MutexExt;
                let state = app_handle.state::<AppState>();
                let _ = crate::system_proxy::restore(&state.inner.data_dir);
                if let Some(core) = state.inner.local_core.lock_recover().take() {
                    let _ = core.stop();
                }
                let _ = crate::helper::helper_request(
                    &state.inner.helper_token,
                    HelperCommand::Stop,
                    Duration::from_secs(4),
                );
                let _ = vela_runtime::flush_dns_cache();
            }
            _ => {}
        });
}
