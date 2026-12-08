import {
  memo,
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import {
  Activity,
  AlertCircle,
  Check,
  ChevronUp,
  Compass,
  GitBranch,
  Globe2,
  Layers,
  LoaderCircle,
  Power,
  ShieldCheck,
  SlidersHorizontal,
  X,
  type LucideIcon,
} from "lucide-react";
import { useKernelLiveContext } from "../context/KernelLiveContext";
import { useOptionalSpatialStage } from "../context/SpatialStageContext";
import { interactionState } from "../experience";
import {
  VELA_EASE_OUT,
  VELA_SPRING_DECK,
  VELA_SPRING_STAGE,
  VELA_SPRING_TACTILE,
  velaToastVariants,
} from "../motion";
import type { ActionErrorHandler, Snapshot } from "../types";
import { countryName, cx, selectedRegion } from "../utils";
import RegionPanel from "./RegionPanel";
import TelemetryChamber, { type TelemetryVizMode } from "./TelemetryChamber";
import { Spinner } from "./ui";

export type Page =
  | "overview"
  | "connections"
  | "nodes"
  | "rules"
  | "subscriptions"
  | "settings";

export type DockTray = "none" | "region" | "telemetry";

const NAV_ITEMS: Array<{ id: Page; label: string; icon: LucideIcon }> = [
  { id: "overview", label: "概览", icon: Compass },
  { id: "connections", label: "连接", icon: Activity },
  { id: "nodes", label: "节点", icon: Globe2 },
  { id: "rules", label: "规则", icon: GitBranch },
  { id: "subscriptions", label: "订阅", icon: Layers },
  { id: "settings", label: "设置", icon: SlidersHorizontal },
];

const PINNED_STORAGE_KEY = "vela.pinnedQuickRegions";

function loadPinnedCodes(): string[] {
  try {
    const raw = window.localStorage.getItem(PINNED_STORAGE_KEY);
    if (!raw) return ["JP", "HK", "SG", "US"];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed)
      ? parsed
          .filter((c): c is string => typeof c === "string")
          .map((c) => c.toUpperCase())
      : ["JP", "HK", "SG", "US"];
  } catch {
    return ["JP", "HK", "SG", "US"];
  }
}

const CommandBar = memo(function CommandBar({
  snapshot,
  page,
  busyAction,
  onNavigate,
  onConnect,
  onDisconnect,
  dockTray,
  onDockTrayChange,
  vizMode,
  onVizModeChange,
  onSelectRegion,
  onSelectAuto,
  onTestDelays,
  hoveredRegion: _hoveredRegion,
  onHoverRegion,
}: {
  snapshot: Snapshot;
  page: Page;
  busyAction: string | null;
  onNavigate: (page: Page) => void;
  onConnect: () => void;
  onDisconnect: () => void;
  dockTray: DockTray;
  onDockTrayChange: (tray: DockTray) => void;
  vizMode: TelemetryVizMode;
  onVizModeChange: (mode: TelemetryVizMode) => void;
  onSelectRegion: (
    code: string,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
  onSelectAuto: (onError?: ActionErrorHandler) => Promise<boolean>;
  onTestDelays?: () => Promise<boolean>;
  hoveredRegion?: string | null;
  onHoverRegion?: (code: string | null) => void;
}) {
  const stage = useOptionalSpatialStage();
  const live = useKernelLiveContext();
  const reducedMotion = useReducedMotion();
  const islandPrompt = stage?.islandPrompt ?? null;
  const islandToast = stage?.islandToast ?? null;
  const chainActive = Boolean(stage?.chainStage?.active);
  const workbenchActive = (stage?.workbenchDepth ?? 0) > 0;

  const dockRef = useRef<HTMLElement>(null);
  const islandRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const promptRef = useRef<HTMLDivElement>(null);

  const [pinnedCodes, setPinnedCodes] = useState<string[]>(loadPinnedCodes);

  const effectiveTray: "none" | "region" | "telemetry" | "prompt" = islandPrompt
    ? "prompt"
    : dockTray;
  const regionExpanded = effectiveTray === "region";
  const telemetryExpanded = effectiveTray === "telemetry";

  const closeTray = useCallback(
    (restoreFocus = false) => {
      onDockTrayChange("none");
      onHoverRegion?.(null);
      if (restoreFocus) triggerRef.current?.focus({ preventScroll: true });
    },
    [onDockTrayChange, onHoverRegion],
  );

  // Auto-collapse region/telemetry tray when a Living Island prompt opens
  useEffect(() => {
    if (islandPrompt && dockTray !== "none") {
      onDockTrayChange("none");
      onHoverRegion?.(null);
    }
  }, [islandPrompt, dockTray, onDockTrayChange, onHoverRegion]);

  // Focus first action button when a new Island prompt arrives
  const islandPromptId = islandPrompt?.id ?? null;
  useEffect(() => {
    if (!islandPromptId) return;
    const raf = window.requestAnimationFrame(() => {
      const btn = promptRef.current?.querySelector<HTMLElement>(
        "button:not(:disabled)",
      );
      (btn ?? promptRef.current)?.focus({ preventScroll: true });
    });
    return () => window.cancelAnimationFrame(raf);
  }, [islandPromptId]);

  // Escape dismissal for Island Prompt
  useEffect(() => {
    if (!islandPrompt) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      if (islandPrompt.canClose === false) return;
      event.preventDefault();
      event.stopPropagation();
      islandPrompt.onClose();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [islandPrompt]);

  // Outside click / Escape dismissal for Region Rail & Telemetry Chamber
  useEffect(() => {
    if (effectiveTray !== "region" && effectiveTray !== "telemetry") return;
    const outside = (event: PointerEvent) => {
      const target = event.target as HTMLElement | null;
      if (dockRef.current?.contains(target)) return;
      if (target?.closest(".map-corner-telemetry")) return;
      closeTray(false);
    };
    const onEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      event.preventDefault();
      closeTray(effectiveTray === "region");
    };
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", onEscape);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("keydown", onEscape);
    };
  }, [effectiveTray, closeTray]);

  const togglePin = useCallback((code: string) => {
    const upper = code.toUpperCase();
    setPinnedCodes((current) => {
      const exists = current.includes(upper);
      const next = exists
        ? current.filter((c) => c !== upper)
        : [upper, ...current.filter((c) => c !== upper)].slice(0, 6);
      try {
        window.localStorage.setItem(PINNED_STORAGE_KEY, JSON.stringify(next));
      } catch {
        // Ignore storage errors.
      }
      return next;
    });
  }, []);

  const handleIslandPointerMove = (event: ReactMouseEvent<HTMLDivElement>) => {
    const el = islandRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    if (!rect.width) return;
    const pct = Math.max(
      0,
      Math.min(100, ((event.clientX - rect.left) / rect.width) * 100),
    );
    el.style.setProperty("--mx", `${pct.toFixed(1)}%`);
  };

  const autoExit = snapshot.defaultExitMode === "auto";
  const autoCount = snapshot.nodes.filter((node) => node.available).length;
  const region = selectedRegion(snapshot);
  const directOnly = snapshot.directOnly;
  const code = autoExit
    ? undefined
    : region?.code || snapshot.selectedRegion || undefined;
  const connected = snapshot.connection.connected;
  const starting = snapshot.connection.starting;
  const scanning = snapshot.scan.running;
  const blockingScan = scanning && !snapshot.scan.background;
  const { canDisconnect } = interactionState(snapshot, busyAction);
  const modeLabel = snapshot.connectionMode === "tun" ? "TUN" : "系统代理";
  const connecting = starting || busyAction === "connect";
  const disconnecting = busyAction === "disconnect";
  const controlBusy = connecting || disconnecting;

  const routeTitle = autoExit
    ? `全部节点 · 自动${directOnly ? " · 预设" : ""}`
    : directOnly
      ? code
        ? `${countryName(code)} · 预设`
        : "代理地区尚未预设"
      : region
        ? `${countryName(region.code)} · ${region.pinnedNodeUnavailable ? "固定不可用" : region.pinnedNodeId ? "固定" : "自动"}`
        : code
          ? `${countryName(code)} · 暂不可用`
          : "尚未选择地区";

  const connectSub = disconnecting
    ? "恢复设置"
    : connecting
      ? `启动${modeLabel}`
      : !connected && blockingScan
        ? "测速中"
        : !connected && scanning
          ? "可先连接"
          : null;

  const shortcutMod = snapshot.platform.startsWith("macos") ? "⌘" : "Ctrl+";
  const dockHidden = (chainActive || workbenchActive) && !islandPrompt;

  const memoryBytes =
    live.connections?.memoryBytes && live.connections.memoryBytes > 0
      ? live.connections.memoryBytes
      : null;

  const toastNode = (
    <AnimatePresence mode="popLayout">
      {islandToast && (
        <motion.div
          key={islandToast.id}
          className={cx("toast aura-island-toast", islandToast.tone)}
          role="status"
          variants={velaToastVariants}
          initial="initial"
          animate="animate"
          exit="exit"
        >
          <span className="toast-icon">
            {islandToast.tone === "error" ? (
              <AlertCircle size={14} />
            ) : (
              <Check size={14} />
            )}
          </span>
          <span>{islandToast.message}</span>
          <button
            type="button"
            className="toast-close"
            onClick={islandToast.onClose}
            aria-label="关闭提示"
          >
            <X size={13} />
          </button>
        </motion.div>
      )}
    </AnimatePresence>
  );

  return (
    <>
      {/* Detached Toast Slot when Dock is hidden behind a Right Drawer or Chain Studio */}
      {dockHidden && (
        <div className="aura-detached-toast-slot">{toastNode}</div>
      )}

      <div
        className={cx(
          "command-scrim",
          (regionExpanded || Boolean(islandPrompt)) && "visible",
          page === "overview" && "on-overview",
        )}
        onClick={() => {
          if (islandPrompt && islandPrompt.canClose !== false) {
            islandPrompt.onClose();
          } else {
            closeTray(false);
          }
        }}
        aria-hidden="true"
      />

      <motion.footer
        ref={dockRef}
        className={cx(
          "command-bar command-dock",
          regionExpanded && "expanded",
          telemetryExpanded && "telemetry-open",
          islandPrompt && "prompt-active",
          page === "overview" && "on-overview",
        )}
        animate={{
          y: dockHidden ? 72 : 0,
          opacity: dockHidden ? 0 : 1,
        }}
        transition={VELA_SPRING_STAGE}
        style={{ pointerEvents: dockHidden ? "none" : undefined }}
      >
        {/* Integrated Luminous Toast Crown floating cleanly above Dock */}
        {!dockHidden && (
          <div
            className={cx(
              "aura-island-toast-slot",
              effectiveTray !== "none" && "is-top-detached",
            )}
          >
            {toastNode}
          </div>
        )}

        {/* GPU-Composited Floating Deck anchored cleanly above Rock-Steady Dock */}
        <AnimatePresence mode="wait">
          {effectiveTray !== "none" && (
            <motion.div
              key={effectiveTray}
              className={cx(
                "dock-floating-deck",
                effectiveTray === "prompt" &&
                  islandPrompt &&
                  `tone-${islandPrompt.tone}`,
              )}
              initial={
                reducedMotion
                  ? { opacity: 0 }
                  : { opacity: 0, y: 16, scale: 0.965 }
              }
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={
                reducedMotion
                  ? { opacity: 0, transition: { duration: 0.14 } }
                  : {
                      opacity: 0,
                      y: 12,
                      scale: 0.97,
                      transition: {
                        duration: 0.2,
                        ease: VELA_EASE_OUT,
                      },
                    }
              }
              transition={
                reducedMotion ? { duration: 0.14 } : VELA_SPRING_DECK
              }
              style={{ transformOrigin: "bottom center" }}
            >
              {regionExpanded && (
                <RegionPanel
                  regions={snapshot.regions}
                  selected={autoExit ? null : snapshot.selectedRegion}
                  autoExit={autoExit}
                  autoCount={autoCount}
                  pinnedCodes={pinnedCodes}
                  onTogglePin={togglePin}
                  onTestDelays={onTestDelays}
                  busyScan={busyAction === "delay-test"}
                  onSelectAuto={onSelectAuto}
                  active={regionExpanded}
                  busy={Boolean(busyAction) || blockingScan || starting}
                  directOnly={directOnly}
                  onSelect={onSelectRegion}
                  onHoverRegion={onHoverRegion}
                  onClosed={() => closeTray(true)}
                />
              )}

              {telemetryExpanded && (
                <TelemetryChamber
                  open={telemetryExpanded}
                  renderOverviewCurve={page === "overview"}
                  vizMode={vizMode}
                  onVizModeChange={onVizModeChange}
                  connected={connected}
                  fresh={live.trafficFresh}
                  history={live.history}
                  liveTraffic={live.traffic}
                  memoryBytes={memoryBytes}
                  onClose={() => closeTray(false)}
                />
              )}

              {islandPrompt && (
                <div
                  ref={promptRef}
                  tabIndex={-1}
                  role="dialog"
                  aria-modal="true"
                  aria-label={islandPrompt.title}
                  className="dock-chamber is-prompt aura-island-prompt"
                >
                  <div className="aura-island-prompt-main">
                    <span
                      className={cx(
                        "aura-island-prompt-orb",
                        islandPrompt.tone,
                      )}
                      aria-hidden="true"
                    >
                      {islandPrompt.tone === "info" ? (
                        <ShieldCheck size={15} />
                      ) : (
                        <AlertCircle size={15} />
                      )}
                    </span>
                    <div className="aura-island-prompt-copy">
                      <strong>{islandPrompt.title}</strong>
                      {islandPrompt.description && (
                        <p>{islandPrompt.description}</p>
                      )}
                      {islandPrompt.note && (
                        <small className="aura-island-prompt-note">
                          {islandPrompt.note}
                        </small>
                      )}
                      {islandPrompt.error && (
                        <div className="aura-island-prompt-error" role="alert">
                          {islandPrompt.error}
                        </div>
                      )}
                    </div>
                  </div>
                  <div className="aura-island-prompt-actions">
                    {islandPrompt.actions.map((action) => (
                      <button
                        key={action.label}
                        type="button"
                        className={cx(
                          "button small",
                          action.tone === "danger"
                            ? "danger"
                            : action.tone === "primary"
                              ? "primary"
                              : action.tone === "subtle"
                                ? "subtle"
                                : "ghost",
                        )}
                        disabled={action.disabled}
                        onClick={() => void action.onClick()}
                      >
                        {action.busy && <Spinner size={12} />}
                        {action.label}
                      </button>
                    ))}
                  </div>
                </div>
              )}
            </motion.div>
          )}
        </AnimatePresence>

        {/* Keep Overview background telemetry SVG hydrated while Telemetry Deck is collapsed */}
        {page === "overview" && !telemetryExpanded && (
          <div className="sr-only-telemetry-keeper" aria-hidden="true">
            <TelemetryChamber
              open={false}
              renderOverviewCurve
              vizMode={vizMode}
              onVizModeChange={onVizModeChange}
              connected={connected}
              fresh={live.trafficFresh}
              history={live.history}
              liveTraffic={live.traffic}
              memoryBytes={memoryBytes}
              onClose={() => closeTray(false)}
            />
          </div>
        )}

        {/* Rock-Steady Single Dock Bar (Zero layout shift or width jump on deck open/close!) */}
        <div
          ref={islandRef}
          className={cx(
            "hz4-dock-island",
            islandPrompt && `tone-${islandPrompt.tone}`,
          )}
          data-tray={effectiveTray}
          onMouseMove={handleIslandPointerMove}
        >
          <div className="dock-bar-row">
            <nav className="hz4-dock-nav" aria-label="主导航">
              {NAV_ITEMS.map((item, index) => {
                const Icon = item.icon;
                const active = page === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    className={cx("hz4-dock-nav-btn", active && "active")}
                    aria-current={active ? "page" : undefined}
                    title={`${item.label} (${shortcutMod}${index + 1})`}
                    onClick={() => {
                      if (dockTray !== "none") closeTray(false);
                      onNavigate(item.id);
                    }}
                  >
                    {active && (
                      <motion.i
                        layoutId="vela-dock-nav-pill"
                        className="hz4-dock-nav-pill"
                        aria-hidden="true"
                        transition={VELA_SPRING_TACTILE}
                      />
                    )}
                    <Icon size={13.5} aria-hidden="true" />
                    <span>{item.label}</span>
                  </button>
                );
              })}
            </nav>

            <span className="hz4-dock-sep" aria-hidden="true" />

            <button
              type="button"
              className={cx(
                "hz4-dock-region-btn command-route",
                regionExpanded && "active",
              )}
              ref={triggerRef}
              onClick={() => {
                if (regionExpanded) closeTray(false);
                else onDockTrayChange("region");
              }}
              aria-expanded={regionExpanded}
              aria-controls="global-region-panel"
              title={`${regionExpanded ? "收起出口地区" : "切换出口地区"} (${shortcutMod}J)`}
            >
              <span className="sr-only">{routeTitle}</span>
              <i className="dock-region-dot" aria-hidden="true" />
              <span className="hz2-dock-exit-name">
                {directOnly
                  ? "本地直连"
                  : autoExit
                    ? "自动"
                    : code
                      ? countryName(code)
                      : "选择地区"}
              </span>
              {!directOnly && !autoExit && region?.bestLatencyMs != null && (
                <span className="hz2-dock-exit-ms">
                  {region.bestLatencyMs} ms
                </span>
              )}
              {!directOnly && autoExit && snapshot.regions.length > 0 && (
                <span className="hz2-dock-exit-count">
                  {snapshot.regions.length} 国
                </span>
              )}
              <ChevronUp
                size={13}
                className="command-region-chevron"
                aria-hidden="true"
              />
            </button>

            <button
              type="button"
              className={cx(
                "connect-control hz0-connect-btn hz4-dock-connect",
                Boolean(connectSub) && "has-sub",
                connected && "connected",
                controlBusy && "starting",
                disconnecting && "disconnecting",
              )}
              disabled={
                disconnecting ||
                (connecting
                  ? false
                  : connected
                    ? !canDisconnect
                    : Boolean(busyAction) ||
                      blockingScan ||
                      !snapshot.coreAvailable)
              }
              onClick={connected || connecting ? onDisconnect : onConnect}
              title={
                connecting && !disconnecting
                  ? "取消连接并清理已启动的内核"
                  : connected
                    ? "断开连接并恢复系统设置"
                    : !snapshot.coreAvailable
                      ? "找不到内置 Mihomo 内核"
                      : blockingScan
                        ? "请等待节点检测完成"
                        : connecting
                          ? `正在启动${modeLabel}`
                          : disconnecting
                            ? "正在断开并恢复系统设置"
                            : busyAction
                              ? "正在处理其它操作"
                              : scanning
                                ? "暂停后台核验并连接，未完成节点稍后继续"
                                : `以${modeLabel}方式接管网络`
              }
            >
              <span className="connect-icon">
                {controlBusy ? (
                  <LoaderCircle size={14} className="spin" />
                ) : (
                  <Power size={14} strokeWidth={2.2} />
                )}
              </span>
              <span className="hz0-connect-labels">
                <strong>
                  {disconnecting
                    ? "正在断开"
                    : connecting
                      ? "取消连接"
                      : connected
                        ? "断开"
                        : "一键连接"}
                </strong>
                {connectSub && <small>{connectSub}</small>}
              </span>
            </button>
          </div>
        </div>
      </motion.footer>
    </>
  );
});

export default CommandBar;
