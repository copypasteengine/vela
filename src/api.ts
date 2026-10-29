import { invoke } from "@tauri-apps/api/core";
import type {
  ActionResult,
  ConnectionMode,
  ConnectionsSnapshot,
  DefaultFallback,
  LaunchSettings,
  ManualNodeInput,
  RegionView,
  RuleInput,
  RulePage,
  RuleQuery,
  RoutingPolicy,
  Snapshot,
  StrategyExitSnapshot,
  SubscriptionInput,
  ThemePreference,
} from "./types";

export const api = {
  snapshot: () => invoke<Snapshot>("get_snapshot"),
  strategyExits: (ruleIds?: string[]) =>
    invoke<StrategyExitSnapshot>("get_strategy_exits", { ruleIds: ruleIds ?? null }),
  rules: (query: RuleQuery) => invoke<RulePage>("get_rules", { query }),
  connections: () => invoke<ConnectionsSnapshot>("get_connections"),
  launchSettings: () => invoke<LaunchSettings>("get_launch_settings"),
  setAutostart: (enabled: boolean) =>
    invoke<LaunchSettings>("set_autostart", { enabled }),
  setSilentStart: (enabled: boolean) =>
    invoke<LaunchSettings>("set_silent_start", { enabled }),
  quitApp: () => invoke<void>("quit_app"),
  addSubscription: (input: SubscriptionInput) =>
    invoke<ActionResult>("add_subscription", { input }),
  refreshSubscription: (subscriptionId: string) =>
    invoke<ActionResult>("refresh_subscription", { subscriptionId }),
  deleteSubscription: (subscriptionId: string) =>
    invoke<ActionResult>("delete_subscription", { subscriptionId }),
  setSubscriptionRuleImport: (subscriptionId: string, enabled: boolean) =>
    invoke<ActionResult>("set_subscription_rule_import", {
      subscriptionId,
      enabled,
    }),
  addManualNode: (input: ManualNodeInput) =>
    invoke<ActionResult>("add_manual_node", { input }),
  addManualLinks: (links: string, name?: string | null) =>
    invoke<ActionResult>("add_manual_links", { links, name: name || null }),
  deleteManualNode: (nodeId: string) =>
    invoke<ActionResult>("delete_manual_node", { nodeId }),
  selectRegion: (code: string) =>
    invoke<ActionResult>("select_region", { input: { code } }),
  setRegionPin: (region: string, nodeId: string | null) =>
    invoke<ActionResult>("set_region_pin", { input: { region, nodeId } }),
  setRoutingPolicy: (policy: RoutingPolicy) =>
    invoke<ActionResult>("set_routing_policy", { policy }),
  setFallback: (fallback: DefaultFallback) =>
    invoke<ActionResult>("set_fallback", { fallback }),
  setConnectionMode: (mode: ConnectionMode) =>
    invoke<ActionResult>("set_connection_mode", { mode }),
  setAllowLan: (allow: boolean) =>
    invoke<ActionResult>("set_allow_lan", { allow }),
  setDnsEnhanced: (enabled: boolean) =>
    invoke<ActionResult>("set_dns_enhanced", { enabled }),
  setIpv6Enabled: (enabled: boolean) =>
    invoke<ActionResult>("set_ipv6_enabled", { enabled }),
  setTheme: (theme: ThemePreference) =>
    invoke<ActionResult>("set_theme", { theme }),
  checkCoreUpdate: () => invoke<ActionResult>("check_core_update"),
  installCoreUpdate: () => invoke<ActionResult>("install_core_update"),
  recheckCore: () => invoke<ActionResult>("recheck_core"),
  setCoreUpdatePreferences: (autoCheck: boolean, autoUpdate: boolean) =>
    invoke<ActionResult>("set_core_update_preferences", {
      autoCheck,
      autoUpdate,
    }),
  openCoreDir: () => invoke<void>("open_core_dir"),
  openCoreReleases: () => invoke<void>("open_core_releases"),
  saveRule: (ruleId: string | null, input: RuleInput) =>
    invoke<ActionResult>("save_rule", { ruleId, input }),
  deleteRule: (ruleId: string) =>
    invoke<ActionResult>("delete_rule", { ruleId }),
  reorderRule: (ruleId: string, direction: number) =>
    invoke<ActionResult>("reorder_rule", { ruleId, direction }),
  startScan: (nodeIds?: string[]) =>
    invoke<Snapshot>("start_scan", { nodeIds: nodeIds ?? null }),
  cancelScan: () => invoke<void>("cancel_scan"),
  connect: () => invoke<ActionResult>("connect"),
  disconnect: () => invoke<ActionResult>("disconnect"),
  checkHelper: () => invoke<ActionResult>("check_helper"),
  refreshDirectExit: () => invoke<Snapshot>("refresh_direct_exit"),
  installHelper: () => invoke<ActionResult>("install_helper"),
  uninstallHelper: () => invoke<ActionResult>("uninstall_helper"),
  helperLogs: () => invoke<string[]>("helper_logs"),
};

export type { RegionView };
