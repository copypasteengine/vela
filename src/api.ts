import { invoke } from "@tauri-apps/api/core";
import type {
  ActionResult,
  ConnectionMode,
  ConnectionsSnapshot,
  LaunchSettings,
  ManualNodeInput,
  RegionView,
  RouteMode,
  RuleInput,
  RulePage,
  RuleQuery,
  Snapshot,
  StrategyExitSnapshot,
  SubscriptionInput,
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
  selectNode: (nodeId: string | null) =>
    invoke<ActionResult>("select_node", { input: { nodeId } }),
  selectRegion: (code: string) =>
    invoke<ActionResult>("select_region", { input: { code } }),
  setRouteMode: (mode: RouteMode) =>
    invoke<ActionResult>("set_route_mode", { mode }),
  setConnectionMode: (mode: ConnectionMode) =>
    invoke<ActionResult>("set_connection_mode", { mode }),
  setAllowLan: (allow: boolean) =>
    invoke<ActionResult>("set_allow_lan", { allow }),
  setDnsEnhanced: (enabled: boolean) =>
    invoke<ActionResult>("set_dns_enhanced", { enabled }),
  setIpv6Enabled: (enabled: boolean) =>
    invoke<ActionResult>("set_ipv6_enabled", { enabled }),
  saveRule: (ruleId: string | null, input: RuleInput) =>
    invoke<ActionResult>("save_rule", { ruleId, input }),
  deleteRule: (ruleId: string) =>
    invoke<ActionResult>("delete_rule", { ruleId }),
  reorderRule: (ruleId: string, direction: number) =>
    invoke<ActionResult>("reorder_rule", { ruleId, direction }),
  startScan: () => invoke<Snapshot>("start_scan"),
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
