import {
  memo,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import {
  AnimatePresence,
  motion,
  useDragControls,
  type PanInfo,
} from "motion/react";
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
import { SPRING_GENTLE, SPRING_ISLAND, SPRING_SNAPPY } from "../motion";
import type { ActionErrorHandler, Snapshot } from "../types";
import { countryMark, countryName, cx, selectedRegion } from "../utils";
import { Spinner } from "./ui";

export type Page =
  | "overview"
  | "connections"
  | "nodes"
  | "rules"
  | "subscriptions"
  | "settings";

const NAV_ITEMS: Array<{ id: Page; label: string; icon: LucideIcon }> = [
  { id: "overview", label: "概览", icon: Compass },
  { id: "nodes", label: "节点", icon: Globe2 },
  { id: "rules", label: "规则", icon: GitBranch },
  { id: "connections", label: "连接", icon: Activity },
  { id: "subscriptions", label: "订阅", icon: Layers },
  { id: "settings", label: "设置", icon: SlidersHorizontal },
];

type RegionPanelModule = typeof import("./RegionPanel");
let loadedRegionPanel: RegionPanelModule | null = null;
let regionPanelRequest: Promise<RegionPanelModule> | null = null;
const loadRegionPanel = () => {
  regionPanelRequest ??= import("./RegionPanel")
    .then((module) => {
      loadedRegionPanel = module;
      return module;
    })
    .catch((error: unknown) => {
      regionPanelRequest = null;
      throw error;
    });
  return regionPanelRequest;
};
const preloadRegionPanel = () => {
  void loadRegionPanel().catch(() => {});
};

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
  regionsOpen,
  onRegionsOpenChange,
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
  regionsOpen: boolean;
  onRegionsOpenChange: (open: boolean) => void;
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
  const islandPrompt = stage?.islandPrompt ?? null;
  const islandToast = stage?.islandToast ?? null;
  const chainActive = Boolean(stage?.chainStage?.active);
  const workbenchActive = (stage?.workbenchDepth ?? 0) > 0;

  const dockRef = useRef<HTMLElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const promptRef = useRef<HTMLDivElement>(null);
  const atlasDragControls = useDragControls();

  const [panelModule, setPanelModule] = useState(loadedRegionPanel);
  const [panelError, setPanelError] = useState<string | null>(null);
  const [pinnedCodes, setPinnedCodes] = useState<string[]>(loadPinnedCodes);

  const RegionPanel = panelModule?.default;
  const expanded = regionsOpen && !islandPrompt && Boolean(RegionPanel);
  const loadingPanel = regionsOpen && !islandPrompt && !RegionPanel;

  const close = useCallback(
    (restoreFocus = true) => {
      onRegionsOpenChange(false);
      onHoverRegion?.(null);
      if (restoreFocus) triggerRef.current?.focus({ preventScroll: true });
    },
    [onHoverRegion, onRegionsOpenChange],
  );

  // Auto-collapse Region Atlas whenever a Living Dynamic Island prompt opens.
  useEffect(() => {
    if (islandPrompt && regionsOpen) {
      onRegionsOpenChange(false);
      onHoverRegion?.(null);
    }
  }, [islandPrompt, regionsOpen, onRegionsOpenChange, onHoverRegion]);

  // Focus prompt only when a new prompt ID opens (avoid stealing focus on poll updates).
  const islandPromptId = islandPrompt?.id ?? null;
  useEffect(() => {
    if (!islandPromptId) return;
    const raf = window.requestAnimationFrame(() => {
      const btn = promptRef.current?.querySelector<HTMLElement>(
        "button:not(:disabled)",
      );
      (btn ?? promptRef.current)?.focus({ preventScroll: true });
    });
    return () => {
      window.cancelAnimationFrame(raf);
    };
  }, [islandPromptId]);

  // Keyboard Escape handling when Living Dynamic Island is in Prompt Mode.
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
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [islandPrompt]);

  useEffect(() => {
    if (panelModule) return;
    let cancelled = false;
    const warmLoad = () => {
      void loadRegionPanel()
        .then((module) => {
          if (!cancelled) setPanelModule(module);
        })
        .catch(() => {});
    };
    const idleWindow = window as Window & {
      requestIdleCallback?: (cb: () => void, opts?: { timeout: number }) => number;
      cancelIdleCallback?: (id: number) => void;
    };
    if (typeof idleWindow.requestIdleCallback === "function") {
      const idleId = idleWindow.requestIdleCallback(warmLoad, { timeout: 600 });
      return () => {
        cancelled = true;
        idleWindow.cancelIdleCallback?.(idleId);
      };
    }
    const timer = window.setTimeout(warmLoad, 240);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [panelModule]);

  useEffect(() => {
    if (!regionsOpen || panelModule) return;
    let cancelled = false;
    void loadRegionPanel()
      .then((module) => {
        if (!cancelled) setPanelModule(module);
      })
      .catch(() => {
        if (cancelled) return;
        setPanelError("地区选择未能载入，点击重试");
        close();
      });
    return () => {
      cancelled = true;
    };
  }, [regionsOpen, panelModule, close]);

  useEffect(() => {
    if (!expanded) return;
    const outside = (event: PointerEvent) => {
      if (!dockRef.current?.contains(event.target as Node)) close(false);
    };
    const focusOutside = (event: FocusEvent) => {
      if (!dockRef.current?.contains(event.target as Node)) close(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (event.defaultPrevented) return;
        event.preventDefault();
        close();
      }
    };
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("focusin", focusOutside);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("focusin", focusOutside);
      document.removeEventListener("keydown", escape);
    };
  }, [expanded, close]);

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

  const handleAtlasDragEnd = (
    _event: MouseEvent | TouchEvent | PointerEvent,
    info: PanInfo,
  ) => {
    if (info.offset.y > 72 || info.velocity.y > 360) {
      close(false);
    }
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
    ? "恢复系统设置"
    : connecting
      ? `正在启动${modeLabel}`
      : !connected && blockingScan
        ? "正在测速"
        : !connected && scanning
          ? "可先连接"
          : null;

  const shortcutMod = snapshot.platform.startsWith("macos") ? "⌘" : "Ctrl+";
  const dockHidden = (chainActive || workbenchActive) && !islandPrompt && !islandToast;

  return (
    <>
      <AnimatePresence>
        {expanded && (
          <motion.div
            key="atlas-scrim"
            className={cx(
              "command-scrim visible",
              page === "overview" && "on-overview",
            )}
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.18 }}
            onClick={() => close(false)}
            aria-hidden="true"
          />
        )}
      </AnimatePresence>

      <motion.footer
        ref={dockRef}
        className={cx(
          "command-bar command-dock",
          expanded && "expanded",
          islandPrompt && "prompt-active",
          page === "overview" && "on-overview",
        )}
        animate={{
          y: dockHidden ? 92 : 0,
          opacity: dockHidden ? 0 : 1,
        }}
        transition={SPRING_GENTLE}
        style={{ pointerEvents: dockHidden ? "none" : undefined }}
      >
        <AnimatePresence>
          {expanded && RegionPanel && (
            <motion.div
              key="atlas-surface"
              className="command-surface aura-atlas-surface"
              initial={{ opacity: 0, y: 26, scale: 0.985 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={{ opacity: 0, y: 20, scale: 0.988 }}
              transition={SPRING_GENTLE}
              drag="y"
              dragListener={false}
              dragControls={atlasDragControls}
              dragConstraints={{ top: 0, bottom: 0 }}
              dragElastic={{ top: 0.04, bottom: 0.4 }}
              dragSnapToOrigin
              onDragEnd={handleAtlasDragEnd}
            >
              <div
                className="atlas-drag-pill"
                aria-hidden="true"
                title="向下拖拽收起地区总览"
                onPointerDown={(event) => atlasDragControls.start(event)}
              >
                <span />
              </div>
              <div className="command-expansion">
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
                  active={expanded}
                  busy={Boolean(busyAction) || blockingScan || starting}
                  directOnly={directOnly}
                  onSelect={onSelectRegion}
                  onHoverRegion={onHoverRegion}
                  onClosed={close}
                />
              </div>
            </motion.div>
          )}
        </AnimatePresence>

        {/* Integrated Luminous Toast Crown attached seamlessly above the Living Dynamic Island */}
        <div className="aura-island-toast-slot">
          <AnimatePresence mode="popLayout">
            {islandToast && (
              <motion.div
                key={islandToast.id}
                className={cx("toast aura-island-toast", islandToast.tone)}
                role="status"
                initial={{ opacity: 0, y: 10, scale: 0.92 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={{ opacity: 0, y: 8, scale: 0.94 }}
                transition={SPRING_ISLAND}
              >
                <span className="toast-icon">
                  {islandToast.tone === "error" ? (
                    <AlertCircle size={15} />
                  ) : (
                    <Check size={15} />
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
        </div>

        <div className="command-row hz2-master-row">
          <motion.div
            layout
            transition={SPRING_ISLAND}
            className={cx(
              "hz4-dock-island",
              islandPrompt && "prompt-mode",
              islandPrompt && `tone-${islandPrompt.tone}`,
            )}
          >
            <AnimatePresence mode="wait" initial={false}>
              {islandPrompt ? (
                <motion.div
                  key={`prompt-${islandPrompt.id}`}
                  ref={promptRef}
                  tabIndex={-1}
                  role="dialog"
                  aria-modal="true"
                  aria-label={islandPrompt.title}
                  className="aura-island-prompt"
                  initial={{ opacity: 0, y: 6, scale: 0.97 }}
                  animate={{ opacity: 1, y: 0, scale: 1 }}
                  exit={{ opacity: 0, y: 4, scale: 0.97 }}
                  transition={{ duration: 0.16, ease: [0.22, 1, 0.36, 1] }}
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
                        <ShieldCheck size={16} />
                      ) : (
                        <AlertCircle size={16} />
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
                        <div
                          className="aura-island-prompt-error"
                          role="alert"
                        >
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
                        {action.busy && <Spinner size={13} />}
                        {action.label}
                      </button>
                    ))}
                  </div>
                </motion.div>
              ) : (
                <motion.div
                  key="dock-nav-row"
                  className="aura-island-nav-row"
                  initial={{ opacity: 0, scale: 0.98 }}
                  animate={{ opacity: 1, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.98 }}
                  transition={{ duration: 0.14 }}
                >
                  <nav className="hz4-dock-nav" aria-label="主导航">
                    {NAV_ITEMS.map((item, index) => {
                      const Icon = item.icon;
                      const active = page === item.id;
                      return (
                        <button
                          key={item.id}
                          type="button"
                          className={cx(
                            "hz4-dock-nav-btn",
                            active && "active",
                          )}
                          aria-current={active ? "page" : undefined}
                          title={`${item.label} (${shortcutMod}${index + 1})`}
                          onClick={() => {
                            if (expanded) close(false);
                            onNavigate(item.id);
                          }}
                        >
                          {active && (
                            <motion.i
                              layoutId="aura-dock-nav-pill"
                              className="hz4-dock-nav-pill"
                              aria-hidden="true"
                              transition={SPRING_SNAPPY}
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
                      expanded && "active",
                    )}
                    ref={triggerRef}
                    onClick={() => {
                      setPanelError(null);
                      if (regionsOpen) close();
                      else onRegionsOpenChange(true);
                    }}
                    onPointerEnter={preloadRegionPanel}
                    onFocus={preloadRegionPanel}
                    aria-expanded={expanded}
                    aria-busy={loadingPanel}
                    aria-controls="global-region-panel"
                    title={`${expanded ? "收起出口地区" : "切换出口地区"} (${shortcutMod}K)`}
                  >
                    <span className="sr-only">{routeTitle}</span>
                    {panelError ? (
                      <span className="hz2-dock-exit-name">重试</span>
                    ) : loadingPanel ? (
                      <>
                        <LoaderCircle
                          size={12.5}
                          className="spin"
                          aria-hidden="true"
                        />
                        <span className="hz2-dock-exit-name">载入中…</span>
                      </>
                    ) : (
                      <>
                        <span className="hz2-exit-badge" aria-hidden="true">
                          {autoExit || !code ? (
                            <Globe2 size={12} />
                          ) : (
                            countryMark(code)
                          )}
                        </span>
                        <span className="hz2-dock-exit-name">
                          {autoExit
                            ? "自动"
                            : code
                              ? countryName(code)
                              : "选择地区"}
                        </span>
                        {!autoExit && region?.bestLatencyMs != null && (
                          <span className="hz2-dock-exit-ms">
                            {region.bestLatencyMs}ms
                          </span>
                        )}
                        {autoExit && snapshot.regions.length > 0 && (
                          <span className="hz2-dock-exit-count">
                            {snapshot.regions.length} 国
                          </span>
                        )}
                        <ChevronUp
                          size={12.5}
                          className="command-region-chevron"
                          aria-hidden="true"
                        />
                      </>
                    )}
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
                        <LoaderCircle size={15} className="spin" />
                      ) : (
                        <Power size={15} strokeWidth={2.2} />
                      )}
                    </span>
                    <span className="hz0-connect-labels">
                      <strong>
                        {disconnecting
                          ? "正在断开"
                          : connecting
                            ? "取消连接"
                            : connected
                              ? "断开代理"
                              : "一键连接"}
                      </strong>
                      {connectSub && <small>{connectSub}</small>}
                    </span>
                  </button>
                </motion.div>
              )}
            </AnimatePresence>
          </motion.div>
        </div>
      </motion.footer>
    </>
  );
});

export default CommandBar;
