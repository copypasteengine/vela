import type {
  ActionResult,
  ActiveExitDelayResult,
  ChainCandidatesProbeRequest,
  ChainCandidatesProbeResult,
  ChainProbeRequest,
  ChainProbeResult,
  ClosedConnectionView,
  ClosePreview,
  CloseResult,
  CloseScope,
  CloudHistoryView,
  ConnectionMode,
  ConnectionsSnapshot,
  DefaultFallback,
  DnsPreferences,
  DnsTestResult,
  GeoInfo,
  GeoPreferences,
  GeoStatus,
  KernelLogEntry,
  KernelStatus,
  KernelTraffic,
  LanAddress,
  LaunchSettings,
  LiveConnectionView,
  MaintenancePreferences,
  ManualNodeInput,
  MatchType,
  NetworkDiagnostics,
  NetworkInterfaceView,
  NodeConfig,
  NodeFilter,
  NodeHealthBucket,
  NodeShareExport,
  NodeSpeedResult,
  NodeUnlockResult,
  NodeView,
  RegionView,
  RestorePreview,
  RouteRule,
  RoutingPolicy,
  RoutingStrategyPreferences,
  RuleBatchInput,
  RuleInput,
  RuleListItem,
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
  Snapshot,
  SnapshotUpdate,
  SnapshotView,
  StrategyExitSnapshot,
  SubscriptionFetchMode,
  SubscriptionInput,
  SubscriptionPreview,
  SubscriptionView,
  SyncPreferences,
  SyncProvider,
  SyncStatus,
  SystemProxyBypassPreferences,
  TargetRouteProbeRequest,
  TargetRouteProbeResult,
  TelemetryStorageStats,
  ThemePreference,
  TrafficHistoryReport,
  TrafficRankingItem,
  TunPreferences,
} from "./types";

type TauriEventCallback = (event: {
  event: string;
  id: number;
  payload: unknown;
}) => void;

interface TauriInternalsMock {
  metadata: {
    currentWindow: { label: string };
    currentWebview: { label: string };
  };
  transformCallback: (fn: TauriEventCallback) => number;
  invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>;
}

const REGION_GEO: Record<
  string,
  { country: string; city: string; ip: string; asn: number; org: string }
> = {
  JP: {
    country: "日本",
    city: "东京",
    ip: "103.149.248.112",
    asn: 2516,
    org: "KDDI Corporation",
  },
  HK: {
    country: "香港",
    city: "香港",
    ip: "154.21.84.46",
    asn: 45102,
    org: "Alibaba HK",
  },
  SG: {
    country: "新加坡",
    city: "新加坡",
    ip: "139.180.194.28",
    asn: 20473,
    org: "Vultr Singapore",
  },
  TW: {
    country: "台湾",
    city: "台北",
    ip: "61.219.142.88",
    asn: 3462,
    org: "HiNet Chunghwa Telecom",
  },
  US: {
    country: "美国",
    city: "洛杉矶",
    ip: "172.86.114.203",
    asn: 209,
    org: "CenturyLink US",
  },
  GB: {
    country: "英国",
    city: "伦敦",
    ip: "185.156.174.62",
    asn: 9009,
    org: "M247 Europe London",
  },
  DE: {
    country: "德国",
    city: "法兰克福",
    ip: "91.199.212.52",
    asn: 24940,
    org: "Hetzner Online GmbH",
  },
  KR: {
    country: "韩国",
    city: "首尔",
    ip: "121.156.98.41",
    asn: 4766,
    org: "Korea Telecom",
  },
};

function makeGeo(code: string, ipOverride?: string): GeoInfo {
  const info = REGION_GEO[code] ?? REGION_GEO.JP;
  return {
    ip: ipOverride ?? info.ip,
    countryCode: code,
    country: info.country,
    city: info.city,
    region: info.city,
    asn: info.asn,
    organization: info.org,
    source: "geoip",
    checkedAt: new Date().toISOString(),
  };
}

function nowIso(): string {
  return new Date().toISOString();
}

export function installDevPreviewBridge(): void {
  const w = window as unknown as {
    __TAURI_INTERNALS__?: TauriInternalsMock;
    __TAURI_EVENT_PLUGIN_INTERNALS__?: { unregisterListener: (event: string, id: number) => void };
  };
  if (w.__TAURI_INTERNALS__) return;

  let callbackSeq = 0;
  const callbacks = new Map<number, TauriEventCallback>();
  const eventListeners = new Map<string, Set<number>>();

  const emit = (event: string, payload: unknown) => {
    const ids = eventListeners.get(event);
    if (!ids) return;
    ids.forEach((id) => {
      const fn = callbacks.get(id);
      if (fn) fn({ event, id, payload });
    });
  };

  let sessionStartedAt = new Date(Date.now() - 180_000).toISOString();
  let revision = 1;
  let catalogueRevision = 1;
  let rulesRevNum = 1;
  let telemetryDemand = 1;
  let logDemand = false;
  let scanTimer: number | null = null;

  const subscriptions: SubscriptionView[] = [
    {
      id: "sub-aether-pro",
      name: "Aether IEPL 全球专线",
      url: "https://sub.aether-net.example/api/v1/client/subscribe?token=vela_demo",
      enabled: true,
      autoUpdate: true,
      fetchMode: "auto",
      nodeCount: 12,
      createdAt: new Date(Date.now() - 86_400_000 * 14).toISOString(),
      updatedAt: new Date(Date.now() - 3_600_000 * 2).toISOString(),
      checkedAt: new Date(Date.now() - 1_800_000).toISOString(),
      refreshNote: "上次同步无异常 · 12 个可用节点",
      lastError: null,
      importRules: true,
      ruleCount: 4,
      ruleImportNote:
        "已导入 4 条分流规则（跳过 2 条本地已覆盖规则）\n+ DOMAIN-SUFFIX,openai.com,PROXY\n+ DOMAIN-SUFFIX,anthropic.com,PROXY\n+ DOMAIN-SUFFIX,github.com,PROXY\n+ GEOSITE,cn,DIRECT",
      traffic: {
        uploadBytes: 24_800_000_000,
        downloadBytes: 186_400_000_000,
        usedBytes: 211_200_000_000,
        totalBytes: 536_870_912_000,
        remainingBytes: 325_670_912_000,
        expiresAt: new Date(Date.now() + 86_400_000 * 48).toISOString(),
        updatedAt: nowIso(),
      },
      nodeFilter: { excludeInfoNodes: true, excludePattern: "剩余|到期|官网" },
    },
    {
      id: "sub-tokyo-bgp",
      name: "Sakura BGP 备用线路",
      url: "https://sakura-bgp.example/clash.yaml",
      enabled: true,
      autoUpdate: false,
      fetchMode: "proxy",
      nodeCount: 4,
      createdAt: new Date(Date.now() - 86_400_000 * 5).toISOString(),
      updatedAt: new Date(Date.now() - 3_600_000 * 12).toISOString(),
      checkedAt: new Date(Date.now() - 3_600_000 * 6).toISOString(),
      refreshNote: "4 个高带宽 BGP 节点已就绪",
      lastError: null,
      importRules: false,
      ruleCount: 0,
      ruleImportNote: null,
      traffic: {
        uploadBytes: 6_200_000_000,
        downloadBytes: 41_900_000_000,
        usedBytes: 48_100_000_000,
        totalBytes: 214_748_364_800,
        remainingBytes: 166_648_364_800,
        expiresAt: new Date(Date.now() + 86_400_000 * 19).toISOString(),
        updatedAt: nowIso(),
      },
      nodeFilter: { excludeInfoNodes: true, excludePattern: null },
    },
  ];

  const nodes: NodeView[] = [
    {
      id: "n-jp-01",
      name: "东京 IEPL · 01",
      protocol: "vless",
      server: "jp01.aether-edge.example",
      port: 443,
      manual: false,
      subscriptionId: "sub-aether-pro",
      subscriptionName: "Aether IEPL 全球专线",
      geo: makeGeo("JP", "103.149.248.112"),
      latencyMs: 38,
      checkedAt: nowIso(),
      available: true,
      selected: true,
      regionPinned: false,
    },
    {
      id: "n-jp-02",
      name: "东京 SoftBank · 02",
      protocol: "hysteria2",
      server: "jp02.aether-edge.example",
      port: 8443,
      manual: false,
      subscriptionId: "sub-aether-pro",
      subscriptionName: "Aether IEPL 全球专线",
      geo: makeGeo("JP", "103.149.248.119"),
      latencyMs: 46,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-jp-03",
      name: "大阪 BGP · Sakura",
      protocol: "trojan",
      server: "osa01.sakura-bgp.example",
      port: 443,
      manual: false,
      subscriptionId: "sub-tokyo-bgp",
      subscriptionName: "Sakura BGP 备用线路",
      geo: makeGeo("JP", "45.76.210.14"),
      latencyMs: 52,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-hk-01",
      name: "香港 IPLC · 01",
      protocol: "shadowsocks",
      server: "hk01.aether-edge.example",
      port: 8388,
      manual: false,
      subscriptionId: "sub-aether-pro",
      subscriptionName: "Aether IEPL 全球专线",
      geo: makeGeo("HK", "154.21.84.46"),
      latencyMs: 22,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-hk-02",
      name: "香港 HKBN · 流媒体",
      protocol: "vless",
      server: "hk02.aether-edge.example",
      port: 443,
      manual: false,
      subscriptionId: "sub-aether-pro",
      subscriptionName: "Aether IEPL 全球专线",
      geo: makeGeo("HK", "154.21.84.91"),
      latencyMs: 28,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-sg-01",
      name: "新加坡 IEPL · 01",
      protocol: "vless",
      server: "sg01.aether-edge.example",
      port: 443,
      manual: false,
      subscriptionId: "sub-aether-pro",
      subscriptionName: "Aether IEPL 全球专线",
      geo: makeGeo("SG", "139.180.194.28"),
      latencyMs: 56,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-sg-02",
      name: "新加坡 AWS · 02",
      protocol: "tuic",
      server: "sg02.aether-edge.example",
      port: 443,
      manual: false,
      subscriptionId: "sub-aether-pro",
      subscriptionName: "Aether IEPL 全球专线",
      geo: makeGeo("SG", "139.180.194.82"),
      latencyMs: 64,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-tw-01",
      name: "台湾 HiNet 原生 · 01",
      protocol: "trojan",
      server: "tw01.aether-edge.example",
      port: 443,
      manual: false,
      subscriptionId: "sub-aether-pro",
      subscriptionName: "Aether IEPL 全球专线",
      geo: makeGeo("TW", "61.219.142.88"),
      latencyMs: 44,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-us-01",
      name: "洛杉矶 CN2 GIA · 01",
      protocol: "vless",
      server: "us-lax01.aether-edge.example",
      port: 443,
      manual: false,
      subscriptionId: "sub-aether-pro",
      subscriptionName: "Aether IEPL 全球专线",
      geo: makeGeo("US", "172.86.114.203"),
      latencyMs: 142,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-us-02",
      name: "硅谷 AI 专线 · 02",
      protocol: "hysteria2",
      server: "us-sjc02.aether-edge.example",
      port: 8443,
      manual: false,
      subscriptionId: "sub-aether-pro",
      subscriptionName: "Aether IEPL 全球专线",
      geo: makeGeo("US", "172.86.114.221"),
      latencyMs: 136,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-us-03",
      name: "美国原生家宽 · 自建",
      protocol: "vless",
      server: "home-us.vela-user.example",
      port: 443,
      manual: true,
      dialerProxy: "香港 IPLC · 01",
      subscriptionId: null,
      subscriptionName: null,
      geo: makeGeo("US", "74.122.189.14"),
      latencyMs: 158,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-gb-01",
      name: "伦敦 BGP · 01",
      protocol: "trojan",
      server: "uk01.aether-edge.example",
      port: 443,
      manual: false,
      subscriptionId: "sub-aether-pro",
      subscriptionName: "Aether IEPL 全球专线",
      geo: makeGeo("GB", "185.156.174.62"),
      latencyMs: 196,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-de-01",
      name: "法兰克福 Hetzner · 01",
      protocol: "vmess",
      server: "de01.sakura-bgp.example",
      port: 443,
      manual: false,
      subscriptionId: "sub-tokyo-bgp",
      subscriptionName: "Sakura BGP 备用线路",
      geo: makeGeo("DE", "91.199.212.52"),
      latencyMs: 184,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-kr-01",
      name: "首尔 KT · 01",
      protocol: "shadowsocks",
      server: "kr01.sakura-bgp.example",
      port: 8388,
      manual: false,
      subscriptionId: "sub-tokyo-bgp",
      subscriptionName: "Sakura BGP 备用线路",
      geo: makeGeo("KR", "121.156.98.41"),
      latencyMs: 68,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
    {
      id: "n-manual-02",
      name: "东京自建 Reality",
      protocol: "vless",
      server: "jp-own.vela-user.example",
      port: 443,
      manual: true,
      subscriptionId: null,
      subscriptionName: null,
      geo: makeGeo("JP", "198.13.42.90"),
      latencyMs: 41,
      checkedAt: nowIso(),
      available: true,
      selected: false,
      regionPinned: false,
    },
  ];

  const rules: RouteRule[] = [
    {
      id: "r-1",
      matchType: "domainSuffix",
      value: "openai.com",
      target: { kind: "region", value: "US" },
      enabled: true,
      subscriptionId: null,
    },
    {
      id: "r-2",
      matchType: "domainSuffix",
      value: "anthropic.com",
      target: { kind: "region", value: "US" },
      enabled: true,
      subscriptionId: null,
    },
    {
      id: "r-3",
      matchType: "domainSuffix",
      value: "github.com",
      target: { kind: "default" },
      enabled: true,
      subscriptionId: null,
    },
    {
      id: "r-4",
      matchType: "processName",
      value: "Cursor",
      target: { kind: "region", value: "US" },
      enabled: true,
      subscriptionId: null,
    },
    {
      id: "r-5",
      matchType: "domainKeyword",
      value: "netflix",
      target: { kind: "region", value: "SG" },
      enabled: true,
      subscriptionId: null,
    },
    {
      id: "r-6",
      matchType: "ipCidr",
      value: "192.168.0.0/16",
      target: { kind: "direct" },
      enabled: true,
      noResolve: true,
      subscriptionId: null,
    },
    {
      id: "r-7",
      matchType: "geoSite",
      value: "cn",
      target: { kind: "direct" },
      enabled: true,
      subscriptionId: null,
    },
    {
      id: "r-8",
      matchType: "domain",
      value: "adservice.google.com",
      target: { kind: "reject" },
      enabled: true,
      subscriptionId: null,
    },
    {
      id: "r-sub-1",
      matchType: "domainSuffix",
      value: "googleapis.com",
      target: { kind: "default" },
      enabled: true,
      subscriptionId: "sub-aether-pro",
    },
    {
      id: "r-sub-2",
      matchType: "domainSuffix",
      value: "figma.com",
      target: { kind: "default" },
      enabled: true,
      subscriptionId: "sub-aether-pro",
    },
    {
      id: "r-sub-3",
      matchType: "dstPort",
      value: "22",
      target: { kind: "direct" },
      enabled: false,
      subscriptionId: "sub-aether-pro",
    },
  ];

  const ruleResources: RuleResource[] = [
    {
      id: "res-ai",
      name: "ai-services",
      behavior: "domain",
      entries: 184,
      updatedAt: new Date(Date.now() - 3_600_000 * 4).toISOString(),
      refreshable: true,
      references: 1,
      rules: [
        { id: "r-1", value: "openai.com", enabled: true, source: "本地规则" },
      ],
    },
    {
      id: "res-lan",
      name: "private-cidr",
      behavior: "ipcidr",
      entries: 32,
      updatedAt: new Date(Date.now() - 86_400_000).toISOString(),
      refreshable: false,
      references: 0,
      rules: [],
    },
  ];

  let pinnedByRegion: Record<string, string | null> = {};
  let defaultExitMode: "region" | "auto" = "region";
  let selectedRegion: string | null = "JP";
  let fallback: DefaultFallback = "direct";
  let directOnly = false;
  let globalProxy = false;
  let connectionMode: ConnectionMode = "systemProxy";
  let allowLan = false;
  let lanListenInterfaces: string[] = [];
  let lanAllowedIps: string[] = [];
  let proxyPort = 7897;
  let closeConnectionsOnSwitch = true;
  let dnsEnhanced = true;
  let ipv6Enabled = false;
  let defaultOutboundInterface: string | null = null;
  const directInterfaceOverrides: Record<string, string> = {};
  const ruleInterfaceOverrides: Record<string, string> = {};
  const effectiveNodeInterface = (n: NodeView): string | null => {
    const ov = directInterfaceOverrides[n.id];
    if (ov === "__default__") return n.protocol === "direct" ? n.interfaceName ?? null : null;
    if (ov) return ov;
    return n.interfaceName ?? null;
  };
  const effectiveRuleInterface = (r: RouteRule): string | null => {
    if (r.target.kind === "reject") return null;
    const ov = ruleInterfaceOverrides[r.id];
    if (ov === "__default__") return null;
    if (ov) return ov;
    return r.outboundInterface ?? null;
  };
  const mockInterfaces: NetworkInterfaceView[] = [
    {
      name: "en0",
      displayName: "Wi-Fi",
      ipv4: ["192.168.1.24"],
      ipv6: [],
      isDefault: true,
      hasGateway: true,
      isPhysical: true,
      isVirtual: false,
      usable: true,
    },
    {
      name: "en5",
      displayName: "USB 2.5G LAN",
      ipv4: ["172.16.25.162"],
      ipv6: [],
      isDefault: false,
      hasGateway: true,
      isPhysical: true,
      isVirtual: false,
      usable: true,
    },
  ];
  let theme: ThemePreference = "dark";
  let connected = true;

  let dnsPrefs: DnsPreferences = {
    bootstrap: ["223.5.5.5", "119.29.29.29"],
    upstreams: [
      "https://dns.alidns.com/dns-query",
      "https://cloudflare-dns.com/dns-query",
    ],
    policies: {
      "geosite:cn": ["https://dns.alidns.com/dns-query"],
    },
    fakeIpFilter: ["*.lan", "*.local", "time.*.com"],
    hosts: {
      "vela.local": ["127.0.0.1"],
    },
  };

  let tunPrefs: TunPreferences = {
    mtu: 9000,
    excludedRoutes: ["10.0.0.0/8", "192.168.0.0/16"],
  };

  let maintenancePrefs: MaintenancePreferences = {
    subscriptionsEnabled: true,
    subscriptionHours: 12,
    verificationEnabled: true,
    verificationMinutes: 60,
  };

  let bypassPrefs: SystemProxyBypassPreferences = {
    useDefaults: true,
    customEntries: ["*.internal.corp", "10.88.0.0/16"],
  };

  let routingStrategy: RoutingStrategyPreferences = {
    strategy: "urlTest",
    healthCheckUrl: "https://www.gstatic.com/generate_204",
    intervalSecs: 300,
    toleranceMs: 50,
  };

  let launchSettings: LaunchSettings = {
    autostartEnabled: true,
    silentStart: false,
    autoConnect: true,
  };

  let shortcutPrefs: ShortcutPreferences = {
    show: "CmdOrCtrl+Shift+V",
    connection: "CmdOrCtrl+Shift+C",
    policy: "CmdOrCtrl+Shift+P",
  };

  let geoPrefs: GeoPreferences = {
    enabled: true,
    autoUpdate: true,
    url: "https://github.com/MetaCubeX/meta-rules-dat/releases/latest/download/geoip.metadb",
    viaProxy: true,
  };

  let geoStatus: GeoStatus = {
    revision: 1,
    preferences: geoPrefs,
    available: true,
    busy: false,
    pendingApply: false,
    received: 8_420_000,
    total: 8_420_000,
    databaseType: "MetaCubeX GeoIP + GeoSite",
    builtAt: new Date(Date.now() - 86_400_000 * 3).toISOString(),
    updatedAt: new Date(Date.now() - 86_400_000 * 2).toISOString(),
    size: 8_420_000,
    error: null,
    source: "online",
  };
  let telemetryRetentionDays = 90;
  let telemetryCleared = false;

  let syncPrefs: SyncPreferences = {
    active: "webdav",
    autoSync: true,
    webdavUrl: "https://dav.vela-cloud.example/vela/",
    webdavUsername: "vela-studio",
    icloudDir: "/Users/xyl/Library/Mobile Documents/com~apple~CloudDocs/Vela",
  };

  let syncStatus: SyncStatus = {
    revision: 1,
    preferences: syncPrefs,
    credentials: {
      webdavPasswordSaved: true,
      encryptionPasswordSaved: true,
      error: null,
    },
    versionCount: 6,
    busy: false,
    state: "synced",
    message: "已与云端保持同步",
    error: null,
    lastSuccess: new Date(Date.now() - 900_000).toISOString(),
    provider: "webdav",
    heads: [
      {
        id: "rev-06",
        parents: ["rev-05"],
        createdAt: new Date(Date.now() - 900_000).toISOString(),
        hash: "9a4f2c8e1b07",
      },
    ],
    history: {
      keep: 10,
      available: 6,
      protected: 1,
      pendingCleanup: 0,
    },
  };

  const protectedCloudRevs = new Set<string>(["rev-06"]);

  let coreAutoCheck = true;
  let coreAutoUpdate = false;
  let coreUpdateAvailable = false;

  const pendingSubPreviews = new Map<
    string,
    { kind: "add" | "refresh" | "all"; input?: SubscriptionInput; subId?: string }
  >();
  const pendingClosePreviews = new Map<string, string[]>();

  let scanState: Snapshot["scan"] = {
    running: false,
    background: false,
    total: 0,
    done: 0,
    failed: 0,
    current: null,
    startedAt: null,
    finishedAt: null,
    message: null,
  };

  function activeNodeForExit(): NodeView | undefined {
    const avail = nodes.filter((n) => n.available);
    if (defaultExitMode === "auto") {
      return [...avail].sort((a, b) => (a.latencyMs ?? 9999) - (b.latencyMs ?? 9999))[0];
    }
    const region = selectedRegion ?? "JP";
    const pinnedId = pinnedByRegion[region];
    if (pinnedId) {
      const found = avail.find((n) => n.id === pinnedId);
      if (found) return found;
    }
    const inRegion = avail
      .filter((n) => n.geo?.countryCode === region)
      .sort((a, b) => (a.latencyMs ?? 9999) - (b.latencyMs ?? 9999));
    return inRegion[0] ?? avail[0];
  }

  function buildRegions(): RegionView[] {
    const byCode = new Map<string, NodeView[]>();
    for (const node of nodes) {
      const code = node.geo?.countryCode;
      if (!code) continue;
      const list = byCode.get(code) ?? [];
      list.push(node);
      byCode.set(code, list);
    }
    return [...byCode.entries()]
      .map(([code, list]) => {
        const available = list.filter((n) => n.available);
        const sorted = [...available].sort(
          (a, b) => (a.latencyMs ?? 9999) - (b.latencyMs ?? 9999),
        );
        const fastest = sorted[0];
        const pinnedId = pinnedByRegion[code] ?? null;
        const pinnedNode = pinnedId ? list.find((n) => n.id === pinnedId) : null;
        return {
          code,
          nodeCount: list.length,
          bestLatencyMs: fastest?.latencyMs ?? null,
          fastestNodeId: fastest?.id ?? null,
          fastestNodeName: fastest?.name ?? null,
          pinnedNodeId: pinnedNode?.id ?? null,
          pinnedNodeName: pinnedNode?.name ?? null,
          pinnedNodeUnavailable: Boolean(pinnedNode && !pinnedNode.available),
          selected: defaultExitMode === "region" && selectedRegion === code,
        };
      })
      .sort((a, b) => (a.bestLatencyMs ?? 9999) - (b.bestLatencyMs ?? 9999));
  }

  function syncNodeSelectionFlags(): void {
    const active = activeNodeForExit();
    for (const n of nodes) {
      const code = n.geo?.countryCode;
      n.selected = Boolean(active && n.id === active.id);
      n.regionPinned = Boolean(code && pinnedByRegion[code] === n.id);
      n.pinnedRegion = n.regionPinned ? code ?? null : null;
    }
  }

  function buildSnapshot(): Snapshot {
    syncNodeSelectionFlags();
    const active = activeNodeForExit();
    const enabledCount = rules.filter((r) => r.enabled).length;
    const localCount = rules.filter((r) => !r.subscriptionId).length;
    const subRuleCount = rules.filter((r) => Boolean(r.subscriptionId)).length;
    const regions = buildRegions();

    for (const sub of subscriptions) {
      sub.nodeCount = nodes.filter((n) => n.subscriptionId === sub.id).length;
      sub.ruleCount = rules.filter((r) => r.subscriptionId === sub.id).length;
    }

    return {
      catalogueRevision,
      pendingVerifications: 0,
      maintenance: { ...maintenancePrefs },
      rulesRevision: `rev-${rulesRevNum}`,
      revision,
      version: "0.9.8",
      platform: "macos",
      dataDir: "/Users/xyl/Library/Application Support/com.vela.proxy",
      subscriptions: subscriptions.map((s) => ({ ...s })),
      nodes: nodes.map((n) => {
        const effIface = effectiveNodeInterface(n);
        const overridden = Boolean(directInterfaceOverrides[n.id]);
        return {
          ...n,
          configuredInterfaceName: n.interfaceName ?? null,
          interfaceName: effIface,
          interfaceOverridden: overridden,
          interfaceOnline: effIface
            ? mockInterfaces.some((i) => i.name === effIface && i.usable)
            : null,
        };
      }),
      regions,
      ruleCount: rules.length,
      enabledRuleCount: enabledCount,
      localRuleCount: localCount,
      subscriptionRuleCount: subRuleCount,
      defaultExitMode,
      selectedRegion,
      selectedRegionPin: selectedRegion ? pinnedByRegion[selectedRegion] ?? null : null,
      fallback,
      directOnly,
      globalProxy,
      connectionMode,
      allowLan,
      lanListenInterfaces: [...lanListenInterfaces],
      lanAllowedIps: [...lanAllowedIps],
      proxyPort,
      closeConnectionsOnSwitch,
      lanEndpoint: (() => {
        if (!allowLan) return null;
        const candidates = [
          { iface: "en0", ip: "192.168.1.42", isVirtual: false },
          { iface: "en5", ip: "10.0.12.8", isVirtual: false },
          { iface: "docker0", ip: "172.17.0.1", isVirtual: true },
        ];
        const scoped =
          lanListenInterfaces.length > 0
            ? candidates.filter((c) => lanListenInterfaces.includes(c.iface))
            : candidates;
        const preferred =
          scoped.find((c) => !c.isVirtual) ?? scoped[0] ?? null;
        return preferred ? `${preferred.ip}:${proxyPort}` : null;
      })(),
      scan: { ...scanState },
      connection: {
        connected,
        starting: false,
        helperInstalled: true,
        helperOutdated: false,
        helperVersion: "1.4.2",
        corePid: connected ? 48210 : null,
        proxyPort,
        startedAt: connected ? sessionStartedAt : null,
        exitGeo: connected && active?.geo ? { ...active.geo } : null,
        exitChecking: false,
        exitError: null,
        uploadBps: connected ? currentUpBps : null,
        downloadBps: connected ? currentDownBps : null,
        trafficCheckedAt: connected ? nowIso() : null,
        error: null,
        warning: null,
        routingWarning: null,
      },
      coreAvailable: true,
      coreVersion: "Mihomo Meta v1.19.3",
      core: {
        available: true,
        version: "Mihomo Meta v1.19.3",
        path: "/Users/xyl/Library/Application Support/com.vela.proxy/core/mihomo",
        source: "bundled",
        userDir: "/Users/xyl/Library/Application Support/com.vela.proxy/core",
        binaryName: "mihomo",
        latestVersion: coreUpdateAvailable ? "v1.19.4" : "v1.19.3",
        updateAvailable: coreUpdateAvailable,
        checkedAt: nowIso(),
        lastError: null,
        autoCheck: coreAutoCheck,
        autoUpdate: coreAutoUpdate,
      },
      directExit: {
        ip: "116.228.89.14",
        countryCode: "CN",
        country: "中国",
        city: "上海",
        region: "上海",
        asn: 4812,
        organization: "China Telecom",
        source: "direct",
        checkedAt: nowIso(),
      },
      dnsEnhanced,
      dns: { ...dnsPrefs },
      tun: { ...tunPrefs },
      ipv6Enabled,
      defaultOutboundInterface,
      osOutboundInterface: "en0",
      autoConnect: launchSettings.autoConnect,
      systemProxyBypass: { ...bypassPrefs },
      routingStrategy: { ...routingStrategy },
      theme,
    };
  }

  // Live traffic + connections simulation
  let currentDownBps = 2_480_000;
  let currentUpBps = 340_000;
  let uploadTotal = 48_240_000;
  let downloadTotal = 426_900_000;
  const trafficHistory: KernelTraffic[] = [];

  function seedTrafficHistory(): void {
    trafficHistory.length = 0;
    const now = Date.now();
    for (let i = 59; i >= 0; i--) {
      const wave =
        Math.sin(i * 0.24) * 0.42 +
        Math.cos(i * 0.11) * 0.28 +
        0.72 +
        (i % 7 === 0 ? 0.45 : 0);
      const down = Math.round(1_250_000 * Math.max(0.18, wave));
      const up = Math.round(down * (0.14 + (i % 5) * 0.03));
      trafficHistory.push({
        sessionId: sessionStartedAt,
        updatedAt: new Date(now - i * 1000).toISOString(),
        downloadBps: down,
        uploadBps: up,
      });
    }
    const last = trafficHistory[trafficHistory.length - 1];
    if (last) {
      currentDownBps = last.downloadBps;
      currentUpBps = last.uploadBps;
    }
  }
  seedTrafficHistory();

  let liveConnections: LiveConnectionView[] = [
    {
      id: "conn-1",
      host: "api.openai.com",
      destinationIp: "104.18.7.192",
      destinationPort: "443",
      network: "tcp",
      inbound: "mixed-in",
      source: "127.0.0.1:54120",
      process: "Cursor",
      processPath: "/Applications/Cursor.app/Contents/MacOS/Cursor",
      rule: "DOMAIN-SUFFIX",
      rulePayload: "openai.com",
      chains: ["硅谷 AI 专线 · 02", "🇺🇸 美国"],
      exitKind: "proxy",
      exitNode: "硅谷 AI 专线 · 02",
      countryCode: "US",
      lastVerifiedIp: "172.86.114.221",
      lastVerifiedAt: nowIso(),
      startedAt: new Date(Date.now() - 82_000).toISOString(),
      upload: 8_420_000,
      download: 42_600_000,
    },
    {
      id: "conn-2",
      host: "github.com",
      destinationIp: "20.205.243.166",
      destinationPort: "443",
      network: "tcp",
      inbound: "vela-lan-0",
      inboundName: "vela-lan-0",
      inboundPort: "7890",
      source: "192.168.1.88:52410",
      sourceIp: "192.168.1.88",
      process: "Google Chrome",
      processPath: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
      rule: "DOMAIN-SUFFIX",
      rulePayload: "github.com",
      chains: ["东京 IEPL · 01", "默认出口"],
      exitKind: "proxy",
      exitNode: "东京 IEPL · 01",
      countryCode: "JP",
      lastVerifiedIp: "103.149.248.112",
      lastVerifiedAt: nowIso(),
      startedAt: new Date(Date.now() - 145_000).toISOString(),
      upload: 2_980_000,
      download: 28_100_000,
    },
    {
      id: "conn-3",
      host: "api.figma.com",
      destinationIp: "52.84.124.71",
      destinationPort: "443",
      network: "tcp",
      inbound: "mixed-in",
      source: "127.0.0.1:54208",
      process: "Figma",
      processPath: "/Applications/Figma.app/Contents/MacOS/Figma",
      rule: "DOMAIN-SUFFIX",
      rulePayload: "figma.com",
      chains: ["东京 IEPL · 01", "默认出口"],
      exitKind: "proxy",
      exitNode: "东京 IEPL · 01",
      countryCode: "JP",
      lastVerifiedIp: "103.149.248.112",
      lastVerifiedAt: nowIso(),
      startedAt: new Date(Date.now() - 210_000).toISOString(),
      upload: 4_120_000,
      download: 64_800_000,
    },
    {
      id: "conn-4",
      host: "www.netflix.com",
      destinationIp: "54.254.178.12",
      destinationPort: "443",
      network: "tcp",
      inbound: "mixed-in",
      source: "127.0.0.1:54312",
      process: "Safari",
      processPath: "/Applications/Safari.app/Contents/MacOS/Safari",
      rule: "DOMAIN-KEYWORD",
      rulePayload: "netflix",
      chains: ["新加坡 IEPL · 01", "🇸🇬 新加坡"],
      exitKind: "proxy",
      exitNode: "新加坡 IEPL · 01",
      countryCode: "SG",
      lastVerifiedIp: "139.180.194.28",
      lastVerifiedAt: nowIso(),
      startedAt: new Date(Date.now() - 48_000).toISOString(),
      upload: 1_120_000,
      download: 118_400_000,
    },
    {
      id: "conn-5",
      host: "registry.npmmirror.com",
      destinationIp: "47.110.22.91",
      destinationPort: "443",
      network: "tcp",
      inbound: "mixed-in",
      source: "127.0.0.1:54399",
      process: "node",
      processPath: "/usr/local/bin/node",
      rule: "GEOSITE",
      rulePayload: "cn",
      chains: ["DIRECT"],
      exitKind: "direct",
      exitNode: "DIRECT",
      countryCode: "CN",
      startedAt: new Date(Date.now() - 32_000).toISOString(),
      upload: 480_000,
      download: 12_900_000,
    },
    {
      id: "conn-6",
      host: "adservice.google.com",
      destinationIp: "142.250.196.194",
      destinationPort: "443",
      network: "udp",
      inbound: "mixed-in",
      source: "127.0.0.1:54418",
      process: "Google Chrome",
      processPath: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
      rule: "DOMAIN",
      rulePayload: "adservice.google.com",
      chains: ["REJECT"],
      exitKind: "reject",
      exitNode: "REJECT",
      countryCode: null,
      startedAt: new Date(Date.now() - 12_000).toISOString(),
      upload: 0,
      download: 0,
    },
  ];

  const recentClosed: ClosedConnectionView[] = [
    {
      id: "closed-1",
      host: "api.anthropic.com",
      destinationIp: "160.79.104.10",
      destinationPort: "443",
      network: "tcp",
      inbound: "mixed-in",
      source: "127.0.0.1:53801",
      process: "Cursor",
      processPath: "/Applications/Cursor.app/Contents/MacOS/Cursor",
      rule: "DOMAIN-SUFFIX",
      rulePayload: "anthropic.com",
      chains: ["洛杉矶 CN2 GIA · 01", "🇺🇸 美国"],
      exitKind: "proxy",
      exitNode: "洛杉矶 CN2 GIA · 01",
      countryCode: "US",
      startedAt: new Date(Date.now() - 420_000).toISOString(),
      closedAt: new Date(Date.now() - 90_000).toISOString(),
      upload: 3_240_000,
      download: 19_850_000,
    },
    {
      id: "closed-2",
      host: "crates.io",
      destinationIp: "13.226.44.88",
      destinationPort: "443",
      network: "tcp",
      inbound: "mixed-in",
      source: "127.0.0.1:53640",
      process: "cargo",
      processPath: "/Users/xyl/.cargo/bin/cargo",
      rule: "MATCH",
      rulePayload: "default",
      chains: ["东京 IEPL · 01", "默认出口"],
      exitKind: "proxy",
      exitNode: "东京 IEPL · 01",
      countryCode: "JP",
      startedAt: new Date(Date.now() - 600_000).toISOString(),
      closedAt: new Date(Date.now() - 180_000).toISOString(),
      upload: 520_000,
      download: 34_100_000,
    },
  ];

  const kernelLogs: KernelLogEntry[] = [
    {
      timestamp: new Date(Date.now() - 45_000).toISOString(),
      level: "info",
      payload: "[TCP] 127.0.0.1:54120 --> api.openai.com:443 match DomainSuffix(openai.com) using 硅谷 AI 专线 · 02",
    },
    {
      timestamp: new Date(Date.now() - 32_000).toISOString(),
      level: "info",
      payload: "[DNS] resolve github.com via https://cloudflare-dns.com/dns-query -> 20.205.243.166 (19ms)",
    },
    {
      timestamp: new Date(Date.now() - 18_000).toISOString(),
      level: "info",
      payload: "[TCP] 127.0.0.1:54312 --> www.netflix.com:443 match DomainKeyword(netflix) using 新加坡 IEPL · 01",
    },
    {
      timestamp: new Date(Date.now() - 9_000).toISOString(),
      level: "warning",
      payload: "[UDP] 127.0.0.1:54418 --> adservice.google.com:443 match Domain(adservice.google.com) using REJECT",
    },
  ];

  function buildRankings(
    by: "process" | "host" | "interface",
    resolvedActive: LiveConnectionView[],
    resolvedClosed: ClosedConnectionView[],
  ): TrafficRankingItem[] {
    const map = new Map<string, TrafficRankingItem>();
    const all = [...resolvedActive, ...resolvedClosed];
    for (const c of all) {
      const rawKey =
        by === "process"
          ? c.process || "未知进程"
          : by === "host"
            ? c.host
            : c.outboundInterface || "";
      if (!rawKey) continue;
      const key = rawKey.toLowerCase();
      const active = resolvedActive.some((x) => x.id === c.id);
      const item = map.get(key) ?? {
        key,
        label: rawKey,
        upload: 0,
        download: 0,
        total: 0,
        connectionCount: 0,
        activeCount: 0,
      };
      item.upload += c.upload;
      item.download += c.download;
      item.total = item.upload + item.download;
      item.connectionCount += 1;
      if (active) item.activeCount += 1;
      map.set(key, item);
    }
    return [...map.values()].sort((a, b) => b.total - a.total);
  }

  function buildConnectionsSnapshot(): ConnectionsSnapshot {
    const lead = liveConnections[0]
      ? {
          process: liveConnections[0].process,
          host: liveConnections[0].host,
          exitNode: liveConnections[0].exitNode,
          countryCode: liveConnections[0].countryCode,
        }
      : null;
    const resolveMockOutbound = <T extends LiveConnectionView>(c: T): T => {
      if (c.exitKind === "reject") {
        return { ...c, outboundInterface: null, outboundInterfaceSource: "none" };
      }
      if (c.exitKind === "direct" && c.exitNode) {
        const directNode = nodes.find(
          (n) => n.protocol === "direct" && n.name === c.exitNode,
        );
        if (directNode?.interfaceName) {
          return {
            ...c,
            outboundInterface: directNode.interfaceName,
            outboundInterfaceSource: "node",
          };
        }
      }
      if (defaultOutboundInterface) {
        return {
          ...c,
          outboundInterface: defaultOutboundInterface,
          outboundInterfaceSource: "global",
        };
      }
      return {
        ...c,
        outboundInterface: "en0",
        outboundInterfaceSource: "os_default",
      };
    };
    const resolvedActive = connected ? liveConnections.map(resolveMockOutbound) : [];
    const resolvedClosed = recentClosed.map(resolveMockOutbound);
    return {
      connected,
      sessionId: connected ? sessionStartedAt : null,
      updatedAt: nowIso(),
      uploadTotal,
      downloadTotal,
      memoryBytes: connected ? 40_265_318 : null,
      activeCount: resolvedActive.length,
      leadConnection: connected ? lead : null,
      connections: resolvedActive,
      recentClosed: resolvedClosed,
      processStats: buildRankings("process", resolvedActive, resolvedClosed),
      hostStats: buildRankings("host", resolvedActive, resolvedClosed),
      interfaceStats: buildRankings("interface", resolvedActive, resolvedClosed),
    };
  }

  let tickPhase = 0;
  window.setInterval(() => {
    if (!connected) return;
    tickPhase += 1;
    const wave =
      Math.sin(tickPhase * 0.42) * 0.45 +
      Math.cos(tickPhase * 0.17) * 0.25 +
      0.85 +
      (tickPhase % 6 === 0 ? 0.52 : 0);
    currentDownBps = Math.round(1_580_000 * Math.max(0.2, wave));
    currentUpBps = Math.round(currentDownBps * (0.14 + (tickPhase % 4) * 0.035));
    downloadTotal += currentDownBps;
    uploadTotal += currentUpBps;
    if (liveConnections[0]) {
      liveConnections[0].download += Math.round(currentDownBps * 0.42);
      liveConnections[0].upload += Math.round(currentUpBps * 0.35);
    }
    if (liveConnections[1]) {
      liveConnections[1].download += Math.round(currentDownBps * 0.28);
      liveConnections[1].upload += Math.round(currentUpBps * 0.22);
    }

    const sample: KernelTraffic = {
      sessionId: sessionStartedAt,
      updatedAt: nowIso(),
      uploadBps: currentUpBps,
      downloadBps: currentDownBps,
    };
    trafficHistory.push(sample);
    if (trafficHistory.length > 60) trafficHistory.shift();

    if (telemetryDemand > 0) {
      emit("kernel-traffic", sample);
      emit("kernel-connections", buildConnectionsSnapshot());
    }
    if (logDemand && tickPhase % 2 === 0) {
      const active = activeNodeForExit();
      const entry: KernelLogEntry = {
        timestamp: nowIso(),
        level: tickPhase % 6 === 0 ? "warning" : "info",
        payload:
          tickPhase % 6 === 0
            ? `[Health] ${active?.name ?? "东京 IEPL · 01"} url-test RTT ${(active?.latencyMs ?? 38) + (tickPhase % 5) - 2}ms`
            : `[TCP] 127.0.0.1:${54400 + (tickPhase % 80)} --> api.openai.com:443 using ${active?.name ?? "东京 IEPL · 01"}`,
      };
      kernelLogs.push(entry);
      if (kernelLogs.length > 200) kernelLogs.shift();
      emit("kernel-log", entry);
    }
  }, 1000);

  function bump(catalogue = false): void {
    revision += 1;
    if (catalogue) catalogueRevision += 1;
    emit("vela://state", null);
  }

  function ok(message?: string | null, catalogue = false): ActionResult {
    bump(catalogue);
    return { snapshot: buildSnapshot(), message: message ?? null };
  }

  function queryRules(query: RuleQuery): RulePage {
    const q = (query.query || "").trim().toLowerCase();
    const list: RuleListItem[] = rules.map((r, idx) => {
      const sub = r.subscriptionId
        ? subscriptions.find((s) => s.id === r.subscriptionId)
        : null;
      return {
        ...r,
        priority: idx + 1,
        sourceName: sub ? sub.name : null,
        effective: r.enabled && (!sub || sub.enabled),
        pauseReason: sub && !sub.enabled ? "所属订阅已暂停" : null,
        canMoveUp: idx > 0,
        canMoveDown: idx < rules.length - 1,
        effectiveOutboundInterface: effectiveRuleInterface(r),
        interfaceOverridden: r.target.kind !== "reject" && Boolean(ruleInterfaceOverrides[r.id]),
      };
    });

    const filtered = list.filter((item) => {
      if (query.source === "local" && item.subscriptionId) return false;
      if (query.source === "subscription" && !item.subscriptionId) return false;
      if (query.enabled != null && item.enabled !== query.enabled) return false;
      if (query.matchType && item.matchType !== query.matchType) return false;
      if (q) {
        const hay = `${item.value} ${item.matchType} ${item.target.value ?? ""} ${item.outboundInterface ?? ""} ${item.effectiveOutboundInterface ?? ""} ${item.sourceName ?? ""}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });

    const offset = Math.max(0, query.offset || 0);
    const limit = Math.max(1, query.limit || 50);
    return {
      items: filtered.slice(offset, offset + limit),
      total: rules.length,
      filteredTotal: filtered.length,
      enabledTotal: rules.filter((r) => r.enabled).length,
      localTotal: rules.filter((r) => !r.subscriptionId).length,
      subscriptionTotal: rules.filter((r) => Boolean(r.subscriptionId)).length,
      offset,
      limit,
    };
  }

  function evaluateRuleMatch(input: RuleTestInput): RuleTestResult {
    const raw = (input.query || "").trim().toLowerCase();
    const domain = raw
      .replace(/^https?:\/\//, "")
      .replace(/\/.*$/, "")
      .replace(/:\d+$/, "");
    const processName = (input.process || "").trim().toLowerCase();
    const srcIp = (input.srcIp || "").trim();
    const inboundName = (input.inboundName || "").trim();
    const inboundPort = input.inboundPort ?? null;

    if (directOnly) {
      return {
        normalizedDomain: domain || null,
        normalizedIp: input.ip || null,
        normalizedProcess: input.process || null,
        normalizedPort: input.port ?? null,
        normalizedNetwork: input.network || "tcp",
        normalizedSrcIp: srcIp || null,
        normalizedInboundName: inboundName || null,
        normalizedInboundPort: inboundPort,
        routingMode: "direct",
        effectiveTarget: { kind: "direct" },
        effectiveReason: "当前处于「全部直连」策略",
        matchedRule: null,
        skippedIpRules: 0,
        geoipCountry: null,
        geoipAvailable: true,
        notes: [],
      };
    }

    if (globalProxy) {
      return {
        normalizedDomain: domain || null,
        normalizedIp: input.ip || null,
        normalizedProcess: input.process || null,
        normalizedPort: input.port ?? null,
        normalizedNetwork: input.network || "tcp",
        normalizedSrcIp: srcIp || null,
        normalizedInboundName: inboundName || null,
        normalizedInboundPort: inboundPort,
        routingMode: "global",
        effectiveTarget: { kind: "default" },
        effectiveReason: "当前处于「全局代理」策略",
        matchedRule: null,
        skippedIpRules: 0,
        geoipCountry: null,
        geoipAvailable: true,
        notes: [],
      };
    }

    const matchPortSpec = (port: number, spec: string): boolean =>
      spec.split("/").some((part) => {
        const t = part.trim();
        if (t.includes("-")) {
          const [s, e] = t.split("-").map(Number);
          return port >= s && port <= e;
        }
        return port === Number(t);
      });

    for (let i = 0; i < rules.length; i++) {
      const r = rules[i];
      if (!r.enabled) continue;
      const val = r.value.toLowerCase();
      let hit = false;
      if (r.matchType === "domain" && domain === val) hit = true;
      if (
        r.matchType === "domainSuffix" &&
        (domain === val || domain.endsWith(`.${val}`))
      )
        hit = true;
      if (r.matchType === "domainKeyword" && domain.includes(val)) hit = true;
      if (
        r.matchType === "processName" &&
        processName &&
        processName.includes(val)
      )
        hit = true;
      if (
        r.matchType === "srcIpCidr" &&
        srcIp &&
        (r.value.split("/")[0] === srcIp || r.value.toLowerCase().startsWith(srcIp.toLowerCase()))
      )
        hit = true;
      if (r.matchType === "inName" && inboundName && inboundName === r.value.trim())
        hit = true;
      if (r.matchType === "inPort" && inboundPort != null && matchPortSpec(inboundPort, r.value))
        hit = true;
      if (r.matchType === "dstPort" && input.port != null && matchPortSpec(input.port, r.value))
        hit = true;
      if (
        r.matchType === "geoSite" &&
        val === "cn" &&
        (domain.endsWith(".cn") ||
          domain.includes("baidu") ||
          domain.includes("taobao") ||
          domain.includes("bilibili") ||
          domain.includes("qq.com"))
      )
        hit = true;
      if (hit) {
        const sub = r.subscriptionId
          ? subscriptions.find((s) => s.id === r.subscriptionId)
          : null;
        const effRuleIface = effectiveRuleInterface(r);
        return {
          normalizedDomain: domain || null,
          normalizedIp: input.ip || null,
          normalizedProcess: input.process || null,
          normalizedPort: input.port ?? null,
          normalizedNetwork: input.network || "tcp",
          normalizedSrcIp: srcIp || null,
          normalizedInboundName: inboundName || null,
          normalizedInboundPort: inboundPort,
          routingMode: "split",
          effectiveTarget: r.target,
          effectiveReason: `命中第 #${i + 1} 条规则`,
          matchedRule: {
            ruleId: r.id,
            priority: i + 1,
            matchType: r.matchType,
            value: r.value,
            target: r.target,
            outboundInterface: effRuleIface,
            sourceName: sub?.name ?? null,
            matchedEntry: r.value,
          },
          resolvedNodeName:
            r.target.kind === "node"
              ? nodes.find((n) => n.id === r.target.value)?.name ?? null
              : activeNodeForExit()?.name ?? null,
          resolvedNodeProtocol:
            r.target.kind === "node"
              ? nodes.find((n) => n.id === r.target.value)?.protocol ?? null
              : activeNodeForExit()?.protocol ?? null,
          outboundInterface:
            r.target.kind === "reject"
              ? null
              : effRuleIface
                ? effRuleIface
                : r.target.kind === "node"
                  ? (() => {
                      const n = nodes.find((node) => node.id === r.target.value);
                      return n ? effectiveNodeInterface(n) || defaultOutboundInterface || "en0" : "en0";
                    })()
                  : defaultOutboundInterface || "en0",
          outboundInterfaceSource:
            r.target.kind === "reject"
              ? "none"
              : effRuleIface
                ? "rule"
                : r.target.kind === "node" &&
                    nodes.find((n) => n.id === r.target.value)?.protocol === "direct"
                  ? "node"
                  : defaultOutboundInterface
                    ? "global"
                    : "os_default",
          skippedIpRules: 0,
          geoipCountry: domain.endsWith(".cn") ? "CN" : "US",
          geoipAvailable: true,
          notes: [],
        };
      }
    }

    return {
      normalizedDomain: domain || null,
      normalizedIp: input.ip || null,
      normalizedProcess: input.process || null,
      normalizedPort: input.port ?? null,
      normalizedNetwork: input.network || "tcp",
      normalizedSrcIp: srcIp || null,
      normalizedInboundName: inboundName || null,
      normalizedInboundPort: inboundPort,
      routingMode: "split",
      effectiveTarget:
        fallback === "proxy" ? { kind: "default" } : { kind: "direct" },
      effectiveReason:
        fallback === "proxy"
          ? "未命中规则 · 按兜底策略走默认代理"
          : "未命中规则 · 按兜底策略直连",
      matchedRule: null,
      skippedIpRules: 0,
      geoipCountry: domain.endsWith(".cn") ? "CN" : null,
      geoipAvailable: true,
      notes: [],
    };
  }

  const rulePresets: RulePresetView[] = [
    {
      id: "preset-ai",
      name: "AI 助手与大模型服务",
      summary: "OpenAI、Claude、Gemini、Perplexity 统一走指定低风控地区。",
      category: "AI 工具",
      defaultTarget: { kind: "region", value: "US" },
      targetConfigurable: true,
      requiresGeosite: false,
      requiresGeoip: false,
      totalCount: 4,
      newCount: 2,
      duplicateCount: 2,
      entries: [
        { matchType: "domainSuffix", value: "openai.com", noResolve: false, alreadyExists: true },
        { matchType: "domainSuffix", value: "anthropic.com", noResolve: false, alreadyExists: true },
        { matchType: "domainSuffix", value: "claude.ai", noResolve: false, alreadyExists: false },
        { matchType: "domainSuffix", value: "gemini.google.com", noResolve: false, alreadyExists: false },
      ],
    },
    {
      id: "preset-streaming",
      name: "海外流媒体解锁",
      summary: "YouTube、Disney+、Spotify 与 Netflix 自动定向至解锁节点。",
      category: "流媒体",
      defaultTarget: { kind: "region", value: "SG" },
      targetConfigurable: true,
      requiresGeosite: false,
      requiresGeoip: false,
      totalCount: 3,
      newCount: 3,
      duplicateCount: 0,
      entries: [
        { matchType: "domainSuffix", value: "youtube.com", noResolve: false, alreadyExists: false },
        { matchType: "domainSuffix", value: "disneyplus.com", noResolve: false, alreadyExists: false },
        { matchType: "domainSuffix", value: "spotify.com", noResolve: false, alreadyExists: false },
      ],
    },
    {
      id: "preset-direct-cn",
      name: "国内常用服务直连",
      summary: "国内站点与局域网段优先直连，避免绕行延迟。",
      category: "基础分流",
      defaultTarget: { kind: "direct" },
      targetConfigurable: false,
      requiresGeosite: true,
      requiresGeoip: true,
      totalCount: 2,
      newCount: 1,
      duplicateCount: 1,
      entries: [
        { matchType: "geoSite", value: "cn", noResolve: false, alreadyExists: true },
        { matchType: "geoIp", value: "cn", noResolve: true, alreadyExists: false },
      ],
    },
  ];

  async function handleInvoke(
    command: string,
    args: Record<string, unknown> = {},
  ): Promise<unknown> {
    // Tauri plugin shims
    if (command === "plugin:event|listen") {
      const event = String(args.event ?? "");
      const handler = Number(args.handler ?? 0);
      let set = eventListeners.get(event);
      if (!set) {
        set = new Set();
        eventListeners.set(event, set);
      }
      set.add(handler);
      return handler;
    }
    if (command === "plugin:event|unlisten") {
      const event = String(args.event ?? "");
      const handler = Number(args.eventId ?? args.handler ?? 0);
      eventListeners.get(event)?.delete(handler);
      return null;
    }
    if (command.startsWith("plugin:window|")) {
      if (command.endsWith("is_maximized")) return false;
      return null;
    }
    if (command.startsWith("plugin:")) return null;

    switch (command) {
      case "take_tray_notice":
        return null;
      case "get_snapshot":
        return buildSnapshot();
      case "get_snapshot_update": {
        const clientCat = args.catalogueRevision as number | null;
        if (clientCat !== catalogueRevision) {
          return { kind: "full", value: buildSnapshot() } satisfies SnapshotUpdate;
        }
        const snap = buildSnapshot();
        return {
          kind: "live",
          value: {
            revision: snap.revision,
            scan: snap.scan,
            connection: snap.connection,
            directExit: snap.directExit,
            pendingVerifications: snap.pendingVerifications,
            core: snap.core,
            coreAvailable: snap.coreAvailable,
            coreVersion: snap.coreVersion,
            lanEndpoint: snap.lanEndpoint,
          },
        } satisfies SnapshotUpdate;
      }
      case "check_helper":
      case "install_helper":
      case "uninstall_helper":
        return { snapshot: buildSnapshot(), message: null } satisfies ActionResult;
      case "set_telemetry_demand":
        telemetryDemand = Number(args.mode ?? 0);
        return null;
      case "get_kernel_status":
        return {
          history: connected ? [...trafficHistory] : [],
          traffic:
            connected && trafficHistory.length
              ? trafficHistory[trafficHistory.length - 1]
              : null,
          connections: buildConnectionsSnapshot(),
        } satisfies KernelStatus;
      case "get_connections":
        return buildConnectionsSnapshot();
      case "get_strategy_exits": {
        const active = activeNodeForExit();
        return {
          connected,
          defaultExit: {
            groupName: "DEFAULT",
            activeNode: active?.name ?? null,
            countryCode: active?.geo?.countryCode ?? null,
            lastVerifiedIp: active?.geo?.ip ?? null,
            lastVerifiedAt: active?.checkedAt ?? null,
            delayMs: active?.latencyMs ?? null,
          },
          rules: rules.map((r) => ({
            ruleId: r.id,
            groupName: r.target.kind === "region" ? r.target.value : r.target.kind,
            activeNode:
              r.target.kind === "region"
                ? nodes.find((n) => n.geo?.countryCode === r.target.value)?.name ?? null
                : active?.name ?? null,
            countryCode:
              r.target.kind === "region"
                ? r.target.value ?? null
                : active?.geo?.countryCode ?? null,
            delayMs:
              r.target.kind === "region"
                ? nodes.find((n) => n.geo?.countryCode === r.target.value)?.latencyMs ?? null
                : active?.latencyMs ?? null,
          })),
        } satisfies StrategyExitSnapshot;
      }
      case "connect": {
        connected = true;
        sessionStartedAt = nowIso();
        seedTrafficHistory();
        const active = activeNodeForExit();
        return ok(`已连接至 ${active?.name ?? "默认出口"}`, false);
      }
      case "disconnect": {
        connected = false;
        return ok("已断开代理连接", false);
      }
      case "select_region": {
        const input = (args.input ?? {}) as { code?: string };
        const code = (input.code || "JP").toUpperCase();
        defaultExitMode = "region";
        selectedRegion = code;
        const info = REGION_GEO[code];
        return ok(`默认出口已切换至 ${info?.country ?? code}`, true);
      }
      case "set_default_exit_mode": {
        const mode = args.mode as "region" | "auto";
        defaultExitMode = mode;
        return ok(mode === "auto" ? "已切为自动选择最快节点" : "已切为按地区固定出口", true);
      }
      case "set_region_pin": {
        const input = (args.input ?? {}) as { region: string; nodeId: string | null };
        pinnedByRegion = { ...pinnedByRegion, [input.region]: input.nodeId };
        const node = input.nodeId ? nodes.find((n) => n.id === input.nodeId) : null;
        return ok(
          node ? `已将 ${input.region} 固定为 ${node.name}` : `已恢复 ${input.region} 自动测速选优`,
          true,
        );
      }
      case "use_node_exit": {
        const nodeId = String(args.nodeId ?? "");
        const node = nodes.find((n) => n.id === nodeId);
        if (node?.geo?.countryCode) {
          defaultExitMode = "region";
          selectedRegion = node.geo.countryCode;
          pinnedByRegion[node.geo.countryCode] = node.id;
        }
        return ok(node ? `已切换并固定至 ${node.name}` : "已切换出口", true);
      }
      case "set_routing_policy": {
        const policy = args.policy as RoutingPolicy;
        directOnly = policy === "direct";
        globalProxy = policy === "global";
        const label =
          policy === "direct" ? "全部直连" : policy === "global" ? "全局代理" : "智能分流";
        return ok(`路由策略已切换为「${label}」`, false);
      }
      case "set_fallback": {
        fallback = args.fallback as DefaultFallback;
        return ok(`未命中流量兜底已改为「${fallback === "proxy" ? "走代理" : "直连"}」`, false);
      }
      case "set_connection_mode": {
        connectionMode = args.mode as ConnectionMode;
        return ok(
          `接管模式已切换为「${connectionMode === "tun" ? "虚拟网卡 TUN" : "系统代理"}」`,
          false,
        );
      }
      case "set_theme": {
        theme = args.theme as ThemePreference;
        return ok(null, false);
      }
      case "probe_active_exit_delay": {
        const active = activeNodeForExit();
        const nextMs = Math.max(14, (active?.latencyMs ?? 42) + Math.round((Math.random() - 0.5) * 8));
        if (active) {
          active.latencyMs = nextMs;
          active.checkedAt = nowIso();
        }
        bump(true);
        return {
          activeNode: active?.name ?? null,
          countryCode: active?.geo?.countryCode ?? null,
          delayMs: nextMs,
          checkedAt: nowIso(),
          error: null,
          consecutiveFailures: 0,
        } satisfies ActiveExitDelayResult;
      }
      case "refresh_network_exit": {
        bump(false);
        return buildSnapshot();
      }
      case "test_node_delays": {
        const targetIds = (args.nodeIds as string[] | null) ?? null;
        let count = 0;
        for (const n of nodes) {
          if (targetIds && !targetIds.includes(n.id)) continue;
          n.latencyMs = Math.max(
            15,
            (n.latencyMs ?? 60) + Math.round((Math.random() - 0.5) * 14),
          );
          n.checkedAt = nowIso();
          count += 1;
        }
        return ok(`已完成 ${count} 个节点的延迟测速`, true);
      }
      case "start_scan": {
        const targetIds = (args.nodeIds as string[] | null) ?? null;
        const list = targetIds ? nodes.filter((n) => targetIds.includes(n.id)) : nodes;
        if (scanTimer != null) window.clearTimeout(scanTimer);
        scanState = {
          running: true,
          background: false,
          total: list.length,
          done: 0,
          failed: 0,
          current: list[0]?.name ?? null,
          startedAt: nowIso(),
          finishedAt: null,
          message: null,
        };
        bump(false);
        let idx = 0;
        const step = () => {
          idx += 1;
          if (idx >= list.length) {
            scanState = {
              running: false,
              background: false,
              total: list.length,
              done: list.length,
              failed: 0,
              current: null,
              startedAt: scanState.startedAt,
              finishedAt: nowIso(),
              message: `节点检测完成：可用 ${list.length} 个，失败 0 个`,
            };
            scanTimer = null;
            bump(true);
            return;
          }
          const n = list[idx];
          if (n) {
            n.latencyMs = Math.max(16, (n.latencyMs ?? 55) + Math.round((Math.random() - 0.5) * 10));
            n.checkedAt = nowIso();
          }
          scanState = {
            ...scanState,
            done: idx,
            current: list[idx]?.name ?? null,
          };
          bump(false);
          scanTimer = window.setTimeout(step, 90);
        };
        scanTimer = window.setTimeout(step, 120);
        return buildSnapshot();
      }
      case "cancel_scan": {
        if (scanTimer != null) window.clearTimeout(scanTimer);
        scanTimer = null;
        scanState = {
          ...scanState,
          running: false,
          finishedAt: nowIso(),
          message: "已取消节点检测",
        };
        bump(false);
        return null;
      }
      case "test_node_speed": {
        const nodeId = String(args.nodeId ?? "");
        const node = nodes.find((n) => n.id === nodeId);
        await new Promise((r) => setTimeout(r, 420));
        const res: NodeSpeedResult = {
          nodeId,
          nodeName: node?.name ?? nodeId,
          downloadMbps: Number((285 + Math.random() * 140).toFixed(1)),
          bytesRead: 32 * 1024 * 1024,
          elapsedMs: 920,
          testedAt: nowIso(),
          source: "Cloudflare Edge",
          cancelled: false,
          error: null,
        };
        if (node && res.downloadMbps != null) {
          node.probeCache = {
            ...node.probeCache,
            speed: {
              downloadMbps: res.downloadMbps,
              bytesRead: res.bytesRead,
              elapsedMs: res.elapsedMs,
              testedAt: res.testedAt,
              source: res.source,
            },
          };
          bump(true);
        }
        return res;
      }
      case "test_node_unlock": {
        const nodeId = String(args.nodeId ?? "");
        const node = nodes.find((n) => n.id === nodeId);
        const region = node?.geo?.countryCode ?? "JP";
        await new Promise((r) => setTimeout(r, 380));
        const res: NodeUnlockResult = {
          nodeId,
          nodeName: node?.name ?? nodeId,
          checkedAt: nowIso(),
          services: [
            { service: "chatgpt", label: "ChatGPT", status: "unlocked", region, detail: "完整支持 Web 与 App", latencyMs: 64 },
            { service: "claude", label: "Claude", status: "unlocked", region, detail: "正常访问", latencyMs: 78 },
            { service: "gemini", label: "Google Gemini", status: "unlocked", region, detail: "完整支持", latencyMs: 52 },
            { service: "netflix", label: "Netflix", status: region === "DE" ? "originalsOnly" : "unlocked", region, detail: region === "DE" ? "仅自制剧" : "完整非自制剧解锁", latencyMs: 88 },
            { service: "youtube", label: "YouTube Premium", status: "unlocked", region, detail: "支持无广告与后台播放", latencyMs: 49 },
          ],
        };
        if (node) {
          node.probeCache = {
            ...node.probeCache,
            unlock: {
              checkedAt: res.checkedAt,
              services: res.services,
            },
          };
          bump(true);
        }
        return res;
      }
      case "get_node_health_timeline": {
        const nodeId = String(args.nodeId ?? "");
        const hours = Math.max(1, Math.min(168, Number(args.hours ?? 24)));
        const node = nodes.find((n) => n.id === nodeId);
        const baseLatency = node?.latencyMs ?? 54;
        const now = Date.now();
        const currentHour = Math.floor(now / 3_600_000) * 3_600_000;
        return Array.from({ length: hours }, (_, i): NodeHealthBucket => {
          const ts = currentHour - (hours - 1 - i) * 3_600_000;
          const active = i % 3 === 0 || i >= hours - 4;
          const total = active ? 2 : 0;
          const ok = active ? (node?.probeError && i === hours - 1 ? 0 : 2) : 0;
          return {
            hourStart: new Date(ts).toISOString(),
            total,
            ok,
            avgLatencyMs: ok > 0 ? Math.max(12, baseLatency + ((i % 5) - 2) * 4) : null,
          };
        });
      }
      case "get_traffic_history": {
        const days = Math.max(1, Math.min(365, Number(args.days ?? 7)));
        const today = new Date();
        const daily = Array.from({ length: days }, (_, idx) => {
          const d = new Date(today);
          d.setDate(today.getDate() - (days - 1 - idx));
          const day = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
          if (telemetryCleared) {
            return { day, uploadBytes: 0, downloadBytes: 0 };
          }
          const scale = 0.65 + ((idx * 37) % 10) * 0.08;
          return {
            day,
            uploadBytes: Math.round(68_000_000 * scale),
            downloadBytes: Math.round(540_000_000 * scale),
          };
        });
        const totalUpload = daily.reduce((s, d) => s + d.uploadBytes, 0);
        const totalDownload = daily.reduce((s, d) => s + d.downloadBytes, 0);
        return {
          days,
          totalUpload,
          totalDownload,
          daily,
          processes: telemetryCleared
            ? []
            : [
                { key: "cursor", label: "Cursor", upload: 184_000_000, download: 1_280_000_000, total: 1_464_000_000, connectionCount: 342, activeCount: 0 },
                { key: "chrome", label: "Google Chrome", upload: 92_000_000, download: 1_040_000_000, total: 1_132_000_000, connectionCount: 618, activeCount: 0 },
              ],
          hosts: telemetryCleared
            ? []
            : [
                { key: "api.anthropic.com", label: "api.anthropic.com", upload: 120_000_000, download: 890_000_000, total: 1_010_000_000, connectionCount: 194, activeCount: 0 },
                { key: "github.com", label: "github.com", upload: 64_000_000, download: 520_000_000, total: 584_000_000, connectionCount: 152, activeCount: 0 },
              ],
          nodes: telemetryCleared
            ? []
            : [
                { key: "n-jp-01", label: "东京 IEPL · 01", upload: 210_000_000, download: 1_620_000_000, total: 1_830_000_000, connectionCount: 480, activeCount: 0 },
                { key: "n-hk-01", label: "香港 IPLC · 01", upload: 90_000_000, download: 820_000_000, total: 910_000_000, connectionCount: 260, activeCount: 0 },
              ],
          subscriptions: telemetryCleared
            ? []
            : [
                { key: "sub-aether-pro", label: "Aether IEPL 全球专线", upload: 300_000_000, download: 2_440_000_000, total: 2_740_000_000, connectionCount: 740, activeCount: 0 },
              ],
          interfaces: telemetryCleared
            ? []
            : [
                { key: "en0", label: "en0", upload: 240_000_000, download: 1_960_000_000, total: 2_200_000_000, connectionCount: 620, activeCount: 0 },
                { key: "en5", label: "en5", upload: 60_000_000, download: 480_000_000, total: 540_000_000, connectionCount: 120, activeCount: 0 },
              ],
        } satisfies TrafficHistoryReport;
      }
      case "get_telemetry_storage_stats": {
        return {
          dbBytes: telemetryCleared ? 16_384 : 188_416,
          retentionDays: telemetryRetentionDays,
          sampleCount: telemetryCleared ? 0 : 124,
          probeCacheCount: telemetryCleared ? 0 : nodes.filter((n) => n.probeCache).length,
          trafficDayCount: telemetryCleared ? 0 : 14,
        } satisfies TelemetryStorageStats;
      }
      case "set_telemetry_retention_days": {
        telemetryRetentionDays = Math.max(7, Math.min(365, Number(args.days ?? 90)));
        return {
          dbBytes: telemetryCleared ? 16_384 : 188_416,
          retentionDays: telemetryRetentionDays,
          sampleCount: telemetryCleared ? 0 : 124,
          probeCacheCount: telemetryCleared ? 0 : nodes.filter((n) => n.probeCache).length,
          trafficDayCount: telemetryCleared ? 0 : 14,
        } satisfies TelemetryStorageStats;
      }
      case "clear_telemetry_history": {
        telemetryCleared = true;
        for (const n of nodes) {
          delete n.probeCache;
          delete n.stability;
        }
        bump(true);
        return {
          dbBytes: 16_384,
          retentionDays: telemetryRetentionDays,
          sampleCount: 0,
          probeCacheCount: 0,
          trafficDayCount: 0,
        } satisfies TelemetryStorageStats;
      }
      case "cancel_node_probe":
        return null;
      case "export_node_share_link": {
        const nodeId = String(args.nodeId ?? "");
        const node = nodes.find((n) => n.id === nodeId) ?? nodes[0];
        const isChain = Boolean(node.dialerProxy);
        const isDirect = node.protocol === "direct";
        return {
          nodeId: node.id,
          nodeName: node.name,
          protocol: node.protocol,
          shareLink:
            isChain || isDirect
              ? null
              : `${node.protocol}://vela-demo-uuid-8f92@${node.server}:${node.port}?security=tls&sni=${node.server}#${encodeURIComponent(node.name)}`,
          yaml: isDirect
            ? `name: "${node.name}"\ntype: direct\ninterface-name: "${node.interfaceName ?? "en0"}"`
            : `name: "${node.name}"\ntype: ${node.protocol}\nserver: ${node.server}\nport: ${node.port}\ntls: true${node.dialerProxy ? `\ndialer-proxy: "${node.dialerProxy}"` : ""}`,
          isChain,
          note: isDirect
            ? "指定网卡直连节点仅绑定本地网卡，请复制 YAML 片段使用。"
            : isChain
              ? "链式代理包含前置跳板配置，请复制 YAML 片段分享。"
              : null,
        } satisfies NodeShareExport;
      }
      case "get_node_config": {
        const nodeId = String(args.nodeId ?? "");
        const node = nodes.find((n) => n.id === nodeId);
        if (node?.protocol === "direct") {
          return {
            name: node.name,
            type: "direct",
            "interface-name": node.interfaceName ?? "en0",
          } satisfies NodeConfig;
        }
        return {
          name: node?.name ?? "",
          type: node?.protocol ?? "vless",
          server: node?.server ?? "",
          port: node?.port ?? 443,
          uuid: "7a4b9e10-81c2-49d0-9b34-vela0001",
          tls: true,
          udp: true,
          "dialer-proxy": node?.dialerProxy ?? undefined,
        } satisfies NodeConfig;
      }
      case "save_node_config": {
        const nodeId = (args.nodeId as string | null) ?? null;
        const value = (args.value ?? {}) as NodeConfig;
        const protocol = String(value.type ?? "vless");
        const isDirect = protocol.toLowerCase() === "direct";
        const interfaceName = value["interface-name"]
          ? String(value["interface-name"]).trim()
          : null;
        const name =
          String(value.name ?? "").trim() ||
          (isDirect ? `直连 · ${interfaceName ?? "网卡"}` : "新自建节点");
        const server = isDirect ? "" : String(value.server ?? "edge.vela-user.example");
        const port = isDirect ? 0 : Number(value.port ?? 443);
        const dialerProxy = isDirect
          ? null
          : value["dialer-proxy"]
            ? String(value["dialer-proxy"])
            : null;
        if (nodeId) {
          const idx = nodes.findIndex((n) => n.id === nodeId);
          if (idx >= 0) {
            nodes[idx] = {
              ...nodes[idx],
              name,
              protocol,
              server,
              port,
              dialerProxy,
              interfaceName,
              interfaceOnline: isDirect ? true : undefined,
            };
          }
          return ok(`已更新节点「${name}」`, true);
        }
        const id = `n-manual-${Date.now()}`;
        nodes.unshift({
          id,
          name,
          protocol,
          server,
          port,
          manual: true,
          dialerProxy,
          interfaceName,
          interfaceOnline: isDirect ? true : undefined,
          subscriptionId: null,
          subscriptionName: null,
          geo: isDirect ? null : makeGeo("US", "74.122.189.99"),
          latencyMs: isDirect ? null : 96,
          checkedAt: isDirect ? null : nowIso(),
          available: true,
          selected: false,
          regionPinned: false,
        });
        return ok(`已保存节点「${name}」`, true);
      }
      case "add_manual_node": {
        const input = (args.input ?? {}) as ManualNodeInput;
        const isDirect = input.protocol === "direct";
        const name =
          input.name?.trim() ||
          (isDirect
            ? `直连 · ${input.interfaceName || "网卡"}`
            : `${input.protocol}-${input.server}`);
        nodes.unshift({
          id: `n-manual-${Date.now()}`,
          name,
          protocol: input.protocol,
          server: isDirect ? "" : input.server || "",
          port: isDirect ? 0 : input.port || 443,
          manual: true,
          interfaceName: input.interfaceName ?? null,
          interfaceOnline: isDirect ? true : undefined,
          geo: isDirect ? null : makeGeo("JP"),
          latencyMs: isDirect ? null : 49,
          checkedAt: isDirect ? null : nowIso(),
          available: true,
          selected: false,
          regionPinned: false,
        });
        return ok(`已添加手动节点「${name}」`, true);
      }
      case "add_manual_links": {
        const links = String(args.links ?? "")
          .split(/\r?\n/)
          .map((l) => l.trim())
          .filter(Boolean);
        const namePrefix = (args.name as string | null)?.trim();
        links.forEach((link, idx) => {
          const proto = link.split("://")[0] || "vless";
          nodes.unshift({
            id: `n-link-${Date.now()}-${idx}`,
            name: namePrefix ? `${namePrefix} #${idx + 1}` : `导入节点 ${idx + 1}`,
            protocol: proto,
            server: `imported-${idx + 1}.vela.example`,
            port: 443,
            manual: true,
            geo: makeGeo("SG"),
            latencyMs: 62 + idx * 7,
            checkedAt: nowIso(),
            available: true,
            selected: false,
            regionPinned: false,
          });
        });
        return ok(`已导入 ${links.length} 个手动节点`, true);
      }
      case "delete_manual_node": {
        const nodeId = String(args.nodeId ?? "");
        const idx = nodes.findIndex((n) => n.id === nodeId);
        if (idx >= 0) nodes.splice(idx, 1);
        return ok("已删除手动节点", true);
      }
      case "probe_chain_latency": {
        const req = (args.request ?? {}) as ChainProbeRequest;
        const entry = nodes.find((n) => n.id === req.entryId);
        const exit = nodes.find((n) => n.id === req.exitId);
        await new Promise((r) => setTimeout(r, 260));
        const entryMs = entry?.latencyMs ?? 28;
        const hopMs = Math.max(24, Math.round((exit?.latencyMs ?? 120) * 0.72));
        return {
          entryId: req.entryId,
          exitId: req.exitId,
          entryMs,
          hopTcpMs: hopMs,
          hopTcpNote: "中转直连落地握手正常",
          chainMs: entryMs + hopMs,
          targetUrl: req.targetUrl || "https://www.gstatic.com/generate_204",
          testedAt: nowIso(),
          error: null,
        } satisfies ChainProbeResult;
      }
      case "probe_chain_candidates": {
        const req = (args.request ?? {}) as ChainCandidatesProbeRequest;
        const fixed = nodes.find((n) => n.id === req.fixedNodeId);
        await new Promise((r) => setTimeout(r, 320));
        return {
          fixedSlot: req.fixedSlot,
          fixedNodeId: req.fixedNodeId,
          targetUrl: req.targetUrl || "https://www.gstatic.com/generate_204",
          testedAt: nowIso(),
          results: req.candidateIds.map((id) => {
            const c = nodes.find((n) => n.id === id);
            return {
              nodeId: id,
              chainMs: (fixed?.latencyMs ?? 30) + Math.round((c?.latencyMs ?? 60) * 0.78),
              error: null,
            };
          }),
        } satisfies ChainCandidatesProbeResult;
      }
      // Rules
      case "get_rules":
        return queryRules((args.query ?? {}) as RuleQuery);
      case "save_rule": {
        const ruleId = (args.ruleId as string | null) ?? null;
        const input = (args.input ?? {}) as RuleInput;
        const cleanedInterface =
          input.target.kind === "reject"
            ? null
            : (input.outboundInterface ?? "").trim() || null;
        const existingIdx = ruleId ? rules.findIndex((r) => r.id === ruleId) : -1;
        if (existingIdx >= 0) {
          rules[existingIdx] = {
            ...rules[existingIdx],
            matchType: input.matchType,
            value: input.value,
            target: input.target,
            outboundInterface: cleanedInterface,
            enabled: input.enabled ?? rules[existingIdx].enabled,
            noResolve: input.noResolve ?? rules[existingIdx].noResolve,
          };
          rulesRevNum += 1;
          return ok("已更新规则", true);
        }
        const created: RouteRule = {
          id: ruleId || `r-${Date.now()}`,
          matchType: input.matchType,
          value: input.value,
          target: input.target,
          outboundInterface: cleanedInterface,
          enabled: input.enabled ?? true,
          noResolve: input.noResolve ?? false,
          subscriptionId: null,
        };
        if (input.insertFirst) {
          rules.unshift(created);
        } else if (input.beforeRuleId) {
          const at = rules.findIndex((r) => r.id === input.beforeRuleId);
          if (at >= 0) rules.splice(at, 0, created);
          else rules.push(created);
        } else {
          rules.push(created);
        }
        rulesRevNum += 1;
        return ok(`已新增规则「${input.value}」`, true);
      }
      case "delete_rule": {
        const id = String(args.ruleId ?? "");
        const idx = rules.findIndex((r) => r.id === id);
        if (idx >= 0) rules.splice(idx, 1);
        rulesRevNum += 1;
        return ok("已删除规则", true);
      }
      case "reorder_rule": {
        const id = String(args.ruleId ?? "");
        const dir = Number(args.direction ?? 0);
        const idx = rules.findIndex((r) => r.id === id);
        const nextIdx = idx + dir;
        if (idx >= 0 && nextIdx >= 0 && nextIdx < rules.length) {
          const [item] = rules.splice(idx, 1);
          rules.splice(nextIdx, 0, item);
        }
        rulesRevNum += 1;
        return ok(null, true);
      }
      case "move_rule": {
        const id = String(args.ruleId ?? "");
        const targetId = (args.targetRuleId as string | null) ?? null;
        const toTop = Boolean(args.toTop);
        const fromIdx = rules.findIndex((r) => r.id === id);
        if (fromIdx >= 0) {
          const [item] = rules.splice(fromIdx, 1);
          if (toTop) {
            rules.unshift(item);
          } else if (targetId) {
            const toIdx = rules.findIndex((r) => r.id === targetId);
            if (toIdx >= 0) rules.splice(toIdx, 0, item);
            else rules.push(item);
          } else {
            rules.push(item);
          }
        }
        rulesRevNum += 1;
        return ok(toTop ? "已置顶该规则" : "已调整规则优先级", true);
      }
      case "batch_update_rules": {
        const input = (args.input ?? {}) as RuleBatchInput;
        const set = new Set(input.ruleIds);
        if (input.action.kind === "delete") {
          for (let i = rules.length - 1; i >= 0; i--) {
            if (set.has(rules[i].id)) rules.splice(i, 1);
          }
        } else if (input.action.kind === "enable") {
          rules.forEach((r) => {
            if (set.has(r.id)) r.enabled = true;
          });
        } else if (input.action.kind === "disable") {
          rules.forEach((r) => {
            if (set.has(r.id)) r.enabled = false;
          });
        } else if (input.action.kind === "setTarget") {
          const nextTarget = input.action.target;
          rules.forEach((r) => {
            if (set.has(r.id)) {
              r.target = nextTarget;
              if (nextTarget.kind === "reject") {
                r.outboundInterface = null;
              }
            }
          });
        } else if (input.action.kind === "setOutboundInterface") {
          const nextIface = (input.action.outboundInterface ?? "").trim() || null;
          rules.forEach((r) => {
            if (set.has(r.id)) {
              if (nextIface && r.target.kind === "reject") return;
              r.outboundInterface = nextIface;
            }
          });
        }
        rulesRevNum += 1;
        return ok(`已批量处理 ${input.ruleIds.length} 条规则`, true);
      }
      case "test_rule_match":
        return evaluateRuleMatch((args.input ?? {}) as RuleTestInput);
      case "list_rule_presets":
        return rulePresets.map((p) => ({
          ...p,
          entries: p.entries.map((e) => ({
            ...e,
            alreadyExists: rules.some(
              (r) => r.matchType === e.matchType && r.value.toLowerCase() === e.value.toLowerCase(),
            ),
          })),
        }));
      case "apply_rule_preset": {
        const presetId = String(args.presetId ?? "");
        const target = (args.target as RuleTarget | null) ?? null;
        const rawInterface = (args.outboundInterface as string | null) ?? null;
        const preset = rulePresets.find((p) => p.id === presetId);
        let added = 0;
        if (preset) {
          const effectiveTarget = target ?? preset.defaultTarget;
          const cleanedInterface =
            effectiveTarget.kind === "reject"
              ? null
              : rawInterface?.trim() || null;
          for (const entry of preset.entries) {
            const exists = rules.some(
              (r) =>
                r.matchType === entry.matchType &&
                r.value.toLowerCase() === entry.value.toLowerCase(),
            );
            if (!exists) {
              rules.unshift({
                id: `r-preset-${Date.now()}-${added}`,
                matchType: entry.matchType as MatchType,
                value: entry.value,
                noResolve: entry.noResolve,
                target: effectiveTarget,
                outboundInterface: cleanedInterface,
                enabled: true,
                subscriptionId: null,
              });
              added += 1;
            }
          }
        }
        rulesRevNum += 1;
        return ok(`已导入场景预设「${preset?.name ?? presetId}」（新增 ${added} 条）`, true);
      }
      case "probe_target_routes": {
        const req = (args.request ?? {}) as TargetRouteProbeRequest;
        await new Promise((r) => setTimeout(r, 240));
        const regions = buildRegions();
        return {
          targetUrl: req.targetUrl,
          testedAt: nowIso(),
          directMs: 285,
          directError: null,
          regions: regions.map((reg) => ({
            regionCode: reg.code,
            bestMs: reg.bestLatencyMs ?? 120,
            bestNodeId: reg.fastestNodeId ?? null,
            bestNodeName: reg.fastestNodeName ?? null,
            testedCount: reg.nodeCount,
            error: null,
          })),
          nodes: nodes
            .filter((n) => !req.regionCode || n.geo?.countryCode === req.regionCode)
            .slice(0, 6)
            .map((n) => ({
              nodeId: n.id,
              nodeName: n.name,
              regionCode: n.geo?.countryCode ?? null,
              delayMs: (n.latencyMs ?? 60) + 12,
              error: null,
            })),
        } satisfies TargetRouteProbeResult;
      }
      // Subscriptions
      case "preview_subscription": {
        const subId = String(args.subscriptionId ?? "");
        const sub = subscriptions.find((s) => s.id === subId);
        const token = `tok-sub-${Date.now()}`;
        pendingSubPreviews.set(token, { kind: "refresh", subId });
        return {
          token,
          sourceName: sub?.name ?? "订阅源",
          added: ["日本 东京 Equinix · 04"],
          removed: [],
          changed: ["东京 IEPL · 01 (端口更新)"],
          filtered: ["剩余流量：303 GB"],
          rulesBefore: sub?.ruleCount ?? 0,
          rulesAfter: (sub?.ruleCount ?? 0) + 1,
          ruleNote: "新增 1 条域名分流规则",
          note: "预览已就绪，确认后将热更新节点列表。",
        } satisfies SubscriptionPreview;
      }
      case "preview_all_subscriptions": {
        const token = `tok-all-${Date.now()}`;
        pendingSubPreviews.set(token, { kind: "all" });
        return {
          token,
          sourceName: `全部 ${subscriptions.length} 个订阅源`,
          added: ["日本 东京 Equinix · 04"],
          removed: [],
          changed: ["东京 IEPL · 01"],
          filtered: ["剩余流量：303 GB"],
          rulesBefore: 4,
          rulesAfter: 5,
          ruleNote: "共 1 条规则更新",
          note: "所有订阅均响应正常。",
          sources: subscriptions.map((s) => ({
            sourceId: s.id,
            sourceName: s.name,
            status: "updated",
            added: s.id === "sub-aether-pro" ? ["日本 东京 Equinix · 04"] : [],
            removed: [],
            changed: s.id === "sub-aether-pro" ? ["东京 IEPL · 01"] : [],
            filtered: [],
            rulesBefore: s.ruleCount,
            rulesAfter: s.ruleCount,
            note: "同步正常",
          })),
        } satisfies SubscriptionPreview;
      }
      case "preview_new_subscription": {
        const input = (args.input ?? {}) as SubscriptionInput;
        const token = `tok-new-${Date.now()}`;
        pendingSubPreviews.set(token, { kind: "add", input });
        return {
          token,
          sourceName: input.name?.trim() || "新导入订阅",
          added: ["新加坡 狮城 · 01", "日本 东京 · 02"],
          removed: [],
          changed: [],
          filtered: [],
          rulesBefore: 0,
          rulesAfter: input.importRules ? 2 : 0,
          ruleNote: input.importRules ? "将导入 2 条规则" : null,
          note: "解析成功，确认后立即加入订阅源。",
        } satisfies SubscriptionPreview;
      }
      case "apply_subscription_preview": {
        const token = String(args.token ?? "");
        const pending = pendingSubPreviews.get(token);
        pendingSubPreviews.delete(token);
        if (pending?.kind === "add" && pending.input) {
          const subId = `sub-${Date.now()}`;
          const name = pending.input.name?.trim() || "新导入订阅";
          subscriptions.push({
            id: subId,
            name,
            url: pending.input.url ?? null,
            enabled: true,
            autoUpdate: pending.input.autoUpdate ?? true,
            fetchMode: pending.input.fetchMode ?? "auto",
            nodeCount: 2,
            createdAt: nowIso(),
            updatedAt: nowIso(),
            checkedAt: nowIso(),
            refreshNote: "刚刚导入 · 2 个可用节点",
            lastError: null,
            importRules: Boolean(pending.input.importRules),
            ruleCount: 0,
            ruleImportNote: null,
            traffic: null,
            nodeFilter: pending.input.nodeFilter ?? { excludeInfoNodes: true, excludePattern: null },
          });
          nodes.push({
            id: `n-${subId}-1`,
            name: `${name} · 新加坡 01`,
            protocol: "vless",
            server: "sg-new.example",
            port: 443,
            manual: false,
            subscriptionId: subId,
            subscriptionName: name,
            geo: makeGeo("SG"),
            latencyMs: 54,
            checkedAt: nowIso(),
            available: true,
            selected: false,
            regionPinned: false,
          });
          return ok(`已添加订阅「${name}」`, true);
        }
        subscriptions.forEach((s) => {
          s.updatedAt = nowIso();
          s.checkedAt = nowIso();
        });
        return ok("订阅更新已应用", true);
      }
      case "discard_subscription_preview":
        pendingSubPreviews.delete(String(args.token ?? ""));
        return null;
      case "delete_subscription": {
        const subId = String(args.subscriptionId ?? "");
        const idx = subscriptions.findIndex((s) => s.id === subId);
        if (idx >= 0) subscriptions.splice(idx, 1);
        for (let i = nodes.length - 1; i >= 0; i--) {
          if (nodes[i].subscriptionId === subId) nodes.splice(i, 1);
        }
        return ok("已移除订阅源", true);
      }
      case "set_subscription_enabled": {
        const subId = String(args.subscriptionId ?? "");
        const enabled = Boolean(args.enabled);
        const sub = subscriptions.find((s) => s.id === subId);
        if (sub) sub.enabled = enabled;
        nodes.forEach((n) => {
          if (n.subscriptionId === subId) n.available = enabled;
        });
        return ok(enabled ? `已恢复订阅「${sub?.name}」` : `已暂停订阅「${sub?.name}」`, true);
      }
      case "set_subscription_auto_update": {
        const sub = subscriptions.find((s) => s.id === String(args.subscriptionId ?? ""));
        if (sub) sub.autoUpdate = Boolean(args.enabled);
        return ok(null, true);
      }
      case "set_subscription_fetch_mode": {
        const sub = subscriptions.find((s) => s.id === String(args.subscriptionId ?? ""));
        if (sub) sub.fetchMode = args.mode as SubscriptionFetchMode;
        return ok("已更新订阅拉取通道", true);
      }
      case "set_subscription_rule_import": {
        const sub = subscriptions.find((s) => s.id === String(args.subscriptionId ?? ""));
        if (sub) sub.importRules = Boolean(args.enabled);
        return ok(null, true);
      }
      case "set_subscription_node_filter": {
        const sub = subscriptions.find((s) => s.id === String(args.subscriptionId ?? ""));
        if (sub) sub.nodeFilter = args.filter as NodeFilter;
        return ok("已更新节点过滤规则", true);
      }
      // Connections management
      case "close_connection": {
        const id = String(args.id ?? "");
        const idx = liveConnections.findIndex((c) => c.id === id);
        if (idx >= 0) {
          const [removed] = liveConnections.splice(idx, 1);
          recentClosed.unshift({ ...removed, closedAt: nowIso() });
          emit("kernel-connections", buildConnectionsSnapshot());
        }
        return null;
      }
      case "preview_close_connections": {
        const scope = args.scope as CloseScope;
        let matching: LiveConnectionView[] = [];
        if (scope.kind === "selected") {
          const set = new Set(scope.value);
          matching = liveConnections.filter((c) => set.has(c.id));
        } else if (scope.kind === "processName") {
          matching = liveConnections.filter((c) => c.process === scope.value);
        } else if (scope.kind === "processPath") {
          matching = liveConnections.filter((c) => c.processPath === scope.value);
        } else if (scope.kind === "node") {
          matching = liveConnections.filter((c) => c.exitNode === scope.value);
        } else if (scope.kind === "outboundInterface") {
          matching = liveConnections.filter(
            (c) => (c.outboundInterface ?? defaultOutboundInterface ?? "en0") === scope.value,
          );
        } else if (scope.kind === "sourceIp") {
          matching = liveConnections.filter((c) => c.sourceIp === scope.value);
        }
        const token = `close-${Date.now()}`;
        pendingClosePreviews.set(
          token,
          matching.map((m) => m.id),
        );
        return {
          token,
          count: matching.length,
          session: sessionStartedAt,
          examples: matching.slice(0, 3).map((m) => `${m.process || "连接"} → ${m.host}`),
        } satisfies ClosePreview;
      }
      case "apply_close_connections": {
        const token = String(args.token ?? "");
        const ids = new Set(pendingClosePreviews.get(token) ?? []);
        pendingClosePreviews.delete(token);
        const before = liveConnections.length;
        const kept: LiveConnectionView[] = [];
        for (const c of liveConnections) {
          if (ids.has(c.id)) {
            recentClosed.unshift({ ...c, closedAt: nowIso() });
          } else {
            kept.push(c);
          }
        }
        liveConnections = kept;
        emit("kernel-connections", buildConnectionsSnapshot());
        return {
          closed: before - kept.length,
          failed: 0,
          interrupted: false,
        } satisfies CloseResult;
      }
      // Settings
      case "get_launch_settings":
        return { ...launchSettings };
      case "set_autostart":
        launchSettings = { ...launchSettings, autostartEnabled: Boolean(args.enabled) };
        return { ...launchSettings };
      case "set_silent_start":
        launchSettings = { ...launchSettings, silentStart: Boolean(args.enabled) };
        return { ...launchSettings };
      case "set_auto_connect":
        launchSettings = { ...launchSettings, autoConnect: Boolean(args.enabled) };
        bump(false);
        return { ...launchSettings };
      case "get_shortcuts":
        return {
          preferences: { ...shortcutPrefs },
          available: true,
          activeCount: Object.values(shortcutPrefs).filter(Boolean).length,
          error: null,
          backend: "macos-hotkey",
          assigned: Object.values(shortcutPrefs).filter(Boolean),
        } satisfies ShortcutStatus;
      case "set_shortcuts":
        shortcutPrefs = { ...(args.preferences as ShortcutPreferences) };
        return {
          preferences: { ...shortcutPrefs },
          available: true,
          activeCount: Object.values(shortcutPrefs).filter(Boolean).length,
          error: null,
          backend: "macos-hotkey",
          assigned: Object.values(shortcutPrefs).filter(Boolean),
        } satisfies ShortcutStatus;
      case "begin_shortcut_recording":
      case "end_shortcut_recording":
        return null;
      case "get_lan_addresses": {
        const list: LanAddress[] = [
          {
            interface: "en0",
            displayName: "Wi-Fi",
            ip: "192.168.1.42",
            preferred: true,
            isVirtual: false,
            listening:
              allowLan &&
              (lanListenInterfaces.length === 0 ||
                lanListenInterfaces.includes("en0")),
          },
          {
            interface: "en5",
            displayName: "USB Ethernet",
            ip: "10.0.12.8",
            preferred: false,
            isVirtual: false,
            listening:
              allowLan &&
              (lanListenInterfaces.length === 0 ||
                lanListenInterfaces.includes("en5")),
          },
          {
            interface: "docker0",
            displayName: "Docker Bridge",
            ip: "172.17.0.1",
            preferred: false,
            isVirtual: true,
            listening:
              allowLan &&
              (lanListenInterfaces.length === 0 ||
                lanListenInterfaces.includes("docker0")),
          },
        ];
        return list;
      }
      case "set_allow_lan":
        allowLan = Boolean(args.allow);
        return ok(allowLan ? "已开启局域网代理共享" : "已关闭局域网共享", false);
      case "set_lan_preferences":
        allowLan = Boolean(args.allowLan);
        lanListenInterfaces = Array.isArray(args.listenInterfaces)
          ? args.listenInterfaces.map((v) => String(v).trim()).filter(Boolean)
          : [];
        lanAllowedIps = Array.isArray(args.allowedIps)
          ? args.allowedIps.map((v) => String(v).trim()).filter(Boolean)
          : [];
        return ok(
          allowLan
            ? lanListenInterfaces.length > 0
              ? `局域网共享已设为仅监听指定网卡（${lanListenInterfaces.join("、")}）`
              : "局域网共享已应用（所有可用网卡）"
            : "已关闭局域网共享",
          false,
        );
      case "cleanup_stale_system_proxy":
        return ok("未发现残留的 Vela 系统代理设置", false);
      case "set_proxy_port":
        proxyPort = Number(args.port ?? 7897);
        return ok(`混合代理端口已设为 ${proxyPort}`, false);
      case "set_close_on_switch":
        closeConnectionsOnSwitch = Boolean(args.enabled);
        return ok(null, false);
      case "set_system_proxy_bypass":
        bypassPrefs = { ...(args.preferences as SystemProxyBypassPreferences) };
        return ok("已保存系统代理绕过名单", false);
      case "set_routing_strategy_preferences":
        routingStrategy = { ...(args.preferences as RoutingStrategyPreferences) };
        return ok("已保存自动选优策略", false);
      case "set_dns_enhanced":
        dnsEnhanced = Boolean(args.enabled);
        return ok(null, false);
      case "list_network_interfaces":
        return mockInterfaces;
      case "get_system_dns_info":
        return {
          servers: ["192.168.5.1", "10.20.0.53"],
          searchDomains: ["corp.example.com", "office.example.com", "lan"],
        };
      case "set_default_outbound_interface": {
        if (connected && connectionMode === "tun") {
          throw new Error("当前处于 TUN 连接状态，请先断开连接后再更改默认出站网卡");
        }
        const raw = (args.interfaceName as string | null) ?? null;
        defaultOutboundInterface = raw?.trim() ? raw.trim() : null;
        return ok(
          defaultOutboundInterface
            ? `默认出站网卡已设置为 ${defaultOutboundInterface}`
            : "已恢复自动跟随系统默认出站网卡",
          false,
        );
      }
      case "set_node_interface_override": {
        const nodeId = String(args.nodeId ?? "");
        const node = nodes.find((n) => n.id === nodeId);
        if (!node) throw new Error("节点不存在");
        const raw = (args.interfaceName as string | null) ?? null;
        const trimmed = raw?.trim() ?? "";
        if (!trimmed) {
          delete directInterfaceOverrides[nodeId];
          return ok("已恢复节点原有网卡配置", true);
        }
        if (trimmed === "__default__" && node.protocol === "direct") {
          throw new Error("直连网卡节点必须绑定具体出站网卡");
        }
        directInterfaceOverrides[nodeId] = trimmed;
        return ok(
          trimmed === "__default__"
            ? "已设为此设备跟随默认出站（仅对当前设备生效，不影响云同步配置）"
            : `已将节点在此设备映射至网卡「${trimmed}」（不影响云同步配置）`,
          true,
        );
      }
      case "set_rule_interface_override": {
        const ruleId = String(args.ruleId ?? "");
        const rule = rules.find((r) => r.id === ruleId);
        if (!rule) throw new Error("规则不存在");
        if (rule.target.kind === "reject") throw new Error("拒绝规则不支持绑定出站网卡");
        const raw = (args.interfaceName as string | null) ?? null;
        const trimmed = raw?.trim() ?? "";
        if (!trimmed) {
          delete ruleInterfaceOverrides[ruleId];
          return ok("已恢复规则原有网卡配置", true);
        }
        ruleInterfaceOverrides[ruleId] = trimmed;
        return ok(
          trimmed === "__default__"
            ? "已将规则在此设备设为跟随默认出站（不影响云同步配置）"
            : `已将规则在此设备映射至网卡「${trimmed}」（不影响云同步配置）`,
          true,
        );
      }
      case "set_ipv6_enabled":
        ipv6Enabled = Boolean(args.enabled);
        return ok(null, false);
      case "set_dns_preferences":
        dnsPrefs = { ...(args.preferences as DnsPreferences) };
        return ok("已应用 DNS 解析配置", false);
      case "set_tun_preferences":
        tunPrefs = { ...(args.preferences as TunPreferences) };
        return ok("已保存虚拟网卡参数", false);
      case "set_maintenance_preferences":
        maintenancePrefs = { ...(args.preferences as MaintenancePreferences) };
        return ok("已保存后台维护策略", false);
      case "test_dns": {
        const domain = String(args.domain || "openai.com").trim() || "openai.com";
        const recordType = (args.recordType as "A" | "AAAA") || "A";
        await new Promise((r) => setTimeout(r, 220));
        return [
          {
            recordType,
            matchedRule: "default",
            kind: "upstream",
            server: "https://cloudflare-dns.com/dns-query",
            domain,
            elapsedMs: 18,
            addresses: recordType === "AAAA" ? ["2606:4700::6812:7c0"] : ["104.18.7.192", "104.18.6.192"],
            error: null,
            boundInterface: defaultOutboundInterface || undefined,
          },
          {
            recordType,
            matchedRule: "geosite:cn",
            kind: "bootstrap",
            server: "https://dns.alidns.com/dns-query",
            domain,
            elapsedMs: 12,
            addresses: recordType === "AAAA" ? ["2606:4700::6812:7c0"] : ["104.18.7.192"],
            error: null,
            boundInterface: defaultOutboundInterface || undefined,
          },
        ] satisfies DnsTestResult[];
      }
      // Core
      case "check_core_update":
        coreUpdateAvailable = true;
        return ok("检测到 Mihomo Meta v1.19.4 可用更新", false);
      case "install_core_update":
        coreUpdateAvailable = false;
        return ok("内核已更新至最新版本", false);
      case "recheck_core":
        return ok("内核完整性校验通过", false);
      case "set_core_update_preferences":
        coreAutoCheck = Boolean(args.autoCheck);
        coreAutoUpdate = Boolean(args.autoUpdate);
        return ok(null, false);
      case "open_core_dir":
      case "open_current_core_dir":
      case "open_core_releases":
      case "open_geo_dir":
        return null;
      // Geo & Rule Resources
      case "get_geo_status":
        return { ...geoStatus };
      case "set_geo_preferences":
        geoPrefs = { ...(args.preferences as GeoPreferences) };
        geoStatus = { ...geoStatus, preferences: geoPrefs, revision: geoStatus.revision + 1 };
        return ok("已保存地理数据库设置", false);
      case "download_geo":
      case "import_geo":
        geoStatus = {
          ...geoStatus,
          updatedAt: nowIso(),
          revision: geoStatus.revision + 1,
        };
        return { ...geoStatus };
      case "cancel_geo":
        return null;
      case "get_rule_resources":
        return ruleResources.map((r) => ({ ...r }));
      case "add_rule_resource": {
        const input = args.input as RuleResourceInput;
        ruleResources.push({
          id: `res-${Date.now()}`,
          name: input.name,
          behavior: input.behavior,
          entries: 42,
          updatedAt: nowIso(),
          refreshable: Boolean(input.url),
          references: 0,
          rules: [],
        });
        return ok(`已新增规则集「${input.name}」`, true);
      }
      case "get_rule_resource_edit": {
        const id = String(args.id ?? "");
        const res = ruleResources.find((r) => r.id === id);
        return {
          revision: "1",
          input: {
            name: res?.name ?? "custom",
            behavior: res?.behavior ?? "domain",
            format: "yaml",
            url: "https://rules.vela.example/list.yaml",
            content: null,
          } satisfies RuleResourceInput,
        };
      }
      case "save_rule_resource": {
        const id = String(args.id ?? "");
        const input = args.input as RuleResourceInput;
        const res = ruleResources.find((r) => r.id === id);
        if (res) {
          res.name = input.name;
          res.behavior = input.behavior;
          res.updatedAt = nowIso();
        }
        return ok("已保存规则集", true);
      }
      case "refresh_rule_resource":
        return ok("已刷新外部规则集", false);
      case "delete_rule_resource": {
        const id = String(args.id ?? "");
        const idx = ruleResources.findIndex((r) => r.id === id);
        if (idx >= 0) ruleResources.splice(idx, 1);
        return ok("已删除规则集", true);
      }
      case "clean_rule_resources":
        return ok("已清理未引用规则集缓存", true);
      // Sync & Backup
      case "get_sync_status":
        return { ...syncStatus };
      case "configure_sync": {
        const input = (args.input ?? {}) as { preferences: SyncPreferences };
        syncPrefs = { ...input.preferences };
        syncStatus = {
          ...syncStatus,
          revision: syncStatus.revision + 1,
          preferences: syncPrefs,
          provider: syncPrefs.active,
          message: "云端同步配置已保存",
        };
        return { ...syncStatus };
      }
      case "test_webdav":
        await new Promise((r) => setTimeout(r, 200));
        return { elapsedMs: 64, message: "WebDAV 连通正常 · 具备读写权限" };
      case "check_sync":
      case "sync_now":
        syncStatus = {
          ...syncStatus,
          revision: syncStatus.revision + 1,
          lastSuccess: nowIso(),
          state: "synced",
          message: "刚刚已完成双向同步",
        };
        return { ...syncStatus };
      case "cloud_history": {
        const provider = (args.provider as SyncProvider) || "webdav";
        return {
          provider,
          history: {
            keep: 10,
            available: 3,
            protected: protectedCloudRevs.size,
            pendingCleanup: 0,
          },
          items: [
            {
              version: {
                id: "rev-06",
                parents: ["rev-05"],
                createdAt: new Date(Date.now() - 900_000).toISOString(),
                hash: "9a4f2c8e1b07",
              },
              protected: protectedCloudRevs.has("rev-06"),
            },
            {
              version: {
                id: "rev-05",
                parents: ["rev-04"],
                createdAt: new Date(Date.now() - 86_400_000).toISOString(),
                hash: "5c1d7f04a932",
              },
              protected: protectedCloudRevs.has("rev-05"),
            },
            {
              version: {
                id: "rev-04",
                parents: [],
                createdAt: new Date(Date.now() - 86_400_000 * 3).toISOString(),
                hash: "1e80b2d144a1",
              },
              protected: protectedCloudRevs.has("rev-04"),
            },
          ],
        } satisfies CloudHistoryView;
      }
      case "protect_cloud_version":
        protectedCloudRevs.add(String(args.revision ?? ""));
        return null;
      case "unprotect_cloud_version":
        protectedCloudRevs.delete(String(args.revision ?? ""));
        return null;
      case "set_history_retention":
        syncStatus = {
          ...syncStatus,
          history: {
            keep: Number(args.keep ?? 10),
            available: 3,
            protected: protectedCloudRevs.size,
            pendingCleanup: 0,
          },
        };
        return { ...syncStatus };
      case "sync_recovery_key":
        return "VELA-RK-9F4A-7C2E-81B0-3D6F";
      case "export_sync_recovery":
        return true;
      case "change_sync_key":
      case "rotate_sync_library":
      case "preview_cloud_version":
        return { ...syncStatus };
      case "pick_icloud_dir":
        return "/Users/xyl/Library/Mobile Documents/com~apple~CloudDocs/Vela";
      case "get_snapshots":
        return [
          {
            name: "auto-2026-12-08-0130.vela",
            createdAt: new Date(Date.now() - 1_800_000).toISOString(),
            size: 148_200,
          },
          {
            name: "pre-update-2026-12-06.vela",
            createdAt: new Date(Date.now() - 86_400_000 * 2).toISOString(),
            size: 142_640,
          },
        ] satisfies SnapshotView[];
      case "preview_snapshot":
      case "preview_backup":
        return {
          token: `restore-${Date.now()}`,
          createdAt: new Date(Date.now() - 1_800_000).toISOString(),
          subscriptions: subscriptions.length,
          nodes: nodes.length,
          rules: rules.length,
          currentSubscriptions: subscriptions.length,
          currentNodes: nodes.length,
          currentRules: rules.length,
          devicePreferences: true,
          warnings: [],
          source: "本地自动快照",
        } satisfies RestorePreview;
      case "apply_restore":
        return ok("配置快照已还原", true);
      case "discard_restore":
        return null;
      case "export_backup":
        return "/Users/xyl/Desktop/vela-backup-2026-12-08.vela";
      // Diagnostics & Logs
      case "get_network_diagnostics":
        return {
          checkedAt: nowIso(),
          platform: "macos",
          outboundInterface: "en0 (Wi-Fi · 192.168.1.42)",
          externalTun: false,
          portConflict: false,
          issues: [
            {
              level: "info",
              message: "本地混合代理端口 7897 监听正常，未发现端口冲突。",
            },
            {
              level: "info",
              message: "Mihomo Meta v1.19.3 与系统权限助手运行健康。",
            },
          ],
        } satisfies NetworkDiagnostics;
      case "helper_logs":
        return [
          "— Vela 控制面运行日志 —",
          `[${new Date(Date.now() - 180_000).toISOString()}] INFO kernel started pid=48210 mixed-port=${proxyPort}`,
          `[${new Date(Date.now() - 120_000).toISOString()}] INFO active exit verified JP 103.149.248.112 (38ms)`,
          `[${new Date(Date.now() - 60_000).toISOString()}] INFO geoip database loaded (8.4 MB)`,
        ];
      case "set_log_demand":
        logDemand = Boolean(args.enabled);
        return null;
      case "get_kernel_logs":
        return [...kernelLogs];
      case "export_diagnostics":
        return "/Users/xyl/Desktop/vela-diagnostics-2026-12-08.zip";
      case "get_operation":
        return null;
      case "cancel_operation":
        return true;
      case "quit_app":
        return null;
      default:
        return null;
    }
  }

  w.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener(event: string, id: number) {
      eventListeners.get(event)?.delete(id);
      callbacks.delete(id);
    },
  };

  w.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main" },
    },
    transformCallback(fn: TauriEventCallback) {
      const id = ++callbackSeq;
      callbacks.set(id, fn);
      return id;
    },
    invoke: handleInvoke,
  };
}
