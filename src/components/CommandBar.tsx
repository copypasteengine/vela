import {
  memo,
  startTransition,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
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
import { useOptionalSpatialStage } from "../context/SpatialStageContext";
import { interactionState } from "../experience";
import { useSlidingThumb } from "../hooks/useSlidingThumb";
import {
  VELA_EASE_OUT,
  VELA_SPRING_DECK,
  VELA_SPRING_DECK_CLOSE,
  VELA_SPRING_STAGE,
  VELA_SPRING_TACTILE,
  velaToastVariants,
} from "../motion";
import type { ActionErrorHandler, Snapshot } from "../types";
import { countryName, cx, isDirectNode, selectedRegion } from "../utils";
import RegionPanel from "./RegionPanel";
import { Spinner } from "./ui";

export type Page =
  | "overview"
  | "connections"
  | "nodes"
  | "rules"
  | "subscriptions"
  | "settings";

export type DockTray = "none" | "region";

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

const DockTrayShell = memo(function DockTrayShell({
  trayKey,
  pinnedWidth,
  reducedMotion,
  children,
}: {
  trayKey: "region" | "prompt";
  pinnedWidth: number | null;
  reducedMotion: boolean;
  children: ReactNode;
}) {
  const measureRef = useRef<HTMLDivElement>(null);
  const [trayHeight, setTrayHeight] = useState(0);

  useLayoutEffect(() => {
    const el = measureRef.current;
    if (!el) return;
    const measure = () => {
      const next = Math.ceil(el.offsetHeight);
      if (next > 0) {
        setTrayHeight((prev) => (prev === next ? prev : next));
      }
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [trayKey, pinnedWidth]);

  return (
    <motion.div
      className="dock-tray-collapse"
      initial={reducedMotion ? { opacity: 0 } : { height: 0 }}
      animate={
        reducedMotion
          ? { opacity: 1, height: "auto", transition: { duration: 0.14 } }
          : {
              height: trayHeight,
              transition: { height: VELA_SPRING_DECK },
            }
      }
      exit={
        reducedMotion
          ? { opacity: 0, transition: { duration: 0.11 } }
          : {
              height: 0,
              transition: { height: VELA_SPRING_DECK_CLOSE },
            }
      }
    >
      <div className="dock-tray-clip">
        <motion.div
          ref={measureRef}
          key={trayKey}
          className="dock-tray-measure"
          style={
            pinnedWidth != null
              ? { width: Math.max(240, pinnedWidth - 2) }
              : undefined
          }
          initial={
            reducedMotion
              ? { opacity: 0 }
              : { opacity: 0, y: 14, scale: 0.978 }
          }
          animate={
            reducedMotion
              ? { opacity: 1, transition: { duration: 0.12 } }
              : {
                  opacity: 1,
                  y: 0,
                  scale: 1,
                  transition: {
                    opacity: { duration: 0.17, ease: VELA_EASE_OUT },
                    y: VELA_SPRING_DECK,
                    scale: VELA_SPRING_DECK,
                  },
                }
          }
          exit={
            reducedMotion
              ? { opacity: 0, transition: { duration: 0.1 } }
              : {
                  opacity: 0,
                  y: 10,
                  scale: 0.985,
                  transition: {
                    opacity: { duration: 0.11, ease: VELA_EASE_OUT },
                    y: VELA_SPRING_DECK_CLOSE,
                    scale: VELA_SPRING_DECK_CLOSE,
                  },
                }
          }
        >
          {children}
          <div className="dock-tray-divider" aria-hidden="true" />
        </motion.div>
      </div>
    </motion.div>
  );
});

const CommandBar = memo(function CommandBar({
  snapshot,
  page,
  busyAction,
  onNavigate,
  onConnect,
  onDisconnect,
  dockTray,
  onDockTrayChange,
  onSelectRegion,
  onSelectAuto,
  onTestDelays,
  hoveredRegion: _hoveredRegion,
  onHoverRegion,
  activeExitLatencyMs,
  activeExitRegionCode,
}: {
  snapshot: Snapshot;
  page: Page;
  busyAction: string | null;
  onNavigate: (page: Page) => void;
  onConnect: () => void;
  onDisconnect: () => void;
  dockTray: DockTray;
  onDockTrayChange: (tray: DockTray) => void;
  onSelectRegion: (
    code: string,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
  onSelectAuto: (onError?: ActionErrorHandler) => Promise<boolean>;
  onTestDelays?: () => Promise<boolean>;
  hoveredRegion?: string | null;
  onHoverRegion?: (code: string | null) => void;
  activeExitLatencyMs?: number | null;
  activeExitRegionCode?: string | null;
}) {
  const stage = useOptionalSpatialStage();
  const reducedMotion = Boolean(useReducedMotion());
  const islandPrompt = stage?.islandPrompt ?? null;
  const islandToast = stage?.islandToast ?? null;
  const chainActive = Boolean(stage?.chainStage?.active);
  const workbenchActive = (stage?.workbenchDepth ?? 0) > 0;

  const dockRef = useRef<HTMLElement>(null);
  const islandRef = useRef<HTMLDivElement>(null);
  const barRowRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const promptRef = useRef<HTMLDivElement>(null);

  const [pinnedCodes, setPinnedCodes] = useState<string[]>(loadPinnedCodes);
  const [navIntent, setNavIntent] = useState<Page | null>(null);
  const shownPage = navIntent ?? page;
  const navThumb = useSlidingThumb<HTMLElement>(shownPage);
  useEffect(() => {
    // The real page caught up (or another path such as ⌘-digits navigated).
    setNavIntent(null);
  }, [page]);
  const [barWidth, setBarWidth] = useState<number>(0);
  const [viewportWidth, setViewportWidth] = useState<number>(() =>
    typeof window !== "undefined" ? window.innerWidth : 1200,
  );

  const effectiveTray: "none" | "region" | "prompt" = islandPrompt
    ? "prompt"
    : dockTray;
  const regionExpanded = effectiveTray === "region";

  useLayoutEffect(() => {
    const row = barRowRef.current;
    if (!row) return;
    const measure = () => {
      const next = Math.ceil(row.getBoundingClientRect().width + 2);
      setBarWidth((prev) => (prev === next ? prev : next));
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(row);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    const onResize = () => setViewportWidth(window.innerWidth);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const closeTray = useCallback(
    (restoreFocus = false) => {
      onDockTrayChange("none");
      onHoverRegion?.(null);
      if (restoreFocus) {
        triggerRef.current?.focus({ preventScroll: true });
      }
    },
    [onDockTrayChange, onHoverRegion],
  );

  // Auto-collapse region tray when a Living Island prompt opens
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
      if (
        event.key !== "Escape" ||
        event.defaultPrevented ||
        event.isComposing ||
        event.keyCode === 229
      ) {
        return;
      }
      if (islandPrompt.canClose === false) return;
      event.preventDefault();
      event.stopPropagation();
      islandPrompt.onClose();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [islandPrompt]);

  // Outside click / Escape dismissal for Region Atlas
  useEffect(() => {
    if (effectiveTray !== "region") return;
    const outside = (event: PointerEvent) => {
      const target = event.target as HTMLElement | null;
      if (dockRef.current?.contains(target)) return;
      closeTray(false);
    };
    const onEscape = (event: KeyboardEvent) => {
      if (
        event.key !== "Escape" ||
        event.defaultPrevented ||
        event.isComposing ||
        event.keyCode === 229
      ) {
        return;
      }
      event.preventDefault();
      closeTray(true);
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
  const autoCount = snapshot.nodes.filter((node) => node.available && !isDirectNode(node)).length;
  const region = selectedRegion(snapshot);
  const directOnly = snapshot.directOnly;
  const code = autoExit
    ? undefined
    : region?.code || snapshot.selectedRegion || undefined;
  const connected = snapshot.connection.connected;
  const pinnedNode =
    region?.pinnedNodeId && !region.pinnedNodeUnavailable
      ? snapshot.nodes.find((node) => node.id === region.pinnedNodeId)
      : undefined;
  const dockRegionLatencyMs =
    !directOnly && !autoExit && region
      ? connected &&
        activeExitLatencyMs != null &&
        (!activeExitRegionCode ||
          activeExitRegionCode.toUpperCase() === region.code.toUpperCase())
        ? activeExitLatencyMs
        : region.pinnedNodeId && !region.pinnedNodeUnavailable
          ? (pinnedNode?.latencyMs ?? null)
          : (region.bestLatencyMs ?? null)
      : null;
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
  const maxAvailableWidth = Math.max(320, viewportWidth - 24);
  const desiredTrayWidth =
    effectiveTray === "region"
      ? 668
      : effectiveTray === "prompt"
        ? 636
        : 0;
  const expandedIslandWidth =
    effectiveTray !== "none"
      ? Math.min(Math.max(barWidth || desiredTrayWidth, desiredTrayWidth), maxAvailableWidth)
      : null;
  const targetIslandWidth =
    effectiveTray !== "none"
      ? expandedIslandWidth
      : barWidth > 0
        ? Math.min(barWidth, maxAvailableWidth)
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
          {islandToast.action && (
            <button
              type="button"
              className="toast-action"
              onClick={() => void islandToast.action?.onClick()}
            >
              {islandToast.action.label}
            </button>
          )}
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

  const toastAtTop =
    page === "overview" && !dockHidden && effectiveTray === "none";

  return (
    <>
      {/* Detached Toast Slot when Dock is hidden behind a Right Drawer or Chain Studio */}
      {dockHidden && (
        <div className="aura-detached-toast-slot">{toastNode}</div>
      )}

      {/* Overview Top-Center Toast Slot so toasts never collide with the bare dual-horizon */}
      {toastAtTop && (
        <div className="aura-overview-toast-slot">{toastNode}</div>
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
        {/* Integrated Luminous Toast Crown floating cleanly above Unified Dock */}
        {!dockHidden && !toastAtTop && (
          <div
            className={cx(
              "aura-island-toast-slot",
              effectiveTray !== "none" && "is-tray-open",
            )}
          >
            {toastNode}
          </div>
        )}

        {/* Single-Body Morphing Dock Island (Expands Upward Smoothly as One Unit) */}
        <motion.div
          ref={islandRef}
          className={cx(
            "hz4-dock-island",
            islandPrompt && `tone-${islandPrompt.tone}`,
          )}
          data-tray={effectiveTray}
          onMouseMove={handleIslandPointerMove}
          initial={false}
          animate={
            targetIslandWidth != null
              ? {
                  width: targetIslandWidth,
                  borderRadius: effectiveTray === "none" ? 23 : 21,
                }
              : {
                  borderRadius: effectiveTray === "none" ? 23 : 21,
                }
          }
          transition={
            reducedMotion
              ? { duration: 0.14 }
              : effectiveTray === "none"
                ? VELA_SPRING_DECK_CLOSE
                : VELA_SPRING_DECK
          }
        >
          <AnimatePresence initial={false}>
            {effectiveTray !== "none" && (
              <DockTrayShell
                key="dock-tray-shell"
                trayKey={effectiveTray}
                pinnedWidth={expandedIslandWidth}
                reducedMotion={reducedMotion}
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
                    busy={
                      blockingScan ||
                      starting ||
                      busyAction === "connect" ||
                      busyAction === "disconnect" ||
                      busyAction === "connection-mode"
                    }
                    directOnly={directOnly}
                    onSelect={onSelectRegion}
                    onHoverRegion={onHoverRegion}
                    onClosed={() => closeTray(true)}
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
              </DockTrayShell>
            )}
          </AnimatePresence>

          <div ref={barRowRef} className="dock-bar-row">
            <nav ref={navThumb.ref} className="hz4-dock-nav" aria-label="主导航">
              <i className="slide-thumb hz4-dock-nav-pill" {...navThumb.thumbProps} />
              {NAV_ITEMS.map((item, index) => {
                const Icon = item.icon;
                const active = shownPage === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    className={cx("hz4-dock-nav-btn", active && "active")}
                    aria-current={active ? "page" : undefined}
                    data-thumb-active={active ? "true" : undefined}
                    title={`${item.label} (${shortcutMod}${index + 1})`}
                    onClick={() => {
                      if (dockTray !== "none") closeTray(false);
                      if (item.id === shownPage) return;
                      // Move the thumb on this frame; mount the next page as
                      // an interruptible transition so it never blocks it.
                      setNavIntent(item.id);
                      startTransition(() => onNavigate(item.id));
                    }}
                  >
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
              {dockRegionLatencyMs != null && (
                <span className="hz2-dock-exit-ms">
                  {dockRegionLatencyMs} ms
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
                    : blockingScan ||
                      busyAction === "connect" ||
                      busyAction === "connection-mode" ||
                      busyAction === "scan" ||
                      busyAction === "helper" ||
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
                {connected && !connecting && !disconnecting ? (
                  // State first, action on intent: green reads "connected",
                  // hover/focus swaps to the destructive "断开".
                  <strong className="connect-swap">
                    <span className="connect-swap-state">已连接</span>
                    <span className="connect-swap-action" aria-hidden="true">
                      断开
                    </span>
                  </strong>
                ) : (
                  <strong>
                    {disconnecting
                      ? "正在断开"
                      : connecting
                        ? "取消连接"
                        : "一键连接"}
                  </strong>
                )}
                {connectSub && <small>{connectSub}</small>}
              </span>
            </button>
          </div>
        </motion.div>
      </motion.footer>
    </>
  );
});

export default CommandBar;
