import {
  memo,
  useEffect,
  useId,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { motion } from "motion/react";
import {
  AlertCircle,
  ArrowDownLeft,
  ArrowRight,
  ArrowUpRight,
  ChevronRight,
  Compass,
  Copy,
  RefreshCw,
  Rss,
  X,
  Zap,
} from "lucide-react";
import { api } from "../api";
import BrandMark from "./BrandMark";
import { useKernelLiveContext } from "../context/KernelLiveContext";
import { interactionState, routingNoticeDestination } from "../experience";
import { SPRING_SNAPPY } from "../motion";
import type {
  ActionErrorHandler,
  ConnectionMode,
  KernelTraffic,
  RoutingPolicy,
  Snapshot,
} from "../types";
import {
  countryName,
  cx,
  formatBytes,
  formatRate,
  formatRelative,
  formatTrafficBytes,
  latencyTone,
} from "../utils";
import type { Page } from "./CommandBar";
import { AnchoredPopover, Spinner } from "./ui";

type TelemetryChartMode = "curve" | "spectrum";
const CHART_MODE_KEY = "vela.telemetryChartMode";

function loadChartMode(): TelemetryChartMode {
  try {
    return window.localStorage.getItem(CHART_MODE_KEY) === "spectrum"
      ? "spectrum"
      : "curve";
  } catch {
    return "curve";
  }
}

export default function Overview({
  snapshot,
  busy,
  regionsOpen,
  hoveredRegion: _hoveredRegion,
  onHoverRegion: _onHoverRegion,
  onSelectRegion: _onSelectRegion,
  onNavigate,
  onSetRoutingPolicy,
  onSetConnectionMode: _onSetConnectionMode,
  onRefreshNetworkExit,
  onToast,
  onActiveLatencyChange,
  notice,
  noticeTone,
}: {
  snapshot: Snapshot;
  busy: string | null;
  regionsOpen: boolean;
  hoveredRegion: string | null;
  onHoverRegion: (code: string | null) => void;
  onSelectRegion: (code: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onNavigate: (page: Page) => void;
  onSetRoutingPolicy: (policy: RoutingPolicy) => void;
  onSetConnectionMode: (mode: ConnectionMode) => void;
  onRefreshNetworkExit: () => void;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
  onActiveLatencyChange?: (delayMs: number | null) => void;
  notice?: string | null;
  noticeTone: "error" | "warning";
}) {
  const live = useKernelLiveContext();
  const [showDetails, setShowDetails] = useState(false);
  const [chartMode, setChartMode] = useState<TelemetryChartMode>(loadChartMode);
  const [activeExit, setActiveExit] = useState<{
    node: string | null;
    delayMs: number | null;
    checkedAt?: string | null;
  } | null>(null);
  const [probingExitDelay, setProbingExitDelay] = useState(false);
  const probingExitRef = useRef(false);
  const probeEpochRef = useRef(0);
  const mountedRef = useRef(true);
  const noticeBtnRef = useRef<HTMLButtonElement>(null);
  const connected = snapshot.connection.connected;
  const starting = snapshot.connection.starting || busy === "connect";

  useEffect(() => {
    return () => {
      mountedRef.current = false;
      onActiveLatencyChange?.(null);
    };
  }, [onActiveLatencyChange]);

  const chooseChartMode = (next: TelemetryChartMode) => {
    setChartMode(next);
    try {
      window.localStorage.setItem(CHART_MODE_KEY, next);
    } catch {
      // Ignore storage failures in restricted webviews.
    }
  };

  const probeExitDelay = async (manual = false) => {
    if (!connected || snapshot.directOnly || probingExitRef.current) return;
    const epoch = probeEpochRef.current;
    probingExitRef.current = true;
    if (manual) setProbingExitDelay(true);
    try {
      const res = await api.probeActiveExitDelay();
      if (!mountedRef.current || probeEpochRef.current !== epoch) return;
      setActiveExit((prev) => {
        const sameNode = Boolean(res.activeNode && res.activeNode === prev?.node);
        return {
          node: res.activeNode ?? prev?.node ?? null,
          delayMs: res.delayMs ?? (sameNode ? (prev?.delayMs ?? null) : null),
          checkedAt:
            res.delayMs != null
              ? res.checkedAt
              : sameNode
                ? (prev?.checkedAt ?? null)
                : null,
        };
      });
      if (manual && res.error) {
        onToast(`当前出口延迟刷新失败：${res.error}`, "error");
      }
    } catch (cause) {
      if (manual && mountedRef.current && probeEpochRef.current === epoch) {
        onToast(
          `当前出口延迟刷新失败：${cause instanceof Error ? cause.message : String(cause)}`,
          "error",
        );
      }
    } finally {
      probingExitRef.current = false;
      if (manual && mountedRef.current) setProbingExitDelay(false);
    }
  };

  useEffect(() => {
    probeEpochRef.current += 1;
    if (!connected || snapshot.directOnly) {
      setActiveExit(null);
      return;
    }
    setActiveExit(null);
    let active = true;
    const epoch = probeEpochRef.current;
    const loadStrategy = () => {
      void api
        .strategyExits([])
        .then((res) => {
          if (!active || probeEpochRef.current !== epoch) return;
          setActiveExit((prev) => ({
            node: res.defaultExit.activeNode ?? null,
            delayMs:
              res.defaultExit.activeNode === prev?.node && prev?.delayMs != null
                ? (res.defaultExit.delayMs ?? prev.delayMs)
                : (res.defaultExit.delayMs ?? null),
            checkedAt:
              res.defaultExit.activeNode === prev?.node ? prev?.checkedAt ?? null : null,
          }));
        })
        .catch(() => undefined);
    };
    loadStrategy();
    const strategyTimer = window.setInterval(loadStrategy, 8000);

    // Lightweight single-exit delay keepalive (25s) only while Overview is visible.
    let probeInitialTimer: number | null = null;
    let probeIntervalTimer: number | null = null;
    if (live.visible) {
      probeInitialTimer = window.setTimeout(() => {
        if (active && probeEpochRef.current === epoch) void probeExitDelay(false);
      }, 600);
      probeIntervalTimer = window.setInterval(() => {
        if (active && probeEpochRef.current === epoch) void probeExitDelay(false);
      }, 25000);
    }
    return () => {
      active = false;
      window.clearInterval(strategyTimer);
      if (probeInitialTimer !== null) window.clearTimeout(probeInitialTimer);
      if (probeIntervalTimer !== null) window.clearInterval(probeIntervalTimer);
    };
  }, [
    connected,
    snapshot.directOnly,
    snapshot.selectedRegion,
    snapshot.defaultExitMode,
    snapshot.catalogueRevision,
    live.visible,
  ]);

  useEffect(() => {
    onActiveLatencyChange?.(activeExit?.delayMs ?? null);
  }, [activeExit?.delayMs, onActiveLatencyChange]);

  const { foregroundScan: scanning, routingBusy: disabled } = interactionState(
    snapshot,
    busy,
  );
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
  const liveLabel =
    !connected || liveReady ? null : stale ? "正在重连" : "等待推送";
  const message =
    notice ||
    exitError ||
    live.error ||
    (scanning
      ? `正在核验节点 ${snapshot.scan.done} / ${snapshot.scan.total}，完成后可切换地区`
      : stale
        ? "实时推送暂时中断，统计为上次收到的结果"
        : null);
  useEffect(() => {
    if (!message && showDetails) {
      setShowDetails(false);
    }
  }, [message, showDetails]);
  const messageTone = notice ? noticeTone : exitError ? "error" : "warning";
  const memory =
    live.connections?.memoryBytes && live.connections.memoryBytes > 0
      ? live.connections.memoryBytes
      : null;
  const started = snapshot.connection.startedAt;
  const startedMs = started ? Date.parse(started) : Number.NaN;
  const elapsed =
    connected && Number.isFinite(startedMs)
      ? Math.max(0, Math.floor((Date.now() - startedMs) / 1000))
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

  const regionTitle = starting
    ? "连接中"
    : network
      ? countryName(network.countryCode)
      : !snapshot.directOnly &&
          snapshot.defaultExitMode === "region" &&
          snapshot.selectedRegion
        ? countryName(snapshot.selectedRegion)
        : "等待核验";
  const heroCountryCode =
    !starting && network?.countryCode
      ? network.countryCode.toUpperCase()
      : !starting &&
          !snapshot.directOnly &&
          snapshot.defaultExitMode === "region" &&
          snapshot.selectedRegion
        ? snapshot.selectedRegion.toUpperCase()
        : null;
  const cityLabel =
    !starting && network?.city && network.city !== regionTitle
      ? network.city
      : null;
  const heroSub = cityLabel
    ? `${cityLabel}${heroCountryCode ? ` · ${heroCountryCode}` : ""}`
    : heroCountryCode || "";
  const ispLabel =
    !starting && network && (network.organization || network.asn)
      ? network.asn
        ? `AS${network.asn}${network.organization ? ` · ${network.organization}` : ""}`
        : network.organization
      : null;

  const firstConn =
    connected && live.connections
      ? (live.connections.leadConnection ?? live.connections.connections?.[0] ?? null)
      : null;
  const formatWhisperExit = (conn: NonNullable<typeof firstConn>) => {
    const raw = conn.exitNode?.trim();
    if (raw) {
      if (raw.toUpperCase() === "DIRECT") return "直连";
      if (raw.toUpperCase() === "REJECT") return "拒绝";
      return raw;
    }
    return conn.countryCode ? countryName(conn.countryCode) : "直连";
  };
  const liveWhisper = liveLabel
    ? liveLabel
    : firstConn
      ? `${firstConn.process ? `${firstConn.process} · ` : ""}${firstConn.host} → ${formatWhisperExit(firstConn)}`
      : connected
        ? snapshot.directOnly
          ? "全部直连运行中"
          : `${snapshot.nodes.filter((n) => n.available).length} 节点就绪`
        : null;

  const activeConnCount =
    connected && live.connections
      ? (live.connections.activeCount ?? live.connections.connections.length)
      : null;

  return (
    <div
      className="page network-overview hz0-overview"
      data-atlas-open={regionsOpen ? "true" : "false"}
      data-conn-state={starting ? "starting" : connected ? "connected" : "disconnected"}
    >
      <div className="hz0-fg">
        {message && (
          <div className={cx("overview-notice hz0-notice", messageTone)}>
            <AlertCircle size={13.5} aria-hidden="true" />
            <span>{message}</span>
            <button
              ref={noticeBtnRef}
              type="button"
              onClick={() =>
                message === snapshot.connection.routingWarning
                  ? onNavigate(routingNoticeDestination(snapshot))
                  : setShowDetails((prev) => !prev)
              }
            >
              {message === snapshot.connection.routingWarning
                ? `查看${routingNoticeDestination(snapshot) === "rules" ? "规则" : "线路"}`
                : "查看详情"}
            </button>
          </div>
        )}

        <div className="hz0-dual-row">
          <section
            className="hz0-hero"
            aria-label={connected && !snapshot.directOnly ? "默认代理出口" : "当前网络出口"}
            title={networkHelp}
          >
            <div className="hz0-status-line">
              <i
                className={cx(
                  "hz0-status-dot",
                  connected && "online",
                  starting && "connecting",
                )}
              />
              <span>
                {connected ? `已连接 · ${uptime}` : `${status} · ${networkDetail}`}
              </span>
            </div>

            <div className="hz0-headline-row">
              <h1>{regionTitle}</h1>
              {heroSub && <span className="hz0-hero-sub">{heroSub}</span>}
            </div>

            <div className="hz0-meta-row">
              <span
                className="hz0-ip"
                title={!starting && network ? network.ip : undefined}
              >
                {starting ? "—" : network?.ip || "—"}
              </span>

              {connected && !snapshot.directOnly && activeExit?.node ? (
                <span className="overview-exit-inline">
                  <button
                    type="button"
                    className="overview-exit-node-btn"
                    title={`前往节点页查看或固定：${activeExit.node}`}
                    onClick={() => onNavigate("nodes")}
                  >
                    <span className="hz0-meta-sep">·</span>
                    <span className="overview-exit-node-label">
                      <span className="overview-exit-node-name">{activeExit.node}</span>
                    </span>
                    <ChevronRight
                      size={12.5}
                      className="overview-exit-node-arrow"
                      aria-hidden="true"
                    />
                  </button>
                  <button
                    type="button"
                    className={cx(
                      "overview-exit-delay-btn",
                      activeExit.delayMs != null ? latencyTone(activeExit.delayMs) : "muted",
                    )}
                    disabled={probingExitDelay}
                    onClick={() => void probeExitDelay(true)}
                    aria-label="刷新当前出口延迟"
                    title={
                      activeExit.checkedAt
                        ? `点击立即重测当前出口延迟 · 上次测于 ${formatRelative(activeExit.checkedAt)}`
                        : "点击立即实测当前出口延迟"
                    }
                  >
                    {probingExitDelay
                      ? "测速中…"
                      : activeExit.delayMs != null
                        ? `${activeExit.delayMs} ms`
                        : "测延迟"}
                  </button>
                </span>
              ) : ispLabel ? (
                <span
                  className="hz0-meta-isp"
                  title={
                    network?.organization ||
                    (network?.asn ? `AS${network.asn}` : undefined)
                  }
                >
                  · {ispLabel}
                </span>
              ) : null}

              <div className="hz0-ip-tools">
                <button
                  className="hz0-icon-btn"
                  type="button"
                  onClick={copyNetworkIp}
                  disabled={starting || !network?.ip}
                  title="复制当前网络出口 IP"
                  aria-label="复制当前网络出口 IP"
                >
                  <Copy size={13} />
                </button>
                <button
                  className="hz0-icon-btn"
                  type="button"
                  onClick={onRefreshNetworkExit}
                  disabled={disabled || checkingExit}
                  title="刷新当前网络出口"
                  aria-label="刷新当前网络出口"
                >
                  {checkingExit ? <Spinner size={13} /> : <RefreshCw size={13} />}
                </button>
              </div>
            </div>
          </section>

          <section className={cx("hz0-tel-col", !connected && "idle")} aria-label="实时网络反馈">
            <div className="hz0-tel-head">
              <div className="hz0-rates">
                <span className="hz0-rate dl">
                  <ArrowDownLeft size={13} aria-hidden="true" />
                  <strong>
                    {formatRate(live.trafficFresh ? live.traffic?.downloadBps : null)}
                  </strong>
                </span>
                <span className="hz0-rate ul">
                  <ArrowUpRight size={13} aria-hidden="true" />
                  <span>
                    {formatRate(live.trafficFresh ? live.traffic?.uploadBps : null)}
                  </span>
                </span>
              </div>

              <div className="hz0-tel-right">
                {liveWhisper && (
                  <span className="hz0-live-whisper" title={liveWhisper}>
                    {liveWhisper}
                  </span>
                )}
                {connected && (
                  <div
                    className="hz0-chart-switch"
                    role="tablist"
                    aria-label="流量视图模式"
                  >
                    {(
                      [
                        { id: "curve", label: "曲线" },
                        { id: "spectrum", label: "频谱" },
                      ] as const
                    ).map((item) => {
                      const active = chartMode === item.id;
                      return (
                        <button
                          key={item.id}
                          type="button"
                          role="tab"
                          aria-selected={active}
                          className={cx(active && "active")}
                          onClick={() => chooseChartMode(item.id)}
                        >
                          {active && (
                            <motion.i
                              layoutId="aura-overview-chart-pill"
                              className="hz0-chart-pill"
                              aria-hidden="true"
                              transition={SPRING_SNAPPY}
                            />
                          )}
                          <span>{item.label}</span>
                        </button>
                      );
                    })}
                  </div>
                )}
              </div>
            </div>

            <div className="hz0-chart-box">
              {chartMode === "spectrum" ? (
                <TrafficSpectrum
                  history={live.history}
                  connected={connected}
                  fresh={live.trafficFresh}
                />
              ) : (
                <TrafficChart
                  history={live.history}
                  connected={connected}
                  fresh={live.trafficFresh}
                />
              )}
            </div>

            <div
              className={cx("hz0-stats-inline", stale && "stale")}
              aria-label="网络统计"
            >
              <Metric label="下载" value={formatTrafficBytes(live.connections?.downloadTotal)} />
              <Metric label="上传" value={formatTrafficBytes(live.connections?.uploadTotal)} />
              <Metric
                label="连接"
                value={activeConnCount != null ? String(activeConnCount) : "—"}
                onClick={connected ? () => onNavigate("connections") : undefined}
                title={connected ? "点击查看实时连接" : undefined}
              />
              <Metric label="内存" value={formatBytes(memory)} />
            </div>
          </section>
        </div>
      </div>

      <AnchoredPopover
        open={showDetails}
        anchorRef={noticeBtnRef}
        title="网络状态详情"
        align="right"
        width={380}
        className="overview-notice-popover"
        onClose={() => setShowDetails(false)}
      >
        <div className="aura-popover-head">
          <div>
            <strong>网络状态详情</strong>
            <small>当前连接的检测与运行信息</small>
          </div>
          <button
            type="button"
            className="icon-button small"
            aria-label="关闭"
            onClick={() => setShowDetails(false)}
          >
            <X size={14} />
          </button>
        </div>
        <p className="overview-notice-details">{message}</p>
      </AnchoredPopover>
    </div>
  );
}

function Metric({
  label,
  value,
  onClick,
  title,
}: {
  label: string;
  value: ReactNode;
  onClick?: () => void;
  title?: string;
}) {
  if (onClick) {
    return (
      <button
        type="button"
        className="hz0-stat-item hz0-stat-btn"
        onClick={onClick}
        title={title}
      >
        <span>{label}</span>
        <strong>{value}</strong>
      </button>
    );
  }
  return (
    <span className="hz0-stat-item">
      <span>{label}</span>
      <strong>{value}</strong>
    </span>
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
    <div className="page welcome-page hz0-overview" data-conn-state="disconnected">
      <section className="welcome-poster hz0-welcome">
        <h2 className="sr-only">欢迎使用 Vela</h2>
        <div className="welcome-poster-head">
          <span className="welcome-mark">
            <BrandMark />
          </span>
          <span className="welcome-badge">VELA · HORIZON ZERO</span>
        </div>
        <h1>从一条线路开始，掌控全局网络出口。</h1>
        <p className="welcome-lead">
          按地区自动调度与实时出口核验的网络工作台。导入订阅或手动添加节点后，内置 Mihomo
          内核将自动完成延迟测速、真实 IP 归属核验与故障切换。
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
  const width = 460;
  const height = 50;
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
    height - 5 - (value / peak) * (height - 11);
  const hasGap = history.some(
    (point, index) =>
      index > 0 &&
      Date.parse(point.updatedAt) - Date.parse(history[index - 1].updatedAt) >
        4000,
  );
  const line = (key: "downloadBps" | "uploadBps") =>
    history
      .map((point, index) => {
        const x = xFor(point);
        const y = yFor(point[key]);
        const gap =
          index > 0 &&
          Date.parse(point.updatedAt) -
            Date.parse(history[index - 1].updatedAt) >
            4000;
        return `${index && !gap ? "L" : "M"}${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(" ");

  const interactive = fresh && connected && history.length > 1;
  const hover =
    interactive && hoverIndex != null ? history[hoverIndex] : null;
  const hoverX = hover ? xFor(hover) : null;
  const hoveredSeconds = hover
    ? Math.max(0, Math.round((end - Date.parse(hover.updatedAt)) / 1000))
    : null;
  const lastPoint = history.length > 1 ? history[history.length - 1] : null;

  return (
    <div
      className={cx(
        "overview-chart",
        !fresh && "inactive",
        interactive && "interactive",
      )}
      role="group"
      tabIndex={interactive ? 0 : -1}
      aria-label="实时流量曲线，可悬停或用左右方向键查看采样点"
      onPointerMove={(event) => {
        if (!interactive) return;
        const rect = event.currentTarget.getBoundingClientRect();
        if (!rect.width) return;
        const targetX =
          Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width)) *
          width;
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
        if (interactive && event.currentTarget.matches(":focus-visible")) {
          setHoverIndex(history.length - 1);
        }
      }}
      onBlur={() => setHoverIndex(null)}
      onKeyDown={(event) => {
        if (!interactive) return;
        if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
          event.preventDefault();
          setHoverIndex((current) => {
            const base = current ?? history.length - 1;
            return Math.max(
              0,
              Math.min(
                history.length - 1,
                base + (event.key === "ArrowLeft" ? -1 : 1),
              ),
            );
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
            <stop offset="0%" stopColor="var(--acid)" stopOpacity=".24" />
            <stop offset="100%" stopColor="var(--acid)" stopOpacity="0" />
          </linearGradient>
        </defs>
        {[17, 36].map((y) => (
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
            {!hasGap && (
              <path
                d={`${line("downloadBps")} L${width},${height} L${Math.max(
                  0,
                  ((Date.parse(history[0].updatedAt) - end + 59000) / 59000) *
                    width,
                ).toFixed(1)},${height} Z`}
                fill={`url(#traffic-${id})`}
              />
            )}
            <path d={line("downloadBps")} className="chart-download" />
            <path d={line("uploadBps")} className="chart-upload" />
            {fresh && connected && lastPoint && !hover && (
              <circle
                cx={xFor(lastPoint)}
                cy={yFor(lastPoint.downloadBps)}
                r="2.8"
                className="chart-hover-dot download"
              />
            )}
          </>
        )}
        {(!fresh || history.length < 2) && (
          <line
            x1="0"
            y1={height - 4}
            x2={width}
            y2={height - 4}
            className="chart-idle-baseline"
          />
        )}
        {hover && hoverX != null && (
          <>
            <line
              x1={hoverX}
              y1="0"
              x2={hoverX}
              y2={height}
              className="chart-hover-line"
            />
            <circle
              cx={hoverX}
              cy={yFor(hover.downloadBps)}
              r="3"
              className="chart-hover-dot download"
            />
            <circle
              cx={hoverX}
              cy={yFor(hover.uploadBps)}
              r="3"
              className="chart-hover-dot upload"
            />
          </>
        )}
      </svg>

      {hover && hoverX != null && (
        <span
          className="overview-chart-tooltip"
          style={{
            left: `${Math.min(86, Math.max(14, (hoverX / width) * 100))}%`,
          }}
        >
          <small>{hoveredSeconds === 0 ? "现在" : `${hoveredSeconds} 秒前`}</small>
          <strong>↓ {formatRate(hover.downloadBps)}</strong>
          <i>↑ {formatRate(hover.uploadBps)}</i>
        </span>
      )}

      {connected && (!fresh || history.length < 2) && (
        <span className="overview-chart-empty">
          {!fresh && history.length
            ? "流量推送中断，正在重连"
            : "等待流量采样…"}
        </span>
      )}
    </div>
  );
});

const TrafficSpectrum = memo(function TrafficSpectrum({
  history,
  connected,
  fresh,
}: {
  history: KernelTraffic[];
  connected: boolean;
  fresh: boolean;
}) {
  const [hoverBucket, setHoverBucket] = useState<number | null>(null);
  const count = 40;
  const width = 460;
  const height = 50;
  const step = width / count;

  const recent = history.slice(-count);
  const pad = Math.max(0, count - recent.length);
  const buckets: Array<KernelTraffic | null> = [
    ...Array.from({ length: pad }, () => null),
    ...recent,
  ];
  const peak = Math.max(
    1024,
    ...recent.map((p) => p.downloadBps + p.uploadBps),
  );
  const interactive = fresh && connected && recent.length > 0;
  const hoverItem =
    interactive && hoverBucket != null ? buckets[hoverBucket] : null;
  const endTs = recent.length
    ? Date.parse(recent[recent.length - 1].updatedAt)
    : 0;
  const hoverSeconds =
    hoverItem && endTs
      ? Math.max(0, Math.round((endTs - Date.parse(hoverItem.updatedAt)) / 1000))
      : null;

  return (
    <div
      className={cx(
        "overview-chart",
        !fresh && "inactive",
        interactive && "interactive",
      )}
      role="group"
      aria-label="实时流量频谱，可悬停查看各时段吞吐"
      onPointerMove={(event) => {
        if (!interactive) return;
        const rect = event.currentTarget.getBoundingClientRect();
        if (!rect.width) return;
        const idx = Math.min(
          count - 1,
          Math.max(0, Math.floor(((event.clientX - rect.left) / rect.width) * count)),
        );
        setHoverBucket(buckets[idx] ? idx : null);
      }}
      onPointerLeave={() => setHoverBucket(null)}
    >
      <svg viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none" aria-hidden="true">
        {buckets.map((point, index) => {
          const total = point ? point.downloadBps + point.uploadBps : 0;
          const norm =
            connected && fresh && point
              ? Math.max(0.14, Math.min(1, total / peak))
              : 0.1;
          const bh = norm * (height - 6);
          const x = index * step + 2;
          const y = height - bh;
          const isPeak = connected && fresh && point != null && norm >= 0.72;
          const isHovered = hoverBucket === index;
          return (
            <rect
              key={index}
              x={x.toFixed(1)}
              y={y.toFixed(1)}
              width={Math.max(4, step - 4.4).toFixed(1)}
              height={bh.toFixed(1)}
              rx="1.6"
              fill={
                connected && point
                  ? isPeak || isHovered
                    ? "var(--accent-primary)"
                    : "var(--acid)"
                  : "var(--faint)"
              }
              fillOpacity={
                connected && point ? (isPeak || isHovered ? 0.96 : 0.78) : 0.28
              }
            />
          );
        })}
      </svg>

      {hoverItem && hoverBucket != null && (
        <span
          className="overview-chart-tooltip"
          style={{
            left: `${Math.min(86, Math.max(14, ((hoverBucket + 0.5) / count) * 100))}%`,
          }}
        >
          <small>{hoverSeconds === 0 ? "现在" : `${hoverSeconds} 秒前`}</small>
          <strong>↓ {formatRate(hoverItem.downloadBps)}</strong>
          <i>↑ {formatRate(hoverItem.uploadBps)}</i>
        </span>
      )}

      {connected && (!fresh || !recent.length) && (
        <span className="overview-chart-empty">
          {!fresh && recent.length
            ? "流量推送中断，正在重连"
            : "等待流量采样…"}
        </span>
      )}
    </div>
  );
});
