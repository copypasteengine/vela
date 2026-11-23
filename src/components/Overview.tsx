import { memo, useEffect, useId, useState, type ReactNode } from "react";
import {
  Activity,
  AlertCircle,
  ArrowDownLeft,
  ArrowUpRight,
  Check,
  Copy,
  Monitor,
  Moon,
  RefreshCw,
  Route,
  Sun,
  Terminal,
} from "lucide-react";
import { api } from "../api";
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
  const copyTerminalCommand = async () => {
    if (starting) return;
    const command = `export http_proxy=http://${terminalEndpoint} https_proxy=http://${terminalEndpoint} all_proxy=socks5h://${terminalEndpoint}`;
    try {
      await navigator.clipboard.writeText(command);
      onToast("终端代理命令已复制");
    } catch {
      onToast("复制失败", "error");
    }
  };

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
        description="当前出口与网络趋势"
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

      <section
        className="overview-network-panel"
        aria-label={connected && !snapshot.directOnly ? "默认代理出口" : "当前网络出口"}
      >
        <div className="overview-exit-heading">
          <span title={networkHelp}>{connected && !snapshot.directOnly ? "默认代理出口" : "当前网络出口"}</span>
        </div>
        <div className="overview-exit-identity">
          <strong className={cx("overview-country-code", (starting || !network?.countryCode) && "unknown")}>
            {!starting && network?.countryCode ? network.countryCode.toUpperCase() : "—"}
          </strong>
          <div className="overview-country-copy">
            <h2>{starting ? "连接中" : network ? countryName(network.countryCode) : "等待核验"}</h2>
            <span className="overview-takeover">
              <i className={cx(connected && "online")} />
              {connected ? `${modeLabel}已接管` : starting ? `正在启动${modeLabel}` : "Vela 未接管"}
            </span>
            {connected && !snapshot.directOnly && activeExit?.node && (
              <small className="overview-exit-node" title={activeExit.node}>
                当前线路：{activeExit.node}
                {activeExit.delayMs != null ? ` · ${activeExit.delayMs} ms` : ""}
              </small>
            )}
          </div>
        </div>
        <div className="overview-exit-address">
          <span className="overview-ip" title={!starting && network ? network.ip : undefined}>
            {starting ? "—" : network?.ip || "—"}
          </span>
          <div className="overview-exit-tools">
            <button
              className="icon-button small"
              type="button"
              onClick={copyTerminalCommand}
              disabled={starting}
              title="复制终端代理命令"
              aria-label="复制终端代理命令"
            >
              <Terminal size={15} />
            </button>
            <button
              className="icon-button small"
              type="button"
              onClick={copyNetworkIp}
              disabled={starting || !network?.ip}
              aria-label="复制当前网络出口 IP"
            >
              <Copy size={15} />
            </button>
            <button
              className="icon-button small"
              type="button"
              onClick={onRefreshNetworkExit}
              disabled={disabled || checkingExit}
              aria-label="刷新当前网络出口"
            >
              {checkingExit ? <Spinner size={15} /> : <RefreshCw size={15} />}
            </button>
          </div>
          <span className={cx("overview-verification", exitError && "failed")} role="status">
            {networkDetail}
          </span>
        </div>
        <div className={cx("overview-notice", message && messageTone)}>
          {message ? (
            <>
              <AlertCircle size={14} aria-hidden="true" />
              <span>{message}</span>
              <button type="button" onClick={() => snapshot.connection.routingWarning ? onNavigate(routingNoticeDestination(snapshot)) : setShowDetails(true)}>
                {snapshot.connection.routingWarning ? `查看${routingNoticeDestination(snapshot) === "rules" ? "规则" : "线路"}` : "查看详情"}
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
      </section>

      <section className="overview-traffic" aria-label="实时网络反馈">
        <div className="overview-section-heading">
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
      <PageHeader
        title="欢迎使用 Vela"
        description="从一条线路开始，按地区管理网络出口。"
      />
      <section className="welcome-content">
        <span className="welcome-mark">
          <Route size={42} strokeWidth={1.5} aria-hidden="true" />
        </span>
        <h2>选择地区，让连接更简单。</h2>
        <p>
          导入订阅或添加节点，核验真实出口后即可选择地区。内核负责自动选择线路与故障转移。
        </p>
        <div className="welcome-actions">
          <button
            className="button primary"
            type="button"
            onClick={() => onNavigate("subscriptions")}
          >
            导入订阅
          </button>
          <button
            className="button ghost"
            type="button"
            onClick={() => onNavigate("subscriptions")}
          >
            手动添加节点
          </button>
        </div>
        <button
          className="text-button"
          type="button"
          disabled={busy}
          onClick={onUseDirect}
        >
          先使用全部直连
        </button>
        <ol className="welcome-steps">
          <li>
            <span className="welcome-step-number">01</span>
            <strong>导入订阅</strong>
            <small>支持 Clash/Mihomo、Base64 与分享链接</small>
          </li>
          <li>
            <span className="welcome-step-number">02</span>
            <strong>核验出口</strong>
            <small>确认线路的真实归属地</small>
          </li>
          <li>
            <span className="welcome-step-number">03</span>
            <strong>选择地区</strong>
            <small>从底栏选择默认代理出口</small>
          </li>
        </ol>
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
