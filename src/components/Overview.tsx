import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  AlertCircle,
  ArrowRight,
  Check,
  ChevronUp,
  Compass,
  Copy,
  Info,
  RefreshCw,
  Rss,
  Zap,
} from "lucide-react";
import { api } from "../api";
import BrandMark from "./BrandMark";
import { useKernelLiveContext } from "../context/KernelLiveContext";
import { interactionState, routingNoticeDestination } from "../experience";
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
import type { DockTray, Page } from "./CommandBar";
import type { TelemetryVizMode } from "./TelemetryChamber";
import { AnchoredPopover, Spinner } from "./ui";

function buildMiniBars(history: KernelTraffic[], count = 10): number[] {
  if (!history.length) return Array.from({ length: count }, () => 18);
  const recent = history.slice(-count);
  const peak = Math.max(1024, ...recent.map((p) => p.downloadBps));
  const padded = [
    ...Array.from({ length: Math.max(0, count - recent.length) }, () => 0),
    ...recent.map((p) => p.downloadBps),
  ];
  return padded.map((v) =>
    Math.max(14, Math.min(100, Math.round((v / peak) * 100))),
  );
}

function buildMiniCurve(history: KernelTraffic[]) {
  const recent = history.slice(-16);
  if (recent.length < 2) return { down: "", up: "" };
  const peak = Math.max(
    1024,
    ...recent.flatMap((p) => [p.downloadBps, p.uploadBps]),
  );
  const w = 44;
  const h = 15;
  const makePath = (key: "downloadBps" | "uploadBps") =>
    recent
      .map((p, i) => {
        const x = (i / (recent.length - 1)) * w;
        const y = h - 1.5 - (p[key] / peak) * (h - 3);
        return `${i === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(" ");
  return { down: makePath("downloadBps"), up: makePath("uploadBps") };
}

export default function Overview({
  snapshot,
  busy,
  dockTray,
  onToggleTelemetry,
  vizMode,
  hoveredRegion,
  onNavigate,
  onSetRoutingPolicy,
  onRefreshNetworkExit,
  onToast,
  onActiveLatencyChange,
  notice,
  noticeTone,
}: {
  snapshot: Snapshot;
  busy: string | null;
  dockTray: DockTray;
  onToggleTelemetry: () => void;
  vizMode: TelemetryVizMode;
  hoveredRegion: string | null;
  onHoverRegion: (code: string | null) => void;
  onSelectRegion: (
    code: string,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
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
  const [exitPopoverOpen, setExitPopoverOpen] = useState(false);
  const [ipCopied, setIpCopied] = useState(false);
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
  const exitPopoverRef = useRef<HTMLDivElement>(null);
  const exitInfoBtnRef = useRef<HTMLButtonElement>(null);

  const connected = snapshot.connection.connected;
  const starting = snapshot.connection.starting || busy === "connect";

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      onActiveLatencyChange?.(null);
    };
  }, [onActiveLatencyChange]);

  // Close Exit Details Popover when Dock tray expands or clicking outside / Esc
  useEffect(() => {
    if (dockTray !== "none" && exitPopoverOpen) {
      setExitPopoverOpen(false);
    }
  }, [dockTray, exitPopoverOpen]);

  useEffect(() => {
    if (!exitPopoverOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (
        exitPopoverRef.current?.contains(target) ||
        exitInfoBtnRef.current?.contains(target)
      ) {
        return;
      }
      setExitPopoverOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        setExitPopoverOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [exitPopoverOpen]);

  const probeExitDelay = async (manual = false) => {
    if (!connected || snapshot.directOnly || probingExitRef.current) return;
    const epoch = probeEpochRef.current;
    probingExitRef.current = true;
    if (manual) setProbingExitDelay(true);
    try {
      const res = await api.probeActiveExitDelay();
      if (!mountedRef.current || probeEpochRef.current !== epoch) return;
      setActiveExit((prev) => {
        const sameNode = Boolean(
          res.activeNode && res.activeNode === prev?.node,
        );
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
      if (manual) {
        if (res.error) {
          onToast(`当前出口延迟刷新失败：${res.error}`, "error");
        } else if (res.delayMs != null) {
          onToast(`当前出口实时延迟 ${res.delayMs} ms`);
        }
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
              res.defaultExit.activeNode === prev?.node
                ? (prev?.checkedAt ?? null)
                : null,
          }));
        })
        .catch(() => undefined);
    };
    loadStrategy();
    const strategyTimer = window.setInterval(loadStrategy, 8000);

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
    if (!message && showDetails) setShowDetails(false);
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
      setIpCopied(true);
      window.setTimeout(() => setIpCopied(false), 1400);
      onToast("当前网络出口 IP 已复制");
    } catch {
      onToast("复制失败", "error");
    }
  };

  const miniBars = useMemo(
    () => buildMiniBars(live.history, 10),
    [live.history],
  );
  const miniCurve = useMemo(() => buildMiniCurve(live.history), [live.history]);

  if (!snapshot.nodes.length && !snapshot.directOnly && !connected) {
    return (
      <FirstFlight
        onNavigate={onNavigate}
        onUseDirect={() => onSetRoutingPolicy("direct")}
        busy={busy !== null}
      />
    );
  }

  const originCity = snapshot.directExit?.city || "本地";
  const activeRegionCode =
    !starting &&
    connected &&
    !snapshot.directOnly &&
    snapshot.connection.exitGeo?.countryCode
      ? snapshot.connection.exitGeo.countryCode.toUpperCase()
      : !starting &&
          !snapshot.directOnly &&
          snapshot.defaultExitMode === "region" &&
          snapshot.selectedRegion
        ? snapshot.selectedRegion.toUpperCase()
        : null;
  const activeRegionName = activeRegionCode
    ? countryName(activeRegionCode)
    : "自动择优";

  const activeRegionView = activeRegionCode
    ? snapshot.regions.find(
        (r) => r.code.toUpperCase() === activeRegionCode,
      )
    : undefined;
  const displayNodeName =
    activeExit?.node ||
    activeRegionView?.pinnedNodeName ||
    activeRegionView?.fastestNodeName ||
    null;
  const whisperDestText = displayNodeName
    ? displayNodeName.includes(activeRegionName)
      ? displayNodeName
      : `${activeRegionName} · ${displayNodeName}`
    : activeRegionName;
  const displayDelayMs =
    activeExit?.delayMs ?? activeRegionView?.bestLatencyMs ?? null;
  const delayToneCls = latencyTone(displayDelayMs);

  const ispLabel =
    !starting && network && (network.organization || network.asn)
      ? network.asn
        ? `AS${network.asn}${network.organization ? ` · ${network.organization}` : ""}`
        : network.organization
      : "—";

  const firstConn =
    connected && live.connections
      ? (live.connections.leadConnection ??
        live.connections.connections?.[0] ??
        null)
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
        : `未接管系统流量 · 连接后按${snapshot.connectionMode === "tun" ? " TUN " : "系统代理"}生效`;

  const activeConnCount =
    connected && live.connections
      ? (live.connections.activeCount ?? live.connections.connections.length)
      : null;

  const totalTraffic =
    connected && live.connections
      ? live.connections.downloadTotal + live.connections.uploadTotal
      : null;

  // Bare Typographic Topbar Center Route Whisper (Portaled cleanly into #vela-topbar-center)
  const previewRegion =
    hoveredRegion && hoveredRegion.toUpperCase() !== activeRegionCode
      ? snapshot.regions.find(
          (r) => r.code.toUpperCase() === hoveredRegion.toUpperCase(),
        ) ?? null
      : null;

  const [topbarCenterEl, setTopbarCenterEl] = useState<HTMLElement | null>(() =>
    typeof document !== "undefined"
      ? document.getElementById("vela-topbar-center")
      : null,
  );
  useLayoutEffect(() => {
    const el = document.getElementById("vela-topbar-center");
    if (el) setTopbarCenterEl(el);
  }, []);

  const routeWhisperNode = topbarCenterEl
    ? createPortal(
        <div className="route-whisper" aria-live="polite">
          <i className="whisper-dot" aria-hidden="true" />
          {previewRegion ? (
            <>
              <em className="whisper-preview">预览</em>
              <span className="whisper-sep" aria-hidden="true">
                →
              </span>
              <span className="whisper-link">
                {(() => {
                  const previewLabel = countryName(previewRegion.code);
                  const fast = previewRegion.fastestNodeName;
                  if (!fast) return previewLabel;
                  return fast.includes(previewLabel)
                    ? fast
                    : `${previewLabel} · ${fast}`;
                })()}
              </span>
              {previewRegion.bestLatencyMs != null && (
                <span className="whisper-mono">
                  {previewRegion.bestLatencyMs} ms
                </span>
              )}
            </>
          ) : snapshot.directOnly ? (
            <>
              <span className="whisper-origin">{originCity}</span>
              <span className="whisper-sep" aria-hidden="true">
                ·
              </span>
              <span className="whisper-link is-muted">
                {connected ? "直连模式运行中" : "已设直连模式"}
              </span>
            </>
          ) : (
            <>
              <span className="whisper-origin">{originCity}</span>
              <span className="whisper-sep" aria-hidden="true">
                →
              </span>
              <button
                type="button"
                className={cx("whisper-link", !connected && "is-muted")}
                onClick={() => onNavigate("nodes")}
                title="查看和管理节点"
              >
                {whisperDestText}
              </button>
              {connected && !snapshot.directOnly && (
                <button
                  type="button"
                  className={cx(
                    "whisper-delay-btn overview-exit-delay-btn",
                    delayToneCls,
                  )}
                  disabled={probingExitDelay}
                  onClick={() => void probeExitDelay(true)}
                  title="点击立即实测当前出口延迟"
                >
                  {probingExitDelay
                    ? "测速中…"
                    : displayDelayMs != null
                      ? `${displayDelayMs} ms`
                      : "测延迟"}
                </button>
              )}
              {activeConnCount != null && (
                <>
                  <span className="whisper-sep" aria-hidden="true">
                    ·
                  </span>
                  <button
                    type="button"
                    className="whisper-link is-muted"
                    onClick={() => onNavigate("connections")}
                    title="查看实时活跃连接"
                  >
                    {activeConnCount} 活跃会话
                  </button>
                </>
              )}
            </>
          )}
        </div>,
        topbarCenterEl,
      )
    : null;

  return (
    <div
      className="page network-overview hz0-overview"
      data-atlas-open={dockTray === "region" ? "true" : "false"}
      data-conn-state={
        starting ? "starting" : connected ? "connected" : "disconnected"
      }
    >
      {topbarCenterEl && routeWhisperNode}

      {/* Subtle Actionable Notice Pill (only visible when attention needed) */}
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

      <AnchoredPopover
        open={showDetails && Boolean(message)}
        anchorRef={noticeBtnRef}
        title={messageTone === "error" ? "连接异常详情" : "运行提示详情"}
        onClose={() => setShowDetails(false)}
        width={380}
        align="left"
      >
        <p className="overview-notice-details">{message}</p>
      </AnchoredPopover>

      {/* Symmetrical Bottom-Left 46px Horizon Wing: Live Rates + Mini-Wave -> Morphs Open Dock Chamber B */}
      <div className="map-corner-telemetry">
        <button
          type="button"
          className={cx("tel-wing-btn", dockTray === "telemetry" && "is-open")}
          aria-expanded={dockTray === "telemetry"}
          aria-label="展开实时上下行波形"
          title="展开 / 收起 60 秒实时吞吐波形（微柱 / 曲线）"
          onClick={() => {
            setExitPopoverOpen(false);
            onToggleTelemetry();
          }}
        >
          <span className="corner-speeds">
            <span className="corner-speed is-down">
              <em>↓</em>
              <strong>
                {connected && live.traffic
                  ? formatRate(live.traffic.downloadBps)
                  : "0 B/s"}
              </strong>
            </span>
            <span className="corner-speed is-up">
              <em>↑</em>
              <strong>
                {connected && live.traffic
                  ? formatRate(live.traffic.uploadBps)
                  : "0 B/s"}
              </strong>
            </span>
          </span>

          <span className="mini-viz" aria-hidden="true">
            {vizMode === "bars" ? (
              <span className="mini-bars">
                {miniBars.map((pct, idx) => (
                  <i key={idx} style={{ height: `${connected ? pct : 18}%` }} />
                ))}
              </span>
            ) : (
              <svg viewBox="0 0 44 15" preserveAspectRatio="none">
                {miniCurve.down ? (
                  <>
                    <path d={miniCurve.down} className="mini-curve-stroke" />
                    <path d={miniCurve.up} className="mini-curve-up" />
                  </>
                ) : (
                  <line
                    x1="0"
                    y1="13"
                    x2="44"
                    y2="13"
                    className="mini-curve-stroke"
                    opacity="0.35"
                  />
                )}
              </svg>
            )}
          </span>

          <ChevronUp className="tel-wing-chev" aria-hidden="true" />
        </button>
      </div>

      {/* Symmetrical Bottom-Right 46px Horizon Wing: Exit IP Copy + Origin-Aware Exit Info Popover */}
      <div className="map-corner-exit">
        <button
          type="button"
          className={cx("corner-ip-btn", ipCopied && "is-done")}
          disabled={!network?.ip || starting}
          onClick={() => void copyNetworkIp()}
          title={
            network?.ip
              ? `点击复制出口 IP：${network.ip}`
              : checkingExit
                ? "正在核验出口 IP…"
                : "暂无出口 IP"
          }
        >
          {ipCopied ? (
            <Check size={12.5} aria-hidden="true" />
          ) : (
            <Copy size={12.5} aria-hidden="true" />
          )}
          <span>
            {checkingExit
              ? "核验中…"
              : network?.ip || (connected ? "等待核验" : "未检测")}
          </span>
        </button>

        <button
          ref={exitInfoBtnRef}
          type="button"
          className={cx("corner-info-btn", exitPopoverOpen && "is-active")}
          aria-expanded={exitPopoverOpen}
          aria-label="出口详情与会话统计"
          title="查看当前出口详情、内存与连接统计"
          onClick={() => setExitPopoverOpen((prev) => !prev)}
        >
          <Info size={14} aria-hidden="true" />
        </button>
      </div>

      {/* Origin-Aware Exit Details Popover (Always mounted for instant transitions & DOM telemetry readout) */}
      <div
        ref={exitPopoverRef}
        className={cx("exit-popover", exitPopoverOpen && "is-open")}
        aria-hidden={!exitPopoverOpen}
      >
        <div className="exit-pop-head">
          <strong>
            {connected && !snapshot.directOnly
              ? `${activeRegionName} 出口`
              : "当前网络出口"}
          </strong>
          <div className="exit-pop-head-acts">
            <span
              className={cx(
                "exit-pop-badge",
                starting ? "is-starting" : !connected && "is-idle",
              )}
            >
              {starting
                ? "连接中"
                : connected
                  ? "已接管"
                  : "待命"}
            </span>
            <button
              type="button"
              className="rail-icon-btn"
              disabled={checkingExit || disabled}
              aria-label="刷新出口 IP 与归属"
              title="刷新出口 IP 与归属"
              onClick={onRefreshNetworkExit}
            >
              {checkingExit ? (
                <Spinner size={12} />
              ) : (
                <RefreshCw size={12.5} aria-hidden="true" />
              )}
            </button>
          </div>
        </div>

        <div className="exit-pop-rows" aria-label="网络统计">
          <div className="exit-pop-row">
            <span>{connected ? "出口线路" : "待选线路"}</span>
            <button
              type="button"
              className="exit-pop-link-btn"
              onClick={() => {
                setExitPopoverOpen(false);
                onNavigate("nodes");
              }}
            >
              {displayNodeName || (snapshot.directOnly ? "本地直连" : "自动择优")}
            </button>
          </div>
          <div className="exit-pop-row">
            <span>{connected && !snapshot.directOnly ? "出口 IP" : "本机直连 IP"}</span>
            <strong>{network?.ip || "—"}</strong>
          </div>
          <div className="exit-pop-row">
            <span>运营商 / ASN</span>
            <strong title={ispLabel || undefined}>{ispLabel}</strong>
          </div>
          <div className="exit-pop-row">
            <span>接管与内核</span>
            <strong>
              {snapshot.connectionMode === "tun" ? "TUN" : "系统代理"}
              {memory ? ` · ${formatBytes(memory)}` : ""}
            </strong>
          </div>
          <div className="exit-pop-row">
            <span>活跃连接</span>
            <button
              type="button"
              className="exit-pop-link-btn"
              onClick={() => {
                setExitPopoverOpen(false);
                onNavigate("connections");
              }}
            >
              {activeConnCount != null ? `${activeConnCount} 条` : "0 条"}
            </button>
          </div>
          <div className="exit-pop-row">
            <span>本次累计</span>
            <strong>
              {totalTraffic != null ? formatTrafficBytes(totalTraffic) : "—"}
            </strong>
          </div>
          <div className="exit-pop-row">
            <span>已运行时长</span>
            <strong>
              {uptime}
              {network?.checkedAt
                ? ` · 核验 ${formatRelative(network.checkedAt)}`
                : ""}
            </strong>
          </div>
        </div>

        <div className="exit-pop-lead">
          <span className="hz0-live-whisper" title={liveWhisper}>
            {liveWhisper}
          </span>
          {connected && displayDelayMs != null && (
            <strong>{displayDelayMs} ms</strong>
          )}
        </div>

        <div className="exit-pop-foot">
          <button
            type="button"
            className="text-button"
            disabled={!network?.ip || starting}
            onClick={() => void copyNetworkIp()}
          >
            <Copy size={12.5} aria-hidden="true" />
            {connected && !snapshot.directOnly ? "复制出口 IP" : "复制本机 IP"}
          </button>
          <button
            type="button"
            className="text-button"
            onClick={() => {
              setExitPopoverOpen(false);
              onNavigate("nodes");
            }}
          >
            管理节点 →
          </button>
        </div>
      </div>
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
    <div className="welcome-page">
      <section className="welcome-poster hz0-welcome" aria-label="首次使用引导">
        <div className="welcome-poster-head">
          <span className="welcome-mark" aria-hidden="true">
            <BrandMark />
          </span>
          <span className="welcome-badge">VELA · READY FOR FLIGHT</span>
        </div>

        <h1>导入节点或订阅，核验出口后即可一键接管</h1>
        <p className="welcome-lead">
          Vela 会自动识别各线路的真实落地国家与连接延迟，只启用实测可用的节点。支持系统代理与
          TUN 虚拟网卡双模式。
        </p>

        <div className="welcome-protocols" aria-label="支持的代理协议">
          {[
            "VLESS Reality",
            "Hysteria2",
            "TUIC v5",
            "AnyTLS",
            "Trojan",
            "Shadowsocks",
            "VMess",
            "WireGuard",
          ].map((proto) => (
            <span key={proto}>{proto}</span>
          ))}
        </div>

        <ol className="welcome-steps">
          <li>
            <span className="welcome-step-number">01 · 导入线路</span>
            <strong>
              <Rss size={14} aria-hidden="true" />
              订阅链接或单条分享配置
            </strong>
            <small>支持远程订阅差量更新，以及本地手动节点独立维护。</small>
          </li>
          <li>
            <span className="welcome-step-number">02 · 出口核验</span>
            <strong>
              <Compass size={14} aria-hidden="true" />
              自动检测真实 IP 与可用延迟
            </strong>
            <small>按国家/地区归类管理，支持链式多跳与单节点解锁检测。</small>
          </li>
          <li>
            <span className="welcome-step-number">03 · 一键接管</span>
            <strong>
              <Zap size={14} aria-hidden="true" />
              系统代理或 TUN 自由切换
            </strong>
            <small>底部 Dock 一键切换地区并接管网络，实时透视每条连接轨迹。</small>
          </li>
        </ol>

        <div className="welcome-actions">
          <button
            type="button"
            className="button primary"
            disabled={busy}
            onClick={() => onNavigate("subscriptions")}
          >
            前往导入订阅或节点
            <ArrowRight size={14} aria-hidden="true" />
          </button>
          <button
            type="button"
            className="button ghost"
            disabled={busy}
            onClick={onUseDirect}
          >
            仅使用直连模式进入
          </button>
        </div>

        <p className="welcome-footnote">
          配置本地加密与权限隔离 · 默认仅本机生效，可按需配置加密备份与 WebDAV / iCloud 同步。
        </p>
      </section>
    </div>
  );
}
