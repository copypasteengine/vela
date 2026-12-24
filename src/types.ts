export type DefaultFallback = "direct" | "proxy";
export type RoutingPolicy = "direct" | "split" | "global";
export type ConnectionMode = "systemProxy" | "tun";
export type ThemePreference = "system" | "dark" | "light";
export type SubscriptionFetchMode = "auto" | "direct" | "proxy";

export interface SystemProxyBypassPreferences {
  useDefaults: boolean;
  customEntries: string[];
}

/** DNS servers and search / split-DNS domains currently handed out by the OS. */
export interface SystemDnsInfo {
  servers: string[];
  searchDomains: string[];
}

export type AutoSelectStrategy = "urlTest" | "fallback";

export interface RoutingStrategyPreferences {
  strategy: AutoSelectStrategy;
  healthCheckUrl: string;
  intervalSecs: number;
  toleranceMs: number;
}

export type MatchType =
  | "domain"
  | "domainSuffix"
  | "domainKeyword"
  | "domainRegex"
  | "ipCidr"
  | "ipCidr6"
  | "srcIpCidr"
  | "geoIp"
  | "geoSite"
  | "ruleSet"
  | "processName"
  | "processPath"
  | "dstPort"
  | "inName"
  | "inPort"
  | "network";
export type TargetKind = "default" | "region" | "node" | "direct" | "reject";
export type ManualProtocol =
  "shadowsocks" | "trojan" | "vmess" | "vless" | "hysteria2" | "tuic" | "direct";

export interface GeoInfo {
  ip: string;
  countryCode: string;
  country: string;
  city?: string | null;
  region?: string | null;
  asn?: number | null;
  organization?: string | null;
  source: string;
  checkedAt: string;
}

export type StabilityGrade = "steady" | "fluctuating" | "unstable";

export interface NodeStabilitySummary {
  sampleCount24h: number;
  successCount24h: number;
  uptimePct24h?: number | null;
  uptimePct7d?: number | null;
  p50LatencyMs?: number | null;
  jitterMs?: number | null;
  score?: number | null;
  grade?: StabilityGrade | null;
  consecutiveFailures: number;
  lastSampleAt?: string | null;
}

export interface CachedSpeedProbe {
  downloadMbps: number;
  bytesRead: number;
  elapsedMs: number;
  testedAt: string;
  source: string;
}

export interface CachedUnlockProbe {
  checkedAt: string;
  services: ServiceUnlockItem[];
}

export interface CachedNodeProbe {
  speed?: CachedSpeedProbe | null;
  unlock?: CachedUnlockProbe | null;
}

export interface NodeHealthBucket {
  hourStart: string;
  total: number;
  ok: number;
  avgLatencyMs?: number | null;
}

export interface DailyTrafficPoint {
  day: string;
  uploadBytes: number;
  downloadBytes: number;
}

export interface TrafficHistoryReport {
  days: number;
  totalUpload: number;
  totalDownload: number;
  daily: DailyTrafficPoint[];
  processes: TrafficRankingItem[];
  hosts: TrafficRankingItem[];
  nodes: TrafficRankingItem[];
  subscriptions: TrafficRankingItem[];
  interfaces?: TrafficRankingItem[];
}

export interface TelemetryStorageStats {
  dbBytes: number;
  retentionDays: number;
  sampleCount: number;
  probeCacheCount: number;
  trafficDayCount: number;
}

export type OutboundInterfaceSource =
  | "rule"
  | "node"
  | "chain_entry"
  | "global"
  | "os_default"
  | "loopback"
  | "mixed"
  | "none";

export interface NetworkInterfaceView {
  name: string;
  displayName?: string | null;
  ipv4: string[];
  ipv6: string[];
  isDefault: boolean;
  hasGateway: boolean;
  isPhysical: boolean;
  isVirtual: boolean;
  usable: boolean;
}

export interface NodeView {
  available: boolean;
  id: string;
  name: string;
  protocol: string;
  server: string;
  port: number;
  manual: boolean;
  dialerProxy?: string | null;
  interfaceName?: string | null;
  configuredInterfaceName?: string | null;
  interfaceOverridden?: boolean;
  interfaceOnline?: boolean | null;
  subscriptionId?: string | null;
  subscriptionName?: string | null;
  geo?: GeoInfo | null;
  latencyMs?: number | null;
  checkedAt?: string | null;
  probeError?: string | null;
  selected: boolean;
  regionPinned: boolean;
  pinnedRegion?: string | null;
  stability?: NodeStabilitySummary | null;
  probeCache?: CachedNodeProbe | null;
}

export interface NodeFilter {
  excludeInfoNodes: boolean;
  excludePattern?: string | null;
}

export interface SubscriptionView {
  autoUpdate: boolean;
  fetchMode?: SubscriptionFetchMode;
  checkedAt?: string | null;
  refreshNote?: string | null;
  enabled: boolean;
  id: string;
  name: string;
  url?: string | null;
  nodeCount: number;
  createdAt: string;
  updatedAt?: string | null;
  lastError?: string | null;
  importRules: boolean;
  ruleCount: number;
  ruleImportNote?: string | null;
  traffic?: SubscriptionTraffic | null;
  nodeFilter: NodeFilter;
}

export interface SubscriptionTraffic {
  uploadBytes: number;
  downloadBytes: number;
  usedBytes: number;
  totalBytes?: number | null;
  remainingBytes?: number | null;
  expiresAt?: string | null;
  updatedAt: string;
}

export interface RegionView {
  code: string;
  nodeCount: number;
  bestLatencyMs?: number | null;
  fastestNodeId?: string | null;
  fastestNodeName?: string | null;
  pinnedNodeId?: string | null;
  pinnedNodeName?: string | null;
  pinnedNodeUnavailable: boolean;
  selected: boolean;
}

export interface StrategyExitView {
  ruleId?: string | null;
  groupName?: string | null;
  activeNode?: string | null;
  countryCode?: string | null;
  lastVerifiedIp?: string | null;
  lastVerifiedAt?: string | null;
  delayMs?: number | null;
  error?: string | null;
}

export interface StrategyExitSnapshot {
  connected: boolean;
  defaultExit: StrategyExitView;
  rules: StrategyExitView[];
}

export type ConnectionExitKind = "proxy" | "direct" | "reject" | "unknown";

export interface LiveConnectionView {
  id: string;
  host: string;
  destinationIp: string;
  destinationPort: string;
  network: string;
  inbound: string;
  inboundName?: string | null;
  inboundIp?: string | null;
  inboundPort?: string | null;
  inboundUser?: string | null;
  source: string;
  sourceIp?: string | null;
  process?: string | null;
  processPath?: string | null;
  rule: string;
  rulePayload: string;
  chains: string[];
  exitKind: ConnectionExitKind;
  exitNode?: string | null;
  outboundInterface?: string | null;
  outboundInterfaceSource?: OutboundInterfaceSource | null;
  countryCode?: string | null;
  lastVerifiedIp?: string | null;
  lastVerifiedAt?: string | null;
  startedAt?: string | null;
  upload: number;
  download: number;
}

export interface ClosedConnectionView extends LiveConnectionView {
  closedAt: string;
}

export interface TrafficRankingItem {
  key: string;
  label: string;
  upload: number;
  download: number;
  total: number;
  connectionCount: number;
  activeCount: number;
}

export interface LeadConnectionView {
  process?: string | null;
  host: string;
  exitNode?: string | null;
  countryCode?: string | null;
}

export interface ConnectionsSnapshot {
  connected: boolean;
  sessionId: string | null;
  updatedAt: string;
  uploadTotal: number;
  downloadTotal: number;
  memoryBytes: number | null;
  activeCount?: number;
  leadConnection?: LeadConnectionView | null;
  connections: LiveConnectionView[];
  recentClosed?: ClosedConnectionView[];
  processStats?: TrafficRankingItem[];
  hostStats?: TrafficRankingItem[];
  interfaceStats?: TrafficRankingItem[];
}

export interface KernelTraffic {
  sessionId: string;
  updatedAt: string;
  uploadBps: number;
  downloadBps: number;
}

export interface KernelStatus {
  history?: KernelTraffic[];
  traffic: KernelTraffic | null;
  connections: ConnectionsSnapshot | null;
}

export interface LaunchSettings {
  autostartEnabled: boolean;
  silentStart: boolean;
  autoConnect: boolean;
}

export interface RuleTarget {
  kind: TargetKind;
  value?: string | null;
}

export interface RouteRule {
  noResolve?: boolean | null;
  id: string;
  matchType: MatchType;
  value: string;
  target: RuleTarget;
  outboundInterface?: string | null;
  enabled: boolean;
  subscriptionId?: string | null;
}

export type RuleSourceFilter = "all" | "local" | "subscription";

export interface RuleListItem extends RouteRule {
  priority: number;
  sourceName?: string | null;
  effective: boolean;
  pauseReason?: string | null;
  canMoveUp: boolean;
  canMoveDown: boolean;
  effectiveOutboundInterface?: string | null;
  interfaceOverridden?: boolean;
}

export interface RuleQuery {
  query: string;
  source: RuleSourceFilter;
  enabled?: boolean | null;
  matchType?: MatchType | null;
  offset: number;
  limit: number;
}

export interface RulePage {
  items: RuleListItem[];
  total: number;
  filteredTotal: number;
  enabledTotal: number;
  localTotal: number;
  subscriptionTotal: number;
  offset: number;
  limit: number;
}

export interface RuleTestInput {
  query: string;
  ip?: string | null;
  process?: string | null;
  port?: number | null;
  network?: string | null;
  srcIp?: string | null;
  inboundName?: string | null;
  inboundPort?: number | null;
}

export interface RuleTestMatch {
  ruleId: string;
  priority: number;
  matchType: MatchType;
  value: string;
  target: RuleTarget;
  outboundInterface?: string | null;
  sourceName?: string | null;
  matchedEntry?: string | null;
}

export interface RuleTestResult {
  normalizedDomain?: string | null;
  normalizedIp?: string | null;
  normalizedProcess?: string | null;
  normalizedPort?: number | null;
  normalizedNetwork?: string | null;
  normalizedSrcIp?: string | null;
  normalizedInboundName?: string | null;
  normalizedInboundPort?: number | null;
  routingMode: string;
  effectiveTarget: RuleTarget;
  effectiveReason: string;
  matchedRule?: RuleTestMatch | null;
  resolvedNodeName?: string | null;
  resolvedNodeProtocol?: string | null;
  outboundInterface?: string | null;
  outboundInterfaceSource?: OutboundInterfaceSource | null;
  skippedIpRules: number;
  geoipCountry?: string | null;
  geoipAvailable: boolean;
  notes: string[];
}

export interface ScanState {
  running: boolean;
  background: boolean;
  total: number;
  done: number;
  failed: number;
  current?: string | null;
  startedAt?: string | null;
  finishedAt?: string | null;
  message?: string | null;
}

export interface ConnectionState {
  connected: boolean;
  starting: boolean;
  helperInstalled: boolean;
  helperOutdated: boolean;
  helperVersion?: string | null;
  corePid?: number | null;
  proxyPort?: number | null;
  startedAt?: string | null;
  exitGeo?: GeoInfo | null;
  exitChecking: boolean;
  exitError?: string | null;
  uploadBps?: number | null;
  downloadBps?: number | null;
  trafficCheckedAt?: string | null;
  error?: string | null;
  warning?: string | null;
  routingWarning?: string | null;
}

export interface NetworkDiagnostics {
  checkedAt: string;
  platform: string;
  issues: { level: "info" | "warning" | "error"; message: string }[];
  outboundInterface?: string | null;
  externalTun: boolean;
  portConflict: boolean;
}

export interface CoreStatus {
  available: boolean;
  version?: string | null;
  path?: string | null;
  source: "user" | "bundled" | string;
  userDir: string;
  binaryName: string;
  latestVersion?: string | null;
  updateAvailable: boolean;
  checkedAt?: string | null;
  lastError?: string | null;
  autoCheck: boolean;
  autoUpdate: boolean;
}

export interface DnsPreferences {
  bootstrap: string[];
  upstreams: string[];
  policies?: Record<string, string[]>;
  policyOutbounds?: Record<string, string>;
  fakeIpFilter?: string[];
  fakeIpRange?: string | null;
  hosts?: Record<string, string[]>;
  directNameserver?: string[];
  directNameserverFollowPolicy?: boolean;
}

export interface Snapshot {
  catalogueRevision: number;
  pendingVerifications: number;
  maintenance: MaintenancePreferences;
  rulesRevision: string;
  revision: number;
  version: string;
  platform: string;
  dataDir: string;
  subscriptions: SubscriptionView[];
  nodes: NodeView[];
  regions: RegionView[];
  ruleCount: number;
  enabledRuleCount: number;
  localRuleCount: number;
  subscriptionRuleCount: number;
  defaultExitMode: "region" | "auto";
  selectedRegion?: string | null;
  selectedRegionPin?: string | null;
  fallback: DefaultFallback;
  directOnly: boolean;
  globalProxy: boolean;
  connectionMode: ConnectionMode;
  allowLan: boolean;
  lanListenInterfaces?: string[];
  lanAllowedIps?: string[];
  proxyPort: number;
  closeConnectionsOnSwitch: boolean;
  lanEndpoint?: string | null;
  scan: ScanState;
  connection: ConnectionState;
  coreAvailable: boolean;
  coreVersion?: string | null;
  core: CoreStatus;
  directExit?: GeoInfo | null;
  dnsEnhanced: boolean;
  dns: DnsPreferences;
  tun?: TunPreferences;
  ipv6Enabled: boolean;
  defaultOutboundInterface?: string | null;
  osOutboundInterface?: string | null;
  autoConnect?: boolean;
  systemProxyBypass?: SystemProxyBypassPreferences;
  routingStrategy?: RoutingStrategyPreferences;
  theme: ThemePreference;
}

export interface MaintenancePreferences {
  subscriptionsEnabled: boolean;
  subscriptionHours: number;
  verificationEnabled: boolean;
  verificationMinutes: number;
}

export type ActionErrorHandler = (message: string) => void;

export interface ActionResult {
  snapshot: Snapshot;
  message?: string | null;
}

export interface SubscriptionInput {
  autoUpdate?: boolean | null;
  fetchMode?: SubscriptionFetchMode | null;
  name?: string | null;
  url?: string | null;
  content?: string | null;
  importRules?: boolean | null;
  nodeFilter?: NodeFilter;
}

export interface ManualNodeInput {
  name?: string | null;
  protocol: ManualProtocol;
  server?: string;
  port?: number;
  interfaceName?: string | null;
  password?: string | null;
  uuid?: string | null;
  cipher?: string | null;
  sni?: string | null;
  tls?: boolean | null;
  network?: string | null;
  host?: string | null;
  path?: string | null;
}

export interface RuleInput {
  insertFirst?: boolean;
  beforeRuleId?: string | null;
  noResolve?: boolean | null;
  matchType: MatchType;
  value: string;
  target: RuleTarget;
  outboundInterface?: string | null;
  enabled?: boolean | null;
}

export type RuleBatchAction =
  | { kind: "enable" }
  | { kind: "disable" }
  | { kind: "setTarget"; target: RuleTarget }
  | { kind: "setOutboundInterface"; outboundInterface?: string | null }
  | { kind: "delete" };

export interface RuleBatchInput {
  ruleIds: string[];
  action: RuleBatchAction;
}

export interface RulePresetEntryView {
  matchType: MatchType;
  value: string;
  noResolve: boolean;
  alreadyExists: boolean;
}

export interface RulePresetView {
  id: string;
  name: string;
  summary: string;
  category: string;
  defaultTarget: RuleTarget;
  targetConfigurable: boolean;
  requiresGeosite: boolean;
  requiresGeoip: boolean;
  totalCount: number;
  newCount: number;
  duplicateCount: number;
  entries: RulePresetEntryView[];
}

export interface GeoPreferences { enabled: boolean; autoUpdate: boolean; url: string; viaProxy: boolean; }
export interface GeoStatus { revision: number; preferences: GeoPreferences; available: boolean; busy: boolean; pendingApply: boolean; received: number; total?: number | null; databaseType?: string | null; builtAt?: string | null; updatedAt?: string | null; size: number; error?: string | null; source?: string | null; }
export type NodeConfig = Record<string, unknown>;

export interface RestorePreview { token: string; createdAt: string; subscriptions: number; nodes: number; rules: number; currentSubscriptions: number; currentNodes: number; currentRules: number; devicePreferences: boolean; warnings: string[]; source: string; }
export interface SnapshotView { name: string; createdAt: string; size: number; }
export type SyncProvider = "webdav" | "icloud";
export interface TunPreferences {
  mtu: number;
  excludedRoutes: string[];
  excludeInterfaces?: string[];
  includeInterfaces?: string[];
}
export interface SyncPreferences { active: SyncProvider | null; autoSync: boolean; webdavUrl: string; webdavUsername: string; icloudDir: string | null; }
export interface CloudVersion { id: string; parents: string[]; createdAt: string; hash: string; }
export interface CloudHistoryItem { version: CloudVersion; protected: boolean; }
export interface CloudHistorySummary { keep: number; available: number; protected: number; pendingCleanup: number; }
export interface CloudHistoryView { provider: SyncProvider; history: CloudHistorySummary | null; items: CloudHistoryItem[]; }
export interface SyncStatus { history?: CloudHistorySummary | null; credentials: { webdavPasswordSaved: boolean; encryptionPasswordSaved: boolean; error?: string | null }; versionCount: number; revision: number; preferences: SyncPreferences; busy: boolean; state: string; message?: string | null; error?: string | null; lastSuccess?: string | null; provider?: SyncProvider | null; heads: CloudVersion[]; pendingPreview?: RestorePreview | null; }

export type SnapshotUpdate =
  | { kind: "full"; value: Snapshot }
  | { kind: "live"; value: Pick<Snapshot, "revision" | "scan" | "connection" | "directExit" | "pendingVerifications" | "core" | "coreAvailable" | "coreVersion" | "lanEndpoint"> };

export interface DnsTestResult {
  recordType: "A" | "AAAA";
  matchedRule: string | null;
  kind: string;
  server: string;
  domain: string;
  elapsedMs: number;
  addresses: string[];
  error: string | null;
  boundInterface?: string | null;
}

export interface SubscriptionPreviewSource {
  sourceId: string;
  sourceName: string;
  status: "updated" | "unchanged" | "failed" | string;
  added: string[];
  removed: string[];
  changed: string[];
  filtered: string[];
  rulesBefore: number;
  rulesAfter: number;
  ruleNote?: string | null;
  note?: string | null;
  error?: string | null;
}

export interface SubscriptionPreview {
  capacity?: ConfigurationCapacity | null;
  token: string;
  sourceName: string;
  added: string[];
  removed: string[];
  changed: string[];
  filtered?: string[];
  rulesBefore: number;
  rulesAfter: number;
  ruleNote: string | null;
  note: string;
  sources?: SubscriptionPreviewSource[];
}

export type CloseScope =
  | { kind: "selected"; value: string[] }
  | {
      kind: "processPath" | "processName" | "node" | "outboundInterface" | "sourceIp";
      value: string;
    };
export interface ClosePreview { token: string; count: number; session: string; examples: string[]; }
export interface CloseResult { closed: number; failed: number; interrupted: boolean; }


export interface ShortcutPreferences { show: string; connection: string; policy: string }
export interface ShortcutStatus { preferences: ShortcutPreferences; available: boolean; activeCount: number; error: string | null; backend?: string; assigned?: string[] }

export interface RuleResource { id: string; name: string; behavior: "domain" | "ipcidr" | "classical"; entries: number; updatedAt: string; refreshable: boolean; references: number; rules: { id: string; value: string; enabled: boolean; source: string }[] }
export interface RuleResourceInput { name: string; behavior: RuleResource["behavior"]; format: "yaml" | "text" | "mrs" | "auto"; url?: string | null; content?: string | null }

export interface OperationStatus { id: string; phase: string; received: number; total: number | null; running: boolean }

export interface ConfigurationCapacity { backupBytes: number; backupLimit: number; tunBytes: number | null; tunLimit: number; warnings: string[] }

export interface KernelLogEntry {
  timestamp: string;
  level: string;
  payload: string;
}

export interface NodeSpeedResult {
  nodeId: string;
  nodeName: string;
  downloadMbps?: number | null;
  bytesRead: number;
  elapsedMs: number;
  testedAt: string;
  source: string;
  cancelled: boolean;
  error?: string | null;
}

export type ServiceUnlockStatus =
  | "unlocked"
  | "originalsOnly"
  | "blocked"
  | "unknown"
  | "error";

export interface ServiceUnlockItem {
  service: string;
  label: string;
  status: ServiceUnlockStatus;
  region?: string | null;
  detail: string;
  latencyMs?: number | null;
}

export interface NodeUnlockResult {
  nodeId: string;
  nodeName: string;
  checkedAt: string;
  services: ServiceUnlockItem[];
}

export interface NodeShareExport {
  nodeId: string;
  nodeName: string;
  protocol: string;
  shareLink?: string | null;
  yaml: string;
  isChain: boolean;
  note?: string | null;
}

export interface LanAddress {
  interface: string;
  displayName?: string | null;
  ip: string;
  preferred: boolean;
  isVirtual?: boolean;
  listening?: boolean;
}

export interface ActiveExitDelayResult {
  activeNode?: string | null;
  countryCode?: string | null;
  delayMs?: number | null;
  checkedAt: string;
  error?: string | null;
  consecutiveFailures?: number;
}

export interface ChainProbeRequest {
  entryId: string;
  exitId: string;
  targetUrl?: string | null;
}

export interface ChainProbeResult {
  entryId: string;
  exitId: string;
  entryMs?: number | null;
  hopTcpMs?: number | null;
  hopTcpNote?: string | null;
  chainMs?: number | null;
  targetUrl: string;
  testedAt: string;
  error?: string | null;
}

export type ChainFixedSlot = "entry" | "exit";

export interface ChainCandidatesProbeRequest {
  fixedSlot: ChainFixedSlot;
  fixedNodeId: string;
  candidateIds: string[];
  targetUrl?: string | null;
}

export interface ChainCandidateLatency {
  nodeId: string;
  chainMs?: number | null;
  error?: string | null;
}

export interface ChainCandidatesProbeResult {
  fixedSlot: ChainFixedSlot;
  fixedNodeId: string;
  targetUrl: string;
  testedAt: string;
  results: ChainCandidateLatency[];
}

export type TargetProbeScope = "regions" | "nodes";

export interface TargetRouteProbeRequest {
  targetUrl: string;
  scope: TargetProbeScope;
  regionCode?: string | null;
}

export interface TargetRegionLatency {
  regionCode: string;
  bestMs?: number | null;
  bestNodeId?: string | null;
  bestNodeName?: string | null;
  testedCount: number;
  error?: string | null;
}

export interface TargetNodeLatency {
  nodeId: string;
  nodeName: string;
  regionCode?: string | null;
  delayMs?: number | null;
  error?: string | null;
}

export interface TargetRouteProbeResult {
  targetUrl: string;
  testedAt: string;
  directMs?: number | null;
  directError?: string | null;
  regions: TargetRegionLatency[];
  nodes: TargetNodeLatency[];
}
