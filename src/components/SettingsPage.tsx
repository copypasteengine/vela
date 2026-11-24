import ShortcutSettings from "./ShortcutSettings";
import DiagnosticsLogs from "./DiagnosticsLogs";
import BrandMark from "./BrandMark";
import { interactionState } from "../experience";
import { usePageState } from "../usePageState";
import DataSettings from "./DataSettings";
import RuleResourceSettings from "./RuleResourceSettings";
import GeoSettings from "./GeoSettings";
import DnsSettings from "./DnsSettings";
import TunSettings from "./TunSettings";
import TerminalProxySettings from "./TerminalProxySettings";
import MaintenanceSettings from "./MaintenanceSettings";
import PageHeader from "./PageHeader";
import NetworkDiagnosticsCard from "./NetworkDiagnosticsCard";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  Check,
  ChevronRight,
  Copy,
  Cpu,
  Download,
  FileText,
  FolderOpen,
  Globe2,
  HardDrive,
  LogOut,
  Monitor,
  Moon,
  Network,
  Palette,
  RefreshCw,
  Rocket,
  Search,
  ShieldCheck,
  ShieldOff,
  SlidersHorizontal,
  Sun,
  Terminal,
  TriangleAlert,
  Wifi,
  X,
} from "lucide-react";
import { api } from "../api";
import type { ActionResult, LaunchSettings, Snapshot, ThemePreference } from "../types";
import {
  cx,
  formatRelative,
} from "../utils";
import { ConfirmDialog, Spinner, Switch } from "./ui";

type SettingsSection = "general" | "network" | "data" | "diagnostics";
type NetworkGroupKey = "connection" | "devices" | "resources";

interface SettingSearchItem {
  id: string;
  title: string;
  subtitle: string;
  breadcrumb: string;
  section: SettingsSection;
  networkGroup?: NetworkGroupKey;
  selector: string;
  keywords: string;
}

const SETTINGS_INDEX: SettingSearchItem[] = [
  {
    id: "appearance",
    title: "外观与窗口快捷键",
    subtitle: "浅色 / 深色 / 跟随系统主题切换与窗口快捷键参考",
    breadcrumb: "通用",
    section: "general",
    selector: '[data-setting-card="appearance"]',
    keywords: "外观 主题 浅色 深色 跟随系统 theme light dark kbd 快捷键",
  },
  {
    id: "launch",
    title: "启动与托盘",
    subtitle: "开机自动启动、静默隐藏主窗口、彻底退出应用",
    breadcrumb: "通用",
    section: "general",
    selector: '[data-setting-card="launch"]',
    keywords: "开机 自启 启动 静默 托盘 退出 autostart silent quit",
  },
  {
    id: "shortcuts",
    title: "全局快捷键",
    subtitle: "配置系统级显示主窗口、连接切换与路由轮换热键",
    breadcrumb: "通用",
    section: "general",
    selector: ".shortcut-settings",
    keywords: "全局 快捷键 热键 组合键 shortcut",
  },
  {
    id: "tun-helper",
    title: "TUN 连接支持",
    subtitle: "安装或升级 TUN 特权助手，支持接管非系统代理应用",
    breadcrumb: "网络与资源 › 连接与访问",
    section: "network",
    networkGroup: "connection",
    selector: '[data-setting-card="tun-helper"]',
    keywords: "tun 助手 特权 虚拟网卡 安装 卸载 权限 helper",
  },
  {
    id: "network-basic",
    title: "网络连接（智能 DNS / IPv6）",
    subtitle: "一键热更新加密智能 DNS 与 IPv6 开关",
    breadcrumb: "网络与资源 › 连接与访问",
    section: "network",
    networkGroup: "connection",
    selector: '[data-setting-card="network-basic"]',
    keywords: "dns 智能解析 ipv6 热更新 网络连接",
  },
  {
    id: "tun-compat",
    title: "连接兼容性（MTU / 内网排除）",
    subtitle: "排障网页卡住、VPN 共存与内网设备直连白名单",
    breadcrumb: "网络与资源 › 连接与访问",
    section: "network",
    networkGroup: "connection",
    selector: ".tun-settings",
    keywords: "tun mtu 兼容性 内网 排除 vpn 共存 nas",
  },
  {
    id: "lan-port",
    title: "局域网共享与代理端口",
    subtitle: "开启 LAN 代理分享、配置混合监听端口 7890 与切线断连",
    breadcrumb: "网络与资源 › 连接与访问",
    section: "network",
    networkGroup: "connection",
    selector: '[data-setting-card="lan-port"]',
    keywords: "局域网 lan 共享 端口 port 7890 socks http 切换线路",
  },
  {
    id: "dns-service",
    title: "网站解析服务（DoH / 备用 DNS）",
    subtitle: "配置自定义加密查询服务器、Bootstrap IP 与本地测验",
    breadcrumb: "网络与资源 › 网站与设备",
    section: "network",
    networkGroup: "devices",
    selector: ".dns-service",
    keywords: "dns doh 加密 查询 服务器 备用 dns测试",
  },
  {
    id: "dns-policies",
    title: "指定网站解析",
    subtitle: "为特定域名指定跟随系统 DNS 或私有内网解析器",
    breadcrumb: "网络与资源 › 网站与设备",
    section: "network",
    networkGroup: "devices",
    selector: ".dns-policies",
    keywords: "指定网站 域名 dns 分流 公司 内网 解析",
  },
  {
    id: "dns-hosts",
    title: "设备网址映射（Hosts）",
    subtitle: "为局域网 IP 指定自定义域名前缀（如 nas.home）",
    breadcrumb: "网络与资源 › 网站与设备",
    section: "network",
    networkGroup: "devices",
    selector: ".dns-hosts",
    keywords: "hosts 设备网址 本地域名 映射",
  },
  {
    id: "dns-exceptions",
    title: "解析兼容性例外",
    subtitle: "Fake-IP 过滤清单：让特殊应用或游戏获取真实地址",
    breadcrumb: "网络与资源 › 网站与设备",
    section: "network",
    networkGroup: "devices",
    selector: ".dns-exceptions",
    keywords: "fakeip 过滤 例外 游戏 解析兼容性",
  },
  {
    id: "terminal",
    title: "终端代理命令",
    subtitle: "一键复制 zsh / bash / fish / PowerShell / CMD / WSL2 环境变量命令",
    breadcrumb: "网络与资源 › 网站与设备",
    section: "network",
    networkGroup: "devices",
    selector: '[data-setting-card="terminal"]',
    keywords: "终端 命令行 terminal zsh bash fish powershell cmd wsl wsl2 export http_proxy all_proxy",
  },
  {
    id: "maintenance",
    title: "订阅与出口自动更新",
    subtitle: "设置订阅自动刷新间隔与定时复核节点真实出口频率",
    breadcrumb: "网络与资源 › 更新与资源",
    section: "network",
    networkGroup: "resources",
    selector: ".maintenance-settings",
    keywords: "自动更新 刷新 订阅 定时复核 出口 maintenance",
  },
  {
    id: "core",
    title: "连接组件（Mihomo 内核）",
    subtitle: "检查下载内核更新、打开自定义内核目录与手动替换指引",
    breadcrumb: "网络与资源 › 更新与资源",
    section: "network",
    networkGroup: "resources",
    selector: '[data-setting-card="core"]',
    keywords: "内核 mihomo core 版本 更新 目录 替换",
  },
  {
    id: "rule-resources",
    title: "规则资源（Rule-Set）",
    subtitle: "查看、编辑、刷新与清理订阅或手动导入的网站/IP 清单",
    breadcrumb: "网络与资源 › 更新与资源",
    section: "network",
    networkGroup: "resources",
    selector: ".rule-resource-settings",
    keywords: "规则集 规则资源 ruleset mrs yaml 缓存 清理",
  },
  {
    id: "geo",
    title: "IP 归属地资料（GeoIP）",
    subtitle: "下载、导入本地 GeoIP 数据库或切换按需启用与代理通道",
    breadcrumb: "网络与资源 › 更新与资源",
    section: "network",
    networkGroup: "resources",
    selector: ".geo-settings",
    keywords: "geoip mmdb 数据库 归属地 国家",
  },
  {
    id: "backup",
    title: "备份恢复与加密快照",
    subtitle: "导出/导入 .velabackup 配置归档与自动快照",
    breadcrumb: "数据与同步",
    section: "data",
    selector: ".data-settings",
    keywords: "备份 导出 导入 快照 恢复 backup velabackup",
  },
  {
    id: "sync",
    title: "多设备云同步（WebDAV / iCloud）",
    subtitle: "加密版本历史管理、WebDAV 服务与 iCloud Drive 同步",
    breadcrumb: "数据与同步",
    section: "data",
    selector: ".sync-settings",
    keywords: "云同步 webdav icloud 历史 密钥 冲突 sync",
  },
  {
    id: "local-data",
    title: "本地数据目录",
    subtitle: "查看与复制配置文件目录位置及当前资产计数",
    breadcrumb: "数据与同步",
    section: "data",
    selector: '[data-setting-card="local-data"]',
    keywords: "数据目录 路径 json 配置 目录 dataDir",
  },
  {
    id: "diagnostics",
    title: "代理冲突检查与诊断日志",
    subtitle: "排查其他 VPN 冲突、检索助手与内核实时运行日志",
    breadcrumb: "诊断",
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
  onSetDnsEnhanced,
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
}: {
  onResourceRules: (id: string) => void;
  snapshot: Snapshot;
  busy: string | null;
  onInstallHelper: () => Promise<boolean>;
  onUninstallHelper: () => Promise<boolean>;
  onLoadLogs: () => Promise<string[] | null>;
  onCheckHelper: () => Promise<boolean>;
  onSetAllowLan: (allow: boolean) => Promise<boolean>;
  onSetDnsEnhanced: (enabled: boolean) => Promise<boolean>;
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
}) {
  const [section, setSection] = usePageState<SettingsSection>("settings.section", "general");
  const [networkGroups, setNetworkGroups] = useState<Record<NetworkGroupKey, boolean>>({
    connection: true,
    devices: false,
    resources: false,
  });
  const [searchQuery, setSearchQuery] = useState("");
  const [highlightedId, setHighlightedId] = useState<string | null>(null);
  const highlightTimer = useRef<number | null>(null);
  const pageRef = useRef<HTMLDivElement>(null);
  const [portDraft, setPortDraft] = useState(String(snapshot.proxyPort));
  const [portError, setPortError] = useState<string | null>(null);
  const [confirmUninstall, setConfirmUninstall] = useState(false);
  const [confirmQuit, setConfirmQuit] = useState(false);
  const [launchSettings, setLaunchSettings] = useState<LaunchSettings | null>(
    null,
  );
  const [launchRevision, setLaunchRevision] = useState(0);
  const [launchBusy, setLaunchBusy] = useState<"autostart" | "silent" | null>(
    null,
  );
  const helperReady = snapshot.connection.helperInstalled;
  const helperOutdated = snapshot.connection.helperOutdated;
  const connected = snapshot.connection.connected;
  const { routingBusy: controlsDisabled, resourceBusy } = interactionState(snapshot, busy);
  const core = snapshot.core;
  const modKey = snapshot.platform.startsWith("macos") ? "⌘" : "Ctrl+";

  useEffect(() => () => {
    if (highlightTimer.current) window.clearTimeout(highlightTimer.current);
  }, []);

  const searchResults = useMemo(() => {
    const tokens = searchQuery.trim().toLowerCase().split(/\s+/).filter(Boolean);
    if (!tokens.length) return [];
    return SETTINGS_INDEX.filter((item) => {
      const haystack = `${item.title} ${item.subtitle} ${item.breadcrumb} ${item.keywords}`.toLowerCase();
      return tokens.every((token) => haystack.includes(token));
    });
  }, [searchQuery]);

  const jumpToSetting = (item: SettingSearchItem) => {
    setSearchQuery("");
    setSection(item.section);
    if (item.section === "network" && item.networkGroup) {
      const group = item.networkGroup;
      setNetworkGroups((current) => ({ ...current, [group]: true }));
    }
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        const root = pageRef.current;
        if (!root) return;
        const target = root.querySelector<HTMLElement>(item.selector);
        if (!target) return;
        if (item.id === "terminal") {
          const details = target.querySelector<HTMLDetailsElement>("details.terminal-proxy");
          if (details) details.open = true;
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

  useEffect(() => { setPortDraft(String(snapshot.proxyPort)); }, [snapshot.proxyPort]);
  const saveProxyPort = async () => {
    const port = Number(portDraft);
    if (!/^\d+$/.test(portDraft) || !Number.isInteger(port) || port < 1 || port > 65535) {
      setPortError("端口需为 1–65535 的整数");
      return;
    }
    setPortError(null);
    await onAction("proxy-port", async () => {
      try { return await api.setProxyPort(port); }
      catch (error) { setPortError(humanError(error)); throw error; }
    });
  };

  useEffect(() => {
    let active = true;
    setLaunchSettings(null);
    void api
      .launchSettings()
      .then((settings) => {
        if (active) setLaunchSettings(settings);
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
      setLaunchSettings(settings);
      onToast(
        enabled ? "已设置为登录时自动启动" : "已关闭登录时自动启动",
        "success",
      );
    } catch (error) {
      onToast(humanError(error), "error");
    } finally {
      setLaunchBusy(null);
    }
  };

  const setSilentStart = async (enabled: boolean) => {
    setLaunchBusy("silent");
    try {
      const settings = await api.setSilentStart(enabled);
      setLaunchSettings(settings);
      onToast(
        enabled ? "自动启动时将隐藏主窗口" : "自动启动时将显示主窗口",
        "success",
      );
    } catch (error) {
      onToast(humanError(error), "error");
    } finally {
      setLaunchBusy(null);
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

  const copyLanEndpoint = async () => {
    if (!snapshot.lanEndpoint) return;
    try {
      await navigator.clipboard.writeText(snapshot.lanEndpoint);
      onToast("局域网代理地址已复制", "success");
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

  const toggleGroup = (key: NetworkGroupKey) => {
    setNetworkGroups((current) => ({ ...current, [key]: !current[key] }));
  };

  return (
    <div ref={pageRef} className="page settings-page" data-highlight={highlightedId || undefined}>
      <PageHeader title="设置" description="按功能分区与关键词直达全部连接、解析、同步与诊断设置。">
        <button
          className="button subtle small"
          type="button"
          disabled={busy !== null}
          onClick={onCheckHelper}
          title="检查助手状态"
          aria-label="检查助手状态"
        >
          {busy === "helper-check" ? <Spinner size={14} /> : <RefreshCw size={14} />}
          检查状态
        </button>
      </PageHeader>

      {snapshot.connection.error && (
        <div className="settings-error-banner">
          <TriangleAlert size={17} />
          <div>
            <strong>最近一次连接失败</strong>
            <span>{snapshot.connection.error}</span>
          </div>
        </div>
      )}

      <div className="settings-tabs-bar">
        <div className="settings-tabs segmented" role="group" aria-label="设置分类">
          {[
            { id: "general" as const, name: "通用", icon: SlidersHorizontal },
            { id: "network" as const, name: "网络与资源", icon: Network },
            { id: "data" as const, name: "数据与同步", icon: HardDrive },
            { id: "diagnostics" as const, name: "诊断", icon: Activity },
          ].map((item) => {
            const Icon = item.icon;
            return (
              <button
                type="button"
                key={item.id}
                aria-pressed={section === item.id}
                className={cx(section === item.id && "active")}
                onClick={(event) => {
                  setSection(item.id);
                  setSearchQuery("");
                  event.currentTarget.closest<HTMLElement>(".page-scroll")?.scrollTo({ top: 0 });
                }}
              >
                <Icon size={13.5} aria-hidden="true" />
                {item.name}
              </button>
            );
          })}
        </div>

        <label className="settings-search">
          <Search size={14} aria-hidden="true" />
          <input
            type="search"
            value={searchQuery}
            onChange={(event) => setSearchQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                setSearchQuery("");
              } else if (event.key === "Enter" && searchResults.length > 0) {
                event.preventDefault();
                jumpToSetting(searchResults[0]);
              }
            }}
            placeholder="搜索设置：端口、DNS、TUN、内核、终端…"
            aria-label="搜索设置"
          />
          {searchQuery && (
            <button
              type="button"
              onClick={() => setSearchQuery("")}
              aria-label="清除设置搜索"
            >
              <X size={13} />
            </button>
          )}
        </label>
      </div>

      {searchQuery.trim() && (
        <section className="settings-search-results" aria-label="设置搜索结果">
          {searchResults.length === 0 ? (
            <div className="settings-search-empty">
              <span>没有找到与「{searchQuery.trim()}」匹配的设置项。</span>
              <button type="button" className="text-button" onClick={() => setSearchQuery("")}>
                清除关键词
              </button>
            </div>
          ) : (
            <ul>
              {searchResults.map((item) => (
                <li key={item.id}>
                  <button
                    type="button"
                    className="settings-search-hit"
                    onClick={() => jumpToSetting(item)}
                  >
                    <div>
                      <strong>{item.title}</strong>
                      <small>{item.subtitle}</small>
                    </div>
                    <span>
                      <em>{item.breadcrumb}</em>
                      <ChevronRight size={14} aria-hidden="true" />
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>
      )}

      {section === "general" && (
        <section className="setting-section general-appearance-card" data-setting-card="appearance">
          <div className="settings-card-head">
            <span className="settings-icon ready">
              <Palette size={19} aria-hidden="true" />
            </span>
            <div>
              <h2>外观与窗口导航</h2>
              <p>选择界面配色模式；所有页面支持全键盘快速切换。</p>
            </div>
            {onSetTheme && (
              <div className="segmented" role="group" aria-label="设置页主题切换">
                <button
                  type="button"
                  className={cx(snapshot.theme === "system" && "active")}
                  aria-pressed={snapshot.theme === "system"}
                  disabled={busy !== null}
                  onClick={() => void onSetTheme("system")}
                >
                  <Monitor size={12.5} aria-hidden="true" />
                  跟随系统
                </button>
                <button
                  type="button"
                  className={cx(snapshot.theme === "light" && "active")}
                  aria-pressed={snapshot.theme === "light"}
                  disabled={busy !== null}
                  onClick={() => void onSetTheme("light")}
                >
                  <Sun size={12.5} aria-hidden="true" />
                  浅色
                </button>
                <button
                  type="button"
                  className={cx(snapshot.theme === "dark" && "active")}
                  aria-pressed={snapshot.theme === "dark"}
                  disabled={busy !== null}
                  onClick={() => void onSetTheme("dark")}
                >
                  <Moon size={12.5} aria-hidden="true" />
                  深色
                </button>
              </div>
            )}
          </div>
          <div className="inline-kbd-bar" aria-label="窗口内快捷导航">
            <span><kbd>{modKey}1–6</kbd> 切换主页面</span>
            <span><kbd>{modKey}K</kbd> 展开 / 收起地区地图</span>
            <span><kbd>Esc</kbd> 关闭抽屉或弹窗</span>
          </div>
        </section>
      )}

      <section className="launch-strip" hidden={section !== "general"} data-setting-card="launch">
        <div className="launch-strip-copy">
          <span className="settings-icon ready">
            <Rocket size={19} />
          </span>
          <div>
            <h2>启动与托盘</h2>
            <p>关闭主窗口只会隐藏；需要彻底退出时使用系统托盘或右侧按钮。</p>
          </div>
        </div>
        <div className="launch-options">
          <div className="launch-option">
            <div>
              <span>登录时自动启动</span>
              <small>登录系统后自动在后台运行 Vela。</small>
            </div>
            <Switch
              checked={launchSettings?.autostartEnabled ?? false}
              onChange={setAutostart}
              disabled={!launchSettings || launchBusy !== null}
              label="登录时自动启动"
            />
          </div>
          <div className="launch-option">
            <div>
              <span>静默启动</span>
              <small>由登录项启动时不弹出主窗口，只显示系统托盘图标。</small>
            </div>
            <Switch
              checked={launchSettings?.silentStart ?? true}
              onChange={setSilentStart}
              disabled={!launchSettings || launchBusy !== null}
              label="静默启动"
            />
          </div>
        </div>
        <button
          className="button ghost launch-quit"
          type="button"
          onClick={() => setConfirmQuit(true)}
        >
          <LogOut size={15} />
          退出应用
        </button>
      </section>

      {section === "general" && <ShortcutSettings platform={snapshot.platform} />}

      {section === "network" && (
        <div className="settings-pillar-grid" aria-label="网络与资源功能分区">
          <button
            type="button"
            className={cx("settings-pillar-card", networkGroups.connection && "open")}
            aria-expanded={networkGroups.connection}
            aria-controls="settings-group-connection"
            onClick={() => toggleGroup("connection")}
          >
            <div className="pillar-card-top">
              <span className="pillar-card-icon"><Network size={16} aria-hidden="true" /></span>
              <strong>连接与访问</strong>
              <span className="pillar-card-state">{networkGroups.connection ? "已展开" : "已折叠"}</span>
            </div>
            <p>TUN 助手、代理端口、局域网共享与兼容性排障。</p>
            <small className="pillar-card-summary">
              {snapshot.connectionMode === "tun" ? "TUN 网卡" : "系统代理"} · 端口 {snapshot.proxyPort}
              {snapshot.allowLan ? " · LAN 已开启" : ""}
            </small>
          </button>

          <button
            type="button"
            className={cx("settings-pillar-card", networkGroups.devices && "open")}
            aria-label="智能 DNS · 4 项"
            aria-expanded={networkGroups.devices}
            aria-controls="settings-group-devices"
            onClick={() => toggleGroup("devices")}
          >
            <div className="pillar-card-top">
              <span className="pillar-card-icon"><Globe2 size={16} aria-hidden="true" /></span>
              <strong>网站与设备</strong>
              <span className="pillar-card-state">{networkGroups.devices ? "已展开" : "已折叠"}</span>
            </div>
            <p>DoH 解析服务、特定网站分流解析、Hosts 与终端命令。</p>
            <small className="pillar-card-summary">
              {snapshot.dnsEnhanced ? "智能 DNS 开启" : "跟随系统 DNS"} · 4 项解析 + 终端
            </small>
          </button>

          <button
            type="button"
            className={cx("settings-pillar-card", networkGroups.resources && "open")}
            aria-expanded={networkGroups.resources}
            aria-controls="settings-group-resources"
            onClick={() => toggleGroup("resources")}
          >
            <div className="pillar-card-top">
              <span className="pillar-card-icon"><Cpu size={16} aria-hidden="true" /></span>
              <strong>更新与资源</strong>
              <span className="pillar-card-state">{networkGroups.resources ? "已展开" : "已折叠"}</span>
            </div>
            <p>Mihomo 内核管理、定时更新策略、规则集与 GeoIP 数据库。</p>
            <small className="pillar-card-summary">
              {snapshot.coreAvailable ? "内核就绪" : "内核缺失"} ·{" "}
              {snapshot.maintenance.subscriptionsEnabled ? `每 ${snapshot.maintenance.subscriptionHours}h 刷新` : "手动刷新"}
            </small>
          </button>
        </div>
      )}

      <div className="settings-board">
        {section === "data" && <DataSettings platform={snapshot.platform} busy={controlsDisabled} connected={connected} onAction={onAction} onToast={onToast} onRestored={() => setLaunchRevision(revision => revision + 1)} />}

        <div id="settings-group-connection" className="settings-group-content" hidden={section !== "network" || !networkGroups.connection}>
          {section === "network" && networkGroups.connection && (
            <div className="settings-section-divider">
              <span>连接与访问 · 4 项</span>
              <button type="button" className="text-button" onClick={() => toggleGroup("connection")}>
                收起
              </button>
            </div>
          )}
          <section className="setting-section" hidden={section !== "network"} data-setting-card="tun-helper">
            <div className="settings-card-head">
              <span
                className={cx(
                  "settings-icon",
                  helperReady && !helperOutdated && "ready",
                )}
              >
                {helperReady ? (
                  <ShieldCheck size={19} />
                ) : (
                  <ShieldOff size={19} />
                )}
              </span>
              <div>
                <h2>TUN 连接支持</h2>
                <p>让不遵循系统代理的软件也能连接。首次使用 TUN 时会自动请求系统授权，通常无需手动安装。</p>
              </div>
              <span
                className={cx(
                  "status-badge",
                  helperReady && !helperOutdated ? "ready" : "idle",
                )}
              >
                {helperOutdated ? "可更新" : helperReady ? "已安装" : "未安装"}
              </span>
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
              <div>
                <span>接管方式</span>
                <strong>
                  {snapshot.connectionMode === "tun"
                    ? "TUN 虚拟网卡"
                    : "系统代理"}
                </strong>
              </div>
              <div>
                <span>当前状态</span>
                <strong>
                  {connected
                    ? snapshot.connectionMode === "tun"
                      ? "TUN 已接管系统流量"
                      : "系统代理已生效"
                    : "未连接"}
                </strong>
              </div>
              <div>
                <span>授权方式</span>
                <strong>系统管理员授权，助手更新时再次确认</strong>
              </div>
            </div>
            <div className="settings-actions">
              <button
                className="button subtle"
                type="button"
                disabled={resourceBusy || connected}
                onClick={onInstallHelper}
              >
                {busy === "helper" ? <Spinner /> : <ShieldCheck size={15} />}
                {helperOutdated
                  ? "更新 TUN 助手"
                  : helperReady
                    ? "重新安装助手"
                    : "安装 TUN 助手"}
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
          </section>

          <section className="setting-section network-card" hidden={section !== "network"} data-setting-card="network-basic">
            <div className="settings-card-head">
              <span
                className={cx("settings-icon", snapshot.dnsEnhanced && "ready")}
              >
                <Globe2 size={19} />
              </span>
              <div>
                <h2>网络连接</h2>
                <p>默认即可使用。遇到网站打不开、内网访问或 VPN 共存问题时，再调整下方选项。</p>
              </div>
            </div>
            <div className="network-switches">
              <div className="inline-field">
                <div>
                  <span>智能 DNS 解析</span>
                  <small>
                    开启后使用加密
                    DNS，代理域名尽量交给远端解析；关闭后完全跟随系统 DNS。
                  </small>
                </div>
                <Switch
                  checked={snapshot.dnsEnhanced}
                  onChange={onSetDnsEnhanced}
                  disabled={controlsDisabled}
                  label="智能 DNS 解析"
                />
              </div>
              <div className="inline-field">
                <div>
                  <span>启用 IPv6</span>
                  <small>
                    默认关闭，防止 IPv6
                    流量绕过代理。只有节点和本地网络都支持时再开启。
                  </small>
                </div>
                <Switch
                  checked={snapshot.ipv6Enabled}
                  onChange={onSetIpv6Enabled}
                  disabled={controlsDisabled}
                  label="启用 IPv6"
                />
              </div>
            </div>
            <div className="network-note">
              <RefreshCw size={13} />
              DNS、IPv6 和局域网共享都会直接热更新当前连接，无需手动断开。
            </div>
          </section>

          <TunSettings hidden={section !== "network"} preferences={snapshot.tun} busy={controlsDisabled} connected={connected && snapshot.connectionMode === "tun"} onAction={onAction} />

          <section className="setting-section lan-card" hidden={section !== "network"} data-setting-card="lan-port">
            <div className="settings-card-head">
              <span className={cx("settings-icon", snapshot.allowLan && "ready")}>
                <Wifi size={19} />
              </span>
              <div>
                <h2>局域网共享</h2>
                <p>
                  允许同一网络内的手机或电脑把这台设备当作 HTTP / SOCKS 代理。
                </p>
              </div>
              <Switch
                checked={snapshot.allowLan}
                onChange={(value) => void onSetAllowLan(value)}
                disabled={controlsDisabled}
                label="局域网共享"
              />
            </div>
            <div className="settings-rows">
              <div>
                <span>当前策略</span>
                <strong>{snapshot.allowLan ? "允许局域网连接" : "仅本机"}</strong>
              </div>
              <div>
                <span>代理地址</span>
                <strong className="lan-address">
                  {snapshot.allowLan
                    ? snapshot.lanEndpoint || "未获取局域网地址"
                    : "127.0.0.1（本机）"}
                  {snapshot.allowLan && snapshot.lanEndpoint && (
                    <button
                      className="icon-button small"
                      type="button"
                      onClick={copyLanEndpoint}
                      aria-label="复制局域网代理地址"
                    >
                      <Copy size={13} />
                    </button>
                  )}
                </strong>
              </div>
              <div>
                <span>协议</span>
                <strong>HTTP / HTTPS CONNECT / SOCKS5</strong>
              </div>
            </div>
            <div className="proxy-port-setting">
              <label className="field"><span>混合代理端口</span><input type="number" min="1" max="65535" step="1" aria-label="混合代理端口" aria-invalid={Boolean(portError)} aria-describedby="proxy-port-note" value={portDraft} onChange={(event) => { setPortDraft(event.target.value); setPortError(null); }} disabled={controlsDisabled} /></label>
              <button type="button" className="button subtle" disabled={controlsDisabled || portDraft === String(snapshot.proxyPort)} onClick={() => void saveProxyPort()}>保存端口</button>
            </div>
            <p className="settings-explanation" id="proxy-port-note">三种协议共用此端口，默认 7890；被占用时会提示，不自动改用其他端口。{connected ? `当前监听 ${snapshot.connection.proxyPort}，修改后重新连接生效。` : "下次连接使用已保存端口。"}</p>
            {connected && snapshot.connection.proxyPort !== snapshot.proxyPort && <p className="form-note">已保存端口 {snapshot.proxyPort}，重新连接后生效。</p>}
            {portError && <p className="form-error" role="alert">{portError}</p>}
            <div className="field full inline-field route-switch-setting"><div><span>切换线路时结束受影响连接</span><small>切换默认地区或固定节点时生效。下载和通话可能中断；关闭则保留已有会话。</small></div><Switch checked={snapshot.closeConnectionsOnSwitch} disabled={controlsDisabled} label="切换线路时结束受影响连接" onChange={enabled => void onAction("close-on-switch", () => api.setCloseOnSwitch(enabled))} /></div>
            {snapshot.allowLan && (
              <div className="lan-warning">
                <TriangleAlert size={14} />
                同一局域网内的设备无需密码即可使用此代理，仅在可信网络开启。
              </div>
            )}
          </section>
        </div>

        <div id="settings-group-devices" className="settings-group-content" hidden={section !== "network" || !networkGroups.devices}>
          {section === "network" && networkGroups.devices && (
            <div className="settings-section-divider">
              <span><span>网站与设备</span> <small>· 5 项</small></span>
              <button type="button" className="text-button" onClick={() => toggleGroup("devices")}>
                收起
              </button>
            </div>
          )}
          {(["service", "policies", "hosts", "exceptions"] as const).map(kind => <DnsSettings key={kind} section={kind} hidden={section !== "network"} preferences={snapshot.dns} enhanced={snapshot.dnsEnhanced} busy={controlsDisabled} onAction={onAction} />)}
          <section className="setting-section terminal-settings" hidden={section !== "network"} data-setting-card="terminal">
            <div className="settings-card-head">
              <span className="settings-icon">
                <Terminal size={19} aria-hidden="true" />
              </span>
              <div>
                <h2>终端代理命令</h2>
                <p>生成并复制常用 Shell 的临时代理环境变量，仅作用于当前终端会话。</p>
              </div>
            </div>
            <TerminalProxySettings
              endpoint={snapshot.allowLan ? snapshot.lanEndpoint ?? null : `127.0.0.1:${connected ? snapshot.connection.proxyPort ?? snapshot.proxyPort : snapshot.proxyPort}`}
              port={connected ? snapshot.connection.proxyPort ?? snapshot.proxyPort : snapshot.proxyPort}
              shared={snapshot.allowLan}
              onToast={onToast}
            />
          </section>
        </div>

        <div id="settings-group-resources" className="settings-group-content" hidden={section !== "network" || !networkGroups.resources}>
          {section === "network" && networkGroups.resources && (
            <div className="settings-section-divider">
              <span>更新、内核与规则资料 · 4 项</span>
              <button type="button" className="text-button" onClick={() => toggleGroup("resources")}>
                收起
              </button>
            </div>
          )}
          {section === "network" && <>
            <MaintenanceSettings preferences={snapshot.maintenance} busy={busy !== null} onAction={onAction} />
            <RuleResourceSettings onResourceRules={onResourceRules} revision={snapshot.catalogueRevision} busy={resourceBusy} onAction={onAction} />
            <GeoSettings busy={resourceBusy} onAction={onAction} onToast={onToast} />
          </>}
          <section className="setting-section" hidden={section !== "network"} data-setting-card="core">
            <div className="settings-card-head">
              <span className="settings-icon ready">
                <Cpu size={19} />
              </span>
              <div>
                <h2>连接组件</h2>
                <p>优先使用你的自定义内核；更新和替换都不需要重新安装应用。</p>
              </div>
              <span
                className={cx("status-badge", core.available ? "ready" : "error")}
              >
                {core.available
                  ? core.updateAvailable
                    ? "可更新"
                    : "就绪"
                  : "缺失"}
              </span>
            </div>
            <div className="settings-rows">
              <div>
                <span>当前版本</span>
                <strong className="truncate">
                  {core.version || "未检测到可运行内核"}
                </strong>
              </div>
              <div>
                <span>内核来源</span>
                <strong>
                  {!core.available ? "未检测到" : core.source === "user" ? "自定义目录" : "随应用内置"}
                </strong>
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
                disabled={busy !== null || coreUpdating}
                onClick={onCheckCoreUpdate}
              >
                {busy === "core-check" ? (
                  <Spinner size={14} />
                ) : (
                  <RefreshCw size={14} />
                )}
                检查更新
              </button>
              <button
                className="button subtle tiny"
                type="button"
                disabled={resourceBusy || connected || coreUpdating}
                onClick={onInstallCoreUpdate}
                title={
                  connected ? "请先断开连接再更新内核" : "下载并替换当前内核"
                }
              >
                {coreUpdating ? (
                  <Spinner size={14} />
                ) : (
                  <Download size={14} />
                )}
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
            {coreUpdating && <p className="settings-explanation" role="status">正在下载并检查内核，可以继续使用 Vela；仅在未连接且没有检测任务时替换。</p>}
            <p className="settings-explanation">
              内置内核位于应用安装目录。自定义目录首次使用时只有 README.txt；下载更新或手动安装后才会写入内核文件。
            </p>
            <div className="core-preferences">
              <div className="inline-field compact-inline">
                <div>
                  <span>自动检查内核</span>
                  <small>启动后和每 6 小时最多检查一次，不下载。</small>
                </div>
                <Switch
                  checked={core.autoCheck}
                  onChange={(enabled) =>
                    onSetCoreUpdatePreferences(
                      enabled,
                      enabled ? core.autoUpdate : false,
                    )
                  }
                  disabled={busy !== null}
                  label="自动检查内核更新"
                />
              </div>
              <div className="inline-field compact-inline">
                <div>
                  <span>自动安装更新</span>
                  <small>只在未连接时替换；TUN 内核会在下次连接时同步。</small>
                </div>
                <Switch
                  checked={core.autoUpdate}
                  onChange={(enabled) =>
                    onSetCoreUpdatePreferences(true, enabled)
                  }
                  disabled={busy !== null}
                  label="自动安装内核更新"
                />
              </div>
            </div>
            <div className="core-manual-note">
              <FolderOpen size={15} />
              <div>
                <strong>手动替换</strong>
                <span>
                  文件名必须是 <code>{core.binaryName}</code>
                  ，只放内核本体。README.txt 已写清下载、解压与放置方式。
                </span>
              </div>
              <button
                className="text-button"
                type="button"
                onClick={openCoreReleases}
              >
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
        </div>

        <section className="setting-section local-data-settings" hidden={section !== "data"} data-setting-card="local-data">
          <div className="settings-card-head">
            <span className="settings-icon">
              <HardDrive size={19} />
            </span>
            <div>
              <h2>本地数据</h2>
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
            <div className="settings-rows">
              <div>
                <span>订阅源</span>
                <strong>{snapshot.subscriptions.length} 个</strong>
              </div>
              <div>
                <span>节点总数</span>
                <strong>{snapshot.nodes.length} 个</strong>
              </div>
            </div>
          </div>
        </section>

        {section === "diagnostics" && <NetworkDiagnosticsCard session={snapshot.connection.startedAt} />}

        {section === "diagnostics" && (
          <DiagnosticsLogs
            connected={connected}
            onLoadLogs={onLoadLogs}
            onToast={onToast}
          />
        )}
      </div>

      <div className="about-line">
        <span className="brand-mini">
          <BrandMark className="title-brand" />
          Vela
        </span>
        <span>v{snapshot.version}</span>
        <span className="dot-separator" />
        <span>
          <Check size={12} />
          本地优先
        </span>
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
