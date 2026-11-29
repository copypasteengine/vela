import {
  memo,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import {
  Activity,
  ChevronUp,
  Compass,
  GitBranch,
  Globe2,
  Layers,
  LoaderCircle,
  Power,
  SlidersHorizontal,
  type LucideIcon,
} from "lucide-react";
import { interactionState } from "../experience";
import { useGlideIndicator } from "../hooks/useGlideIndicator";
import type {
  ActionErrorHandler,
  Snapshot,
} from "../types";
import { countryMark, countryName, cx, selectedRegion } from "../utils";

export type Page =
  "overview" | "connections" | "nodes" | "rules" | "subscriptions" | "settings";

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
      ? parsed.filter((c): c is string => typeof c === "string").map((c) => c.toUpperCase())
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
  onSelectRegion: (code: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onSelectAuto: (onError?: ActionErrorHandler) => Promise<boolean>;
  onTestDelays?: () => Promise<boolean>;
  hoveredRegion?: string | null;
  onHoverRegion?: (code: string | null) => void;
}) {
  const dockRef = useRef<HTMLElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const navRef = useRef<HTMLElement>(null);

  const [panelModule, setPanelModule] = useState(loadedRegionPanel);
  const [panelError, setPanelError] = useState<string | null>(null);
  const [pinnedCodes, setPinnedCodes] = useState<string[]>(loadPinnedCodes);

  const RegionPanel = panelModule?.default;
  const expanded = regionsOpen && Boolean(RegionPanel);
  const loadingPanel = regionsOpen && !RegionPanel;

  const close = useCallback(
    (restoreFocus = true) => {
      onRegionsOpenChange(false);
      onHoverRegion?.(null);
      if (restoreFocus) triggerRef.current?.focus({ preventScroll: true });
    },
    [onHoverRegion, onRegionsOpenChange],
  );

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
    if (!regionsOpen) return;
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
  }, [regionsOpen, close]);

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

  const navGlide = useGlideIndicator(navRef, ".hz4-dock-nav-btn.active", [
    page,
    Boolean(snapshot),
  ]);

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

  return (
    <>
      <div
        className={cx("command-scrim", expanded && "visible", page === "overview" && "on-overview")}
        onClick={() => close(false)}
        aria-hidden="true"
      />
      <footer
        ref={dockRef}
        className={cx(
          "command-bar command-dock",
          expanded && "expanded",
          page === "overview" && "on-overview",
        )}
      >
        <div className="command-surface">
          <div className="command-reveal" inert={!expanded} aria-hidden={!expanded}>
            <div className="command-expansion">
              {RegionPanel && (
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
              )}
            </div>
          </div>
        </div>

        <div className="command-row hz2-master-row">
          <div className="hz4-dock-island">
            <nav ref={navRef} className="hz4-dock-nav" aria-label="主导航">
              <i
                className="hz4-dock-nav-glide"
                aria-hidden="true"
                style={{
                  width: `${navGlide.width}px`,
                  transform: `translate3d(${navGlide.left}px, 0, 0)`,
                  opacity: navGlide.visible ? 1 : 0,
                }}
              />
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
                      if (expanded) close(false);
                      onNavigate(item.id);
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
              className={cx("hz4-dock-region-btn command-route", expanded && "active")}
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
                  <LoaderCircle size={12.5} className="spin" aria-hidden="true" />
                  <span className="hz2-dock-exit-name">载入中…</span>
                </>
              ) : (
                <>
                  <span className="hz2-exit-badge" aria-hidden="true">
                    {autoExit || !code ? <Globe2 size={12} /> : countryMark(code)}
                  </span>
                  <span className="hz2-dock-exit-name">
                    {autoExit ? "自动" : code ? countryName(code) : "选择地区"}
                  </span>
                  {!autoExit && region?.bestLatencyMs != null && (
                    <span className="hz2-dock-exit-ms">{region.bestLatencyMs}ms</span>
                  )}
                  {autoExit && snapshot.regions.length > 0 && (
                    <span className="hz2-dock-exit-count">{snapshot.regions.length} 国</span>
                  )}
                  <ChevronUp size={12.5} className="command-region-chevron" aria-hidden="true" />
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
                    : Boolean(busyAction) || blockingScan || !snapshot.coreAvailable)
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
          </div>
        </div>
      </footer>
    </>
  );
});

export default CommandBar;
