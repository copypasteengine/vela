import ShortcutSettings from "./ShortcutSettings";
import DiagnosticsLogs from "./DiagnosticsLogs";
import { interactionState } from "../experience";
import { usePageState } from "../usePageState";
import DataSettings from "./DataSettings";
import RuleResourceSettings from "./RuleResourceSettings";
import GeoSettings from "./GeoSettings";
import DnsSettings from "./DnsSettings";
import TunSettings from "./TunSettings";
import SystemProxyBypassSettings from "./SystemProxyBypassSettings";
import RoutingStrategySettings from "./RoutingStrategySettings";
import LanOnboardingCard from "./LanOnboardingCard";
import InterfacePicker from "./InterfacePicker";
import TerminalProxySettings from "./TerminalProxySettings";
import MaintenanceSettings from "./MaintenanceSettings";
import NetworkDiagnosticsCard from "./NetworkDiagnosticsCard";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { AnimatePresence, motion } from "motion/react";
import {
  velaPopoverVariants,
  velaSectionVariants,
} from "../motion";
import { useSlidingThumb } from "../hooks/useSlidingThumb";
import {
  Activity,
  ChevronDown,
  ChevronRight,
  Copy,
  Cpu,
  Download,
  FileText,
  FolderOpen,
  Globe2,
  HardDrive,
  Info,
  Layers,
  LogOut,
  Monitor,
  Moon,
  Network,
  Power,
  RefreshCw,
  Search,
  ShieldCheck,
  SlidersHorizontal,
  Sun,
  Terminal,
  TriangleAlert,
  type LucideIcon,
} from "lucide-react";
import { api } from "../api";
import type { ActionErrorHandler, ActionResult, LanAddress, LaunchSettings, Snapshot, ThemePreference } from "../types";
import { cx, formatRelative, isDirectNode } from "../utils";
import { SavedIndicator, useTransientSaved } from "./SettingsFields";
import { ConfirmDialog, GlidingGroup, SearchInput, Spinner, Switch } from "./ui";

type SettingsSection =
  | "general"
  | "proxy"
  | "dns"
  | "core"
  | "resources"
  | "data"
  | "diagnostics";

interface NavGroup {
  label: string;
  items: {
    id: SettingsSection;
    name: string;
    icon: LucideIcon;
  }[];
}

const NAV_GROUPS: NavGroup[] = [
  {
    label: "常规",
    items: [
      {
        id: "general",
        name: "通用",
        icon: SlidersHorizontal,
      },
      {
        id: "proxy",
        name: "代理与连接",
        icon: Network,
      },
      {
        id: "dns",
        name: "内网与 DNS",
        icon: Globe2,
      },
    ],
  },
  {
    label: "维护与资源",
    items: [
      {
        id: "core",
        name: "内核与更新",
        icon: Cpu,
      },
      {
        id: "resources",
        name: "规则与地理库",
        icon: Layers,
      },
    ],
  },
  {
    label: "数据与排障",
    items: [
      {
        id: "data",
        name: "数据与同步",
        icon: HardDrive,
      },
      {
        id: "diagnostics",
        name: "诊断与日志",
        icon: Activity,
      },
    ],
  },
];

const ALL_NAV_ITEMS = NAV_GROUPS.flatMap((group) => group.items);
const VALID_SECTIONS = new Set<string>(ALL_NAV_ITEMS.map((item) => item.id));

interface SettingSearchItem {
  id: string;
  title: string;
  category: string;
  section: SettingsSection;
  selector: string;
  keywords: string;
}

const SETTINGS_INDEX: SettingSearchItem[] = [
  {
    id: "appearance",
    title: "外观与窗口快捷键",
    category: "通用",
    section: "general",
    selector: '[data-setting-card="appearance"]',
    keywords: "外观 主题 浅色 深色 跟随系统 theme light dark kbd 快捷键",
  },
  {
    id: "launch",
    title: "启动与托盘 / 自动连接 / 退出应用",
    category: "通用",
    section: "general",
    selector: '[data-setting-card="launch"]',
    keywords: "开机 自启 启动 静默 自动连接 托盘 退出 autostart silent autoconnect quit",
  },
  {
    id: "shortcuts",
    title: "全局快捷键",
    category: "通用",
    section: "general",
    selector: ".shortcut-settings",
    keywords: "全局 快捷键 热键 组合键 shortcut",
  },
  {
    id: "about",
    title: "关于 Vela",
    category: "通用",
    section: "general",
    selector: '[data-setting-card="about"]',
    keywords: "关于 版本 版本号 version about 平台 platform 数据目录",
  },
  {
    id: "lan-port",
    title: "代理端口与局域网共享",
    category: "代理与连接",
    section: "proxy",
    selector: '[data-setting-card="lan-port"]',
    keywords: "端口 port 7890 socks http 局域网 lan 共享 切换出口 切换线路 结束连接",
  },
  {
    id: "intranet-bypass",
    title: "内网直连（公司域名 / 内网地址）",
    category: "内网与 DNS",
    section: "dns",
    selector: '[data-setting-card="intranet-bypass"]',
    keywords: "系统代理 忽略 绕过 bypass 内网 公司 局域网 localhost 直连 TUN 内网域名 DNS 搜索域 proxyoverride ignore-hosts",
  },
  {
    id: "routing-strategy",
    title: "自动选路与健康检查（url-test / fallback）",
    category: "代理与连接",
    section: "proxy",
    selector: '[data-setting-card="routing-strategy"]',
    keywords: "选路 策略 url-test fallback 稳定主备 最低延迟 容差 tolerance 健康检查 health check 间隔",
  },
  {
    id: "network-basic",
    title: "IPv6 与协议开关",
    category: "代理与连接",
    section: "proxy",
    selector: '[data-setting-card="network-basic"]',
    keywords: "ipv6 热更新 网络连接",
  },
  {
    id: "default-outbound-interface",
    title: "默认出站网卡",
    category: "代理与连接",
    section: "proxy",
    selector: '[data-setting-card="network-basic"]',
    keywords: "默认出站网卡 网卡 多网卡 出口 有线 无线 interface",
  },
  {
    id: "tun-helper",
    title: "TUN 虚拟网卡支持",
    category: "代理与连接",
    section: "proxy",
    selector: '[data-setting-card="tun-helper"]',
    keywords: "tun 助手 特权 虚拟网卡 安装 卸载 权限 helper",
  },
  {
    id: "tun-compat",
    title: "TUN 兼容性与高级选项（MTU / 额外放行）",
    category: "代理与连接",
    section: "proxy",
    selector: ".tun-settings",
    keywords: "tun mtu 兼容性 内网 排除 额外放行 vpn 共存 nas 网卡",
  },
  {
    id: "terminal",
    title: "终端代理命令",
    category: "代理与连接",
    section: "proxy",
    selector: '[data-setting-card="terminal"]',
    keywords: "终端 命令行 terminal zsh bash fish powershell cmd wsl wsl2 export http_proxy all_proxy",
  },
  {
    id: "dns-service",
    title: "普通网站解析（智能 DNS / 加密 DNS）",
    category: "内网与 DNS",
    section: "dns",
    selector: ".dns-service",
    keywords: "dns 智能解析 doh 加密 查询 服务器 备用 dns测试 普通网站",
  },
  {
    id: "dns-policies",
    title: "高级：指定网站解析",
    category: "内网与 DNS",
    section: "dns",
    selector: ".dns-policies",
    keywords: "指定网站 域名 dns 分流 公司 内网 解析 高级",
  },
  {
    id: "dns-hosts",
    title: "高级：设备网址映射（Hosts）",
    category: "内网与 DNS",
    section: "dns",
    selector: ".dns-hosts",
    keywords: "hosts 设备网址 本地域名 映射 高级",
  },
  {
    id: "dns-exceptions",
    title: "高级：解析兼容性例外与虚拟地址段",
    category: "内网与 DNS",
    section: "dns",
    selector: ".dns-exceptions",
    keywords: "fakeip 过滤 例外 游戏 解析兼容性 虚拟地址段 高级",
  },
  {
    id: "core",
    title: "Mihomo 内核管理",
    category: "内核与更新",
    section: "core",
    selector: '[data-setting-card="core"]',
    keywords: "内核 mihomo core 版本 更新 目录 替换",
  },
  {
    id: "maintenance",
    title: "订阅刷新与定时复核出口",
    category: "内核与更新",
    section: "core",
    selector: ".maintenance-settings",
    keywords: "自动更新 刷新 订阅 定时复核 出口 maintenance",
  },
  {
    id: "rule-resources",
    title: "规则资源（Rule-Set）",
    category: "规则与地理库",
    section: "resources",
    selector: ".rule-resource-settings",
    keywords: "规则集 规则资源 ruleset mrs yaml 缓存 清理",
  },
  {
    id: "geo",
    title: "IP 归属地资料（GeoIP）",
    category: "规则与地理库",
    section: "resources",
    selector: ".geo-settings",
    keywords: "geoip mmdb 数据库 归属地 国家",
  },
  {
    id: "backup",
    title: "备份恢复与自动快照",
    category: "数据与同步",
    section: "data",
    selector: ".data-settings",
    keywords: "备份 导出 导入 快照 恢复 backup velabackup",
  },
  {
    id: "telemetry-storage",
    title: "本地统计与节点画像",
    category: "数据与同步",
    section: "data",
    selector: ".telemetry-settings",
    keywords: "统计 数据库 占用 保留 清空 节点画像 解锁 历史流量 sqlite",
  },
  {
    id: "sync",
    title: "多设备云同步（WebDAV / iCloud）",
    category: "数据与同步",
    section: "data",
    selector: ".sync-settings",
    keywords: "云同步 webdav icloud 历史 密钥 冲突 sync",
  },
  {
    id: "local-data",
    title: "本地数据目录",
    category: "数据与同步",
    section: "data",
    selector: '[data-setting-card="local-data"]',
    keywords: "数据目录 路径 json 配置 目录 dataDir",
  },
  {
    id: "diagnostics",
    title: "代理冲突检查与诊断日志",
    category: "诊断与日志",
    section: "diagnostics",
    selector: ".logs-card",
    keywords: "诊断 日志 冲突 检查 vpn 内核日志 导出",
  },
];

export default function SettingsPage({
  snapshot,
  busy,
  onInstallHelper,
  onUninstallHelper,
  onLoadLogs,
  onCheckHelper,
  onSetAllowLan,
  onSetLanPreferences,
  onSetDnsEnhanced,
  onSetDefaultOutboundInterface,
  onSetIpv6Enabled,
  onSetTheme,
  onCheckCoreUpdate,
  onInstallCoreUpdate,
  coreUpdating,
  onRecheckCore,
  onSetCoreUpdatePreferences,
  onToast,
  onAction,
  onResourceRules,
  requestedSection,
  globalErrorShown = false,
}: {
  onResourceRules: (id: string) => void;
  requestedSection?: { section: string; seq: number } | null;
  snapshot: Snapshot;
  busy: string | null;
  onInstallHelper: () => Promise<boolean>;
  onUninstallHelper: () => Promise<boolean>;
  onLoadLogs: () => Promise<string[] | null>;
  onCheckHelper: () => Promise<boolean>;
  onSetAllowLan: (allow: boolean) => Promise<boolean>;
  onSetLanPreferences?: (
    allowLan: boolean,
    listenInterfaces: string[],
    allowedIps: string[],
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
  onSetDnsEnhanced: (enabled: boolean) => Promise<boolean>;
  onSetDefaultOutboundInterface?: (interfaceName: string | null) => Promise<boolean>;
  onSetIpv6Enabled: (enabled: boolean) => Promise<boolean>;
  onSetTheme?: (theme: ThemePreference) => Promise<boolean>;
  onCheckCoreUpdate: () => Promise<boolean>;
  onInstallCoreUpdate: () => Promise<boolean>;
  coreUpdating: boolean;
  onRecheckCore: () => Promise<boolean>;
  onSetCoreUpdatePreferences: (
    autoCheck: boolean,
    autoUpdate: boolean,
  ) => Promise<boolean>;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
  globalErrorShown?: boolean;
}) {
  const [storedSection, setSection] = usePageState<string>("settings.section", "general");
  const activeSection: SettingsSection = VALID_SECTIONS.has(storedSection)
    ? (storedSection as SettingsSection)
    : storedSection === "network"
      ? "proxy"
      : "general";

  useEffect(() => {
    if (requestedSection && VALID_SECTIONS.has(requestedSection.section)) {
      setSection(requestedSection.section);
    }
  }, [requestedSection, setSection]);

  const [searchQuery, setSearchQuery] = useState("");
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchActiveIdx, setSearchActiveIdx] = useState(0);
  const [highlightedId, setHighlightedId] = useState<string | null>(null);
  const highlightTimer = useRef<number | null>(null);
  const pageRef = useRef<HTMLDivElement>(null);
  const searchWrapRef = useRef<HTMLDivElement>(null);
  const searchPopoverRef = useRef<HTMLDivElement>(null);
  const detailScrollRef = useRef<HTMLDivElement>(null);
  const bentoGridRef = useRef<HTMLDivElement>(null);
  const prevSectionRef = useRef<SettingsSection>(activeSection);
  const railThumb = useSlidingThumb<HTMLElement>(activeSection, "y");
  const [portDraft, setPortDraft] = useState(String(snapshot.proxyPort));
  const [portError, setPortError] = useState<string | null>(null);
  const [portSaved, markPortSaved] = useTransientSaved();
  const [networkSaved, markNetworkSaved] = useTransientSaved();
  const portSavingRef = useRef<string | null>(null);
  const skipPortBlurRef = useRef(false);
  const [confirmUninstall, setConfirmUninstall] = useState(false);
  const [confirmQuit, setConfirmQuit] = useState(false);
  const [lanAddresses, setLanAddresses] = useState<LanAddress[]>([]);
  const [showVirtualLanScope, setShowVirtualLanScope] = useState(false);
  const [selectedLanEndpoint, setSelectedLanEndpoint] = useState<string | null>(null);
  const [showLanAllowlist, setShowLanAllowlist] = useState(false);
  const [lanAllowlistDraft, setLanAllowlistDraft] = useState("");
  const [lanAllowlistError, setLanAllowlistError] = useState<string | null>(null);
  const [launchSettings, setLaunchSettings] = useState<LaunchSettings | null>(null);
  const [launchRevision, setLaunchRevision] = useState(0);
  const launchOverridesRef = useRef<Partial<LaunchSettings>>({});
  const [launchBusy, setLaunchBusy] = useState<
    "autostart" | "silent" | "autoconnect" | null
  >(null);

  const helperReady = snapshot.connection.helperInstalled;
  const helperOutdated = snapshot.connection.helperOutdated;
  const connected = snapshot.connection.connected;
  const { routingBusy: controlsDisabled, resourceBusy } = interactionState(snapshot, busy);
  const core = snapshot.core;

  const currentNav = ALL_NAV_ITEMS.find((item) => item.id === activeSection) ?? ALL_NAV_ITEMS[0];

  useEffect(() => () => {
    if (highlightTimer.current) window.clearTimeout(highlightTimer.current);
  }, []);

  useEffect(() => {
    if (prevSectionRef.current === activeSection) return;
    prevSectionRef.current = activeSection;
    const grid = bentoGridRef.current;
    if (
      !grid ||
      typeof grid.animate !== "function" ||
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
    ) {
      return;
    }
    const anim = grid.animate(
      [
        { opacity: 0.28, transform: "translate3d(0, 3px, 0)" },
        { opacity: 1, transform: "translate3d(0, 0, 0)" },
      ],
      { duration: 220, easing: "cubic-bezier(0.32, 0.72, 0, 1)" },
    );
    return () => anim.cancel();
  }, [activeSection]);

  useEffect(() => {
    if (!searchOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!searchWrapRef.current?.contains(event.target as Node)) {
        setSearchOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => document.removeEventListener("pointerdown", onPointerDown, true);
  }, [searchOpen]);

  const searchResults = useMemo(() => {
    const tokens = searchQuery.trim().toLowerCase().split(/\s+/).filter(Boolean);
    if (!tokens.length) return [];
    return SETTINGS_INDEX.filter((item) => {
      const haystack = `${item.title} ${item.category} ${item.keywords}`.toLowerCase();
      return tokens.every((token) => haystack.includes(token));
    });
  }, [searchQuery]);

  useEffect(() => {
    setSearchActiveIdx(0);
  }, [searchQuery]);

  useEffect(() => {
    if (!searchOpen || !searchPopoverRef.current) return;
    const active = searchPopoverRef.current.querySelector<HTMLElement>(
      `[data-settings-idx="${searchActiveIdx}"]`,
    );
    active?.scrollIntoView({ block: "nearest" });
  }, [searchActiveIdx, searchOpen]);

  const switchSection = (next: SettingsSection) => {
    setSection(next);
    setSearchQuery("");
    setSearchOpen(false);
    detailScrollRef.current?.scrollTo({ top: 0 });
    if (document.activeElement instanceof HTMLElement && document.activeElement.closest(".settings-search-box")) {
      document.activeElement.blur();
    }
  };

  const jumpToSetting = (item: SettingSearchItem) => {
    setSearchQuery("");
    setSearchOpen(false);
    setSection(item.section);
    if (document.activeElement instanceof HTMLElement && document.activeElement.closest(".settings-search-box")) {
      document.activeElement.blur();
    }
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        const root = pageRef.current;
        if (!root) return;
        const target = root.querySelector<HTMLElement>(item.selector);
        if (!target) return;
        // Search hits may live in folded expert panels; reveal every ancestor.
        for (let node = target.closest("details"); node; node = node.parentElement?.closest("details") ?? null) {
          node.open = true;
        }
        target.scrollIntoView({ behavior: "smooth", block: "start" });
        target.classList.remove("setting-card-highlight");
        void target.offsetWidth;
        target.classList.add("setting-card-highlight");
        setHighlightedId(item.id);
        if (highlightTimer.current) window.clearTimeout(highlightTimer.current);
        highlightTimer.current = window.setTimeout(() => {
          target.classList.remove("setting-card-highlight");
          setHighlightedId(null);
        }, 1250);
      });
    });
  };

  useEffect(() => {
    setPortDraft(String(snapshot.proxyPort));
    portSavingRef.current = null;
  }, [snapshot.proxyPort]);
  const saveProxyPort = async (rawValue: string) => {
    const trimmed = rawValue.trim();
    if (trimmed === String(snapshot.proxyPort)) {
      setPortError(null);
      return;
    }
    const port = Number(trimmed);
    if (!/^\d+$/.test(trimmed) || !Number.isInteger(port) || port < 1 || port > 65535) {
      setPortError("端口需为 1–65535 的整数");
      return;
    }
    if (portSavingRef.current === trimmed) return;
    portSavingRef.current = trimmed;
    setPortError(null);
    const ok = await onAction("proxy-port", async () => {
      try {
        return await api.setProxyPort(port);
      } catch (error) {
        setPortError(humanError(error));
        portSavingRef.current = null;
        throw error;
      }
    });
    if (ok) markPortSaved();
    else portSavingRef.current = null;
  };

  useEffect(() => {
    let active = true;
    launchOverridesRef.current = {};
    setLaunchSettings(null);
    void api
      .launchSettings()
      .then((settings) => {
        if (active) {
          setLaunchSettings({ ...settings, ...launchOverridesRef.current });
        }
      })
      .catch((error) => {
        if (active) onToast(`读取启动设置失败：${humanError(error)}`, "error");
      });
    return () => {
      active = false;
    };
  }, [onToast, launchRevision]);

  const setAutostart = async (enabled: boolean) => {
    setLaunchBusy("autostart");
    try {
      const settings = await api.setAutostart(enabled);
      launchOverridesRef.current.autostartEnabled = settings.autostartEnabled;
      setLaunchSettings((prev) => ({
        ...(prev ?? settings),
        autostartEnabled: settings.autostartEnabled,
      }));
      onToast(
        enabled ? "已设置为登录时自动启动" : "已关闭登录时自动启动",
        "success",
      );
    } catch (error) {
      onToast(humanError(error), "error");
    } finally {
      setLaunchBusy((cur) => (cur === "autostart" ? null : cur));
    }
  };

  const setSilentStart = async (enabled: boolean) => {
    setLaunchBusy("silent");
    try {
      const settings = await api.setSilentStart(enabled);
      launchOverridesRef.current.silentStart = settings.silentStart;
      setLaunchSettings((prev) => ({
        ...(prev ?? settings),
        silentStart: settings.silentStart,
      }));
      onToast(
        enabled ? "自动启动时将隐藏主窗口" : "自动启动时将显示主窗口",
        "success",
      );
    } catch (error) {
      onToast(humanError(error), "error");
    } finally {
      setLaunchBusy((cur) => (cur === "silent" ? null : cur));
    }
  };

  const setAutoConnect = async (enabled: boolean) => {
    setLaunchBusy("autoconnect");
    try {
      const settings = await api.setAutoConnect(enabled);
      launchOverridesRef.current.autoConnect = settings.autoConnect;
      setLaunchSettings((prev) => ({
        ...(prev ?? settings),
        autoConnect: settings.autoConnect,
      }));
      onToast(
        enabled ? "下次启动 Vela 后将自动连接" : "已关闭启动后自动连接",
        "success",
      );
    } catch (error) {
      onToast(humanError(error), "error");
    } finally {
      setLaunchBusy((cur) => (cur === "autoconnect" ? null : cur));
    }
  };

  const copyDataDir = async () => {
    try {
      await navigator.clipboard.writeText(snapshot.dataDir);
      onToast("数据目录已复制", "success");
    } catch {
      onToast("复制失败", "error");
    }
  };

  const lanListenInterfaces = useMemo(
    () => snapshot.lanListenInterfaces ?? [],
    [snapshot.lanListenInterfaces],
  );
  const lanAllowedIps = useMemo(
    () => snapshot.lanAllowedIps ?? [],
    [snapshot.lanAllowedIps],
  );
  const lanListenKey = lanListenInterfaces.join(",");
  const lanAllowedKey = lanAllowedIps.join("\n");

  const loadLanAddresses = useCallback(async () => {
    try {
      const list = await api.lanAddresses();
      setLanAddresses(list);
    } catch {
      // Ignore transient interface read errors in background refresh.
    }
  }, []);

  useEffect(() => {
    if (!snapshot.allowLan) return;
    void loadLanAddresses();
  }, [snapshot.allowLan, lanListenKey, snapshot.defaultOutboundInterface, loadLanAddresses]);

  useEffect(() => {
    if (
      !snapshot.allowLan ||
      typeof window === "undefined" ||
      !("__TAURI_INTERNALS__" in window)
    ) {
      return;
    }
    let active = true;
    const stop = listen("vela://network-changed", () => {
      if (active) void loadLanAddresses();
    });
    return () => {
      active = false;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, [snapshot.allowLan, loadLanAddresses]);

  useEffect(() => {
    setLanAllowlistDraft(lanAllowedKey);
    setLanAllowlistError(null);
  }, [lanAllowedKey]);

  const activePort = connected
    ? snapshot.connection.proxyPort ?? snapshot.proxyPort
    : snapshot.proxyPort;
  const localEndpoint = `127.0.0.1:${activePort}`;
  const displayLanEndpoint = snapshot.allowLan
    ? selectedLanEndpoint ?? snapshot.lanEndpoint ?? null
    : null;

  const commitLanPreferences = async (
    nextAllow: boolean,
    nextIfaces: string[],
    nextAllowed: string[],
    onError?: ActionErrorHandler,
  ) => {
    if (!onSetLanPreferences) {
      return onSetAllowLan(nextAllow);
    }
    const ok = await onSetLanPreferences(nextAllow, nextIfaces, nextAllowed, onError);
    if (ok) {
      markPortSaved();
      void loadLanAddresses();
    }
    return ok;
  };

  const lanScopeOptions = useMemo(() => {
    const byName = new Map<
      string,
      { name: string; displayName?: string | null; ips: string[]; isVirtual: boolean; preferred: boolean }
    >();
    for (const addr of lanAddresses) {
      const existing = byName.get(addr.interface);
      if (existing) {
        if (!existing.ips.includes(addr.ip)) existing.ips.push(addr.ip);
        existing.preferred ||= addr.preferred;
      } else {
        byName.set(addr.interface, {
          name: addr.interface,
          displayName: addr.displayName,
          ips: [addr.ip],
          isVirtual: Boolean(addr.isVirtual),
          preferred: addr.preferred,
        });
      }
    }
    return Array.from(byName.values());
  }, [lanAddresses]);

  const offlineSelectedLanIfaces = useMemo(
    () =>
      lanListenInterfaces.filter(
        (name) => !lanScopeOptions.some((item) => item.name === name),
      ),
    [lanListenInterfaces, lanScopeOptions],
  );
  const hasVirtualLanScope = lanScopeOptions.some((item) => item.isVirtual);
  const visibleLanScopeOptions = lanScopeOptions.filter(
    (item) =>
      showVirtualLanScope ||
      !item.isVirtual ||
      lanListenInterfaces.includes(item.name),
  );

  const copyLanEndpoint = async () => {
    if (!displayLanEndpoint) return;
    try {
      await navigator.clipboard.writeText(displayLanEndpoint);
      onToast("局域网代理地址已复制", "success");
    } catch {
      onToast("复制失败", "error");
    }
  };

  const copyLiveEndpoint = async () => {
    try {
      await navigator.clipboard.writeText(liveEndpoint);
      onToast("代理监听地址已复制", "success");
    } catch {
      onToast("复制失败", "error");
    }
  };

  const openCoreDir = async () => {
    try {
      await api.openCoreDir();
      onToast("已打开自定义内核目录，README.txt 中有安装说明", "neutral");
    } catch (error) {
      onToast(humanError(error), "error");
    }
  };

  const openCurrentCoreDir = async () => {
    try {
      await api.openCurrentCoreDir();
      onToast("已打开当前内核所在目录", "neutral");
    } catch (error) {
      onToast(humanError(error), "error");
    }
  };

  const openCoreReleases = async () => {
    try {
      await api.openCoreReleases();
    } catch (error) {
      onToast(humanError(error), "error");
    }
  };

  const liveEndpoint = snapshot.allowLan && displayLanEndpoint
    ? displayLanEndpoint
    : localEndpoint;

  const coreVerShort = core.version?.match(/v?\d+\.\d+\.\d+/)?.[0];
  const coreArchMatch = core.version?.match(/\b(darwin|linux|windows)\s+(arm64|amd64|x86_64|386)\b/i)?.[0];
  const coreVersionSummary = coreVerShort
    ? `Mihomo ${coreVerShort}${coreArchMatch ? ` · ${coreArchMatch}` : ""}`
    : core.version;
  const appVersionLabel = snapshot.version.startsWith("v")
    ? snapshot.version
    : `v${snapshot.version}`;
  const platformLabel =
    snapshot.platform === "macos"
      ? "macOS"
      : snapshot.platform === "windows"
        ? "Windows"
        : snapshot.platform === "linux"
          ? "Linux"
          : snapshot.platform;
  const versionCopyText = coreVerShort
    ? `Vela ${appVersionLabel} (${platformLabel}) · Mihomo ${coreVerShort}`
    : `Vela ${appVersionLabel} (${platformLabel})`;

  const copyVersionInfo = async () => {
    try {
      await navigator.clipboard.writeText(versionCopyText);
      onToast("版本信息已复制", "success");
    } catch {
      onToast("复制失败", "error");
    }
  };

  return (
    <div ref={pageRef} className="page settings-page" data-highlight={highlightedId || undefined}>
      <div className="settings-head-bar">
        <div className="settings-head-left">
          <h1>设置</h1>
          <span className="settings-head-sub">
            <i className={cx("hz-kicker-dot", core.available && "live")} aria-hidden="true" />
            <span>
              {core.available ? (coreVerShort ? `Mihomo ${coreVerShort}` : "Mihomo 就绪") : "内核缺失"} · {snapshot.allowLan ? "局域网共享" : "仅本机"} · 修改自动保存
            </span>
          </span>
        </div>

        <div className="settings-search-box" ref={searchWrapRef}>
          <SearchInput
            value={searchQuery}
            onChange={(val) => {
              setSearchQuery(val);
              setSearchOpen(Boolean(val.trim()));
            }}
            onClear={() => {
              setSearchQuery("");
              setSearchOpen(false);
            }}
            onFocus={() => {
              if (searchQuery.trim()) setSearchOpen(true);
            }}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing || event.keyCode === 229) return;
              if (event.key === "Escape" && !searchQuery) {
                if (searchOpen) {
                  event.preventDefault();
                  event.stopPropagation();
                  setSearchOpen(false);
                }
                return;
              }
              if (event.key === "ArrowDown" && searchResults.length > 0) {
                event.preventDefault();
                setSearchOpen(true);
                setSearchActiveIdx((i) => (i + 1) % searchResults.length);
                return;
              }
              if (event.key === "ArrowUp" && searchResults.length > 0) {
                event.preventDefault();
                setSearchOpen(true);
                setSearchActiveIdx(
                  (i) => (i - 1 + searchResults.length) % searchResults.length,
                );
                return;
              }
              if (event.key === "Enter" && searchResults.length > 0) {
                event.preventDefault();
                const target = searchResults[searchActiveIdx] ?? searchResults[0];
                if (target) jumpToSetting(target);
              }
            }}
            placeholder="搜索设置（TUN、WebDAV、快捷键）…"
            ariaLabel="搜索设置"
            clearLabel="清除设置搜索"
            className="settings-spotlight-search"
          />

          <AnimatePresence>
            {searchOpen && searchQuery.trim() && (
              <motion.div
                key="settings-spotlight-pop"
                ref={searchPopoverRef}
                className="settings-search-popover aura-popover"
                role="region"
                aria-label="设置搜索结果"
                custom={false}
                variants={velaPopoverVariants}
                initial="initial"
                animate="animate"
                exit="exit"
                style={{ transformOrigin: "top right" }}
              >
                {searchResults.length === 0 ? (
                  <div className="settings-nav-empty">
                    <span>未找到「{searchQuery.trim()}」</span>
                    <button
                      type="button"
                      className="text-button"
                      onClick={() => {
                        setSearchQuery("");
                        setSearchOpen(false);
                      }}
                    >
                      清除
                    </button>
                  </div>
                ) : (
                  <ul>
                    {searchResults.map((item, idx) => (
                      <li key={item.id}>
                        <button
                          type="button"
                          data-settings-idx={idx}
                          className={cx(
                            "settings-nav-hit",
                            idx === searchActiveIdx && "is-focused",
                          )}
                          onMouseEnter={() => setSearchActiveIdx(idx)}
                          onClick={() => jumpToSetting(item)}
                        >
                          <div>
                            <strong>{item.title}</strong>
                            <small>{item.category}</small>
                          </div>
                          <ChevronRight size={13} aria-hidden="true" />
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </motion.div>
            )}
          </AnimatePresence>
        </div>
      </div>

      {snapshot.connection.error && !globalErrorShown && (
        <div className="settings-error-banner">
          <TriangleAlert size={17} />
          <div>
            <strong>最近一次连接失败</strong>
            <span>{snapshot.connection.error}</span>
          </div>
        </div>
      )}

      <div className="settings-workbench settings-two-pane">
        <aside className="settings-rail">
          <nav ref={railThumb.ref} className="settings-nav" role="tablist" aria-label="设置分类">
            <i className="slide-thumb settings-rail-pill" {...railThumb.thumbProps} />
            {ALL_NAV_ITEMS.map((item) => {
              const Icon = item.icon;
              const active = activeSection === item.id;
              return (
                <button
                  type="button"
                  role="tab"
                  key={item.id}
                  aria-selected={active}
                  aria-pressed={active}
                  className={cx("settings-nav-btn", active && "active is-active")}
                  data-thumb-active={active ? "true" : undefined}
                  onClick={() => switchSection(item.id)}
                >
                  <Icon size={14.5} aria-hidden="true" />
                  <span>{item.name}</span>
                </button>
              );
            })}
          </nav>

          <div className="settings-rail-foot">
            <small>当前混合监听</small>
            <button
              type="button"
              className="settings-rail-port-btn"
              onClick={() => void copyLiveEndpoint()}
              title={`点击复制代理监听地址：${liveEndpoint}`}
              aria-label={`复制当前监听地址 ${liveEndpoint}`}
            >
              <span>{liveEndpoint}</span>
              <Copy size={13} aria-hidden="true" />
            </button>
          </div>
        </aside>

        <div className="settings-detail-pane">
          <div ref={detailScrollRef} className="settings-detail-scroll">
            <motion.div
              ref={bentoGridRef}
              className="settings-detail-content settings-bento-grid"
              variants={velaSectionVariants}
              initial="initial"
              animate="animate"
            >
              {activeSection === "general" && (
                <section className="setting-section general-appearance-card" data-setting-card="appearance">
                  <div className="settings-card-head">
                    <span className="settings-card-icon" aria-hidden="true">
                      <Sun size={15} />
                    </span>
                    <div>
                      <h3>外观主题</h3>
                      <p>与顶部外观开关实时同步</p>
                    </div>
                  </div>
                  {onSetTheme && (
                    <div className="theme-preview-grid" role="group" aria-label="设置页主题切换">
                      <button
                        type="button"
                        className={cx("theme-preview-card", snapshot.theme === "system" && "active")}
                        aria-pressed={snapshot.theme === "system"}
                        onClick={() => void onSetTheme("system")}
                      >
                        <span className="theme-swatch is-system" aria-hidden="true" />
                        <span className="theme-card-label">
                          <Monitor size={12.5} aria-hidden="true" />
                          <span>跟随系统</span>
                        </span>
                        <span className="theme-card-sub">随系统切换浅色与深色</span>
                      </button>
                      <button
                        type="button"
                        className={cx("theme-preview-card", snapshot.theme === "light" && "active")}
                        aria-pressed={snapshot.theme === "light"}
                        onClick={() => void onSetTheme("light")}
                      >
                        <span className="theme-swatch is-light" aria-hidden="true" />
                        <span className="theme-card-label">
                          <Sun size={12.5} aria-hidden="true" />
                          <span>浅色</span>
                        </span>
                        <span className="theme-card-sub">适合明亮环境</span>
                      </button>
                      <button
                        type="button"
                        className={cx("theme-preview-card", snapshot.theme === "dark" && "active")}
                        aria-pressed={snapshot.theme === "dark"}
                        onClick={() => void onSetTheme("dark")}
                      >
                        <span className="theme-swatch is-dark" aria-hidden="true" />
                        <span className="theme-card-label">
                          <Moon size={12.5} aria-hidden="true" />
                          <span>深色</span>
                        </span>
                        <span className="theme-card-sub">适合夜间与低光环境</span>
                      </button>
                    </div>
                  )}
                </section>
              )}

              <section className="setting-section launch-strip" hidden={activeSection !== "general"} data-setting-card="launch">
                <div className="settings-card-head">
                  <span className="settings-card-icon" aria-hidden="true">
                    <Power size={15} />
                  </span>
                  <div>
                    <h3>启动与托盘</h3>
                    <p>关闭窗口最小化到托盘。</p>
                  </div>
                </div>
                <div className="settings-item-row">
                  <div>
                    <span>登录时自动启动</span>
                    <small>开机登录后后台运行 Vela。</small>
                  </div>
                  <Switch
                    checked={launchSettings?.autostartEnabled ?? false}
                    onChange={setAutostart}
                    disabled={!launchSettings || launchBusy === "autostart"}
                    label="登录时自动启动"
                  />
                </div>
                <div className="settings-item-row">
                  <div>
                    <span>静默启动</span>
                    <small>自启时不弹出主窗口。</small>
                  </div>
                  <Switch
                    checked={launchSettings?.silentStart ?? true}
                    onChange={setSilentStart}
                    disabled={!launchSettings || launchBusy === "silent"}
                    label="静默启动"
                  />
                </div>
                <div className="settings-item-row">
                  <div>
                    <span>启动后自动连接</span>
                    <small>打开 Vela 后自动连接上次所选出口；若尚无可用节点则静默跳过。</small>
                  </div>
                  <Switch
                    checked={launchSettings?.autoConnect ?? snapshot.autoConnect ?? false}
                    onChange={setAutoConnect}
                    disabled={launchBusy === "autoconnect"}
                    label="启动后自动连接"
                  />
                </div>
                <div className="settings-item-row">
                  <div>
                    <span>退出应用</span>
                    <small>停止内核并恢复系统网络设置。</small>
                  </div>
                  <button
                    className="button ghost small launch-quit"
                    type="button"
                    onClick={() => setConfirmQuit(true)}
                  >
                    <LogOut size={14} aria-hidden="true" />
                    退出应用
                  </button>
                </div>
              </section>

              {activeSection === "general" && <ShortcutSettings platform={snapshot.platform} />}

              {activeSection === "general" && (
                <section className="setting-section about-settings" data-setting-card="about">
                  <div className="settings-card-head">
                    <span className="settings-card-icon" aria-hidden="true">
                      <Info size={15} />
                    </span>
                    <div>
                      <h3>关于 Vela</h3>
                      <p>客户端版本与本机运行环境信息。</p>
                    </div>
                  </div>
                  <div className="settings-item-row">
                    <div>
                      <span>当前版本</span>
                      <small className="about-meta-line">
                        <code className="about-version-tag">Vela {appVersionLabel}</code>
                        <span>
                          {platformLabel}
                          {coreVerShort ? ` · Mihomo ${coreVerShort}` : ""}
                        </span>
                      </small>
                    </div>
                    <button
                      type="button"
                      className="button ghost small"
                      onClick={() => void copyVersionInfo()}
                      aria-label={`复制版本信息 Vela ${appVersionLabel}`}
                    >
                      <Copy size={13.5} aria-hidden="true" />
                      复制版本
                    </button>
                  </div>
                  {snapshot.dataDir && (
                    <div className="settings-item-row">
                      <div>
                        <span>数据目录</span>
                        <small className="mono about-data-dir" title={snapshot.dataDir}>
                          {snapshot.dataDir}
                        </small>
                      </div>
                      <button
                        type="button"
                        className="button ghost small"
                        onClick={() => void copyDataDir()}
                        aria-label="复制数据目录路径"
                      >
                        <Copy size={13.5} aria-hidden="true" />
                        复制路径
                      </button>
                    </div>
                  )}
                </section>
              )}

              <section className="setting-section lan-card" hidden={activeSection !== "proxy"} data-setting-card="lan-port">
                <div className="settings-card-head">
                  <span className="settings-card-icon" aria-hidden="true">
                    <Network size={15} />
                  </span>
                  <div>
                    <h3>代理监听与行为</h3>
                    <p>混合端口、局域网共享与切线策略。</p>
                  </div>
                  <div className="settings-head-right">
                    <button
                      type="button"
                      className="settings-endpoint-chip clickable"
                      onClick={() => void copyLiveEndpoint()}
                      title={`点击复制代理监听地址：${liveEndpoint}`}
                      aria-label={`复制代理监听地址 ${liveEndpoint}`}
                    >
                      <span>{liveEndpoint}</span>
                      <Copy size={11} aria-hidden="true" />
                    </button>
                    <SavedIndicator saved={portSaved} />
                  </div>
                </div>
                <div className="proxy-port-setting">
                  <div className="proxy-port-copy">
                    <span>混合代理端口</span>
                    <small id="proxy-port-note">
                      HTTP / SOCKS5 共用（默认 7890）；{connected ? `当前监听 ${snapshot.connection.proxyPort}，重连生效。` : "按 Enter 生效。"}
                    </small>
                    {connected && snapshot.connection.proxyPort !== snapshot.proxyPort && (
                      <p className="form-note">已保存端口 {snapshot.proxyPort}，重新连接后生效。</p>
                    )}
                    {portError && <p className="form-error" role="alert">{portError}</p>}
                  </div>
                  <div className="proxy-port-controls">
                    <input
                      type="number"
                      min="1"
                      max="65535"
                      step="1"
                      aria-label="混合代理端口"
                      aria-invalid={Boolean(portError)}
                      aria-describedby="proxy-port-note"
                      value={portDraft}
                      onChange={(event) => { setPortDraft(event.target.value); setPortError(null); }}
                      onBlur={(event) => {
                        if (skipPortBlurRef.current) {
                          skipPortBlurRef.current = false;
                          return;
                        }
                        void saveProxyPort(event.currentTarget.value);
                      }}
                      onKeyDown={(event) => {
                        if (event.nativeEvent.isComposing) return;
                        if (event.key === "Enter") {
                          event.preventDefault();
                          skipPortBlurRef.current = true;
                          void saveProxyPort(event.currentTarget.value);
                          event.currentTarget.blur();
                        } else if (event.key === "Escape") {
                          event.preventDefault();
                          skipPortBlurRef.current = true;
                          setPortDraft(String(snapshot.proxyPort));
                          setPortError(null);
                          event.currentTarget.blur();
                        }
                      }}
                      disabled={controlsDisabled}
                    />
                  </div>
                </div>

                <div className="settings-item-row">
                  <div>
                    <span>局域网共享</span>
                    <small>
                      允许同一网络内的手机或电脑使用此代理；当前地址：
                      {snapshot.allowLan
                        ? ` ${displayLanEndpoint || (lanListenInterfaces.length > 0 ? "已选监听网卡均未在线" : "未获取局域网地址")}`
                        : " 127.0.0.1（仅本机）"}
                    </small>
                  </div>
                  <div className="settings-inline-actions">
                    {snapshot.allowLan && displayLanEndpoint && (
                      <button
                        className="icon-button small"
                        type="button"
                        onClick={copyLanEndpoint}
                        aria-label="复制局域网代理地址"
                        title="复制局域网代理地址"
                      >
                        <Copy size={13} />
                      </button>
                    )}
                    <Switch
                      checked={snapshot.allowLan}
                      onChange={(value) => {
                        return onSetAllowLan(value).then((ok) => {
                          if (ok) markPortSaved();
                        });
                      }}
                      disabled={controlsDisabled}
                      label="局域网共享"
                    />
                  </div>
                </div>
                {snapshot.allowLan && (
                  <>
                    <div className="lan-scope-panel">
                      <div className="lan-scope-head">
                        <span>监听范围</span>
                        <GlidingGroup
                          activeKey={lanListenInterfaces.length > 0 ? "scoped" : "all"}
                          className="segmented compact-mode"
                          role="group"
                          ariaLabel="局域网监听范围"
                        >
                          <button
                            type="button"
                            className={cx(lanListenInterfaces.length === 0 && "active")}
                            aria-pressed={lanListenInterfaces.length === 0}
                            disabled={controlsDisabled}
                            onClick={() => {
                              if (lanListenInterfaces.length === 0) return;
                              void commitLanPreferences(true, [], lanAllowedIps);
                            }}
                          >
                            所有网卡
                          </button>
                          <button
                            type="button"
                            className={cx(lanListenInterfaces.length > 0 && "active")}
                            aria-pressed={lanListenInterfaces.length > 0}
                            disabled={controlsDisabled}
                            onClick={() => {
                              if (lanListenInterfaces.length > 0) return;
                              const preferred =
                                lanScopeOptions.find((item) => !item.isVirtual && item.preferred) ??
                                lanScopeOptions.find((item) => !item.isVirtual) ??
                                lanScopeOptions[0];
                              if (!preferred) {
                                onToast("未检测到可指定的在线网卡", "neutral");
                                return;
                              }
                              void commitLanPreferences(true, [preferred.name], lanAllowedIps);
                            }}
                          >
                            指定网卡
                          </button>
                        </GlidingGroup>
                        {lanListenInterfaces.length > 0 && hasVirtualLanScope && (
                          <button
                            type="button"
                            className="text-button small"
                            onClick={() => setShowVirtualLanScope((v) => !v)}
                          >
                            {showVirtualLanScope ? "隐藏虚拟网卡" : "显示虚拟网卡"}
                          </button>
                        )}
                      </div>

                      {lanListenInterfaces.length > 0 && (
                        <>
                          <div className="lan-nic-selector" role="group" aria-label="选择要监听的网卡">
                            {visibleLanScopeOptions.map((item) => {
                              const checked = lanListenInterfaces.includes(item.name);
                              const onlyOne = checked && lanListenInterfaces.length === 1;
                              return (
                                <button
                                  key={item.name}
                                  type="button"
                                  className={cx("lan-nic-chip", checked && "active")}
                                  aria-pressed={checked}
                                  disabled={controlsDisabled}
                                  onClick={() => {
                                    if (onlyOne) {
                                      onToast("指定网卡模式下至少保留 1 块网卡；如需监听全部请切换为「所有网卡」", "neutral");
                                      return;
                                    }
                                    const next = checked
                                      ? lanListenInterfaces.filter((n) => n !== item.name)
                                      : [...lanListenInterfaces, item.name];
                                    void commitLanPreferences(true, next, lanAllowedIps);
                                  }}
                                >
                                  <span>{item.displayName ? `${item.name} · ${item.displayName}` : item.name}</span>
                                  {item.ips[0] && <code>{item.ips[0]}</code>}
                                  {item.isVirtual && <em className="virtual-tag">虚拟</em>}
                                  {item.preferred && <em>推荐</em>}
                                </button>
                              );
                            })}
                            {offlineSelectedLanIfaces.map((name) => (
                              <button
                                key={`offline-${name}`}
                                type="button"
                                className="lan-nic-chip offline active"
                                disabled={controlsDisabled}
                                title="点击移除离线网卡"
                                onClick={() => {
                                  if (lanListenInterfaces.length === 1) {
                                    void commitLanPreferences(true, [], lanAllowedIps);
                                    return;
                                  }
                                  const next = lanListenInterfaces.filter((n) => n !== name);
                                  void commitLanPreferences(true, next, lanAllowedIps);
                                }}
                              >
                                <span>{name}</span>
                                <em>未在线 · 移除</em>
                              </button>
                            ))}
                          </div>
                          <p className="lan-guide-note">
                            本机回环 <code>127.0.0.1</code> 始终保持监听，仅对上方所选网卡开放局域网端口。
                          </p>
                        </>
                      )}

                      <div className="lan-allowlist-row">
                        <button
                          type="button"
                          className="text-button small"
                          aria-expanded={showLanAllowlist}
                          onClick={() => setShowLanAllowlist((v) => !v)}
                        >
                          {showLanAllowlist ? "收起来源网段限制" : `限制允许接入的来源网段（可选${lanAllowedIps.length > 0 ? ` · 已设 ${lanAllowedIps.length} 条` : ""}）`}
                        </button>
                        {showLanAllowlist && (
                          <div className="lan-allowlist-editor">
                            <textarea
                              aria-label="允许接入的来源网段"
                              rows={2}
                              value={lanAllowlistDraft}
                              disabled={controlsDisabled}
                              placeholder="例如：192.168.1.0/24, 10.0.0.5（留空不限制）"
                              onChange={(e) => {
                                setLanAllowlistDraft(e.target.value);
                                setLanAllowlistError(null);
                              }}
                            />
                            <div className="lan-allowlist-actions">
                              <small className="lan-guide-note">
                                留空允许监听网卡所在局域网的任意设备；本机回环 <code>127.0.0.0/8</code> 与 <code>::1/128</code> 始终放行。
                              </small>
                              <button
                                type="button"
                                className="button subtle tiny"
                                disabled={controlsDisabled}
                                onClick={() => {
                                  const entries = lanAllowlistDraft
                                    .split(/[\s,;，；]+/)
                                    .map((item) => item.trim())
                                    .filter(Boolean);
                                  setLanAllowlistError(null);
                                  void commitLanPreferences(
                                    true,
                                    lanListenInterfaces,
                                    entries,
                                    (message) => setLanAllowlistError(message),
                                  );
                                }}
                              >
                                保存网段限制
                              </button>
                            </div>
                            {lanAllowlistError && (
                              <small className="field-error">{lanAllowlistError}</small>
                            )}
                          </div>
                        )}
                      </div>
                    </div>

                    <div className="lan-warning">
                      <TriangleAlert size={14} />
                      {lanAllowedIps.length > 0
                        ? "已限制仅允许指定网段接入，但仍无密码认证，请仅在可信网络开启。"
                        : "同一局域网内的设备无需密码即可使用此代理，仅在可信网络开启。"}
                    </div>
                    <LanOnboardingCard
                      port={activePort}
                      fallbackEndpoint={snapshot.lanEndpoint}
                      listenInterfaces={lanListenInterfaces}
                      refreshKey={`${lanListenKey}|${snapshot.defaultOutboundInterface || ""}`}
                      onSelectEndpoint={setSelectedLanEndpoint}
                      onToast={onToast}
                    />
                  </>
                )}

                <div className="settings-item-row route-switch-setting">
                  <div>
                    <span>切换出口时结束受影响的连接</span>
                    <small>关闭则保留已有连接。</small>
                  </div>
                  <Switch
                    checked={snapshot.closeConnectionsOnSwitch}
                    disabled={controlsDisabled}
                    label="切换出口时结束受影响的连接"
                    onChange={(enabled) => {
                      return onAction("close-on-switch", () =>
                        api.setCloseOnSwitch(enabled),
                      ).then((ok) => {
                        if (ok) markPortSaved();
                      });
                    }}
                  />
                </div>
              </section>

              <RoutingStrategySettings
                hidden={activeSection !== "proxy"}
                preferences={snapshot.routingStrategy}
                busy={controlsDisabled}
                connected={connected}
                onAction={onAction}
              />

              <section className="setting-section network-card" hidden={activeSection !== "proxy"} data-setting-card="network-basic">
                <div className="settings-card-head">
                  <span className="settings-card-icon" aria-hidden="true">
                    <Globe2 size={15} />
                  </span>
                  <div>
                    <h3>协议与出站网卡</h3>
                    <p>修改后热更新。智能 DNS 已移至「内网与 DNS」统一管理。</p>
                  </div>
                  <SavedIndicator saved={networkSaved} />
                </div>
                <div className="network-switches">
                  <div className="inline-field">
                    <div>
                      <span>启用 IPv6</span>
                      <small>
                        默认关闭，防止 IPv6 流量绕过代理。只有节点和本地网络都支持时再开启。
                      </small>
                    </div>
                    <Switch
                      checked={snapshot.ipv6Enabled}
                      onChange={(enabled) => {
                        return onSetIpv6Enabled(enabled).then((ok) => {
                          if (ok) markNetworkSaved();
                        });
                      }}
                      disabled={controlsDisabled}
                      label="启用 IPv6"
                    />
                  </div>
                  <div className="inline-field">
                    <div>
                      <span>默认出站网卡</span>
                      <small>
                        {connected && snapshot.connectionMode === "tun"
                          ? "当前处于 TUN 连接状态，请先断开连接后再更改默认出站网卡。"
                          : "代理节点和默认直连流量使用的本机网卡；留空则自动跟随系统默认路由。"}
                      </small>
                    </div>
                    <InterfacePicker
                      allowAuto
                      deferManualCommit
                      ariaLabel="默认出站网卡"
                      osDefaultInterface={snapshot.osOutboundInterface}
                      value={snapshot.defaultOutboundInterface || ""}
                      disabled={
                        controlsDisabled ||
                        !onSetDefaultOutboundInterface ||
                        (connected && snapshot.connectionMode === "tun")
                      }
                      onChange={(next) => {
                        if (!onSetDefaultOutboundInterface) return;
                        void onSetDefaultOutboundInterface(next.trim() || null).then(
                          (ok) => {
                            if (ok) markNetworkSaved();
                          },
                        );
                      }}
                    />
                  </div>
                </div>
              </section>

              <section className="setting-section" hidden={activeSection !== "proxy"} data-setting-card="tun-helper">
                <div className="settings-card-head">
                  <span className="settings-card-icon" aria-hidden="true">
                    <ShieldCheck size={15} />
                  </span>
                  <div>
                    <h3>TUN 连接支持</h3>
                    <p>让不遵循系统代理的软件也能连接。首次使用 TUN 时会自动请求系统授权。</p>
                  </div>
                  <div className="settings-head-right">
                    <span className={cx("status-badge", helperReady && !helperOutdated ? "ready" : "idle")}>
                      {helperOutdated ? "可更新" : helperReady ? "已安装" : "未安装"}
                    </span>
                    <button
                      className="button subtle tiny"
                      type="button"
                      disabled={busy === "helper-check" || busy === "helper"}
                      onClick={onCheckHelper}
                      title="检查助手状态"
                      aria-label="检查助手状态"
                    >
                      {busy === "helper-check" ? <Spinner size={13} /> : <RefreshCw size={13} />}
                      检查状态
                    </button>
                    <button
                      className="button subtle tiny"
                      type="button"
                      disabled={resourceBusy || connected}
                      onClick={onInstallHelper}
                    >
                      {busy === "helper" ? <Spinner /> : <ShieldCheck size={14} />}
                      {helperOutdated ? "更新助手" : helperReady ? "重新安装" : "安装助手"}
                    </button>
                    {helperReady && (
                      <button
                        className="text-button danger-text"
                        type="button"
                        disabled={resourceBusy || connected}
                        onClick={() => setConfirmUninstall(true)}
                      >
                        卸载助手
                      </button>
                    )}
                  </div>
                </div>
                <div className="settings-rows">
                  <div>
                    <span>助手状态</span>
                    <strong>
                      {helperReady
                        ? helperOutdated
                          ? `v${snapshot.connection.helperVersion || "—"} · 连接 TUN 时自动更新`
                          : `v${snapshot.connection.helperVersion || "—"} 运行正常`
                        : "首次连接时安装"}
                    </strong>
                  </div>
                </div>
              </section>

              <TunSettings
                hidden={activeSection !== "proxy"}
                preferences={snapshot.tun}
                busy={controlsDisabled}
                connected={connected && snapshot.connectionMode === "tun"}
                onAction={onAction}
              />

              <section className="setting-section terminal-settings" hidden={activeSection !== "proxy"} data-setting-card="terminal">
                <div className="settings-card-head">
                  <span className="settings-card-icon" aria-hidden="true">
                    <Terminal size={15} />
                  </span>
                  <div>
                    <h3>终端代理命令</h3>
                    <p>复制当前终端会话的临时代理环境变量。</p>
                  </div>
                </div>
                <TerminalProxySettings
                  endpoint={snapshot.allowLan ? (displayLanEndpoint ?? localEndpoint) : localEndpoint}
                  port={activePort}
                  shared={snapshot.allowLan && Boolean(displayLanEndpoint)}
                  platform={snapshot.platform}
                  visible={activeSection === "proxy"}
                  onToast={onToast}
                />
              </section>

              <SystemProxyBypassSettings
                hidden={activeSection !== "dns"}
                preferences={snapshot.systemProxyBypass}
                busy={controlsDisabled}
                activeSystemProxy={connected && snapshot.connectionMode === "systemProxy"}
                onAction={onAction}
              />

              <DnsSettings
                section="service"
                hidden={activeSection !== "dns"}
                preferences={snapshot.dns}
                enhanced={snapshot.dnsEnhanced}
                busy={controlsDisabled || Boolean(busy?.startsWith("dns-"))}
                tunConnected={connected && snapshot.connectionMode === "tun"}
                directNodes={snapshot.nodes.filter(
                  (node) => node.available && isDirectNode(node),
                )}
                onAction={onAction}
                onSetEnhanced={onSetDnsEnhanced}
              />

              <details
                className="settings-fold dns-advanced-panel"
                hidden={activeSection !== "dns"}
                data-setting-card="dns-advanced"
              >
                <summary>
                  <span>
                    <strong>高级 DNS 规则</strong>
                    <small>
                      指定网站解析、设备网址映射、解析例外与虚拟地址段 · 日常无需修改
                    </small>
                  </span>
                  <ChevronDown size={15} aria-hidden="true" />
                </summary>
                <div className="dns-advanced-body">
                  {(["policies", "hosts", "exceptions"] as const).map((kind) => (
                    <DnsSettings
                      key={kind}
                      section={kind}
                      preferences={snapshot.dns}
                      enhanced={snapshot.dnsEnhanced}
                      busy={controlsDisabled || Boolean(busy?.startsWith("dns-"))}
                      tunConnected={connected && snapshot.connectionMode === "tun"}
                      directNodes={snapshot.nodes.filter(
                        (node) => node.available && isDirectNode(node),
                      )}
                      onAction={onAction}
                    />
                  ))}
                </div>
              </details>

              {activeSection === "core" && (
                <>
                  <section className="setting-section" data-setting-card="core">
                    <div className="settings-card-head">
                      <span className="settings-card-icon" aria-hidden="true">
                        <Cpu size={15} />
                      </span>
                      <div>
                        <h3>连接组件</h3>
                        <p>优先使用自定义内核；更新与替换均无需重新安装应用。</p>
                      </div>
                      <span className={cx("status-badge", core.available ? "ready" : "error")}>
                        {core.available ? (core.updateAvailable ? "可更新" : "就绪") : "缺失"}
                      </span>
                    </div>
                    <div className="settings-rows">
                      <div>
                        <span>当前版本</span>
                        <strong className="truncate" title={core.version || undefined}>
                          {core.version ? coreVersionSummary : "未检测到可运行内核"}
                        </strong>
                      </div>
                      <div>
                        <span>内核来源</span>
                        <strong>{!core.available ? "未检测到" : core.source === "user" ? "自定义目录" : "随应用内置"}</strong>
                      </div>
                      <div>
                        <span>最新版本</span>
                        <strong>
                          {core.latestVersion || "尚未检查"}
                          {core.checkedAt ? ` · ${formatRelative(core.checkedAt)}` : ""}
                        </strong>
                      </div>
                    </div>
                    <div className="core-actions">
                      <button
                        className="button subtle tiny"
                        type="button"
                        disabled={busy === "core-check" || coreUpdating}
                        onClick={onCheckCoreUpdate}
                      >
                        {busy === "core-check" ? <Spinner size={14} /> : <RefreshCw size={14} />}
                        检查更新
                      </button>
                      <button
                        className="button subtle tiny"
                        type="button"
                        disabled={resourceBusy || connected || coreUpdating}
                        onClick={onInstallCoreUpdate}
                        title={connected ? "请先断开连接再更新内核" : "下载并替换当前内核"}
                      >
                        {coreUpdating ? <Spinner size={14} /> : <Download size={14} />}
                        {coreUpdating ? "正在准备更新…" : core.updateAvailable ? "下载更新" : "下载最新"}
                      </button>
                      <button
                        className="button subtle tiny"
                        type="button"
                        onClick={openCoreDir}
                      >
                        <FolderOpen size={14} />
                        打开自定义内核目录
                      </button>
                      <button
                        className="button subtle tiny"
                        type="button"
                        disabled={!core.available || !core.path}
                        title={core.path || "未检测到可用内核"}
                        onClick={openCurrentCoreDir}
                      >
                        <FolderOpen size={14} />
                        打开当前内核位置
                      </button>
                    </div>
                    {coreUpdating && (
                      <p className="settings-explanation" role="status">
                        正在下载并检查内核，可以继续使用 Vela；仅在未连接且没有检测任务时替换。
                      </p>
                    )}
                    <p className="settings-explanation">
                      内置内核位于应用安装目录。自定义目录首次使用时只有 README.txt；下载更新或手动安装后才会写入内核文件。
                    </p>
                    <div className="core-preferences-list">
                      <div className="settings-item-row">
                        <div>
                          <span>自动检查内核</span>
                          <small>启动后和每 6 小时最多检查一次，不下载。</small>
                        </div>
                        <Switch
                          checked={core.autoCheck}
                          onChange={(enabled) =>
                            onSetCoreUpdatePreferences(enabled, enabled ? core.autoUpdate : false)
                          }
                          disabled={controlsDisabled}
                          label="自动检查内核更新"
                        />
                      </div>
                      <div className="settings-item-row">
                        <div>
                          <span>自动安装更新</span>
                          <small>只在未连接时替换；TUN 内核会在下次连接时同步。</small>
                        </div>
                        <Switch
                          checked={core.autoUpdate}
                          onChange={(enabled) => onSetCoreUpdatePreferences(true, enabled)}
                          disabled={controlsDisabled}
                          label="自动安装内核更新"
                        />
                      </div>
                    </div>
                    <div className="core-manual-note">
                      <div>
                        <strong>手动替换</strong>
                        <span>
                          文件名必须是 <code>{core.binaryName}</code>
                          ，只放内核本体。README.txt 已写清下载、解压与放置方式。
                        </span>
                      </div>
                      <button className="text-button" type="button" onClick={openCoreReleases}>
                        下载页
                      </button>
                    </div>
                    <div className={cx("core-path-line", (core.lastError || !core.available) && "error")}>
                      <span title={core.lastError || core.path || undefined}>
                        {core.lastError || core.path || "未找到内核，放入内核文件后点击重新检测"}
                      </span>
                      <button
                        className="text-button"
                        type="button"
                        disabled={controlsDisabled || coreUpdating}
                        onClick={onRecheckCore}
                      >
                        {busy === "core-recheck" ? "检测中…" : "重新检测"}
                      </button>
                    </div>
                  </section>

                  <MaintenanceSettings preferences={snapshot.maintenance} busy={controlsDisabled} onAction={onAction} />
                </>
              )}

              {activeSection === "resources" && (
                <>
                  <RuleResourceSettings
                    onResourceRules={onResourceRules}
                    revision={snapshot.catalogueRevision}
                    busy={resourceBusy}
                    onAction={onAction}
                  />
                  <GeoSettings busy={resourceBusy} onAction={onAction} onToast={onToast} />
                </>
              )}

              {activeSection === "data" && (
                <>
                  <DataSettings
                    platform={snapshot.platform}
                    busy={controlsDisabled}
                    connected={connected}
                    onAction={onAction}
                    onToast={onToast}
                    onRestored={() => setLaunchRevision((revision) => revision + 1)}
                  />
                  <section className="setting-section local-data-settings" data-setting-card="local-data">
                    <div className="settings-card-head">
                      <span className="settings-card-icon" aria-hidden="true">
                        <HardDrive size={15} />
                      </span>
                      <div>
                        <h3>本地数据</h3>
                        <p>配置使用 JSON；备份和云同步由你主动启用。</p>
                      </div>
                    </div>
                    <div className="local-data-body">
                      <div className="data-path-box">
                        <FileText size={16} />
                        <code title={snapshot.dataDir}>{snapshot.dataDir}</code>
                        <button
                          className="icon-button small"
                          type="button"
                          onClick={copyDataDir}
                          aria-label="复制路径"
                        >
                          <Copy size={14} />
                        </button>
                      </div>
                    </div>
                  </section>
                </>
              )}

              {activeSection === "diagnostics" && (
                <>
                  <NetworkDiagnosticsCard
                    session={snapshot.connection.startedAt}
                    defaultOutboundInterface={snapshot.defaultOutboundInterface}
                    connectionMode={snapshot.connectionMode}
                    canCleanupProxy={!(connected && snapshot.connectionMode === "systemProxy") && !controlsDisabled}
                    onCleanupProxy={() => onAction("cleanup-stale-proxy", () => api.cleanupStaleSystemProxy())}
                  />
                  <DiagnosticsLogs
                    connected={connected}
                    onLoadLogs={onLoadLogs}
                    onToast={onToast}
                  />
                </>
              )}
            </motion.div>
          </div>
        </div>
      </div>

      {confirmUninstall && (
        <ConfirmDialog
          title="卸载 TUN 特权助手？"
          description="助手和内置内核会从系统目录移除。下次连接时需要重新授权安装。"
          confirmLabel="卸载助手"
          danger
          busy={busy === "helper"}
          onClose={() => setConfirmUninstall(false)}
          onConfirm={async () => {
            const ok = await onUninstallHelper();
            if (ok) setConfirmUninstall(false);
          }}
        />
      )}

      {confirmQuit && (
        <ConfirmDialog
          title="退出 Vela？"
          description="应用会停止代理、恢复系统网络设置，并退出系统托盘。"
          confirmLabel="退出应用"
          danger
          onClose={() => setConfirmQuit(false)}
          onConfirm={async () => {
            try {
              await api.quitApp();
            } catch (error) {
              onToast(humanError(error), "error");
              setConfirmQuit(false);
            }
          }}
        />
      )}
    </div>
  );
}

function humanError(error: unknown) {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
}
