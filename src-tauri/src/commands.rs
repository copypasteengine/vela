use crate::models::{
    ActionResult, AppSnapshot, ConnectionMode, ConnectionsSnapshot, DefaultFallback,
    LaunchSettings, ManualNodeInput, RegionPinInput, RoutingPolicy, RuleInput, RulePage, RuleQuery,
    SelectRegionInput, StrategyExitSnapshot, SubscriptionInput, ThemePreference,
};
use crate::state::AppState;
use tauri::{AppHandle, State};

type CommandResult<T> = Result<T, String>;

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[tauri::command]
pub async fn get_snapshot(state: State<'_, AppState>) -> CommandResult<AppSnapshot> {
    Ok(state.inner.snapshot().await)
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
pub async fn get_launch_settings(state: State<'_, AppState>) -> CommandResult<LaunchSettings> {
    let silent_start = state.inner.data.read().await.silent_start;
    Ok(LaunchSettings {
        autostart_enabled: crate::launch::is_autostart_enabled(),
        silent_start,
    })
}

#[tauri::command]
pub async fn set_autostart(
    state: State<'_, AppState>,
    enabled: bool,
) -> CommandResult<LaunchSettings> {
    crate::launch::set_autostart(enabled).map_err(err)?;
    let silent_start = state.inner.data.read().await.silent_start;
    Ok(LaunchSettings {
        autostart_enabled: crate::launch::is_autostart_enabled(),
        silent_start,
    })
}

#[tauri::command]
pub async fn set_silent_start(
    state: State<'_, AppState>,
    enabled: bool,
) -> CommandResult<LaunchSettings> {
    state.inner.data.write().await.silent_start = enabled;
    state.inner.persist().await.map_err(err)?;
    Ok(LaunchSettings {
        autostart_enabled: crate::launch::is_autostart_enabled(),
        silent_start: enabled,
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
pub async fn set_allow_lan(state: State<'_, AppState>, allow: bool) -> CommandResult<ActionResult> {
    state.inner.set_allow_lan(allow).await.map_err(err)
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
pub fn open_core_releases(state: State<'_, AppState>) -> CommandResult<()> {
    state.inner.open_core_releases().map_err(err)
}

#[tauri::command]
pub async fn refresh_direct_exit(state: State<'_, AppState>) -> CommandResult<AppSnapshot> {
    state.inner.refresh_direct_exit().await.map_err(err)?;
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
pub async fn start_scan(
    state: State<'_, AppState>,
    node_ids: Option<Vec<String>>,
) -> CommandResult<AppSnapshot> {
    state.inner.start_scan(node_ids).await.map_err(err)?;
    Ok(state.inner.snapshot().await)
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
