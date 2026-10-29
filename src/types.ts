export type DefaultFallback = "direct" | "proxy";
export type RoutingPolicy = "direct" | "split" | "global";
export type ConnectionMode = "systemProxy" | "tun";
export type ThemePreference = "system" | "dark" | "light";
export type MatchType =
  | "domain"
  | "domainSuffix"
  | "domainKeyword"
  | "domainRegex"
  | "ipCidr"
  | "ipCidr6"
  | "geoIp";
export type TargetKind = "default" | "region" | "node" | "direct" | "reject";
export type ManualProtocol =
  | "shadowsocks"
  | "trojan"
  | "vmess"
  | "vless"
  | "hysteria2"
  | "tuic";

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

export interface NodeView {
  id: string;
  name: string;
  protocol: string;
  server: string;
  port: number;
  manual: boolean;
  subscriptionId?: string | null;
  subscriptionName?: string | null;
  geo?: GeoInfo | null;
  latencyMs?: number | null;
  checkedAt?: string | null;
  probeError?: string | null;
  selected: boolean;
  regionPinned: boolean;
}

export interface SubscriptionView {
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
  source: string;
  process?: string | null;
  processPath?: string | null;
  rule: string;
  rulePayload: string;
  chains: string[];
  exitKind: ConnectionExitKind;
  exitNode?: string | null;
  countryCode?: string | null;
  lastVerifiedIp?: string | null;
  lastVerifiedAt?: string | null;
  startedAt?: string | null;
  upload: number;
  download: number;
}

export interface ConnectionsSnapshot {
  connected: boolean;
  updatedAt: string;
  uploadTotal: number;
  downloadTotal: number;
  connections: LiveConnectionView[];
}

export interface LaunchSettings {
  autostartEnabled: boolean;
  silentStart: boolean;
}

export interface RuleTarget {
  kind: TargetKind;
  value?: string | null;
}

export interface RouteRule {
  id: string;
  matchType: MatchType;
  value: string;
  target: RuleTarget;
  enabled: boolean;
  subscriptionId?: string | null;
}

export type RuleSourceFilter = "all" | "local" | "subscription";

export interface RuleListItem extends RouteRule {
  priority: number;
  sourceName?: string | null;
  canMoveUp: boolean;
  canMoveDown: boolean;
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

export interface ScanState {
  running: boolean;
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
  exitIp?: string | null;
  exitCountry?: string | null;
  uploadBps?: number | null;
  downloadBps?: number | null;
  trafficCheckedAt?: string | null;
  error?: string | null;
  warning?: string | null;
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

export interface Snapshot {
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
  selectedRegion?: string | null;
  fallback: DefaultFallback;
  directOnly: boolean;
  globalProxy: boolean;
  connectionMode: ConnectionMode;
  allowLan: boolean;
  lanEndpoint?: string | null;
  scan: ScanState;
  connection: ConnectionState;
  coreAvailable: boolean;
  coreVersion?: string | null;
  core: CoreStatus;
  directExit?: GeoInfo | null;
  dnsEnhanced: boolean;
  ipv6Enabled: boolean;
  theme: ThemePreference;
}

export interface ActionResult {
  snapshot: Snapshot;
  message?: string | null;
}

export interface SubscriptionInput {
  name?: string | null;
  url?: string | null;
  content?: string | null;
  importRules?: boolean | null;
}

export interface ManualNodeInput {
  name?: string | null;
  protocol: ManualProtocol;
  server: string;
  port: number;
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
  matchType: MatchType;
  value: string;
  target: RuleTarget;
  enabled?: boolean | null;
}
