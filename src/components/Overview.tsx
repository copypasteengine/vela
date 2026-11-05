import { memo, useId, useState, type ReactNode } from "react";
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
} from "lucide-react";
import type {
  ConnectionMode,
  KernelTraffic,
  RoutingPolicy,
  Snapshot,
  ThemePreference,
} from "../types";
import type { KernelLive } from "../useKernelLive";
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
  live,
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
  live: KernelLive;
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
  const [showModeHelp, setShowModeHelp] = useState(false);
  const [showDetails, setShowDetails] = useState(false);
  const connected = snapshot.connection.connected;
  const starting = snapshot.connection.starting || busy === "connect";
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
          ? `核验于${formatRelative(network.checkedAt)}`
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
            <span>接管 <button type="button" className="text-button" aria-label="连接方式说明" onClick={() => setShowModeHelp(true)}>怎么选</button></span>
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

      {showModeHelp && <Modal title="选择连接方式" description="两种方式都使用你选择的地区和规则。" onClose={() => setShowModeHelp(false)}>
        <p><strong>系统代理：</strong>适合浏览器等遵循系统代理设置的软件，通常无需额外授权，可以先从它开始。</p>
        <p><strong>TUN：</strong>用于系统代理不起作用的软件或 UDP 流量。首次使用需要系统管理员授权；Vela 会自动准备连接支持。</p>
        <p className="settings-explanation">使用其他 VPN 时可先选系统代理。确需 TUN 时，可在设置 → 网络与资源 → 连接兼容性中调整。</p>
        <button className="button primary" onClick={() => setShowModeHelp(false)}>知道了</button>
      </Modal>}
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
  const width = 600,
    height = 100;
  const peak = Math.max(
    1024,
    ...history.flatMap((point) => [point.downloadBps, point.uploadBps]),
  );
  const end = history.length
    ? Date.parse(history[history.length - 1].updatedAt)
    : 0;
  const line = (key: "downloadBps" | "uploadBps") =>
    history
      .map((point, index) => {
        const x = Math.max(
          0,
          ((Date.parse(point.updatedAt) - end + 59000) / 59000) * width,
        );
        const y = height - 6 - (point[key] / peak) * (height - 16);
        const gap = index > 0 && Date.parse(point.updatedAt) - Date.parse(history[index - 1].updatedAt) > 4000;
        return `${index && !gap ? "L" : "M"}${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(" ");
  return (
    <div className={cx("overview-chart", !fresh && "inactive")}>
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
      </svg>
      {fresh && history.length > 1 && (
        <small className="overview-chart-scale">{formatRate(peak)}</small>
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
