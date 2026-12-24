use crate::models::{
    ActionResult, AppSnapshot, ConnectionMode, ConnectionsSnapshot, DefaultFallback,
    LaunchSettings, ManualNodeInput, RegionPinInput, RoutingPolicy, RuleInput, RulePage, RuleQuery,
    SelectRegionInput, StrategyExitSnapshot, SubscriptionInput, ThemePreference,
};
use crate::state::AppState;
use tauri::{AppHandle, State};

type CommandResult<T> = Result<T, String>;

#[tauri::command]
pub async fn rotate_sync_library(state: State<'_, AppState>, provider: crate::sync::Provider) -> CommandResult<crate::sync::SyncStatus> {
    state.inner.rotate_sync_library(provider).await.map_err(err)
}

fn err(error: impl std::fmt::Display) -> String {
    format!("{error:#}")
}

#[tauri::command]
pub async fn get_snapshot(state: State<'_, AppState>) -> CommandResult<AppSnapshot> {
    Ok(state.inner.snapshot().await)
}

#[tauri::command]
pub async fn get_snapshot_update(state: State<'_, AppState>, catalogue_revision: Option<u64>) -> CommandResult<crate::models::SnapshotUpdate> {
    Ok(state.inner.snapshot_update(catalogue_revision).await)
}

/// DNS servers and search domains the OS currently uses. The settings page
/// shows them so "automatic intranet" behaviour is visible before connecting.
#[tauri::command]
pub fn get_system_dns_info() -> CommandResult<crate::system_dns::SystemDnsInfo> {
    Ok(crate::system_dns::discover())
}

#[tauri::command]
pub async fn get_network_diagnostics(
    state: State<'_, AppState>,
) -> CommandResult<crate::network_diagnostics::NetworkDiagnostics> {
    state.inner.network_diagnostics().await.map_err(err)
}

#[tauri::command]
pub async fn get_strategy_exits(
    state: State<'_, AppState>,
    rule_ids: Option<Vec<String>>,
) -> CommandResult<StrategyExitSnapshot> {
    state.inner.strategy_exits(rule_ids).await.map_err(err)
}

#[tauri::command]
pub async fn get_rules(state: State<'_, AppState>, query: RuleQuery) -> CommandResult<RulePage> {
    Ok(state.inner.rules(query).await)
}

#[tauri::command]
pub async fn get_connections(state: State<'_, AppState>) -> CommandResult<ConnectionsSnapshot> {
    state.inner.connections().await.map_err(err)
}

#[tauri::command]
pub async fn close_connection(
    state: State<'_, AppState>,
    id: String,
    session: chrono::DateTime<chrono::Utc>,
) -> CommandResult<()> {
    state.inner.close_connection(id, session).await.map_err(err)
}

#[tauri::command]
pub async fn preview_close_connections(state: State<'_, AppState>, scope: crate::connection_actions::CloseScope, session: chrono::DateTime<chrono::Utc>) -> CommandResult<crate::connection_actions::ClosePreview> {
    state.inner.preview_close_connections(scope, session).await.map_err(err)
}
#[tauri::command]
pub async fn apply_close_connections(state: State<'_, AppState>, token: String) -> CommandResult<crate::connection_actions::CloseResult> {
    state.inner.apply_close_connections(token).await.map_err(err)
}
#[tauri::command]
pub async fn set_close_on_switch(state: State<'_, AppState>, enabled: bool) -> CommandResult<ActionResult> {
    state.inner.set_close_on_switch(enabled).await.map_err(err)
}

#[tauri::command]
pub fn set_telemetry_demand(state: State<'_, AppState>, mode: u16) -> CommandResult<()> {
    state.inner.set_telemetry_demand(mode).map_err(err)
}

#[tauri::command]
pub fn get_kernel_status(state: State<'_, AppState>) -> crate::models::KernelStatus {
    use crate::sync_util::MutexExt;
    state.inner.kernel_status.lock_recover().clone()
}

#[tauri::command]
pub fn set_log_demand(state: State<'_, AppState>, enabled: bool) {
    state.inner.set_log_demand(enabled);
}

#[tauri::command]
pub fn get_kernel_logs(state: State<'_, AppState>) -> Vec<crate::models::KernelLogEntry> {
    state.inner.kernel_logs()
}

#[tauri::command]
pub async fn get_launch_settings(state: State<'_, AppState>) -> CommandResult<LaunchSettings> {
    let data = state.inner.data.read().await;
    Ok(LaunchSettings {
        autostart_enabled: crate::launch::is_autostart_enabled(),
        silent_start: data.silent_start,
        auto_connect: data.auto_connect,
    })
}

#[tauri::command]
pub async fn set_autostart(
    state: State<'_, AppState>,
    enabled: bool,
) -> CommandResult<LaunchSettings> {
    crate::launch::set_autostart(enabled).map_err(err)?;
    let data = state.inner.data.read().await;
    Ok(LaunchSettings {
        autostart_enabled: crate::launch::is_autostart_enabled(),
        silent_start: data.silent_start,
        auto_connect: data.auto_connect,
    })
}

#[tauri::command]
pub async fn set_silent_start(
    state: State<'_, AppState>,
    enabled: bool,
) -> CommandResult<LaunchSettings> {
    state.inner.set_silent_start(enabled).await.map_err(err)?;
    let auto_connect = state.inner.data.read().await.auto_connect;
    Ok(LaunchSettings {
        autostart_enabled: crate::launch::is_autostart_enabled(),
        silent_start: enabled,
        auto_connect,
    })
}

#[tauri::command]
pub async fn set_auto_connect(
    state: State<'_, AppState>,
    enabled: bool,
) -> CommandResult<LaunchSettings> {
    state.inner.set_auto_connect(enabled).await.map_err(err)?;
    let silent_start = state.inner.data.read().await.silent_start;
    Ok(LaunchSettings {
        autostart_enabled: crate::launch::is_autostart_enabled(),
        silent_start,
        auto_connect: enabled,
    })
}

#[tauri::command]
pub async fn quit_app(app: AppHandle) -> CommandResult<()> {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        app.exit(0);
    });
    Ok(())
}

#[tauri::command]
pub async fn add_subscription(
    state: State<'_, AppState>,
    input: SubscriptionInput,
) -> CommandResult<ActionResult> {
    state.inner.add_subscription(input).await.map_err(err)
}

#[tauri::command]
pub async fn set_maintenance_preferences(
    state: State<'_, AppState>,
    preferences: crate::maintenance::MaintenancePreferences,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_maintenance_preferences(preferences)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn refresh_subscription(
    state: State<'_, AppState>,
    subscription_id: String,
) -> CommandResult<ActionResult> {
    state
        .inner
        .refresh_subscription(subscription_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn delete_subscription(
    state: State<'_, AppState>,
    subscription_id: String,
) -> CommandResult<ActionResult> {
    state
        .inner
        .delete_subscription(subscription_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_subscription_rule_import(
    state: State<'_, AppState>,
    subscription_id: String,
    enabled: bool,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_subscription_rule_import(subscription_id, enabled)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_subscription_auto_update(
    state: State<'_, AppState>,
    subscription_id: String,
    enabled: bool,
) -> CommandResult<ActionResult> {
    state.inner.set_subscription_auto_update(subscription_id, enabled).await.map_err(err)
}

#[tauri::command]
pub async fn set_subscription_fetch_mode(
    state: State<'_, AppState>,
    subscription_id: String,
    mode: crate::models::SubscriptionFetchMode,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_subscription_fetch_mode(subscription_id, mode)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn add_manual_node(
    state: State<'_, AppState>,
    input: ManualNodeInput,
) -> CommandResult<ActionResult> {
    state.inner.add_manual_node(input).await.map_err(err)
}

#[tauri::command]
pub async fn add_manual_links(
    state: State<'_, AppState>,
    links: String,
    name: Option<String>,
) -> CommandResult<ActionResult> {
    state.inner.add_manual_links(links, name).await.map_err(err)
}

#[tauri::command]
pub async fn delete_manual_node(
    state: State<'_, AppState>,
    node_id: String,
) -> CommandResult<ActionResult> {
    state.inner.delete_manual_node(node_id).await.map_err(err)
}

#[tauri::command]
pub async fn set_routing_policy(
    state: State<'_, AppState>,
    policy: RoutingPolicy,
) -> CommandResult<ActionResult> {
    state.inner.set_routing_policy(policy).await.map_err(err)
}

#[tauri::command]
pub async fn set_fallback(
    state: State<'_, AppState>,
    fallback: DefaultFallback,
) -> CommandResult<ActionResult> {
    state.inner.set_fallback(fallback).await.map_err(err)
}

#[tauri::command]
pub async fn set_connection_mode(
    state: State<'_, AppState>,
    mode: ConnectionMode,
) -> CommandResult<ActionResult> {
    state.inner.set_connection_mode(mode).await.map_err(err)
}

#[tauri::command]
pub async fn set_system_proxy_bypass(
    state: State<'_, AppState>,
    preferences: crate::system_proxy::SystemProxyBypassPreferences,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_system_proxy_bypass(preferences)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_routing_strategy_preferences(
    state: State<'_, AppState>,
    preferences: crate::models::RoutingStrategyPreferences,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_routing_strategy_preferences(preferences)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_allow_lan(state: State<'_, AppState>, allow: bool) -> CommandResult<ActionResult> {
    state.inner.set_allow_lan(allow).await.map_err(err)
}

#[tauri::command]
pub async fn set_lan_preferences(
    state: State<'_, AppState>,
    allow_lan: bool,
    listen_interfaces: Vec<String>,
    allowed_ips: Vec<String>,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_lan_preferences(allow_lan, listen_interfaces, allowed_ips)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn cleanup_stale_system_proxy(
    state: State<'_, AppState>,
) -> CommandResult<ActionResult> {
    state
        .inner
        .cleanup_stale_system_proxy()
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_tun_preferences(state: State<'_, AppState>, preferences: crate::tun::TunPreferences) -> CommandResult<ActionResult> {
    state.inner.set_tun_preferences(preferences).await.map_err(err)
}

#[tauri::command]
pub async fn set_dns_preferences(
    state: State<'_, AppState>,
    preferences: crate::dns::DnsPreferences,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_dns_preferences(preferences)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_dns_enhanced(
    state: State<'_, AppState>,
    enabled: bool,
) -> CommandResult<ActionResult> {
    state.inner.set_dns_enhanced(enabled).await.map_err(err)
}

#[tauri::command]
pub async fn set_ipv6_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> CommandResult<ActionResult> {
    state.inner.set_ipv6_enabled(enabled).await.map_err(err)
}

#[tauri::command]
pub async fn set_default_outbound_interface(
    state: State<'_, AppState>,
    interface_name: Option<String>,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_default_outbound_interface(interface_name)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_node_interface_override(
    state: State<'_, AppState>,
    node_id: String,
    interface_name: Option<String>,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_node_interface_override(node_id, interface_name)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_rule_interface_override(
    state: State<'_, AppState>,
    rule_id: String,
    interface_name: Option<String>,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_rule_interface_override(rule_id, interface_name)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn list_network_interfaces(
    state: State<'_, AppState>,
    refresh: Option<bool>,
) -> CommandResult<Vec<crate::network_interfaces::NetworkInterfaceView>> {
    state
        .inner
        .list_network_interfaces(refresh.unwrap_or(false))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_proxy_port(state: State<'_, AppState>, port: u16) -> CommandResult<ActionResult> {
    state.inner.set_proxy_port(port).await.map_err(err)
}

#[tauri::command]
pub async fn set_theme(
    state: State<'_, AppState>,
    theme: ThemePreference,
) -> CommandResult<ActionResult> {
    state.inner.set_theme(theme).await.map_err(err)
}

#[tauri::command]
pub async fn check_core_update(state: State<'_, AppState>) -> CommandResult<ActionResult> {
    state.inner.check_core_update().await.map_err(err)
}

#[tauri::command]
pub async fn install_core_update(state: State<'_, AppState>) -> CommandResult<ActionResult> {
    state.inner.install_core_update().await.map_err(err)
}

#[tauri::command]
pub async fn recheck_core(state: State<'_, AppState>) -> CommandResult<ActionResult> {
    state.inner.recheck_core().await.map_err(err)
}

#[tauri::command]
pub async fn set_core_update_preferences(
    state: State<'_, AppState>,
    auto_check: bool,
    auto_update: bool,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_core_update_preferences(auto_check, auto_update)
        .await
        .map_err(err)
}

#[tauri::command]
pub fn open_core_dir(state: State<'_, AppState>) -> CommandResult<()> {
    state.inner.open_core_dir().map_err(err)
}

#[tauri::command]
pub fn open_current_core_dir(state: State<'_, AppState>) -> CommandResult<()> {
    state.inner.open_current_core_dir().map_err(err)
}

#[tauri::command]
pub fn open_core_releases(state: State<'_, AppState>) -> CommandResult<()> {
    state.inner.open_core_releases().map_err(err)
}

#[tauri::command]
pub async fn refresh_network_exit(state: State<'_, AppState>) -> CommandResult<AppSnapshot> {
    state.inner.refresh_network_exit().await.map_err(err)?;
    Ok(state.inner.snapshot().await)
}

#[tauri::command]
pub async fn select_region(
    state: State<'_, AppState>,
    input: SelectRegionInput,
) -> CommandResult<ActionResult> {
    state.inner.select_region(input).await.map_err(err)
}

#[tauri::command]
pub async fn set_region_pin(
    state: State<'_, AppState>,
    input: RegionPinInput,
) -> CommandResult<ActionResult> {
    state.inner.set_region_pin(input).await.map_err(err)
}

#[tauri::command]
pub async fn save_rule(
    state: State<'_, AppState>,
    rule_id: Option<String>,
    input: RuleInput,
) -> CommandResult<ActionResult> {
    state.inner.save_rule(rule_id, input).await.map_err(err)
}

#[tauri::command]
pub async fn delete_rule(
    state: State<'_, AppState>,
    rule_id: String,
) -> CommandResult<ActionResult> {
    state.inner.delete_rule(rule_id).await.map_err(err)
}

#[tauri::command]
pub async fn reorder_rule(
    state: State<'_, AppState>,
    rule_id: String,
    direction: i32,
) -> CommandResult<ActionResult> {
    state
        .inner
        .reorder_rule(rule_id, direction)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn move_rule(
    state: State<'_, AppState>,
    rule_id: String,
    target_rule_id: Option<String>,
    to_top: Option<bool>,
) -> CommandResult<ActionResult> {
    state
        .inner
        .move_rule(rule_id, target_rule_id, to_top.unwrap_or(false))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn test_rule_match(
    state: State<'_, AppState>,
    input: crate::rule_matcher::RuleTestInput,
) -> CommandResult<crate::rule_matcher::RuleTestResult> {
    state.inner.test_rule_match(input).await.map_err(err)
}

#[tauri::command]
pub async fn batch_update_rules(
    state: State<'_, AppState>,
    input: crate::models::RuleBatchInput,
) -> CommandResult<ActionResult> {
    state.inner.batch_update_rules(input).await.map_err(err)
}

#[tauri::command]
pub async fn list_rule_presets(
    state: State<'_, AppState>,
) -> CommandResult<Vec<crate::rule_presets::RulePresetView>> {
    Ok(state.inner.list_rule_presets().await)
}

#[tauri::command]
pub async fn apply_rule_preset(
    state: State<'_, AppState>,
    preset_id: String,
    target: Option<crate::models::RuleTarget>,
    outbound_interface: Option<String>,
) -> CommandResult<ActionResult> {
    state
        .inner
        .apply_rule_preset(preset_id, target, outbound_interface)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_default_exit_mode(
    state: State<'_, AppState>,
    mode: crate::models::DefaultExitMode,
) -> CommandResult<ActionResult> {
    state.inner.set_default_exit_mode(mode).await.map_err(err)
}

#[tauri::command]
pub async fn start_scan(
    state: State<'_, AppState>,
    node_ids: Option<Vec<String>>,
) -> CommandResult<AppSnapshot> {
    state.inner.start_scan(node_ids).await.map_err(err)?;
    Ok(state.inner.snapshot().await)
}

#[tauri::command]
pub async fn test_node_delays(
    state: State<'_, AppState>,
    node_ids: Option<Vec<String>>,
) -> CommandResult<ActionResult> {
    state.inner.test_node_delays(node_ids).await.map_err(err)
}

#[tauri::command]
pub async fn test_node_speed(
    state: State<'_, AppState>,
    node_id: String,
) -> CommandResult<crate::node_probe::NodeSpeedResult> {
    state.inner.test_node_speed(node_id).await.map_err(err)
}

#[tauri::command]
pub async fn test_node_unlock(
    state: State<'_, AppState>,
    node_id: String,
) -> CommandResult<crate::node_probe::NodeUnlockResult> {
    state.inner.test_node_unlock(node_id).await.map_err(err)
}

#[tauri::command]
pub fn cancel_node_probe(state: State<'_, AppState>) {
    state.inner.cancel_node_probe();
}

#[tauri::command]
pub async fn get_node_health_timeline(
    state: State<'_, AppState>,
    node_id: String,
    hours: Option<u32>,
) -> CommandResult<Vec<crate::telemetry_store::NodeHealthBucket>> {
    let store = state.inner.telemetry_store.clone();
    let hours = hours.unwrap_or(24);
    tokio::task::spawn_blocking(move || store.node_health_timeline(&node_id, hours))
        .await
        .map_err(|error| format!("读取节点健康时间线失败：{error}"))?
        .map_err(err)
}

#[tauri::command]
pub async fn get_traffic_history(
    state: State<'_, AppState>,
    days: Option<u32>,
) -> CommandResult<crate::telemetry_store::TrafficHistoryReport> {
    let store = state.inner.telemetry_store.clone();
    let days = days.unwrap_or(7);
    tokio::task::spawn_blocking(move || store.traffic_history(days))
        .await
        .map_err(|error| format!("读取历史流量统计失败：{error}"))?
        .map_err(err)
}

#[tauri::command]
pub async fn get_telemetry_storage_stats(
    state: State<'_, AppState>,
) -> CommandResult<crate::telemetry_store::TelemetryStorageStats> {
    let store = state.inner.telemetry_store.clone();
    tokio::task::spawn_blocking(move || store.storage_stats())
        .await
        .map_err(|error| format!("读取统计存储信息失败：{error}"))?
        .map_err(err)
}

#[tauri::command]
pub async fn set_telemetry_retention_days(
    state: State<'_, AppState>,
    days: u16,
) -> CommandResult<crate::telemetry_store::TelemetryStorageStats> {
    let store = state.inner.telemetry_store.clone();
    tokio::task::spawn_blocking(move || {
        store.set_retention_days(days)?;
        store.storage_stats()
    })
    .await
    .map_err(|error| format!("保存统计保留天数失败：{error}"))?
    .map_err(err)
}

#[tauri::command]
pub async fn clear_telemetry_history(
    state: State<'_, AppState>,
) -> CommandResult<crate::telemetry_store::TelemetryStorageStats> {
    let store = state.inner.telemetry_store.clone();
    let stats = tokio::task::spawn_blocking(move || {
        store.clear_all()?;
        store.storage_stats()
    })
    .await
    .map_err(|error| format!("清空统计历史失败：{error}"))?
    .map_err(err)?;
    state.inner.invalidate_catalogue();
    Ok(stats)
}

#[tauri::command]
pub async fn export_node_share_link(
    state: State<'_, AppState>,
    node_id: String,
) -> CommandResult<crate::subscription::NodeShareExport> {
    state
        .inner
        .export_node_share_link(node_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn get_lan_addresses(state: State<'_, AppState>) -> CommandResult<Vec<crate::core::LanAddress>> {
    Ok(state.inner.lan_addresses().await)
}

#[tauri::command]
pub async fn cancel_scan(state: State<'_, AppState>) -> CommandResult<()> {
    state.inner.cancel_scan().await.map_err(err)
}

#[tauri::command]
pub async fn connect(state: State<'_, AppState>) -> CommandResult<ActionResult> {
    state.inner.connect().await.map_err(err)
}

#[tauri::command]
pub async fn disconnect(state: State<'_, AppState>) -> CommandResult<ActionResult> {
    state.inner.disconnect().await.map_err(err)
}

#[tauri::command]
pub async fn check_helper(state: State<'_, AppState>) -> CommandResult<ActionResult> {
    state.inner.check_helper().await.map_err(err)
}

#[tauri::command]
pub async fn install_helper(state: State<'_, AppState>) -> CommandResult<ActionResult> {
    state.inner.install_helper().await.map_err(err)
}

#[tauri::command]
pub async fn uninstall_helper(state: State<'_, AppState>) -> CommandResult<ActionResult> {
    state.inner.uninstall_helper().await.map_err(err)
}

#[tauri::command]
pub async fn helper_logs(state: State<'_, AppState>) -> CommandResult<Vec<String>> {
    state.inner.helper_logs().await.map_err(err)
}

#[tauri::command]
pub async fn set_subscription_enabled(
    state: State<'_, AppState>,
    subscription_id: String,
    enabled: bool,
    pause_proxy: Option<bool>,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_subscription_enabled(subscription_id, enabled, pause_proxy.unwrap_or(false))
        .await
        .map_err(err)
}
#[tauri::command]
pub async fn get_node_config(
    state: State<'_, AppState>,
    node_id: String,
) -> CommandResult<serde_yaml::Value> {
    state.inner.get_node_config(node_id).await.map_err(err)
}
#[tauri::command]
pub async fn save_node_config(
    state: State<'_, AppState>,
    node_id: Option<String>,
    value: serde_yaml::Value,
) -> CommandResult<ActionResult> {
    state
        .inner
        .save_node_config(node_id, value)
        .await
        .map_err(err)
}
#[tauri::command]
pub async fn use_node_exit(state: State<'_, AppState>, node_id: String) -> CommandResult<ActionResult> {
    state.inner.use_node_exit(node_id).await.map_err(err)
}
#[tauri::command]
pub async fn get_geo_status(
    state: State<'_, AppState>,
) -> CommandResult<crate::geodata::GeoStatus> {
    Ok(state.inner.geo_status().await)
}
#[tauri::command]
pub async fn set_geo_preferences(
    state: State<'_, AppState>,
    preferences: crate::geodata::GeoPreferences,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_geo_preferences(preferences)
        .await
        .map_err(err)
}
#[tauri::command]
pub async fn download_geo(state: State<'_, AppState>) -> CommandResult<crate::geodata::GeoStatus> {
    state.inner.start_geo_download().await.map_err(err)
}
#[tauri::command]
pub fn cancel_geo(state: State<'_, AppState>) {
    state
        .inner
        .geo_cancel
        .store(true, std::sync::atomic::Ordering::SeqCst);
}
#[tauri::command]
pub async fn import_geo(state: State<'_, AppState>) -> CommandResult<crate::geodata::GeoStatus> {
    state.inner.import_geo().await.map_err(err)
}

#[tauri::command]
pub async fn export_backup(
    state: State<'_, AppState>,
    password: Option<String>,
    encrypted: bool,
    include_device: bool,
    include_files: bool,
) -> CommandResult<Option<String>> {
    state
        .inner
        .export_backup(password.unwrap_or_default(), encrypted, include_device, include_files)
        .await
        .map_err(err)
}
#[tauri::command]
pub async fn preview_backup(
    state: State<'_, AppState>,
    password: Option<String>,
) -> CommandResult<Option<crate::backup::RestorePreview>> {
    state.inner.preview_backup(password).await.map_err(err)
}
#[tauri::command]
pub async fn apply_restore(
    state: State<'_, AppState>,
    token: String,
) -> CommandResult<ActionResult> {
    state.inner.apply_restore(token).await.map_err(err)
}
#[tauri::command]
pub async fn get_snapshots(
    state: State<'_, AppState>,
) -> CommandResult<Vec<crate::backup::SnapshotView>> {
    state.inner.snapshots().await.map_err(err)
}
#[tauri::command]
pub async fn preview_snapshot(
    state: State<'_, AppState>,
    name: String,
) -> CommandResult<crate::backup::RestorePreview> {
    state.inner.preview_snapshot(name).await.map_err(err)
}
#[tauri::command]
pub async fn get_sync_status(state: State<'_, AppState>) -> CommandResult<crate::sync::SyncStatus> {
    Ok(state.inner.sync_status().await)
}
#[tauri::command]
pub async fn configure_sync(
    state: State<'_, AppState>,
    input: crate::sync::SyncInput,
) -> CommandResult<crate::sync::SyncStatus> {
    state.inner.configure_sync(input).await.map_err(err)
}
#[tauri::command]
pub async fn test_webdav(state: State<'_, AppState>, input: crate::sync::SyncInput) -> CommandResult<crate::sync::ConnectionTest> {
    state.inner.test_webdav(input).await.map_err(err)
}
#[tauri::command]
pub async fn pick_icloud_dir(state: State<'_, AppState>) -> CommandResult<Option<String>> {
    state.inner.pick_icloud_dir().await.map_err(err)
}
#[tauri::command]
pub async fn check_sync(
    state: State<'_, AppState>,
    provider: crate::sync::Provider,
) -> CommandResult<crate::sync::SyncStatus> {
    state.inner.check_sync(provider).await.map_err(err)
}
#[tauri::command]
pub async fn sync_now(
    state: State<'_, AppState>,
    provider: crate::sync::Provider,
    resolution: Option<String>,
    revision: Option<String>,
) -> CommandResult<crate::sync::SyncStatus> {
    state
        .inner
        .sync_now(provider, resolution, revision)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn open_geo_dir(state: State<'_, AppState>) -> CommandResult<()> {
    let directory = state.inner.data_dir.join("resources");
    tokio::fs::create_dir_all(&directory).await.map_err(err)?;
    crate::core_manager::open_path(&directory).map_err(err)
}
#[tauri::command]
pub async fn discard_restore(state: State<'_, AppState>, token: String) -> CommandResult<()> {
    let matched = {
        let mut pending = state.inner.pending_restore.lock().await;
        let matched = pending.as_ref().is_some_and(|p| p.token == token);
        if matched {
            *pending = None;
        }
        matched
    };
    if matched {
        state.inner.discard_cloud_preview(&token).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn test_dns(
    state: State<'_, AppState>,
    preferences: crate::dns::DnsPreferences,
    domain: Option<String>,
    record_type: Option<crate::dns_probe::RecordType>,
) -> CommandResult<Vec<crate::dns_probe::DnsTestResult>> {
    state
        .inner
        .test_dns(preferences, domain, record_type.unwrap_or_default())
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_subscription_node_filter(
    state: State<'_, AppState>,
    subscription_id: String,
    filter: crate::models::NodeFilter,
) -> CommandResult<ActionResult> {
    state
        .inner
        .set_subscription_node_filter(subscription_id, filter)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn preview_subscription(state: State<'_, AppState>, subscription_id: String, operation_id: Option<String>) -> CommandResult<crate::maintenance::SubscriptionPreview> {
    state.inner.subscription_job.run(operation_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()), state.inner.preview_subscription(subscription_id)).await.map_err(err)
}
#[tauri::command]
pub async fn preview_all_subscriptions(state: State<'_, AppState>, operation_id: Option<String>) -> CommandResult<crate::maintenance::SubscriptionPreview> {
    state.inner.subscription_job.run(operation_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()), state.inner.preview_all_subscriptions()).await.map_err(err)
}
#[tauri::command]
pub async fn apply_subscription_preview(state: State<'_, AppState>, token: String) -> CommandResult<ActionResult> {
    state.inner.apply_subscription_preview(token).await.map_err(err)
}
#[tauri::command]
pub async fn discard_subscription_preview(state: State<'_, AppState>, token: String) -> CommandResult<()> {
    state.inner.discard_subscription_preview(token).await; Ok(())
}

#[tauri::command]
pub async fn export_diagnostics(state: State<'_, AppState>) -> CommandResult<Option<String>> {
    state.inner.export_diagnostics().await.map_err(err)
}


#[tauri::command]
pub async fn get_rule_resources(state: State<'_, AppState>) -> CommandResult<Vec<crate::rule_resources::View>> { Ok(state.inner.rule_resources().await) }
#[tauri::command]
pub async fn add_rule_resource(state: State<'_, AppState>, input: crate::rule_resources::Input) -> CommandResult<ActionResult> { state.inner.add_rule_resource(input).await.map_err(err) }
#[tauri::command]
pub async fn refresh_rule_resource(state: State<'_, AppState>, id: String) -> CommandResult<ActionResult> { state.inner.refresh_rule_resource(id).await.map_err(err) }
#[tauri::command]
pub async fn delete_rule_resource(state: State<'_, AppState>, id: String) -> CommandResult<ActionResult> { state.inner.delete_rule_resource(id).await.map_err(err) }

#[tauri::command]
pub async fn preview_new_subscription(state: State<'_, AppState>, input: SubscriptionInput, operation_id: Option<String>) -> CommandResult<crate::maintenance::SubscriptionPreview> { state.inner.subscription_job.run(operation_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()), state.inner.preview_new_subscription(input)).await.map_err(err) }

#[tauri::command]
pub fn get_operation(state: State<'_, AppState>, kind: String) -> CommandResult<Option<crate::operations::Progress>> {
    match kind.as_str() { "subscription" => Ok(state.inner.subscription_job.status()), _ => Err("操作类型无效".into()) }
}
#[tauri::command]
pub fn cancel_operation(state: State<'_, AppState>, kind: String, id: String) -> CommandResult<bool> {
    match kind.as_str() { "subscription" => Ok(state.inner.subscription_job.cancel(&id)), _ => Err("操作类型无效".into()) }
}

#[tauri::command]
pub async fn get_rule_resource_edit(state: State<'_, AppState>, id: String) -> CommandResult<crate::rule_resources::EditView> { state.inner.rule_resource_edit(id).await.map_err(err) }
#[tauri::command]
pub async fn save_rule_resource(state: State<'_, AppState>, id: String, revision: String, input: crate::rule_resources::Input) -> CommandResult<ActionResult> { state.inner.save_rule_resource(Some(id), Some(revision), input).await.map_err(err) }
#[tauri::command]
pub async fn clean_rule_resources(state: State<'_, AppState>, ids: Vec<String>, cache: bool) -> CommandResult<ActionResult> { state.inner.clean_rule_resources(ids, cache).await.map_err(err) }


#[tauri::command]
pub async fn cloud_history(state: State<'_, AppState>, provider: crate::sync::Provider) -> CommandResult<crate::sync::history::HistoryView> {
    state.inner.cloud_history(provider).await.map_err(err)
}

#[tauri::command]
pub async fn set_history_retention(state: State<'_, AppState>, provider: crate::sync::Provider, keep: usize) -> CommandResult<crate::sync::SyncStatus> {
    state.inner.set_history_retention(provider, keep).await.map_err(err)
}

#[tauri::command]
pub async fn protect_cloud_version(state: State<'_, AppState>, provider: crate::sync::Provider, revision: String) -> CommandResult<()> {
    state.inner.protect_cloud_version(provider, revision).await.map_err(err)
}

#[tauri::command]
pub async fn preview_cloud_version(state: State<'_, AppState>, provider: crate::sync::Provider, revision: String) -> CommandResult<crate::sync::SyncStatus> {
    state.inner.preview_cloud_version(provider, revision).await.map_err(err)
}

#[tauri::command]
pub async fn sync_recovery_key(state: State<'_, AppState>) -> CommandResult<String> {
    state.inner.sync_recovery_key().await.map_err(err)
}

#[tauri::command]
pub async fn export_sync_recovery(state: State<'_, AppState>) -> CommandResult<bool> {
    state.inner.export_sync_recovery().await.map_err(err)
}

#[tauri::command]
pub async fn change_sync_key(state: State<'_, AppState>, password: Option<String>) -> CommandResult<crate::sync::SyncStatus> {
    state.inner.change_sync_key(password).await.map_err(err)
}

#[tauri::command]
pub async fn unprotect_cloud_version(state: State<'_, AppState>, provider: crate::sync::Provider, revision: String) -> CommandResult<()> {
    state.inner.unprotect_cloud_version(provider, revision).await.map_err(err)
}

#[tauri::command]
pub async fn probe_active_exit_delay(
    state: State<'_, AppState>,
) -> CommandResult<crate::node_probe::ActiveExitDelayResult> {
    state.inner.probe_active_exit_delay().await.map_err(err)
}

#[tauri::command]
pub async fn probe_chain_latency(
    state: State<'_, AppState>,
    request: crate::node_probe::ChainProbeRequest,
) -> CommandResult<crate::node_probe::ChainProbeResult> {
    state.inner.probe_chain_latency(request).await.map_err(err)
}

#[tauri::command]
pub async fn probe_chain_candidates(
    state: State<'_, AppState>,
    request: crate::node_probe::ChainCandidatesProbeRequest,
) -> CommandResult<crate::node_probe::ChainCandidatesProbeResult> {
    state.inner.probe_chain_candidates(request).await.map_err(err)
}

#[tauri::command]
pub async fn probe_target_routes(
    state: State<'_, AppState>,
    request: crate::node_probe::TargetRouteProbeRequest,
) -> CommandResult<crate::node_probe::TargetRouteProbeResult> {
    state.inner.probe_target_routes(request).await.map_err(err)
}
