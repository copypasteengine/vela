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
import { useEffect, useState } from "react";
import {
  Check,
  ChevronDown,
  Copy,
  Cpu,
  Download,
  FileText,
  FolderOpen,
  Globe2,
  HardDrive,
  LogOut,
  RefreshCw,
  Rocket,
  ShieldCheck,
  ShieldOff,
  TriangleAlert,
  Wifi,
} from "lucide-react";
import { api } from "../api";
import type { ActionResult, LaunchSettings, Snapshot } from "../types";
import {
  cx,
  formatRelative,
} from "../utils";
import { ConfirmDialog, Spinner, Switch } from "./ui";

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
  const [section, setSection] = usePageState("settings.section", "general");
  const [networkGroups, setNetworkGroups] = usePageState("settings.networkGroups", {
    connection: true,
    devices: false,
    resources: false,
  });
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

  return (
    <div className="page settings-page">
      <PageHeader title="设置" description="配置接管、内核与应用偏好。">
        <button
          className="icon-button"
          type="button"
          disabled={busy !== null}
          onClick={onCheckHelper}
          title="检查助手状态"
          aria-label="检查助手状态"
        >
          {busy === "helper-check" ? <Spinner /> : <RefreshCw size={16} />}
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
        <div className="settings-tabs segmented" role="group" aria-label="设置分类">{[{ id: "general", name: "通用" }, { id: "network", name: "网络与资源" }, { id: "data", name: "数据与同步" }, { id: "diagnostics", name: "诊断" }].map((item) => <button type="button" key={item.id} aria-pressed={section === item.id} className={cx(section === item.id && "active")} onClick={(event) => { setSection(item.id); event.currentTarget.closest<HTMLElement>(".page-scroll")?.scrollTo({ top: 0 }); }}>{item.name}</button>)}</div>
      </div>
      {section === "general" && <ShortcutSettings platform={snapshot.platform} />}
      <section className="launch-strip" hidden={section !== "general"}>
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

      <div className="settings-board">
        {section === "data" && <DataSettings platform={snapshot.platform} busy={controlsDisabled} connected={connected} onAction={onAction} onToast={onToast} onRestored={() => setLaunchRevision(revision => revision + 1)} />}
        {section === "network" && <SettingsGroupHeading
          title="连接与访问"
          description="连接支持、基础网络和 TUN 兼容性。"
          summary={`${snapshot.connectionMode === "tun" ? "TUN" : "系统代理"}${snapshot.allowLan ? " · 局域网共享" : ""}`}
          open={networkGroups.connection}
          controls="settings-group-connection"
          onToggle={() => setNetworkGroups((current) => ({ ...current, connection: !current.connection }))}
        />}
        <div id="settings-group-connection" className="settings-group-content" hidden={section !== "network" || !networkGroups.connection}>
        <section className="setting-section" hidden={section !== "network"}>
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

        <section className="setting-section network-card" hidden={section !== "network"}>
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

        <section className="setting-section lan-card" hidden={section !== "network"}>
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

        {section === "network" && <SettingsGroupHeading
          title="网站与设备"
          description="每项单独保存，只需配置用得到的部分。"
          summary={`${snapshot.dnsEnhanced ? "智能 DNS" : "系统 DNS"} · 4 项`}
          open={networkGroups.devices}
          controls="settings-group-devices"
          onToggle={() => setNetworkGroups((current) => ({ ...current, devices: !current.devices }))}
        />}
        <div id="settings-group-devices" className="settings-group-content" hidden={section !== "network" || !networkGroups.devices}>
        {(["service", "policies", "hosts", "exceptions"] as const).map(kind => <DnsSettings key={kind} section={kind} hidden={section !== "network"} preferences={snapshot.dns} enhanced={snapshot.dnsEnhanced} busy={controlsDisabled} onAction={onAction} />)}
        <section className="setting-section terminal-settings" hidden={section !== "network"}>
          <TerminalProxySettings
            endpoint={snapshot.allowLan ? snapshot.lanEndpoint ?? null : `127.0.0.1:${connected ? snapshot.connection.proxyPort ?? snapshot.proxyPort : snapshot.proxyPort}`}
            shared={snapshot.allowLan}
            onToast={onToast}
          />
        </section>
        </div>
        {section === "network" && <SettingsGroupHeading
          title="更新与资源"
          description="订阅更新、规则资料与连接组件。"
          summary={`${snapshot.maintenance.subscriptionsEnabled ? "自动刷新" : "手动刷新"} · ${snapshot.coreAvailable ? "内核就绪" : "内核缺失"}`}
          open={networkGroups.resources}
          controls="settings-group-resources"
          onToggle={() => setNetworkGroups((current) => ({ ...current, resources: !current.resources }))}
        />}
        <div id="settings-group-resources" className="settings-group-content" hidden={section !== "network" || !networkGroups.resources}>
        {section === "network" && <>
          <MaintenanceSettings preferences={snapshot.maintenance} busy={busy !== null} onAction={onAction} />
          <RuleResourceSettings onResourceRules={onResourceRules} revision={snapshot.catalogueRevision} busy={resourceBusy} onAction={onAction} />
          <GeoSettings busy={resourceBusy} onAction={onAction} onToast={onToast} />
        </>}
        <section className="setting-section" hidden={section !== "network"}>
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



        <section className="setting-section" hidden={section !== "data"}>
          <div className="settings-card-head">
            <span className="settings-icon">
              <HardDrive size={19} />
            </span>
            <div>
              <h2>本地数据</h2>
              <p>配置使用 JSON；备份和云同步由你主动启用。</p>
            </div>
          </div>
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

function SettingsGroupHeading({
  title,
  description,
  summary,
  open,
  controls,
  onToggle,
}: {
  title: string;
  description: string;
  summary: string;
  open: boolean;
  controls: string;
  onToggle: () => void;
}) {
  return (
    <div className="settings-group-heading">
      <div>
        <h2>{title}</h2>
        <p>{description}</p>
      </div>
      <button
        className="settings-group-toggle"
        type="button"
        aria-expanded={open}
        aria-controls={controls}
        onClick={onToggle}
      >
        <span>{summary}</span>
        <ChevronDown className="settings-group-chevron" size={15} aria-hidden="true" />
      </button>
    </div>
  );
}

function humanError(error: unknown) {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
}
