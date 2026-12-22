import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type Dispatch,
  type SetStateAction,
} from "react";
import { createPortal } from "react-dom";
import {
  AlertCircle,
  ArrowRight,
  Check,
  ChevronRight,
  Compass,
  Copy,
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
  RoutingPolicy,
  Snapshot,
} from "../types";
import {
  countryName,
  cx,
  formatRelative,
  latencyTone,
} from "../utils";
import type { DockTray, Page } from "./CommandBar";
import OverviewTelemetry from "./OverviewTelemetry";
import { AnchoredPopover, Spinner } from "./ui";

const shortZhRegions = new Intl.DisplayNames(["zh-CN"], {
  type: "region",
  style: "short",
});
const shortEnRegions = new Intl.DisplayNames(["en"], {
  type: "region",
  style: "short",
});

function shortRegionTitle(code?: string | null): string {
  if (!code) return "未知地区";
  const upper = code.toUpperCase();
  try {
    return shortZhRegions.of(upper) || countryName(upper);
  } catch {
    return countryName(upper);
  }
}

function shortEnglishRegion(code?: string | null): string {
  if (!code) return "";
  const upper = code.toUpperCase();
  try {
    return shortEnRegions.of(upper) || "";
  } catch {
    return "";
  }
}

export type ActiveExitState = {
  contextKey: string;
  node: string | null;
  countryCode: string | null;
  delayMs: number | null;
  checkedAt?: string | null;
};

export default function Overview({
  snapshot,
  busy,
  dockTray,
  hoveredRegion,
  onNavigate,
  onSetRoutingPolicy,
  onRefreshNetworkExit,
  onToast,
  activeExit,
  exitContextKey,
  onActiveExitChange,
  notice,
  noticeTone,
}: {
  snapshot: Snapshot;
  busy: string | null;
  dockTray: DockTray;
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
  activeExit: ActiveExitState | null;
  exitContextKey: string | null;
  onActiveExitChange: Dispatch<SetStateAction<ActiveExitState | null>>;
  notice?: string | null;
  noticeTone: "error" | "warning";
}) {
  const live = useKernelLiveContext();
  const [showDetails, setShowDetails] = useState(false);
  const [ipCopied, setIpCopied] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [probingExitDelay, setProbingExitDelay] = useState(false);
  const [exitProbeFailures, setExitProbeFailures] = useState(0);
  const probingExitRef = useRef(false);
  const probeEpochRef = useRef(0);
  const mountedRef = useRef(true);
  const noticeBtnRef = useRef<HTMLButtonElement>(null);

  const connected = snapshot.connection.connected;
  const starting = snapshot.connection.starting || busy === "connect";

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // Keep the live uptime clock ticking smoothly once per second while connected.
  useEffect(() => {
    if (!connected) return;
    setNowMs(Date.now());
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [connected]);

  // Portal anchor in topbar center (used only for map-pin hover preview so the
  // topbar stays calm and never duplicates the bottom-left hero).
  const [topbarCenterEl, setTopbarCenterEl] = useState<HTMLElement | null>(() =>
    typeof document !== "undefined"
      ? document.getElementById("vela-topbar-center")
      : null,
  );
  useLayoutEffect(() => {
    const el = document.getElementById("vela-topbar-center");
    if (el) setTopbarCenterEl(el);
  }, []);

  const probeExitDelay = async (manual = false) => {
    const ctx = exitContextKey;
    if (!connected || snapshot.directOnly || !ctx || probingExitRef.current) return;
    const epoch = probeEpochRef.current;
    probingExitRef.current = true;
    if (manual) setProbingExitDelay(true);
    try {
      const res = await api.probeActiveExitDelay();
      if (!mountedRef.current || probeEpochRef.current !== epoch) return;
      setExitProbeFailures(res.error ? (res.consecutiveFailures ?? 0) : 0);
      onActiveExitChange((prev) => {
        const cur = prev?.contextKey === ctx ? prev : null;
        const sameNode = Boolean(
          res.activeNode && res.activeNode === cur?.node,
        );
        return {
          contextKey: ctx,
          node: res.activeNode ?? cur?.node ?? null,
          countryCode:
            res.countryCode ?? (sameNode ? (cur?.countryCode ?? null) : null),
          delayMs: res.delayMs ?? (sameNode ? (cur?.delayMs ?? null) : null),
          checkedAt:
            res.delayMs != null
              ? res.checkedAt
              : sameNode
                ? (cur?.checkedAt ?? null)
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

  const probeExitDelayRef = useRef(probeExitDelay);
  probeExitDelayRef.current = probeExitDelay;

  useEffect(() => {
    probeEpochRef.current += 1;
    setExitProbeFailures(0);
    if (!connected || snapshot.directOnly || !exitContextKey) {
      return;
    }
    let active = true;
    const ctx = exitContextKey;
    const epoch = probeEpochRef.current;
    const loadStrategy = () => {
      void api
        .strategyExits([])
        .then((res) => {
          if (!active || probeEpochRef.current !== epoch) return;
          onActiveExitChange((prev) => {
            const cur = prev?.contextKey === ctx ? prev : null;
            const nextNode = res.defaultExit.activeNode ?? null;
            const sameNode = Boolean(nextNode && nextNode === cur?.node);
            return {
              contextKey: ctx,
              node: nextNode,
              countryCode:
                res.defaultExit.countryCode ??
                (sameNode ? (cur?.countryCode ?? null) : null),
              delayMs:
                sameNode && cur?.delayMs != null
                  ? (res.defaultExit.delayMs ?? cur.delayMs)
                  : (res.defaultExit.delayMs ?? null),
              checkedAt: sameNode ? (cur?.checkedAt ?? null) : null,
            };
          });
        })
        .catch(() => undefined);
    };
    loadStrategy();
    const strategyTimer = window.setInterval(loadStrategy, 8000);
    return () => {
      active = false;
      window.clearInterval(strategyTimer);
    };
  }, [connected, snapshot.directOnly, exitContextKey, onActiveExitChange]);

  useEffect(() => {
    if (!connected || snapshot.directOnly || !exitContextKey || !live.visible) {
      return;
    }
    let active = true;
    const epoch = probeEpochRef.current;
    const probeInitialTimer = window.setTimeout(() => {
      if (active && probeEpochRef.current === epoch) {
        void probeExitDelayRef.current(false);
      }
    }, 600);
    const probeIntervalTimer = window.setInterval(() => {
      if (active && probeEpochRef.current === epoch) {
        void probeExitDelayRef.current(false);
      }
    }, 25000);
    return () => {
      active = false;
      window.clearTimeout(probeInitialTimer);
      window.clearInterval(probeIntervalTimer);
    };
  }, [connected, snapshot.directOnly, exitContextKey, live.visible]);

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
  const exitProbeWarning =
    connected && !snapshot.directOnly && exitProbeFailures >= 3
      ? `当前出口连续 ${exitProbeFailures} 次探测超时，建议切换地区或重新测速`
      : null;
  const message =
    notice ||
    exitError ||
    live.error ||
    (scanning
      ? `正在核验节点 ${snapshot.scan.done} / ${snapshot.scan.total}，完成后可切换地区`
      : stale
        ? "实时推送暂时中断，统计为上次收到的结果"
        : exitProbeWarning);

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
      ? Math.max(0, Math.floor((nowMs - startedMs) / 1000))
      : null;
  const uptime =
    elapsed == null
      ? null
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

  if (!snapshot.nodes.length && !snapshot.directOnly && !connected) {
    return (
      <FirstFlight
        onNavigate={onNavigate}
        onUseDirect={() => onSetRoutingPolicy("direct")}
        busy={busy !== null}
      />
    );
  }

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

  const activeRegionView = activeRegionCode
    ? snapshot.regions.find(
        (r) => r.code.toUpperCase() === activeRegionCode,
      )
    : undefined;

  // Hero always truthfully shows the current active network exit:
  // connected proxy -> exitGeo (fallback selectedRegion); disconnected -> directExit.
  const heroCode =
    !starting && network?.countryCode
      ? network.countryCode.toUpperCase()
      : activeRegionCode;

  const regionTitle = starting
    ? "连接中"
    : network?.countryCode
      ? shortRegionTitle(network.countryCode)
      : !snapshot.directOnly && activeRegionCode
        ? shortRegionTitle(activeRegionCode)
        : snapshot.directOnly
          ? "本机直连"
          : "自动择优";

  const enName = shortEnglishRegion(heroCode);
  const rawCity = !starting ? network?.city?.trim() || "" : "";
  const cityDistinct =
    rawCity &&
    rawCity.toLowerCase() !== regionTitle.toLowerCase() &&
    rawCity.toLowerCase() !== enName.toLowerCase();
  const heroSub = starting
    ? ""
    : cityDistinct
      ? `${rawCity}${heroCode ? ` · ${heroCode}` : ""}`
      : enName && enName.toUpperCase() !== heroCode
        ? `${enName}${heroCode ? ` · ${heroCode}` : ""}`
        : heroCode || enName || "";

  const pinnedNode =
    activeRegionView?.pinnedNodeId && !activeRegionView.pinnedNodeUnavailable
      ? snapshot.nodes.find((n) => n.id === activeRegionView.pinnedNodeId)
      : undefined;
  const displayNodeName =
    activeExit?.node ||
    activeRegionView?.pinnedNodeName ||
    activeRegionView?.fastestNodeName ||
    null;
  const displayDelayMs =
    activeExit?.delayMs ??
    (activeRegionView?.pinnedNodeId && !activeRegionView.pinnedNodeUnavailable
      ? (pinnedNode?.latencyMs ?? null)
      : (activeRegionView?.bestLatencyMs ?? null));
  const delayToneCls = latencyTone(displayDelayMs);

  const ispLabel =
    !starting && network && (network.organization || network.asn)
      ? network.asn
        ? `AS${network.asn}${network.organization ? ` · ${network.organization}` : ""}`
        : network.organization
      : null;

  const modeText = snapshot.connectionMode === "tun" ? "TUN" : "系统代理";
  const statusLineText = starting
    ? `正在建立${modeText}连接…`
    : connected
      ? snapshot.directOnly
        ? `直连运行中${uptime ? ` · ${uptime}` : ""}`
        : `已连接${uptime ? ` · ${uptime}` : ""}`
      : `待命 · 本机直连 · ${modeText}`;

  const activeConnCount =
    connected && live.connections
      ? (live.connections.activeCount ?? live.connections.connections.length)
      : null;

  // Map-pin hover preview whisper in topbar center (keeps topbar completely empty at rest).
  const previewRegion =
    hoveredRegion && hoveredRegion.toUpperCase() !== activeRegionCode
      ? snapshot.regions.find(
          (r) => r.code.toUpperCase() === hoveredRegion.toUpperCase(),
        ) ?? null
      : null;

  const previewNode =
    topbarCenterEl && previewRegion
      ? createPortal(
          <div className="route-whisper" aria-live="polite">
            <i className="whisper-dot" aria-hidden="true" />
            <em className="whisper-preview">预览</em>
            <span className="whisper-sep" aria-hidden="true">
              →
            </span>
            <span className="whisper-link">
              {(() => {
                const label = shortRegionTitle(previewRegion.code);
                const fast = previewRegion.fastestNodeName;
                if (!fast) return label;
                return fast.includes(label) ? fast : `${label} · ${fast}`;
              })()}
            </span>
            {previewRegion.bestLatencyMs != null && (
              <span className="whisper-mono">
                {previewRegion.bestLatencyMs} ms
              </span>
            )}
          </div>,
          topbarCenterEl,
        )
      : null;

  const ipTooltip = [
    network?.ip,
    ispLabel,
    network?.checkedAt ? `核验 ${formatRelative(network.checkedAt)}` : null,
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <div
      className="page network-overview hz0-overview"
      data-atlas-open={dockTray !== "none" ? "true" : "false"}
      data-conn-state={
        starting ? "starting" : connected ? "connected" : "disconnected"
      }
    >
      {previewNode}

      {/* Subtle Actionable Notice Pill (only visible when attention needed) */}
      {message && (
        <div className={cx("overview-notice hz0-notice", messageTone)}>
          <AlertCircle size={13.5} aria-hidden="true" />
          <span title={message}>{message}</span>
          <button
            ref={noticeBtnRef}
            type="button"
            onClick={() =>
              message === snapshot.connection.routingWarning
                ? onNavigate(routingNoticeDestination(snapshot))
                : message === exitProbeWarning
                  ? onNavigate("nodes")
                  : setShowDetails((prev) => !prev)
            }
          >
            {message === snapshot.connection.routingWarning
              ? `查看${routingNoticeDestination(snapshot) === "settings" ? "设置" : routingNoticeDestination(snapshot) === "rules" ? "规则" : "节点"}`
              : message === exitProbeWarning
                ? "查看节点"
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
        align="right"
      >
        <p className="overview-notice-details">{message}</p>
      </AnchoredPopover>

      {/* Frameless Dual-Horizon directly on the map canvas, cleanly above the centered Dock */}
      <div className="hz0-fg">
        <div className="hz0-dual-row">
          <section
            className="hz0-hero"
            aria-label={
              connected && !snapshot.directOnly ? "默认代理出口" : "当前网络出口"
            }
          >
            <div className="hz0-status-line">
              <i
                className={cx(
                  "hz0-status-dot",
                  connected && "online",
                  starting && "connecting",
                )}
                aria-hidden="true"
              />
              <span>{statusLineText}</span>
            </div>

            <div className="hz0-headline-row">
              <h1 title={regionTitle}>{regionTitle}</h1>
              {heroSub && (
                <span className="hz0-hero-sub" title={heroSub}>
                  {heroSub}
                </span>
              )}
            </div>

            <div className="hz0-meta-row">
              <span className="hz0-ip" title={ipTooltip || undefined}>
                {checkingExit
                  ? "核验中…"
                  : network?.ip || (connected ? "等待核验" : "—")}
              </span>

              {connected && !snapshot.directOnly && displayNodeName ? (
                <>
                  <span className="hz0-meta-sep" aria-hidden="true">
                    ·
                  </span>
                  <button
                    type="button"
                    className="overview-exit-node-btn"
                    title={`查看或管理节点：${displayNodeName}`}
                    onClick={() => onNavigate("nodes")}
                  >
                    <span className="overview-exit-node-name">
                      {displayNodeName}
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
                </>
              ) : ispLabel ? (
                <>
                  <span className="hz0-meta-sep" aria-hidden="true">
                    ·
                  </span>
                  <span className="hz0-meta-isp" title={ispLabel}>
                    {ispLabel}
                  </span>
                </>
              ) : null}

              {(snapshot.defaultOutboundInterface || snapshot.osOutboundInterface) && (
                <>
                  <span className="hz0-meta-sep" aria-hidden="true">
                    ·
                  </span>
                  <button
                    type="button"
                    className={cx(
                      "overview-nic-chip",
                      snapshot.defaultOutboundInterface && "is-locked",
                    )}
                    title={
                      snapshot.defaultOutboundInterface
                        ? `当前锁定默认出站网卡：${snapshot.defaultOutboundInterface}（点击前往设置调整）`
                        : `当前跟随系统默认网卡：${snapshot.osOutboundInterface}（点击前往设置调整）`
                    }
                    onClick={() => onNavigate("settings")}
                  >
                    {snapshot.defaultOutboundInterface
                      ? `网卡 ${snapshot.defaultOutboundInterface}`
                      : `系统 ${snapshot.osOutboundInterface}`}
                  </button>
                </>
              )}

              <div className="hz0-ip-tools">
                <button
                  className={cx("hz0-icon-btn", ipCopied && "is-done")}
                  type="button"
                  onClick={() => void copyNetworkIp()}
                  disabled={starting || !network?.ip}
                  title={
                    network?.ip
                      ? `复制当前出口 IP：${network.ip}`
                      : "暂无出口 IP"
                  }
                  aria-label="复制当前网络出口 IP"
                >
                  {ipCopied ? <Check size={12.5} /> : <Copy size={12.5} />}
                </button>
                <button
                  className="hz0-icon-btn"
                  type="button"
                  onClick={onRefreshNetworkExit}
                  disabled={disabled || checkingExit}
                  title="刷新当前网络出口 IP 与归属"
                  aria-label="刷新当前网络出口"
                >
                  {checkingExit ? (
                    <Spinner size={12.5} />
                  ) : (
                    <RefreshCw size={12.5} />
                  )}
                </button>
              </div>
            </div>
          </section>

          <OverviewTelemetry
            connected={connected}
            fresh={live.trafficFresh}
            stale={stale}
            history={live.history}
            liveTraffic={live.traffic}
            downloadTotal={
              connected ? (live.connections?.downloadTotal ?? null) : null
            }
            uploadTotal={
              connected ? (live.connections?.uploadTotal ?? null) : null
            }
            activeConnCount={activeConnCount}
            memoryBytes={memory}
            liveStatus={liveLabel}
            onOpenConnections={() => onNavigate("connections")}
          />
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
          Vela 会自动识别各节点的真实落地国家与连接延迟，只启用实测可用的节点。支持系统代理与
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
            <span className="welcome-step-number">01 · 导入节点</span>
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
