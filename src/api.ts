import { invoke } from "@tauri-apps/api/core";
import type {
  ActionResult,
  ActiveExitDelayResult,
  ChainCandidatesProbeRequest,
  ChainCandidatesProbeResult,
  ChainProbeRequest,
  ChainProbeResult,
  CloudHistoryView,
  ConnectionMode,
  ConnectionsSnapshot,
  DefaultFallback,
  DnsPreferences,
  DnsTestResult,
  GeoPreferences,
  GeoStatus,
  KernelLogEntry,
  KernelStatus,
  LanAddress,
  LaunchSettings,
  MaintenancePreferences,
  ManualNodeInput,
  NetworkDiagnostics,
  NetworkInterfaceView,
  NodeConfig,
  NodeFilter,
  NodeHealthBucket,
  NodeShareExport,
  NodeSpeedResult,
  NodeUnlockResult,
  OperationStatus,
  RegionView,
  RestorePreview,
  RoutingPolicy,
  RoutingStrategyPreferences,
  RuleBatchInput,
  RuleInput,
  RulePage,
  RulePresetView,
  RuleQuery,
  RuleResource,
  RuleResourceInput,
  RuleTarget,
  RuleTestInput,
  RuleTestResult,
  ShortcutPreferences,
  ShortcutStatus,
  TelemetryStorageStats,
  TrafficHistoryReport,
  Snapshot,
  SnapshotUpdate,
  SnapshotView,
  StrategyExitSnapshot,
  SubscriptionFetchMode,
  TargetRouteProbeRequest,
  TargetRouteProbeResult,
  SubscriptionInput,
  SubscriptionPreview,
  SyncPreferences,
  SyncProvider,
  SyncStatus,
  SystemDnsInfo,
  SystemProxyBypassPreferences,
  ThemePreference,
  TunPreferences,
} from "./types";

export const api = {
  operation: (kind: string) => invoke<OperationStatus | null>("get_operation", { kind }),
  cancelOperation: (kind: string, id: string) => invoke<boolean>("cancel_operation", { kind, id }),
  previewNewSubscription: (input: SubscriptionInput, operationId?: string) => invoke<SubscriptionPreview>("preview_new_subscription", { input, operationId }),
  ruleResourceEdit: (id: string) => invoke<{input: RuleResourceInput; revision: string}>("get_rule_resource_edit", { id }),
  saveRuleResource: (id: string, revision: string, input: RuleResourceInput) => invoke<ActionResult>("save_rule_resource", { id, revision, input }),
  cleanRuleResources: (ids: string[], cache: boolean) => invoke<ActionResult>("clean_rule_resources", { ids, cache }),
  ruleResources: () => invoke<RuleResource[]>("get_rule_resources"),
  addRuleResource: (input: RuleResourceInput) => invoke<ActionResult>("add_rule_resource", { input }),
  refreshRuleResource: (id: string) => invoke<ActionResult>("refresh_rule_resource", { id }),
  deleteRuleResource: (id: string) => invoke<ActionResult>("delete_rule_resource", { id }),
  shortcuts: () => invoke<ShortcutStatus>("get_shortcuts"),
  setShortcuts: (preferences: ShortcutPreferences) => invoke<ShortcutStatus>("set_shortcuts", { preferences }),
  beginShortcutRecording: (token: string) => invoke<void>("begin_shortcut_recording", { token }),
  endShortcutRecording: (token: string) => invoke<void>("end_shortcut_recording", { token }),
  exportDiagnostics: () => invoke<string | null>("export_diagnostics"),
  testDns: (preferences: DnsPreferences, domain?: string, recordType: "A" | "AAAA" = "A") => invoke<DnsTestResult[]>("test_dns", { preferences, domain, recordType }),
  setTunPreferences: (preferences: TunPreferences) => invoke<ActionResult>("set_tun_preferences", { preferences }),
  setDnsPreferences: (preferences: DnsPreferences) => invoke<ActionResult>("set_dns_preferences", { preferences }),
  setMaintenancePreferences: (preferences: MaintenancePreferences) => invoke<ActionResult>("set_maintenance_preferences", { preferences }),
  setSubscriptionEnabled: (subscriptionId: string, enabled: boolean, pauseProxy = false) => invoke<ActionResult>("set_subscription_enabled", { subscriptionId, enabled, pauseProxy }),
  setSubscriptionAutoUpdate: (subscriptionId: string, enabled: boolean) => invoke<ActionResult>("set_subscription_auto_update", { subscriptionId, enabled }),
  setSubscriptionFetchMode: (subscriptionId: string, mode: SubscriptionFetchMode) => invoke<ActionResult>("set_subscription_fetch_mode", { subscriptionId, mode }),
  setSubscriptionNodeFilter: (subscriptionId: string, filter: NodeFilter) => invoke<ActionResult>("set_subscription_node_filter", { subscriptionId, filter }),
  nodeConfig: (nodeId: string) => invoke<NodeConfig>("get_node_config", { nodeId }),
  saveNodeConfig: (nodeId: string | null, value: NodeConfig) => invoke<ActionResult>("save_node_config", { nodeId, value }),
  useNodeExit: (nodeId: string) => invoke<ActionResult>("use_node_exit", { nodeId }),
  openGeoDir: () => invoke<void>("open_geo_dir"),
  discardRestore: (token: string) => invoke<void>("discard_restore", { token }),
  geoStatus: () => invoke<GeoStatus>("get_geo_status"),
  setGeoPreferences: (preferences: GeoPreferences) => invoke<ActionResult>("set_geo_preferences", { preferences }),
  downloadGeo: () => invoke<GeoStatus>("download_geo"),
  cancelGeo: () => invoke<void>("cancel_geo"),
  importGeo: () => invoke<GeoStatus>("import_geo"),
  exportBackup: (password: string | null, encrypted: boolean, includeDevice: boolean, includeFiles: boolean) => invoke<string | null>("export_backup", { password, encrypted, includeDevice, includeFiles }),
  previewBackup: (password: string | null) => invoke<RestorePreview | null>("preview_backup", { password }),
  applyRestore: (token: string) => invoke<ActionResult>("apply_restore", { token }),
  snapshots: () => invoke<SnapshotView[]>("get_snapshots"),
  previewSnapshot: (name: string) => invoke<RestorePreview>("preview_snapshot", { name }),
  cloudHistory: (provider: SyncProvider) => invoke<CloudHistoryView>("cloud_history", { provider }),
  setHistoryRetention: (provider: SyncProvider, keep: number) => invoke<SyncStatus>("set_history_retention", { provider, keep }),
  unprotectCloudVersion: (provider: SyncProvider, revision: string) => invoke<void>("unprotect_cloud_version", { provider, revision }),
  protectCloudVersion: (provider: SyncProvider, revision: string) => invoke<void>("protect_cloud_version", { provider, revision }),
  previewCloudVersion: (provider: SyncProvider, revision: string) => invoke<SyncStatus>("preview_cloud_version", { provider, revision }),
  syncRecoveryKey: () => invoke<string>("sync_recovery_key"),
  exportSyncRecovery: () => invoke<boolean>("export_sync_recovery"),
  changeSyncKey: (password?: string) => invoke<SyncStatus>("change_sync_key", { password: password ?? null }),
  syncStatus: () => invoke<SyncStatus>("get_sync_status"),
  rotateSyncLibrary: (provider: SyncProvider) => invoke<SyncStatus>("rotate_sync_library", { provider }),
  configureSync: (preferences: SyncPreferences, webdavPassword?: string, encryptionPassword?: string, generateKey = false) => invoke<SyncStatus>("configure_sync", { input: { preferences, generateKey, webdavPassword: webdavPassword ?? null, encryptionPassword: encryptionPassword ?? null } }),
  pickIcloudDir: () => invoke<string | null>("pick_icloud_dir"),
  testWebdav: (preferences: SyncPreferences, webdavPassword?: string) => invoke<{ elapsedMs: number; message: string }>("test_webdav", { input: { preferences, webdavPassword: webdavPassword ?? null, encryptionPassword: null } }),
  checkSync: (provider: SyncProvider) => invoke<SyncStatus>("check_sync", { provider }),
  syncNow: (provider: SyncProvider, resolution?: "local" | "remote", revision?: string) => invoke<SyncStatus>("sync_now", { provider, resolution: resolution ?? null, revision: revision ?? null }),
  snapshot: () => invoke<Snapshot>("get_snapshot"),
  snapshotUpdate: (catalogueRevision: number | null) => invoke<SnapshotUpdate>("get_snapshot_update", { catalogueRevision }),
  strategyExits: (ruleIds?: string[]) =>
    invoke<StrategyExitSnapshot>("get_strategy_exits", { ruleIds: ruleIds ?? null }),
  rules: (query: RuleQuery) => invoke<RulePage>("get_rules", { query }),
  connections: () => invoke<ConnectionsSnapshot>("get_connections"),
  previewCloseConnections: (scope: import("./types").CloseScope, session: string) => invoke<import("./types").ClosePreview>("preview_close_connections", { scope, session }),
  applyCloseConnections: (token: string) => invoke<import("./types").CloseResult>("apply_close_connections", { token }),
  setCloseOnSwitch: (enabled: boolean) => invoke<import("./types").ActionResult>("set_close_on_switch", { enabled }),
  closeConnection: (id: string, session: string) => invoke<void>("close_connection", { id, session }),
  setTelemetryDemand: (mode: number) => invoke<void>("set_telemetry_demand", { mode }),
  kernelStatus: () => invoke<KernelStatus>("get_kernel_status"),
  networkDiagnostics: () => invoke<NetworkDiagnostics>("get_network_diagnostics"),
  launchSettings: () => invoke<LaunchSettings>("get_launch_settings"),
  setAutostart: (enabled: boolean) =>
    invoke<LaunchSettings>("set_autostart", { enabled }),
  setSilentStart: (enabled: boolean) =>
    invoke<LaunchSettings>("set_silent_start", { enabled }),
  setAutoConnect: (enabled: boolean) =>
    invoke<LaunchSettings>("set_auto_connect", { enabled }),
  quitApp: () => invoke<void>("quit_app"),
  addSubscription: (input: SubscriptionInput) =>
    invoke<ActionResult>("add_subscription", { input }),
  previewSubscription: (subscriptionId: string, operationId?: string) => invoke<import("./types").SubscriptionPreview>("preview_subscription", { subscriptionId, operationId }),
  previewAllSubscriptions: (operationId?: string) => invoke<import("./types").SubscriptionPreview>("preview_all_subscriptions", { operationId }),
  applySubscriptionPreview: (token: string) => invoke<ActionResult>("apply_subscription_preview", { token }),
  discardSubscriptionPreview: (token: string) => invoke<void>("discard_subscription_preview", { token }),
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
    invoke<ActionResult>("add_manual_links", { links, name: name ?? null }),
  deleteManualNode: (nodeId: string) =>
    invoke<ActionResult>("delete_manual_node", { nodeId }),
  setDefaultExitMode: (mode: "region" | "auto") =>
    invoke<ActionResult>("set_default_exit_mode", { mode }),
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
  setSystemProxyBypass: (preferences: SystemProxyBypassPreferences) =>
    invoke<ActionResult>("set_system_proxy_bypass", { preferences }),
  setRoutingStrategyPreferences: (preferences: RoutingStrategyPreferences) =>
    invoke<ActionResult>("set_routing_strategy_preferences", { preferences }),
  setAllowLan: (allow: boolean) =>
    invoke<ActionResult>("set_allow_lan", { allow }),
  setLanPreferences: (
    allowLan: boolean,
    listenInterfaces: string[],
    allowedIps: string[],
  ) =>
    invoke<ActionResult>("set_lan_preferences", {
      allowLan,
      listenInterfaces,
      allowedIps,
    }),
  cleanupStaleSystemProxy: () =>
    invoke<ActionResult>("cleanup_stale_system_proxy"),
  setProxyPort: (port: number) => invoke<ActionResult>("set_proxy_port", { port }),
  setDnsEnhanced: (enabled: boolean) =>
    invoke<ActionResult>("set_dns_enhanced", { enabled }),
  listNetworkInterfaces: (refresh = false) =>
    invoke<NetworkInterfaceView[]>("list_network_interfaces", { refresh }),
  getSystemDnsInfo: () => invoke<SystemDnsInfo>("get_system_dns_info"),
  setDefaultOutboundInterface: (interfaceName: string | null) =>
    invoke<ActionResult>("set_default_outbound_interface", { interfaceName }),
  setNodeInterfaceOverride: (nodeId: string, interfaceName: string | null) =>
    invoke<ActionResult>("set_node_interface_override", { nodeId, interfaceName }),
  setRuleInterfaceOverride: (ruleId: string, interfaceName: string | null) =>
    invoke<ActionResult>("set_rule_interface_override", { ruleId, interfaceName }),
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
  openCurrentCoreDir: () => invoke<void>("open_current_core_dir"),
  openCoreReleases: () => invoke<void>("open_core_releases"),
  saveRule: (ruleId: string | null, input: RuleInput) =>
    invoke<ActionResult>("save_rule", { ruleId, input }),
  deleteRule: (ruleId: string) =>
    invoke<ActionResult>("delete_rule", { ruleId }),
  reorderRule: (ruleId: string, direction: number) =>
    invoke<ActionResult>("reorder_rule", { ruleId, direction }),
  moveRule: (
    ruleId: string,
    options: { targetRuleId?: string | null; toTop?: boolean },
  ) =>
    invoke<ActionResult>("move_rule", {
      ruleId,
      targetRuleId: options.targetRuleId ?? null,
      toTop: options.toTop ?? false,
    }),
  testRuleMatch: (input: RuleTestInput) =>
    invoke<RuleTestResult>("test_rule_match", { input }),
  batchUpdateRules: (input: RuleBatchInput) =>
    invoke<ActionResult>("batch_update_rules", { input }),
  listRulePresets: () => invoke<RulePresetView[]>("list_rule_presets"),
  applyRulePreset: (
    presetId: string,
    target?: RuleTarget | null,
    outboundInterface?: string | null,
  ) =>
    invoke<ActionResult>("apply_rule_preset", {
      presetId,
      target: target ?? null,
      outboundInterface: outboundInterface ?? null,
    }),
  startScan: (nodeIds?: string[]) =>
    invoke<Snapshot>("start_scan", { nodeIds: nodeIds ?? null }),
  testNodeDelays: (nodeIds?: string[]) =>
    invoke<ActionResult>("test_node_delays", { nodeIds: nodeIds ?? null }),
  testNodeSpeed: (nodeId: string) =>
    invoke<NodeSpeedResult>("test_node_speed", { nodeId }),
  testNodeUnlock: (nodeId: string) =>
    invoke<NodeUnlockResult>("test_node_unlock", { nodeId }),
  cancelNodeProbe: () => invoke<void>("cancel_node_probe"),
  getNodeHealthTimeline: (nodeId: string, hours?: number) =>
    invoke<NodeHealthBucket[]>("get_node_health_timeline", {
      nodeId,
      hours: hours ?? 24,
    }),
  getTrafficHistory: (days?: number) =>
    invoke<TrafficHistoryReport>("get_traffic_history", { days: days ?? 7 }),
  getTelemetryStorageStats: () =>
    invoke<TelemetryStorageStats>("get_telemetry_storage_stats"),
  setTelemetryRetentionDays: (days: number) =>
    invoke<TelemetryStorageStats>("set_telemetry_retention_days", { days }),
  clearTelemetryHistory: () =>
    invoke<TelemetryStorageStats>("clear_telemetry_history"),
  probeActiveExitDelay: () =>
    invoke<ActiveExitDelayResult>("probe_active_exit_delay"),
  probeChainLatency: (request: ChainProbeRequest) =>
    invoke<ChainProbeResult>("probe_chain_latency", { request }),
  probeChainCandidates: (request: ChainCandidatesProbeRequest) =>
    invoke<ChainCandidatesProbeResult>("probe_chain_candidates", { request }),
  probeTargetRoutes: (request: TargetRouteProbeRequest) =>
    invoke<TargetRouteProbeResult>("probe_target_routes", { request }),
  exportNodeShareLink: (nodeId: string) =>
    invoke<NodeShareExport>("export_node_share_link", { nodeId }),
  lanAddresses: () => invoke<LanAddress[]>("get_lan_addresses"),
  cancelScan: () => invoke<void>("cancel_scan"),
  connect: () => invoke<ActionResult>("connect"),
  disconnect: () => invoke<ActionResult>("disconnect"),
  checkHelper: () => invoke<ActionResult>("check_helper"),
  refreshNetworkExit: () => invoke<Snapshot>("refresh_network_exit"),
  installHelper: () => invoke<ActionResult>("install_helper"),
  uninstallHelper: () => invoke<ActionResult>("uninstall_helper"),
  helperLogs: () => invoke<string[]>("helper_logs"),
  setLogDemand: (enabled: boolean) => invoke<void>("set_log_demand", { enabled }),
  kernelLogs: () => invoke<KernelLogEntry[]>("get_kernel_logs"),
};

export type { RegionView };
