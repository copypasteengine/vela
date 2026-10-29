import { useEffect, useState } from "react";
import {
  Check,
  Clipboard,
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
  RefreshCw,
  Rocket,
  ShieldCheck,
  ShieldOff,
  Sun,
  TriangleAlert,
  Wifi,
} from "lucide-react";
import { api } from "../api";
import type { LaunchSettings, Snapshot, ThemePreference } from "../types";
import {
  countryMark,
  countryName,
  cx,
  formatRelative,
  selectedRegion,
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
  onSetTheme,
  onCheckCoreUpdate,
  onInstallCoreUpdate,
  onRecheckCore,
  onSetCoreUpdatePreferences,
  onToast,
}: {
  snapshot: Snapshot;
  busy: string | null;
  onInstallHelper: () => Promise<boolean>;
  onUninstallHelper: () => Promise<boolean>;
  onLoadLogs: () => Promise<string[] | null>;
  onCheckHelper: () => Promise<boolean>;
  onSetAllowLan: (allow: boolean) => Promise<boolean>;
  onSetDnsEnhanced: (enabled: boolean) => Promise<boolean>;
  onSetIpv6Enabled: (enabled: boolean) => Promise<boolean>;
  onSetTheme: (theme: ThemePreference) => Promise<boolean>;
  onCheckCoreUpdate: () => Promise<boolean>;
  onInstallCoreUpdate: () => Promise<boolean>;
  onRecheckCore: () => Promise<boolean>;
  onSetCoreUpdatePreferences: (
    autoCheck: boolean,
    autoUpdate: boolean,
  ) => Promise<boolean>;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [logs, setLogs] = useState<string[] | null>(null);
  const [loadingLogs, setLoadingLogs] = useState(false);
  const [confirmUninstall, setConfirmUninstall] = useState(false);
  const [confirmLan, setConfirmLan] = useState(false);
  const [confirmQuit, setConfirmQuit] = useState(false);
  const [launchSettings, setLaunchSettings] = useState<LaunchSettings | null>(null);
  const [launchBusy, setLaunchBusy] = useState<"autostart" | "silent" | null>(null);
  const region = selectedRegion(snapshot);
  const helperReady = snapshot.connection.helperInstalled;
  const helperOutdated = snapshot.connection.helperOutdated;
  const connected = snapshot.connection.connected;
  const core = snapshot.core;

  useEffect(() => {
    let active = true;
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
  }, [onToast]);

  const setAutostart = async (enabled: boolean) => {
    setLaunchBusy("autostart");
    try {
      const settings = await api.setAutostart(enabled);
      setLaunchSettings(settings);
      onToast(enabled ? "已设置为登录时自动启动" : "已关闭登录时自动启动", "success");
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
      onToast(enabled ? "自动启动时将隐藏主窗口" : "自动启动时将显示主窗口", "success");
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

  const loadLogs = async () => {
    setLoadingLogs(true);
    const value = await onLoadLogs();
    setLoadingLogs(false);
    if (value) setLogs(value);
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
      onToast("已打开内核目录，README.txt 中有放置说明", "neutral");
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
      <header className="page-heading">
        <div>
          <span className="tiny-index">06 / 系统</span>
          <h1>设置</h1>
        </div>
        <div className="page-actions">
          <button
            className="icon-button"
            type="button"
            disabled={busy === "helper-check"}
            onClick={onCheckHelper}
            title="检查助手状态"
            aria-label="检查助手状态"
          >
            {busy === "helper-check" ? <Spinner /> : <RefreshCw size={16} />}
          </button>
        </div>
      </header>

      {snapshot.connection.error && (
        <div className="settings-error-banner">
          <TriangleAlert size={17} />
          <div>
            <strong>最近一次连接失败</strong>
            <span>{snapshot.connection.error}</span>
          </div>
        </div>
      )}

      <section className="launch-strip">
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
              <small>登录系统后自动在后台运行 PinRoute。</small>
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
        <section className="setting-section">
          <div className="settings-card-head">
            <span className={cx("settings-icon", helperReady && "ready")}>
              {helperReady ? <ShieldCheck size={19} /> : <ShieldOff size={19} />}
            </span>
            <div>
              <h2>TUN 特权助手</h2>
              <p>仅 TUN 模式需要；只负责启动和停止内置 Mihomo。</p>
            </div>
            <span className={cx("status-badge", helperReady && !helperOutdated ? "ready" : "idle")}>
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
              <strong>{snapshot.connectionMode === "tun" ? "TUN 虚拟网卡" : "系统代理"}</strong>
            </div>
            <div>
              <span>当前状态</span>
              <strong>
                {connected
                  ? snapshot.connectionMode === "tun"
                    ? "TUN 已接管系统流量"
                    : "系统代理已生效"
                  : "直连"}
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
              disabled={busy === "helper" || connected}
              onClick={onInstallHelper}
            >
              {busy === "helper" ? <Spinner /> : <ShieldCheck size={15} />}
              {helperOutdated ? "更新 TUN 助手" : helperReady ? "重新安装助手" : "安装 TUN 助手"}
            </button>
            {helperReady && (
              <button
                className="text-button danger-text"
                type="button"
                disabled={busy === "helper" || connected}
                onClick={() => setConfirmUninstall(true)}
              >
                卸载助手
              </button>
            )}
          </div>
        </section>

        <section className="setting-section network-card">
          <div className="settings-card-head">
            <span className={cx("settings-icon", snapshot.dnsEnhanced && "ready")}>
              <Globe2 size={19} />
            </span>
            <div>
              <h2>DNS 与 IPv6</h2>
              <p>不需要理解 DNS 覆写细节，只选择是否让内核接管域名解析。</p>
            </div>
          </div>
          <div className="network-switches">
            <div className="inline-field">
              <div>
                <span>智能 DNS 解析</span>
                <small>
                  开启后使用加密 DNS，代理域名尽量交给远端解析；关闭后完全跟随系统 DNS。
                </small>
              </div>
              <Switch
                checked={snapshot.dnsEnhanced}
                onChange={onSetDnsEnhanced}
                disabled={busy === "dns"}
                label="智能 DNS 解析"
              />
            </div>
            <div className="inline-field">
              <div>
                <span>启用 IPv6</span>
                <small>
                  默认关闭，防止 IPv6 流量绕过代理。只有节点和本地网络都支持时再开启。
                </small>
              </div>
              <Switch
                checked={snapshot.ipv6Enabled}
                onChange={onSetIpv6Enabled}
                disabled={busy === "ipv6"}
                label="启用 IPv6"
              />
            </div>
          </div>
          <div className="network-note">
            <RefreshCw size={13} />
            DNS、IPv6 和局域网共享都会直接热更新当前连接，无需手动断开。
          </div>
        </section>

        <section className="setting-section lan-card">
          <div className="settings-card-head">
            <span className={cx("settings-icon", snapshot.allowLan && "ready")}>
              <Wifi size={19} />
            </span>
            <div>
              <h2>局域网共享</h2>
              <p>允许同一网络内的手机或电脑把这台设备当作 HTTP / SOCKS 代理。</p>
            </div>
            <Switch
              checked={snapshot.allowLan}
              onChange={(value) => (value ? setConfirmLan(true) : void onSetAllowLan(false))}
              disabled={busy === "lan"}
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
                  ? connected
                    ? snapshot.lanEndpoint || "未获取局域网地址"
                    : "连接后显示"
                  : "127.0.0.1（本机）"}
                {snapshot.allowLan && snapshot.lanEndpoint && (
                  <button className="icon-button small" type="button" onClick={copyLanEndpoint} aria-label="复制局域网代理地址">
                    <Copy size={13} />
                  </button>
                )}
              </strong>
            </div>
            <div>
              <span>协议</span>
              <strong>HTTP / HTTPS / SOCKS5</strong>
            </div>
          </div>
          {snapshot.allowLan && (
            <div className="lan-warning">
              <TriangleAlert size={14} />
              同一局域网内的设备无需密码即可使用此代理，仅在可信网络开启。
            </div>
          )}
        </section>

        <section className="setting-section appearance-card">
          <div className="settings-card-head">
            <span className="settings-icon ready">
              {snapshot.theme === "light" ? (
                <Sun size={19} />
              ) : snapshot.theme === "dark" ? (
                <Moon size={19} />
              ) : (
                <Monitor size={19} />
              )}
            </span>
            <div>
              <h2>外观</h2>
              <p>跟随系统最省心，也可以固定为浅色或深色。</p>
            </div>
          </div>
          <div className="theme-choice" aria-label="外观主题">
            {(
              [
                ["system", Monitor, "跟随系统"],
                ["dark", Moon, "深色"],
                ["light", Sun, "浅色"],
              ] as const
            ).map(([value, Icon, label]) => (
              <button
                key={value}
                type="button"
                className={cx(snapshot.theme === value && "active")}
                disabled={busy === "theme"}
                onClick={() => {
                  if (snapshot.theme !== value) void onSetTheme(value);
                }}
              >
                <Icon size={14} />
                {label}
              </button>
            ))}
          </div>
          <div className="network-note">
            <Sun size={13} />
            切换会立即生效，并同步系统窗口标题栏。
          </div>
        </section>

        <section className="setting-section">
          <div className="settings-card-head">
            <span className="settings-icon ready">
              <Cpu size={19} />
            </span>
            <div>
              <h2>Mihomo 内核</h2>
              <p>优先使用你的自定义内核；更新和替换都不需要重新安装应用。</p>
            </div>
            <span className={cx("status-badge", core.available ? "ready" : "error")}>
              {core.available ? (core.updateAvailable ? "可更新" : "就绪") : "缺失"}
            </span>
          </div>
          <div className="settings-rows">
            <div>
              <span>当前版本</span>
              <strong className="truncate">{core.version || "未检测到可运行内核"}</strong>
            </div>
            <div>
              <span>内核来源</span>
              <strong>{core.source === "user" ? "自定义目录" : "随应用内置"}</strong>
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
              disabled={busy === "core-check" || busy === "core-update"}
              onClick={onCheckCoreUpdate}
            >
              {busy === "core-check" ? <Spinner size={14} /> : <RefreshCw size={14} />}
              检查更新
            </button>
            <button
              className="button subtle tiny"
              type="button"
              disabled={busy === "core-check" || busy === "core-update" || connected}
              onClick={onInstallCoreUpdate}
              title={connected ? "请先断开连接再更新内核" : "下载并替换当前内核"}
            >
              {busy === "core-update" ? <Spinner size={14} /> : <Download size={14} />}
              {core.updateAvailable ? "下载更新" : "下载最新"}
            </button>
            <button className="button subtle tiny" type="button" onClick={openCoreDir}>
              <FolderOpen size={14} />
              打开内核目录
            </button>
          </div>
          <div className="core-preferences">
            <div className="inline-field compact-inline">
              <div>
                <span>自动检查内核</span>
                <small>启动后和每 6 小时最多检查一次，不下载。</small>
              </div>
              <Switch
                checked={core.autoCheck}
                onChange={(enabled) =>
                  onSetCoreUpdatePreferences(enabled, enabled ? core.autoUpdate : false)
                }
                disabled={busy === "core-preferences"}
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
                disabled={busy === "core-preferences"}
                label="自动安装内核更新"
              />
            </div>
          </div>
          <div className="core-manual-note">
            <FolderOpen size={15} />
            <div>
              <strong>手动替换</strong>
              <span>
                文件名必须是 <code>{core.binaryName}</code>，只放内核本体。README.txt
                已写清下载、解压与放置方式。
              </span>
            </div>
            <button className="text-button" type="button" onClick={openCoreReleases}>
              下载页
            </button>
          </div>
          {(core.lastError || core.path) && (
            <div className={cx("core-path-line", core.lastError && "error")}>
              <span>{core.lastError || core.path}</span>
              <button
                className="text-button"
                type="button"
                disabled={busy === "core-recheck"}
                onClick={onRecheckCore}
              >
                {busy === "core-recheck" ? "检测中…" : "重新检测"}
              </button>
            </div>
          )}
        </section>

        <section className="setting-section">
          <div className="settings-card-head">
            <span className="settings-icon">
              <HardDrive size={19} />
            </span>
            <div>
              <h2>本地数据</h2>
              <p>订阅、节点凭据和规则只保存在本机。</p>
            </div>
          </div>
          <div className="data-path-box">
            <FileText size={16} />
            <code title={snapshot.dataDir}>{snapshot.dataDir}</code>
            <button className="icon-button small" type="button" onClick={copyDataDir} aria-label="复制路径">
              <Copy size={14} />
            </button>
          </div>
          <div className="settings-rows">
            <div>
              <span>默认代理出口</span>
              <strong>
                {region
                  ? `${countryMark(region.code)} ${countryName(region.code)} · ${
                      region.pinnedNodeName ? `固定 ${region.pinnedNodeName}` : "地区自动"
                    }${snapshot.connection.exitIp ? ` · ${snapshot.connection.exitIp}` : ""}`
                  : "未选择"}
              </strong>
            </div>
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

        <section className="setting-section logs-card">
          <div className="settings-card-head">
            <span className="settings-icon">
              <Clipboard size={19} />
            </span>
            <div>
              <h2>诊断日志</h2>
              <p>只在需要排查连接问题时查看，日志不会上传。</p>
            </div>
            <button
              className="button subtle tiny"
              type="button"
              onClick={loadLogs}
              disabled={loadingLogs}
            >
              {loadingLogs ? <Spinner /> : <RefreshCw size={14} />}
              读取日志
            </button>
          </div>
          {logs ? (
            <pre className="log-view">
              {logs.length ? logs.join("\n") : "没有可用的助手日志。"}
            </pre>
          ) : (
            <div className="logs-empty">
              <FileText size={18} />
              <span>读取最近的内核与特权助手日志。</span>
            </div>
          )}
        </section>
      </div>

      <div className="about-line">
        <span className="brand-mini">
          <span />
          PinRoute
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

      {confirmLan && (
        <ConfirmDialog
          title="开启局域网共享？"
          description="同一局域网内的设备无需密码即可通过这台设备访问网络。开启前请确认当前网络是可信网络。"
          confirmLabel="开启共享"
          busy={busy === "lan"}
          onClose={() => setConfirmLan(false)}
          onConfirm={async () => {
            const ok = await onSetAllowLan(true);
            if (ok) setConfirmLan(false);
          }}
        />
      )}

      {confirmQuit && (
        <ConfirmDialog
          title="退出 PinRoute？"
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
