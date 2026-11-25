import { memo, useEffect, useId, useRef, useState, type MouseEvent as ReactMouseEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import {
  Activity,
  AlertCircle,
  ArrowDownLeft,
  ArrowRight,
  ArrowUpRight,
  Check,
  ChevronDown,
  Compass,
  Copy,
  Eraser,
  Monitor,
  Moon,
  RefreshCw,
  Rss,
  SlidersHorizontal,
  Sun,
  Terminal,
  Zap,
} from "lucide-react";
import {
  buildClearTerminalCommand,
  buildQuickTerminalCommand,
  findTerminalShellOption,
  loadPreferredTerminalShell,
  savePreferredTerminalShell,
  terminalShellOptions,
  type TerminalShellId,
  type TerminalShellOption,
} from "../terminalProxy";
import { api } from "../api";
import BrandMark from "./BrandMark";
import { useKernelLiveContext } from "../context/KernelLiveContext";
import type {
  ConnectionMode,
  KernelTraffic,
  RoutingPolicy,
  Snapshot,
  ThemePreference,
} from "../types";
import {
  countryName,
  cx,
  formatBytes,
  formatRate,
  formatRelative,
} from "../utils";
import type { Page } from "./CommandBar";
import PageHeader from "./PageHeader";
import RoutingPolicySwitch from "./RoutingPolicySwitch";
import { Modal, Spinner } from "./ui";
import { interactionState, routingNoticeDestination } from "../experience";

export default function Overview({
  snapshot,
  busy,
  onNavigate,
  onSetRoutingPolicy,
  onSetConnectionMode,
  onSetTheme,
  onRefreshNetworkExit,
  onToast,
  notice,
  noticeTone,
}: {
  snapshot: Snapshot;
  busy: string | null;
  onNavigate: (page: Page) => void;
  onSetRoutingPolicy: (policy: RoutingPolicy) => void;
  onSetConnectionMode: (mode: ConnectionMode) => void;
  onSetTheme: (theme: ThemePreference) => Promise<boolean>;
  onRefreshNetworkExit: () => void;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
  notice?: string | null;
  noticeTone: "error" | "warning";
}) {
  const live = useKernelLiveContext();
  const [showDetails, setShowDetails] = useState(false);
  const [activeExit, setActiveExit] = useState<{
    node: string | null;
    delayMs: number | null;
  } | null>(null);
  const connected = snapshot.connection.connected;
  const starting = snapshot.connection.starting || busy === "connect";

  useEffect(() => {
    if (!connected || snapshot.directOnly) {
      setActiveExit(null);
      return;
    }
    let active = true;
    const load = () => {
      void api
        .strategyExits([])
        .then((res) => {
          if (!active) return;
          setActiveExit({
            node: res.defaultExit.activeNode ?? null,
            delayMs: res.defaultExit.delayMs ?? null,
          });
        })
        .catch(() => undefined);
    };
    load();
    const timer = window.setInterval(load, 8000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [connected, snapshot.directOnly, snapshot.catalogueRevision]);
  const { foregroundScan: scanning, routingBusy: disabled } = interactionState(snapshot, busy);
  const policy: RoutingPolicy = snapshot.directOnly
    ? "direct"
    : snapshot.globalProxy
      ? "global"
      : "split";
  const themeLabel =
    snapshot.theme === "light"
      ? "浅色"
      : snapshot.theme === "dark"
        ? "深色"
        : "跟随系统";
  const ThemeIcon =
    snapshot.theme === "light"
      ? Sun
      : snapshot.theme === "dark"
        ? Moon
        : Monitor;
  const nextTheme: ThemePreference =
    snapshot.theme === "system"
      ? "light"
      : snapshot.theme === "light"
        ? "dark"
        : "system";
  const network = connected ? snapshot.connection.exitGeo : snapshot.directExit;
  const checkingExit =
    starting || snapshot.connection.exitChecking || busy === "network-exit";
  const exitError = connected ? snapshot.connection.exitError : null;
  const status = starting
    ? "正在连接"
    : busy === "disconnect"
      ? "正在断开"
      : connected
        ? "已连接"
        : "未连接";
  const modeLabel = snapshot.connectionMode === "tun" ? "TUN" : "系统代理";
  const networkDetail = starting
    ? "连接后重新核验"
    : checkingExit
      ? "正在核验出口"
      : exitError
        ? "检测失败，可刷新重试"
        : network
          ? `核验于 ${formatRelative(network.checkedAt)}`
          : connected
            ? "等待核验"
            : "尚未检测";
  const networkHelp = connected
    ? snapshot.directOnly
      ? "通过 Vela 核验的直连出口；其他系统 VPN 仍可能影响此地址"
      : snapshot.defaultExitMode === "auto"
        ? "全部节点自动选择的实测出口，地区可能变化；指定地区的规则仍按其目标转发"
        : "所选默认地区的实测代理出口；分流规则仍决定各网站的出口"
    : "当前系统网络的出口；其他系统 VPN 仍可能影响此地址，不代表物理所在地";
  const liveReady = connected && live.trafficFresh;
  const stale =
    connected &&
    Boolean(
      (live.traffic && !live.trafficFresh) ||
      (live.connections && !live.connectionsFresh),
    );
  const liveLabel = !connected
    ? "等待连接"
    : liveReady
      ? "实时"
      : stale
        ? "正在重连"
        : "等待推送";
  const policyDetail = snapshot.directOnly
    ? "全部流量直连，代理与规则暂停"
    : snapshot.globalProxy
      ? "全部流量经过默认代理出口，分流规则暂停"
      : `${snapshot.enabledRuleCount} 条规则启用，未命中${snapshot.fallback === "direct" ? "直连" : "走默认代理"}`;
  const message =
    notice ||
    exitError ||
    live.error ||
    (scanning
      ? `正在核验节点 ${snapshot.scan.done} / ${snapshot.scan.total}，完成后可切换地区`
      : stale
        ? "实时推送暂时中断，统计为上次收到的结果"
        : null);
  const messageTone = notice ? noticeTone : exitError ? "error" : "warning";
  const memory =
    live.connections?.memoryBytes && live.connections.memoryBytes > 0
      ? live.connections.memoryBytes
      : null;
  const started = snapshot.connection.startedAt;
  const elapsed =
    connected && started
      ? Math.max(0, Math.floor((Date.now() - Date.parse(started)) / 1000))
      : null;
  const uptime =
    elapsed == null
      ? "—"
      : [
          Math.floor(elapsed / 3600),
          Math.floor(elapsed / 60) % 60,
          elapsed % 60,
        ]
          .map((value) => String(value).padStart(2, "0"))
          .join(":");
  const copyNetworkIp = async () => {
    if (!network?.ip || starting) return;
    try {
      await navigator.clipboard.writeText(network.ip);
      onToast("当前网络出口 IP 已复制");
    } catch {
      onToast("复制失败", "error");
    }
  };

  const proxyPort = connected
    ? snapshot.connection.proxyPort ?? snapshot.proxyPort
    : snapshot.proxyPort;
  const terminalEndpoint =
    snapshot.allowLan && snapshot.lanEndpoint
      ? snapshot.lanEndpoint
      : `127.0.0.1:${proxyPort}`;

  if (!snapshot.nodes.length && !snapshot.directOnly && !connected) {
    return (
      <FirstFlight
        onNavigate={onNavigate}
        onUseDirect={() => onSetRoutingPolicy("direct")}
        busy={busy !== null}
      />
    );
  }

  return (
    <div className="page network-overview">
      <PageHeader
        title="概览"
        description="当前出口状态、代理模式与实时流量趋势。"
        status={
          <span className={cx("connection-status", connected && "online")}>
            <i />
            {status}
          </span>
        }
      >
        <div className="overview-mode-controls">
          <div>
            <span>路由</span>
            <RoutingPolicySwitch value={policy} onChange={onSetRoutingPolicy} disabled={disabled} />
          </div>
          <div>
            <span>接管</span>
            <div className="segmented" role="group" aria-label="接管方式">
              <button type="button" className={cx(snapshot.connectionMode === "systemProxy" && "active")}
                aria-pressed={snapshot.connectionMode === "systemProxy"} disabled={disabled}
                onClick={() => onSetConnectionMode("systemProxy")}>系统代理</button>
              <button type="button" className={cx(snapshot.connectionMode === "tun" && "active")}
                aria-pressed={snapshot.connectionMode === "tun"} disabled={disabled}
                onClick={() => onSetConnectionMode("tun")}>TUN</button>
            </div>
          </div>
        </div>
        <button
          className="icon-button"
          type="button"
          disabled={busy !== null}
          onClick={() => void onSetTheme(nextTheme)}
          title={`外观：${themeLabel}`}
          aria-label={`外观：${themeLabel}，切换主题`}
        >
          <ThemeIcon size={17} aria-hidden="true" />
        </button>
      </PageHeader>

      <div className="overview-workbench">
      <section
        className="overview-network-panel"
        aria-label={connected && !snapshot.directOnly ? "默认代理出口" : "当前网络出口"}
      >
        <div className="overview-exit-main">
          <div className="overview-exit-identity">
            <strong className={cx("overview-country-code", (starting || !network?.countryCode) && "unknown")}>
              {!starting && network?.countryCode ? network.countryCode.toUpperCase() : "—"}
            </strong>
            <div className="overview-country-copy">
              <div className="overview-exit-heading">
                <span title={networkHelp}>{connected && !snapshot.directOnly ? "默认代理出口" : "当前网络出口"}</span>
                <span className="overview-takeover">
                  <i className={cx(connected && "online")} />
                  {connected ? `${modeLabel}已接管` : starting ? `正在启动${modeLabel}` : "Vela 未接管"}
                </span>
              </div>
              <h2>{starting ? "连接中" : network ? countryName(network.countryCode) : "等待核验"}</h2>
              {connected && !snapshot.directOnly && activeExit?.node && (
                <button
                  type="button"
                  className="overview-exit-node overview-exit-node-btn"
                  title={`前往节点页查看或固定：${activeExit.node}`}
                  onClick={() => onNavigate("nodes")}
                >
                  当前线路：{activeExit.node}
                  {activeExit.delayMs != null ? ` · ${activeExit.delayMs} ms` : ""}
                </button>
              )}
            </div>
          </div>
          <div className="overview-exit-address">
            <div className="overview-ip-group">
              <span className="overview-ip-label">出口 IP</span>
              <span className="overview-ip" title={!starting && network ? network.ip : undefined}>
                {starting ? "—" : network?.ip || "—"}
              </span>
              <div className="overview-exit-tools">
                <button
                  className="icon-button small"
                  type="button"
                  onClick={copyNetworkIp}
                  disabled={starting || !network?.ip}
                  title="复制当前网络出口 IP"
                  aria-label="复制当前网络出口 IP"
                >
                  <Copy size={15} />
                </button>
                <button
                  className="icon-button small"
                  type="button"
                  onClick={onRefreshNetworkExit}
                  disabled={disabled || checkingExit}
                  title="刷新当前网络出口"
                  aria-label="刷新当前网络出口"
                >
                  {checkingExit ? <Spinner size={15} /> : <RefreshCw size={15} />}
                </button>
              </div>
            </div>
            <div className="overview-verification-row">
              <span className={cx("overview-verification", exitError && "failed")} role="status">
                {networkDetail}
              </span>
            </div>
          </div>
        </div>
        <div className="overview-panel-footer">
          <div className={cx("overview-notice", message && messageTone)}>
            {message ? (
              <>
                <AlertCircle size={14} aria-hidden="true" />
                <span>{message}</span>
                <button type="button" onClick={() => message === snapshot.connection.routingWarning ? onNavigate(routingNoticeDestination(snapshot)) : setShowDetails(true)}>
                  {message === snapshot.connection.routingWarning ? `查看${routingNoticeDestination(snapshot) === "rules" ? "规则" : "线路"}` : "查看详情"}
                </button>
              </>
            ) : (
              <>
                <Check size={13} aria-hidden="true" />
                <span>
                  {policyDetail}
                  {!connected && !starting ? "；连接后生效" : ""}
                </span>
              </>
            )}
          </div>
          <div className="overview-local-proxy">
            <span className="overview-local-label">
              {snapshot.allowLan && snapshot.lanEndpoint ? "局域网代理" : "本地代理"}
            </span>
            <span className="overview-endpoint" title="本地代理监听地址">
              {terminalEndpoint}
            </span>
            <OverviewTerminalCopy
              platform={snapshot.platform}
              endpoint={terminalEndpoint}
              port={proxyPort}
              allowLan={snapshot.allowLan}
              disabled={starting}
              onOpenSettings={() => onNavigate("settings")}
              onToast={onToast}
            />
          </div>
        </div>
      </section>

      <section className="overview-traffic" aria-label="实时网络反馈">
        <div className="overview-section-heading">
          <div className="overview-traffic-title">
            <h2>
              <Activity size={15} aria-hidden="true" />
              实时流量
            </h2>
            <span className={cx("live-label", liveReady && "active")}>
              <i />
              {liveLabel}
            </span>
          </div>
          <div className="overview-rates">
            <div>
              <span>
                <ArrowDownLeft size={14} aria-hidden="true" />
                下载
              </span>
              <strong>
                {formatRate(live.trafficFresh ? live.traffic?.downloadBps : null)}
              </strong>
            </div>
            <div>
              <span>
                <ArrowUpRight size={14} aria-hidden="true" />
                上传
              </span>
              <strong>
                {formatRate(live.trafficFresh ? live.traffic?.uploadBps : null)}
              </strong>
            </div>
          </div>
        </div>
        <TrafficChart
          history={live.history}
          connected={connected}
          fresh={live.trafficFresh}
        />
        <div className="overview-chart-caption">
          <span>最近 60 秒</span>
          <span>
            <i className="download-key" />
            下载
            <i className="upload-key" />
            上传
          </span>
        </div>
        <div
          className={cx("overview-metrics", stale && "stale")}
          aria-label="网络统计"
        >
          <Metric
            label="本次下载"
            value={formatBytes(live.connections?.downloadTotal)}
          />
          <Metric
            label="本次上传"
            value={formatBytes(live.connections?.uploadTotal)}
          />
          <Metric label="连接时长" value={uptime} />
          <Metric label="内核内存" value={formatBytes(memory)} />
        </div>
      </section>
      </div>
      {showDetails && (
        <Modal
          title="网络状态详情"
          description="当前连接的检测与运行信息"
          onClose={() => setShowDetails(false)}
        >
          <p className="overview-notice-details">{message || policyDetail}</p>
        </Modal>
      )}
    </div>
  );
}

function Metric({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="overview-metric">
      <span>{label}</span>
      <strong>{value}</strong>
    </div>
  );
}

function FirstFlight({
  onNavigate,
  onUseDirect,
  busy,
}: {
  onNavigate: (page: Page) => void;
  onUseDirect: () => void;
  busy: boolean;
}) {
  return (
    <div className="page welcome-page">
      <section className="welcome-poster">
        <h2 className="sr-only">欢迎使用 Vela</h2>
        <div className="welcome-poster-head">
          <span className="welcome-mark">
            <BrandMark />
          </span>
          <span className="welcome-badge">VELA · 网络控制台</span>
        </div>
        <h1>从一条线路开始，掌控全局网络出口。</h1>
        <p className="welcome-lead">
          按地区自动调度与实时出口核验的网络工作台。导入订阅或手动添加节点后，内置 Mihomo 内核将自动完成延迟测速、真实 IP 归属核验与故障切换。
        </p>
        <div className="welcome-actions">
          <button
            className="button primary"
            type="button"
            onClick={() => onNavigate("subscriptions")}
          >
            立即导入订阅
            <ArrowRight size={15} aria-hidden="true" />
          </button>
          <button
            className="button ghost"
            type="button"
            onClick={() => onNavigate("nodes")}
          >
            前往节点管理
          </button>
          <button
            className="text-button"
            type="button"
            disabled={busy}
            onClick={onUseDirect}
          >
            先以直连模式进入控制台
          </button>
        </div>
        <div className="welcome-protocols" aria-label="支持格式与协议">
          <span>Clash / Mihomo YAML</span>
          <span>Base64 订阅</span>
          <span>VLESS / Trojan / VMess</span>
          <span>Shadowsocks / Hysteria2</span>
        </div>

        <ol className="welcome-steps" aria-label="启用流程">
          <li>
            <span className="welcome-step-number">01 · 导入来源</span>
            <strong>
              <Rss size={14} aria-hidden="true" />
              订阅链接或单条分享配置
            </strong>
            <small>支持远程订阅自动差量更新，以及本地手动节点独立维护。</small>
          </li>
          <li>
            <span className="welcome-step-number">02 · 出口核验</span>
            <strong>
              <Compass size={14} aria-hidden="true" />
              自动检测真实 IP 与可用延迟
            </strong>
            <small>只选出可实际连通的节点，按国家/地区归类管理，支持链式多跳。</small>
          </li>
          <li>
            <span className="welcome-step-number">03 · 一键接管</span>
            <strong>
              <Zap size={14} aria-hidden="true" />
              系统代理或 TUN 虚网卡自由切换
            </strong>
            <small>底部控制栏选择默认出口地区后随时一键连接，实时查看每条请求轨迹。</small>
          </li>
        </ol>

        <p className="welcome-footnote">
          配置本地加密与权限隔离 · 默认仅本机生效，可按需配置加密订阅备份与 WebDAV 同步。
        </p>
      </section>
    </div>
  );
}

const TrafficChart = memo(function TrafficChart({
  history,
  connected,
  fresh,
}: {
  history: KernelTraffic[];
  connected: boolean;
  fresh: boolean;
}) {
  const id = useId().replaceAll(":", "");
  const [hoverIndex, setHoverIndex] = useState<number | null>(null);
  const width = 600,
    height = 100;
  const peak = Math.max(
    1024,
    ...history.flatMap((point) => [point.downloadBps, point.uploadBps]),
  );
  const end = history.length
    ? Date.parse(history[history.length - 1].updatedAt)
    : 0;
  const xFor = (point: KernelTraffic) =>
    Math.max(
      0,
      ((Date.parse(point.updatedAt) - end + 59000) / 59000) * width,
    );
  const yFor = (value: number) =>
    height - 6 - (value / peak) * (height - 16);
  const line = (key: "downloadBps" | "uploadBps") =>
    history
      .map((point, index) => {
        const x = xFor(point);
        const y = yFor(point[key]);
        const gap = index > 0 && Date.parse(point.updatedAt) - Date.parse(history[index - 1].updatedAt) > 4000;
        return `${index && !gap ? "L" : "M"}${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(" ");
  const interactive = fresh && connected && history.length > 1;
  const hover = interactive && hoverIndex != null ? history[hoverIndex] : null;
  const hoverX = hover ? xFor(hover) : null;
  const hoveredSeconds = hover
    ? Math.max(0, Math.round((end - Date.parse(hover.updatedAt)) / 1000))
    : null;
  return (
    <div
      className={cx("overview-chart", !fresh && "inactive", interactive && "interactive")}
      role="group"
      tabIndex={interactive ? 0 : -1}
      aria-label="实时流量曲线，可悬停或用左右方向键查看采样点"
      onPointerMove={(event) => {
        if (!interactive) return;
        const rect = event.currentTarget.getBoundingClientRect();
        if (!rect.width) return;
        const targetX = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width)) * width;
        let next = 0;
        let distance = Number.POSITIVE_INFINITY;
        history.forEach((point, index) => {
          const current = Math.abs(xFor(point) - targetX);
          if (current < distance) {
            distance = current;
            next = index;
          }
        });
        setHoverIndex(next);
      }}
      onPointerLeave={() => setHoverIndex(null)}
      onFocus={(event) => {
        if (interactive && event.currentTarget.matches(":focus-visible")) setHoverIndex(history.length - 1);
      }}
      onBlur={() => setHoverIndex(null)}
      onKeyDown={(event) => {
        if (!interactive) return;
        if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
          event.preventDefault();
          setHoverIndex((current) => {
            const base = current ?? history.length - 1;
            return Math.max(0, Math.min(history.length - 1, base + (event.key === "ArrowLeft" ? -1 : 1)));
          });
        } else if (event.key === "Home" || event.key === "End") {
          event.preventDefault();
          setHoverIndex(event.key === "Home" ? 0 : history.length - 1);
        }
      }}
    >
      <svg
        viewBox={`0 0 ${width} ${height}`}
        preserveAspectRatio="none"
        role="img"
        aria-label={`最近 60 秒上传与下载速率曲线，${history.length} 个采样点`}
      >
        <defs>
          <linearGradient id={`traffic-${id}`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="var(--acid)" stopOpacity=".22" />
            <stop offset="100%" stopColor="var(--acid)" stopOpacity=".02" />
          </linearGradient>
        </defs>
        {[15, 54, 94].map((y) => (
          <line
            key={y}
            x1="0"
            y1={y}
            x2={width}
            y2={y}
            className="chart-grid"
          />
        ))}
        {[150, 300, 450].map((x) => (
          <line
            key={x}
            x1={x}
            y1="0"
            x2={x}
            y2={height}
            className="chart-grid vertical"
          />
        ))}
        {history.length > 1 && (
          <>
            {!history.some((point, index) => index > 0 && Date.parse(point.updatedAt) - Date.parse(history[index - 1].updatedAt) > 4000) && <path
              d={`${line("downloadBps")} L${width},${height} L${Math.max(0, ((Date.parse(history[0].updatedAt) - end + 59000) / 59000) * width).toFixed(1)},${height} Z`}
              fill={`url(#traffic-${id})`}
            />}
            <path d={line("downloadBps")} className="chart-download" />
            <path d={line("uploadBps")} className="chart-upload" />
          </>
        )}
        {hover && hoverX != null && (
          <>
            <line x1={hoverX} y1="0" x2={hoverX} y2={height} className="chart-hover-line" />
            <circle cx={hoverX} cy={yFor(hover.downloadBps)} r="3" className="chart-hover-dot download" />
            <circle cx={hoverX} cy={yFor(hover.uploadBps)} r="3" className="chart-hover-dot upload" />
          </>
        )}
      </svg>
      {fresh && history.length > 1 && !hover && (
        <small className="overview-chart-scale">
          峰值 {formatRate(peak)}
        </small>
      )}
      {hover && hoverX != null && (
        <span
          className="overview-chart-tooltip"
          style={{ left: `${Math.min(88, Math.max(12, (hoverX / width) * 100))}%` }}
        >
          <small>{hoveredSeconds === 0 ? "现在" : `${hoveredSeconds} 秒前`}</small>
          <strong>↓ {formatRate(hover.downloadBps)}</strong>
          <i>↑ {formatRate(hover.uploadBps)}</i>
        </span>
      )}
      {(!fresh || history.length < 2) && (
        <span className="overview-chart-empty">
          {!connected
            ? "连接后开始记录"
            : !fresh && history.length
              ? "流量推送中断，正在重连"
              : "等待流量数据"}
        </span>
      )}
    </div>
  );
});

function OverviewTerminalCopy({
  platform,
  endpoint,
  port,
  allowLan,
  disabled,
  onOpenSettings,
  onToast,
}: {
  platform: string;
  endpoint: string;
  port: number;
  allowLan: boolean;
  disabled: boolean;
  onOpenSettings: () => void;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [shell, setShell] = useState<TerminalShellId>(() =>
    loadPreferredTerminalShell(platform),
  );
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  const [rect, setRect] = useState<DOMRect | null>(null);
  const groupRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const caretRef = useRef<HTMLButtonElement>(null);

  const options = terminalShellOptions(platform);
  const primaryOptions = options.filter((item) => item.group === "primary");
  const otherOptions = options.filter((item) => item.group === "other");
  const activeOption = findTerminalShellOption(platform, shell);
  const endpointStatus =
    allowLan && !endpoint.startsWith("127.") ? `${endpoint} · 局域网` : `${endpoint} · 仅本机`;

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1400);
    return () => window.clearTimeout(timer);
  }, [copied]);

  useEffect(() => {
    if (!open) return;
    const close = () => setOpen(false);
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (groupRef.current?.contains(target) || menuRef.current?.contains(target)) {
        return;
      }
      close();
    };
    const onFocusIn = (event: FocusEvent) => {
      const target = event.target as Node;
      if (groupRef.current?.contains(target) || menuRef.current?.contains(target)) {
        return;
      }
      close();
    };
    const onScroll = (event: Event) => {
      if (menuRef.current?.contains(event.target as Node)) return;
      close();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      close();
      caretRef.current?.focus();
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("focusin", onFocusIn);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("resize", close);
    window.addEventListener("blur", close);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("focusin", onFocusIn);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("blur", close);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [open]);

  const copyCommand = async (text: string, toastMessage: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      onToast(toastMessage);
    } catch {
      onToast("复制失败", "error");
    }
  };

  const handlePrimaryCopy = () => {
    if (disabled) return;
    const command = buildQuickTerminalCommand(activeOption.id, { endpoint, port });
    const message =
      activeOption.id === "wsl" && !allowLan
        ? "已复制 WSL2 (NAT) 命令；请先在设置开启「局域网共享」并允许防火墙放行"
        : `已复制 ${activeOption.label} 终端代理命令（${activeOption.id === "wsl" ? `宿主机:${port}` : endpoint}）`;
    void copyCommand(command, message);
  };

  const toggleMenu = () => {
    if (disabled || !groupRef.current) return;
    if (open) {
      setOpen(false);
      return;
    }
    setRect(groupRef.current.getBoundingClientRect());
    setOpen(true);
  };

  const handleContextMenu = (event: ReactMouseEvent<HTMLButtonElement>) => {
    event.preventDefault();
    toggleMenu();
  };

  const chooseOption = (option: TerminalShellOption) => {
    setShell(option.id);
    savePreferredTerminalShell(option.id);
    setOpen(false);
    const command = buildQuickTerminalCommand(option.id, { endpoint, port });
    const message =
      option.id === "wsl" && !allowLan
        ? "已切换并复制 WSL2 (NAT) 命令；需在设置开启「局域网共享」并允许防火墙放行"
        : `已切换为 ${option.label} 并复制代理命令`;
    void copyCommand(command, message);
  };

  const handleCopyClear = () => {
    setOpen(false);
    void copyCommand(
      buildClearTerminalCommand(activeOption.id),
      `已复制 ${activeOption.label} 清除代理命令`,
    );
  };

  const menuWidth =
    typeof window !== "undefined"
      ? Math.min(296, Math.max(240, window.innerWidth - 32))
      : 292;
  const placeAbove =
    rect && typeof window !== "undefined"
      ? rect.bottom + 360 > window.innerHeight && rect.top > 360
      : false;

  const renderOption = (option: TerminalShellOption) => {
    const selected = option.id === activeOption.id;
    return (
      <button
        key={option.id}
        type="button"
        role="menuitemradio"
        aria-checked={selected}
        aria-label={option.label}
        className={cx("overview-terminal-menu-item", selected && "active")}
        onClick={() => chooseOption(option)}
      >
        <span className="overview-terminal-menu-copy">
          <span className="overview-terminal-menu-title">
            <span>{option.label}</span>
            {option.requiresAllowLan && !allowLan && (
              <span className="overview-terminal-warn">需开局域网共享</span>
            )}
          </span>
          <small>{option.hint}</small>
        </span>
        {selected && <Check size={14} aria-hidden="true" />}
      </button>
    );
  };

  return (
    <div ref={groupRef} className={cx("overview-terminal-split", open && "open")}>
      <button
        type="button"
        className={cx("overview-terminal-main", copied && "copied")}
        disabled={disabled}
        onClick={handlePrimaryCopy}
        onContextMenu={handleContextMenu}
        title={`复制 ${activeOption.label} 终端代理命令（${activeOption.id === "wsl" ? `宿主机:${port}` : endpoint}），右键可切换终端`}
        aria-label="复制终端代理命令"
      >
        {copied ? <Check size={13} aria-hidden="true" /> : <Terminal size={13} aria-hidden="true" />}
        <span className="overview-terminal-prefix">终端</span>
        <span className="overview-terminal-dot" aria-hidden="true">·</span>
        <span className="overview-terminal-tag">{activeOption.shortLabel}</span>
      </button>
      <button
        ref={caretRef}
        type="button"
        className="overview-terminal-caret"
        disabled={disabled}
        onClick={toggleMenu}
        aria-label="切换终端代理格式"
        aria-haspopup="menu"
        aria-expanded={open}
        title="切换终端格式或复制清除命令"
      >
        <ChevronDown size={12} aria-hidden="true" />
      </button>
      {open &&
        rect &&
        createPortal(
          <div
            ref={menuRef}
            className="overview-terminal-menu"
            role="menu"
            aria-label="终端代理命令格式"
            style={{
              width: menuWidth,
              left: Math.max(
                16,
                Math.min(rect.right - menuWidth, window.innerWidth - menuWidth - 16),
              ),
              top: placeAbove ? undefined : rect.bottom + 8,
              bottom: placeAbove ? window.innerHeight - rect.top + 8 : undefined,
              maxHeight: placeAbove
                ? Math.max(200, rect.top - 24)
                : Math.max(220, window.innerHeight - rect.bottom - 24),
            }}
          >
            <div className="overview-terminal-menu-head">
              <span>终端代理格式</span>
              <span className="overview-terminal-menu-endpoint">{endpointStatus}</span>
            </div>
            {primaryOptions.map(renderOption)}
            {otherOptions.length > 0 && (
              <>
                <div className="overview-terminal-menu-divider">其他平台</div>
                {otherOptions.map(renderOption)}
              </>
            )}
            <div className="overview-terminal-menu-foot">
              <button
                type="button"
                role="menuitem"
                aria-label="复制清除代理命令"
                className="overview-terminal-menu-action"
                onClick={handleCopyClear}
              >
                <Eraser size={13} aria-hidden="true" />
                <span>复制清除代理命令（{activeOption.shortLabel}）</span>
              </button>
              <button
                type="button"
                role="menuitem"
                aria-label="终端设置与局域网共享"
                className="overview-terminal-menu-action"
                onClick={() => {
                  setOpen(false);
                  onOpenSettings();
                }}
              >
                <SlidersHorizontal size={13} aria-hidden="true" />
                <span>终端设置与局域网共享</span>
              </button>
            </div>
          </div>,
          document.body,
        )}
    </div>
  );
}
