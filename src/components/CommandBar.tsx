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
  Globe2,
  ListFilter,
  LoaderCircle,
  Pin,
  Power,
  Rss,
  Settings,
  Waypoints,
} from "lucide-react";
import type { ActionErrorHandler, Snapshot } from "../types";
import { countryMark, countryName, cx, selectedRegion } from "../utils";
import { interactionState } from "../experience";

export type Page =
  "overview" | "connections" | "nodes" | "rules" | "subscriptions" | "settings";

type RegionPanelModule = typeof import("./RegionPanel");
let loadedRegionPanel: RegionPanelModule | null = null;
let regionPanelRequest: Promise<RegionPanelModule> | null = null;
const loadRegionPanel = () => {
  regionPanelRequest ??= import("./RegionPanel").then((module) => {
    loadedRegionPanel = module;
    return module;
  }).catch((error: unknown) => {
    regionPanelRequest = null;
    throw error;
  });
  return regionPanelRequest;
};
const preloadRegionPanel = () => { void loadRegionPanel().catch(() => {}); };

const navItems: Array<{ id: Page; label: string; icon: typeof Activity }> = [
  { id: "overview", label: "概览", icon: Activity },
  { id: "nodes", label: "节点", icon: Globe2 },
  { id: "rules", label: "规则", icon: ListFilter },
  { id: "connections", label: "连接", icon: Waypoints },
  { id: "subscriptions", label: "订阅", icon: Rss },
  { id: "settings", label: "设置", icon: Settings },
];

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
}) {
  const dockRef = useRef<HTMLElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const [panelModule, setPanelModule] = useState(loadedRegionPanel);
  const [panelError, setPanelError] = useState<string | null>(null);
  const [mounted, setMounted] = useState(false);
  const RegionPanel = panelModule?.default;
  const expanded = regionsOpen && Boolean(RegionPanel);
  const loadingPanel = regionsOpen && !RegionPanel;
  const close = useCallback((restoreFocus = true) => {
    onRegionsOpenChange(false);
    if (restoreFocus) triggerRef.current?.focus({ preventScroll: true });
  }, [onRegionsOpenChange]);
  useEffect(() => {
    if (!regionsOpen || panelModule) return;
    let cancelled = false;
    void loadRegionPanel().then((module) => {
      if (!cancelled) setPanelModule(module);
    }).catch(() => {
      if (cancelled) return;
      setPanelError("地区选择未能载入，点击重试");
      close();
    });
    return () => { cancelled = true; };
  }, [regionsOpen, panelModule, close]);
  useEffect(() => {
    if (expanded) { setMounted(true); return; }
    // Only resource cleanup is delayed. Visibility, focus and interaction follow
    // expanded immediately, including when a closing transition is reversed.
    const delay = window.matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 180;
    const timer = window.setTimeout(() => setMounted(false), delay);
    return () => window.clearTimeout(timer);
  }, [expanded]);
  useEffect(() => {
    if (!regionsOpen) return;
    const outside = (event: PointerEvent) => {
      if (!dockRef.current?.contains(event.target as Node)) close(false);
    };
    const focusOutside = (event: FocusEvent) => {
      if (!dockRef.current?.contains(event.target as Node)) close(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") { event.preventDefault(); close(); }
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
  const autoExit = snapshot.defaultExitMode === "auto";
  const autoCount = snapshot.nodes.filter(node => node.available).length;
  const region = selectedRegion(snapshot);
  const regionPinned = Boolean(region?.pinnedNodeId);
  const pinnedUnavailable = Boolean(region?.pinnedNodeUnavailable);
  const directOnly = snapshot.directOnly;
  const code = autoExit ? undefined : region?.code || snapshot.selectedRegion || undefined;
  const unavailable = !autoExit && Boolean(snapshot.selectedRegion && (!region || pinnedUnavailable));
  const connected = snapshot.connection.connected;
  const globalProxy = snapshot.globalProxy;
  const fallbackDirect =
    !directOnly && snapshot.fallback === "direct" && !globalProxy;
  const starting = snapshot.connection.starting;
  const scanning = snapshot.scan.running;
  const blockingScan = scanning && !snapshot.scan.background;
  const { canDisconnect } = interactionState(snapshot, busyAction);
  const modeLabel = snapshot.connectionMode === "tun" ? "TUN" : "系统代理";
  const connecting = starting || busyAction === "connect";
  const disconnecting = busyAction === "disconnect";
  const controlBusy = connecting || disconnecting;
  const routeTitle = autoExit ? `全部节点 · 自动${directOnly ? " · 预设" : ""}` : directOnly
    ? code ? `${countryName(code)} · 预设` : "代理地区尚未预设"
    : region
      ? `${countryName(region.code)} · ${pinnedUnavailable ? "固定不可用" : regionPinned ? "固定" : "自动"}`
      : code ? `${countryName(code)} · 暂不可用` : "尚未选择地区";
  const routeDetail = disconnecting
    ? "正在停止内核并恢复系统设置"
    : connecting
      ? `正在启动${modeLabel}`
      : directOnly
        ? "当前全部直连 · 代理地区仅作预设"
        : autoExit
          ? `${autoCount} 个启用节点 · 出口地区可变`
          : region && pinnedUnavailable
            ? `${region.pinnedNodeName || "固定节点"} 暂不可用 · 请在节点页核验或取消固定`
          : globalProxy
          ? connected
            ? "全局流量经过所选代理地区"
            : "开启后将忽略全部分流规则"
          : fallbackDirect
            ? connected
              ? "未命中规则直连 · 规则按目标转发"
              : region
                ? regionPinned
                  ? `${region.pinnedNodeName || "当前线路"} · 不自动切换`
                  : `${region.nodeCount} 个节点 · 供规则目标使用`
                : unavailable ? "所选地区暂无可用线路 · 请启用来源或核验节点" : "在地区列表选择代理出口"
            : region
              ? regionPinned
                ? `${region.pinnedNodeName || "当前线路"}`
                : `${region.nodeCount} 个节点自动比速`
              : unavailable ? "所选地区暂无可用线路 · 请启用来源或核验节点" : "在地区列表选择代理出口";
  const routeState = disconnecting
    ? "断开中"
    : connecting
      ? "连接中"
      : connected
        ? directOnly
          ? "直连"
          : pinnedUnavailable || unavailable
            ? "不可用"
            : globalProxy
              ? "全局"
              : fallbackDirect
                ? "规则"
                : autoExit ? "自动" : region
                  ? regionPinned
                    ? "固定"
                    : "自动"
                  : "待设置"
        : directOnly
          ? "未连接"
          : unavailable
            ? "不可用"
            : region || autoExit
              ? "未连接"
              : "待设置";

  const shortcutMod = snapshot.platform.startsWith("macos") ? "⌘" : "Ctrl+";

  return (
    <>
      <div
        className={cx("command-scrim", expanded && "visible")}
        onClick={() => close(false)}
        aria-hidden="true"
      />
      <footer ref={dockRef} className={cx("command-bar command-dock", expanded && "expanded")}>
      <div className="command-surface">
        <div className="command-reveal" inert={!expanded} aria-hidden={!expanded}>
          <div className="command-expansion">
            {RegionPanel && (expanded || mounted) && (
              <RegionPanel
                regions={snapshot.regions}
                selected={autoExit ? null : snapshot.selectedRegion}
                autoExit={autoExit}
                autoCount={autoCount}
                onSelectAuto={onSelectAuto}
                active={expanded}
                busy={Boolean(busyAction) || blockingScan || starting}
                directOnly={directOnly}
                onSelect={onSelectRegion}
                onClosed={close}
              />
            )}
          </div>
        </div>
      </div>

      <div className="command-row">
        <nav className="command-nav" aria-label="主导航">
          {navItems.map((item, index) => {
            const Icon = item.icon;
            return (
              <button
                key={item.id}
                type="button"
                className={cx("command-nav-item", page === item.id && "active")}
                aria-current={page === item.id ? "page" : undefined}
                title={`${item.label} (${shortcutMod}${index + 1})`}
                onClick={() => onNavigate(item.id)}
              >
                <Icon size={15.5} strokeWidth={1.9} aria-hidden="true" />
                <span>{item.label}</span>
                {item.id === "overview" && connected && (
                  <span className="nav-live-dot" aria-hidden="true" />
                )}
              </button>
            );
          })}
        </nav>

        <div className="command-route-group">
          <button
            type="button"
            className="command-route"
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
            title={`展开地区面板，选择默认出口 (${shortcutMod}K)`}
          >
            <span className={cx("route-flag", code && "known")}>
              {autoExit ? "AUTO" : countryMark(code)}
            </span>
            <div className="route-copy">
              <strong className="route-title">{routeTitle}</strong>
              <small
                className="route-detail"
                role={panelError ? "alert" : loadingPanel ? "status" : undefined}
              >
                {panelError || (loadingPanel ? "正在准备地区选择…" : routeDetail)}
              </small>
            </div>
            <span
              title={
                routeState === "固定"
                  ? "固定线路"
                  : pinnedUnavailable
                    ? "固定线路暂不可用"
                    : undefined
              }
              className={cx(
                "route-mode",
                controlBusy
                  ? "connecting"
                  : unavailable
                    ? "error"
                    : !connected && region
                      ? "direct"
                      : directOnly
                        ? "direct"
                        : globalProxy
                          ? "fixed"
                          : region
                            ? regionPinned
                              ? "fixed"
                              : "auto"
                            : "empty",
              )}
            >
              {routeState === "固定" ? (
                <Pin size={10} fill="currentColor" />
              ) : (
                routeState
              )}
            </span>
            {loadingPanel ? (
              <LoaderCircle size={14} className="spin" aria-hidden="true" />
            ) : (
              <ChevronUp size={15} className="command-region-chevron" aria-hidden="true" />
            )}
          </button>
        </div>

        <button
          type="button"
          className={cx(
            "connect-control",
            connected && "connected",
            controlBusy && "starting",
            disconnecting && "disconnecting",
          )}
          disabled={
            disconnecting || (connecting ? false : connected ? !canDisconnect : Boolean(busyAction) || blockingScan || !snapshot.coreAvailable)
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
                        : scanning ? "暂停后台核验并连接，未完成节点稍后继续" : `以${modeLabel}方式接管网络`
          }
        >
          <span className="connect-icon">
            {controlBusy ? (
              <LoaderCircle size={17} className="spin" />
            ) : (
              <Power size={17} strokeWidth={2.2} />
            )}
          </span>
          <span>
            <strong>
              {disconnecting
                  ? "正在断开"
                  : connecting
                    ? "取消连接"
                  : connected
                    ? "断开"
                    : "连接"}
            </strong>
            <small>
              {disconnecting
                  ? "恢复系统设置"
                  : connecting
                    ? `正在启动${modeLabel}`
                  : connected
                    ? `${modeLabel}已接管`
                    : blockingScan
                      ? "正在测速"
                      : scanning ? "可先连接" : `启动${modeLabel}`}
            </small>
          </span>
        </button>
      </div>
    </footer>
    </>
  );
});

export default CommandBar;
