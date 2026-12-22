import type {
  MatchType,
  NodeView,
  OutboundInterfaceSource,
  RuleTarget,
  Snapshot,
} from "./types";

const regionNames = new Intl.DisplayNames(["zh-CN"], { type: "region" });
const englishRegionNames = new Intl.DisplayNames(["en"], { type: "region" });

export function countryName(code?: string | null): string {
  if (!code) return "未知地区";
  try {
    return regionNames.of(code.toUpperCase()) || code.toUpperCase();
  } catch {
    return code.toUpperCase();
  }
}

export function countryMark(code?: string | null): string {
  if (!code || !/^[A-Za-z]{2}$/.test(code)) return "--";
  return code.toUpperCase();
}

export function locationLine(node?: NodeView | null): string {
  if (!node?.geo) return "等待检测";
  const country = countryName(node.geo.countryCode);
  let enCountry = "";
  try {
    enCountry = node.geo.countryCode
      ? (englishRegionNames.of(node.geo.countryCode.toUpperCase()) || "")
      : "";
  } catch {
    enCountry = "";
  }
  const norm = (v?: string | null) =>
    (v || "").trim().toLowerCase().replace(/\s+/g, " ");
  const countryNorms = new Set(
    [norm(country), norm(enCountry), norm(node.geo.country)]
      .filter(Boolean)
      .flatMap((s) => [s, s.replace(/\s+sar.*$/, ""), s.replace(/\s+china$/, "")]),
  );
  const rawCity = (node.geo.city || "").trim();
  const rawRegion = (node.geo.region || "").trim();
  const cityDistinct = rawCity && !countryNorms.has(norm(rawCity));
  const regionDistinct = !cityDistinct && rawRegion && !countryNorms.has(norm(rawRegion));
  const primary = cityDistinct ? rawCity : regionDistinct ? rawRegion : "";
  return primary ? `${primary} · ${country}` : country;
}

export function latencyLabel(value?: number | null): string {
  if (value == null) return "—";
  return `${value} ms`;
}

export function latencyTone(value?: number | null): string {
  if (value == null) return "muted";
  if (value <= 100) return "good";
  if (value <= 260) return "warn";
  return "bad";
}

export function formatRate(value?: number | null): string {
  if (value == null || !Number.isFinite(value)) return "—";
  const rate = Math.max(0, value);
  if (rate < 1024) return `${rate} B/s`;
  if (rate < 1024 * 1024) {
    const kb = rate / 1024;
    return `${kb >= 100 ? Math.round(kb) : kb.toFixed(1)} KB/s`;
  }
  return `${(rate / (1024 * 1024)).toFixed(1)} MB/s`;
}

export function formatBytes(value?: number | null): string {
  if (value == null || !Number.isFinite(value)) return "—";
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
  let size = Math.max(0, value);
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }
  if (unit === 0) return `${Math.round(size)} B`;
  return `${size >= 100 ? size.toFixed(0) : size.toFixed(1)} ${units[unit]}`;
}

export function formatTrafficBytes(value?: number | null): string {
  if (value == null || !Number.isFinite(value)) return "—";
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
  let size = Math.max(0, value);
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }
  if (unit === 0) return `${Math.round(size)} B`;
  if (unit >= 3) return `${size >= 100 ? size.toFixed(1) : size.toFixed(2)} ${units[unit]}`;
  if (unit === 2) return `${size >= 100 ? size.toFixed(1) : size.toFixed(2)} ${units[unit]}`;
  return `${size >= 100 ? size.toFixed(0) : size.toFixed(1)} ${units[unit]}`;
}

export function formatRelative(value?: string | null): string {
  if (!value) return "尚未检测";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "未知";
  const diff = Date.now() - date.getTime();
  if (diff < 45_000) return "刚刚";
  if (diff < 3_600_000) return `${Math.round(diff / 60_000)} 分钟前`;
  if (diff < 86_400_000) return `${Math.round(diff / 3_600_000)} 小时前`;
  return new Intl.DateTimeFormat("zh-CN", {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  }).format(date);
}

export function dateOnly(value?: string | null): string {
  if (!value) return "—";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "—";
  return new Intl.DateTimeFormat("zh-CN", {
    year: "numeric",
    month: "short",
    day: "numeric",
  }).format(date);
}

export function dateTime(value?: string | null): string {
  if (!value) return "—";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "—";
  return new Intl.DateTimeFormat("zh-CN", {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  }).format(date);
}

export function dateTimeSeconds(value?: string | null): string {
  if (!value) return "—";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "—";
  return new Intl.DateTimeFormat("zh-CN", {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  }).format(date);
}

export const matchTypeLabels: Record<MatchType, string> = {
  domain: "完整域名",
  domainSuffix: "域名后缀",
  domainKeyword: "域名关键词",
  domainRegex: "域名正则",
  ipCidr: "IP 段",
  ipCidr6: "IPv6 段",
  srcIpCidr: "来源网段",
  geoIp: "IP 归属国",
  geoSite: "域名分类",
  ruleSet: "规则集",
  processName: "进程名",
  processPath: "进程路径",
  dstPort: "目标端口",
  inName: "入站名称",
  inPort: "入站端口",
  network: "传输协议",
};

export const matchTypeClash: Record<MatchType, string> = {
  domain: "DOMAIN",
  domainSuffix: "DOMAIN-SUFFIX",
  domainKeyword: "DOMAIN-KEYWORD",
  domainRegex: "DOMAIN-REGEX",
  ipCidr: "IP-CIDR",
  ipCidr6: "IP-CIDR6",
  srcIpCidr: "SRC-IP-CIDR",
  geoIp: "GEOIP",
  geoSite: "GEOSITE",
  ruleSet: "RULE-SET",
  processName: "PROCESS-NAME",
  processPath: "PROCESS-PATH",
  dstPort: "DST-PORT",
  inName: "IN-NAME",
  inPort: "IN-PORT",
  network: "NETWORK",
};

export function targetLabel(target: RuleTarget, snapshot: Snapshot): string {
  switch (target.kind) {
    case "default":
      return "默认代理出口";
    case "direct":
      return "直连";
    case "reject":
      return "拒绝";
    case "region": {
      const code = target.value?.toUpperCase() || "";
      const region = snapshot.regions.find((item) => item.code === code);
      if (region?.pinnedNodeUnavailable) {
        return `${countryName(code)} · 固定不可用`;
      }
      return `${countryName(code)} · ${region?.pinnedNodeId ? "固定" : "自动"}`;
    }
    case "node": {
      const node = snapshot.nodes.find((item) => item.id === target.value);
      if (!node) return "节点已删除";
      if (isDirectNode(node)) {
        return node.interfaceName ? `${node.name} (${node.interfaceName})` : node.name;
      }
      return node.name;
    }
  }
}

export function selectedRegion(snapshot: Snapshot) {
  if (snapshot.defaultExitMode === "auto" || !snapshot.selectedRegion) return undefined;
  const code = snapshot.selectedRegion.toUpperCase();
  return snapshot.regions.find((region) => region.code.toUpperCase() === code);
}

export function fastestNodeForRegion(snapshot: Snapshot, code: string): NodeView | undefined {
  const normalized = code.toUpperCase();
  const region = snapshot.regions.find((item) => item.code.toUpperCase() === normalized);
  return snapshot.nodes.find((node) => node.id === region?.fastestNodeId);
}

export function cx(...values: Array<string | false | null | undefined>): string {
  return values.filter(Boolean).join(" ");
}

export function isDirectNode(
  node?: Pick<NodeView, "protocol"> | null,
): boolean {
  return (node?.protocol || "").toLowerCase() === "direct";
}

export function outboundInterfaceSourceLabel(
  source?: OutboundInterfaceSource | null,
): string {
  switch (source) {
    case "rule":
      return "规则指定网卡";
    case "node":
      return "节点指定网卡";
    case "chain_entry":
      return "前置节点网卡";
    case "global":
      return "默认出站网卡";
    case "os_default":
      return "系统默认路由";
    case "loopback":
      return "本机回环";
    case "mixed":
      return "多网卡候选池";
    case "none":
      return "无";
    default:
      return "跟随系统";
  }
}

export function protocolLabel(protocol: string): string {
  const labels: Record<string, string> = {
    ss: "SS",
    ssr: "SSR",
    vmess: "VMess",
    vless: "VLESS",
    trojan: "Trojan",
    hysteria: "Hysteria",
    hysteria2: "Hysteria2",
    tuic: "TUIC",
    snell: "Snell",
    anytls: "AnyTLS",
    wireguard: "WireGuard",
    socks5: "SOCKS5",
    http: "HTTP",
    direct: "直连网卡",
  };
  return labels[protocol.toLowerCase()] || protocol.toUpperCase();
}
