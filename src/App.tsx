import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { AnimatePresence, MotionConfig, motion } from "motion/react";
import {
  AlertTriangle,
  Copy,
  Gauge,
  Minus,
  Monitor,
  Moon,
  Square,
  Sun,
  X,
} from "lucide-react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import CommandBar, { type Page } from "./components/CommandBar";
import Overview from "./components/Overview";
import NodesPage from "./components/NodesPage";
import ConnectionsPage from "./components/ConnectionsPage";
import RulesPage from "./components/RulesPage";
import SubscriptionsPage from "./components/SubscriptionsPage";
import SettingsPage from "./components/SettingsPage";
import BrandMark from "./components/BrandMark";
import HorizonMapCanvas from "./components/HorizonMapCanvas";
import RoutingPolicySwitch from "./components/RoutingPolicySwitch";
import TerminalCopyControl from "./components/TerminalCopyControl";
import { Spinner, Toast } from "./components/ui";
import { KernelLiveProvider } from "./context/KernelLiveContext";
import {
  SpatialStageProvider,
  useIslandPromptRegistration,
  useSpatialStage,
} from "./context/SpatialStageContext";
import { useAppController } from "./hooks/useAppController";
import {
  connectionNotice,
  interactionState,
  routingNoticeDestination,
} from "./experience";
import {
  pageDirection,
  pageStageVariants,
  SPRING_GENTLE,
  SPRING_SNAPPY,
} from "./motion";
import type { ConnectionMode, RoutingPolicy, ThemePreference } from "./types";
import { cx } from "./utils";

const LINUX_RESIZE_EDGES: Array<{
  edge:
    | "North"
    | "South"
    | "East"
    | "West"
    | "NorthEast"
    | "NorthWest"
    | "SouthEast"
    | "SouthWest";
  className: string;
}> = [
  { edge: "North", className: "n" },
  { edge: "South", className: "s" },
  { edge: "East", className: "e" },
  { edge: "West", className: "w" },
  { edge: "NorthWest", className: "nw" },
  { edge: "NorthEast", className: "ne" },
  { edge: "SouthWest", className: "sw" },
  { edge: "SouthEast", className: "se" },
];

export default function App() {
  return (
    <MotionConfig reducedMotion="user">
      <SpatialStageProvider>
        <AppContent />
      </SpatialStageProvider>
    </MotionConfig>
  );
}

function AppContent() {
  const controller = useAppController();
  const stage = useSpatialStage();
  const { snapshot, page, setPage } = controller;
  const [hoveredRegion, setHoveredRegion] = useState<string | null>(null);
  const [hoveredSubRegions, setHoveredSubRegions] = useState<string[] | null>(
    null,
  );
  const [liveExitCodes, setLiveExitCodes] = useState<string[]>([]);
  const [nodesFocusRegion, setNodesFocusRegion] = useState<string>(() => {
    try {
      const raw = window.localStorage.getItem("vela.page.nodes.filter");
      return raw ? JSON.parse(raw) : "all";
    } catch {
      return "all";
    }
  });
  const [overviewExitLatencyMs, setOverviewExitLatencyMs] = useState<
    number | null
  >(null);
  const [settingsSectionReq, setSettingsSectionReq] = useState<{
    section: string;
    seq: number;
  } | null>(null);

  const pageScrollRef = useRef<HTMLDivElement>(null);
  const mainRef = useRef<HTMLElement>(null);
  const prevPageRef = useRef<Page>(page);
  const directionRef = useRef(0);
  const scrollPositions = useRef<Partial<Record<Page, number>>>({});

  // Compute directional velocity synchronously before render so AnimatePresence receives exact custom direction.
  if (prevPageRef.current !== page) {
    directionRef.current = pageDirection(prevPageRef.current, page);
    prevPageRef.current = page;
  }
  const direction = directionRef.current;

  useLayoutEffect(() => {
    pageScrollRef.current?.scrollTo({
      top: scrollPositions.current[page] || 0,
    });
  }, [page]);

  useEffect(() => {
    const frame = requestAnimationFrame(() => {
      mainRef.current?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [page]);

  useEffect(() => {
    const pagesByKey: Record<string, Page> = {
      "1": "overview",
      "2": "nodes",
      "3": "rules",
      "4": "connections",
      "5": "subscriptions",
      "6": "settings",
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.defaultPrevented ||
        event.altKey ||
        event.shiftKey ||
        !(event.metaKey || event.ctrlKey)
      ) {
        return;
      }
      if (document.querySelector('[role="dialog"][aria-modal="true"]')) return;
      const target = event.target as HTMLElement | null;
      const inRegionPanel = Boolean(target?.closest("#global-region-panel"));
      if (
        target?.closest("input, textarea, select, [contenteditable='true']") &&
        !(inRegionPanel && event.key.toLowerCase() === "k")
      ) {
        return;
      }
      const targetPage = pagesByKey[event.key];
      if (targetPage) {
        event.preventDefault();
        controller.setRegionsOpen(false);
        setPage(targetPage);
        return;
      }
      if (event.key.toLowerCase() === "k") {
        event.preventDefault();
        controller.setRegionsOpen((open) => !open);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [controller.setRegionsOpen, setPage]);

  const ready = Boolean(snapshot);
  const isMac = snapshot ? snapshot.platform.startsWith("macos") : true;
  const isLinux = Boolean(snapshot?.platform.startsWith("linux"));
  const [windowMaximized, setWindowMaximized] = useState(false);

  useEffect(() => {
    if (!ready || isMac) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    const win = getCurrentWindow();
    const syncMaximized = () => {
      void win
        .isMaximized()
        .then((maximized) => {
          if (active) setWindowMaximized(Boolean(maximized));
        })
        .catch(() => {});
    };
    syncMaximized();
    void win
      .onResized(() => {
        syncMaximized();
      })
      .then((dispose) => {
        if (active) unlisten = dispose;
        else dispose();
      })
      .catch(() => {});
    return () => {
      active = false;
      unlisten?.();
    };
  }, [isMac, ready]);

  const beginWindowDrag = useCallback((event: ReactMouseEvent<HTMLElement>) => {
    if (event.button !== 0) return;
    const target = event.target as HTMLElement;
    if (target.closest("button, a, input, select, textarea, [data-no-drag]")) {
      return;
    }
    event.preventDefault();
    void getCurrentWindow()
      .startDragging()
      .catch(() => {});
  }, []);

  const toggleWindowMaximize = useCallback(
    (event: ReactMouseEvent<HTMLElement>) => {
      if (isMac || event.button !== 0) return;
      const target = event.target as HTMLElement;
      if (target.closest("button, a, input, select, textarea, [data-no-drag]")) {
        return;
      }
      event.preventDefault();
      void getCurrentWindow()
        .toggleMaximize()
        .catch(() => {});
    },
    [isMac],
  );

  useEffect(() => {
    setHoveredRegion(null);
    setHoveredSubRegions(null);
  }, [controller.regionsOpen, page]);

  const navigateSubscriptions = useCallback(
    () => setPage("subscriptions"),
    [setPage],
  );
  const openResourceRules = useCallback(
    (id: string) => {
      controller.setResourceRules(id);
      setPage("rules");
    },
    [controller, setPage],
  );

  const subscriptionRegionCodes = useMemo(
    () =>
      snapshot
        ? snapshot.regions.map((region) => region.code.toUpperCase())
        : [],
    [snapshot?.regions],
  );

  useEffect(() => {
    if (!snapshot?.connection.connected) {
      setLiveExitCodes([]);
      setOverviewExitLatencyMs(null);
    }
  }, [snapshot?.connection.connected]);

  useEffect(() => {
    setOverviewExitLatencyMs(null);
  }, [snapshot?.selectedRegion, snapshot?.defaultExitMode, snapshot?.directOnly]);

  // Register TUN permission prompt into Living Dynamic Island (zero modal popup)
  const { permissionPrompt, setPermissionPrompt, connect } = controller;
  const tunPrompt = useMemo(
    () =>
      permissionPrompt
        ? {
            tone: "info" as const,
            title: "需要安装 TUN 特权助手",
            description:
              "仅 TUN 模式需管理员权限创建虚拟网卡；系统只询问一次授权，助手仅操作内置 Mihomo 内核。",
            canClose: true,
            onClose: () => setPermissionPrompt(false),
            actions: [
              {
                label: "取消",
                tone: "ghost" as const,
                onClick: () => setPermissionPrompt(false),
              },
              {
                label: "继续并授权",
                tone: "primary" as const,
                onClick: () => {
                  setPermissionPrompt(false);
                  void connect();
                },
              },
            ],
          }
        : null,
    [permissionPrompt, setPermissionPrompt, connect],
  );
  useIslandPromptRegistration("app-tun-permission", tunPrompt);

  if (!snapshot) {
    return (
      <div className="splash">
        <BrandMark className="splash-brand" />
        <h1>Vela</h1>
        <p>正在读取本地路由配置</p>
        <span className="splash-loader" />
        {controller.startupError && (
          <div className="splash-error">{controller.startupError}</div>
        )}
      </div>
    );
  }

  const connectionError =
    snapshot.connection.error &&
    snapshot.connection.error !== controller.dismissedError
      ? snapshot.connection.error
      : null;
  const warning = connectionNotice(snapshot);
  const overviewShowsNotice =
    page === "overview" &&
    (snapshot.nodes.length > 0 ||
      snapshot.directOnly ||
      snapshot.connection.connected);
  const connected = snapshot.connection.connected;
  const starting =
    snapshot.connection.starting || controller.busy === "connect";
  const proxyPort = connected
    ? (snapshot.connection.proxyPort ?? snapshot.proxyPort)
    : snapshot.proxyPort;
  const terminalEndpoint =
    snapshot.allowLan && snapshot.lanEndpoint
      ? snapshot.lanEndpoint
      : `127.0.0.1:${proxyPort}`;

  const firstFlight =
    !snapshot.nodes.length && !snapshot.directOnly && !connected;
  const network = connected ? snapshot.connection.exitGeo : snapshot.directExit;
  const overviewMapCode =
    !snapshot.directOnly &&
    snapshot.defaultExitMode === "region" &&
    snapshot.selectedRegion
      ? (connected ? network?.countryCode : null) || snapshot.selectedRegion
      : network?.countryCode || null;
  const nodesFocusCode =
    nodesFocusRegion !== "all" && nodesFocusRegion !== "unscanned"
      ? nodesFocusRegion
      : null;
  const mapActiveCode =
    page === "overview" && firstFlight
      ? null
      : page === "nodes"
        ? nodesFocusCode || overviewMapCode
        : overviewMapCode;
  const mapOriginCode = snapshot.directExit?.countryCode ?? null;
  const mapDirectOnly =
    page === "nodes" && nodesFocusCode
      ? false
      : page === "connections" && connected
        ? false
        : snapshot.directOnly;
  const mapRegionItem = mapActiveCode
    ? snapshot.regions.find(
        (r) => r.code.toUpperCase() === mapActiveCode.toUpperCase(),
      )
    : undefined;
  const mapActiveLatencyMs =
    page === "overview" && connected && !snapshot.directOnly
      ? (overviewExitLatencyMs ??
        (mapRegionItem?.pinnedNodeId ? null : (mapRegionItem?.bestLatencyMs ?? null)))
      : (mapRegionItem?.bestLatencyMs ?? null);
  const { routingBusy: mapSelectBusy } = interactionState(
    snapshot,
    controller.busy,
  );
  const policy: RoutingPolicy = snapshot.directOnly
    ? "direct"
    : snapshot.globalProxy
      ? "global"
      : "split";
  const hasAvailableNodes = snapshot.nodes.some((node) => node.available);
  const testingDelays = controller.busy === "delay-test";
  const scanning = snapshot.scan.running;
  const themeOrder: ThemePreference[] = ["system", "light", "dark"];
  const currentTheme: ThemePreference = snapshot.theme ?? "system";
  const nextTheme: ThemePreference =
    themeOrder[(themeOrder.indexOf(currentTheme) + 1) % themeOrder.length];
  const themeTooltip =
    currentTheme === "system"
      ? "外观：跟随系统（点击切换浅色）"
      : currentTheme === "light"
        ? "外观：浅色（点击切换深色）"
        : "外观：深色（点击跟随系统）";
  const ThemeIcon =
    currentTheme === "light" ? Sun : currentTheme === "dark" ? Moon : Monitor;

  const chainActive = Boolean(stage.chainStage?.active);
  const mapMode = chainActive
    ? ("chain" as const)
    : page === "overview"
      ? ("overview" as const)
      : page === "nodes"
        ? ("nodes" as const)
        : page === "connections" && !connected
          ? ("standby" as const)
          : ("panorama" as const);
  const mapHighlightCodes =
    page === "subscriptions"
      ? (hoveredSubRegions ?? subscriptionRegionCodes)
      : page === "connections" && connected
        ? liveExitCodes
        : undefined;
  const mapExtraArcCodes =
    page === "connections" && connected ? liveExitCodes : undefined;
  const mapHoveredCode =
    page === "overview" ||
    page === "nodes" ||
    page === "rules" ||
    (page === "connections" && connected)
      ? hoveredRegion
      : null;

  const isRecessed = stage.recessedDepth > 0;

  return (
    <div
      className="app-shell"
      data-page={page}
      data-platform={isMac ? "macos" : "desktop"}
      data-maximized={windowMaximized ? "true" : "false"}
      data-atlas-open={
        page === "overview" && controller.regionsOpen ? "true" : "false"
      }
      data-chain-active={chainActive ? "true" : "false"}
      data-recessed={isRecessed ? "true" : "false"}
      data-conn-state={
        starting ? "starting" : connected ? "connected" : "disconnected"
      }
    >
      <div className="hz2-world-stage">
        <HorizonMapCanvas
          mode={mapMode}
          regions={snapshot.regions}
          activeCode={mapActiveCode}
          originCode={mapOriginCode}
          activeLatencyMs={mapActiveLatencyMs}
          highlightCodes={mapHighlightCodes}
          extraArcCodes={mapExtraArcCodes}
          showActiveCallout={page === "overview" || page === "nodes"}
          connected={connected}
          directOnly={mapDirectOnly}
          hoveredCode={mapHoveredCode}
          atlasOpen={page === "overview" && controller.regionsOpen}
          hasNotice={Boolean(
            overviewShowsNotice &&
              (connectionError || controller.startupError || warning),
          )}
          chainStage={stage.chainStage}
          onHoverRegion={
            page === "overview" || page === "nodes"
              ? setHoveredRegion
              : undefined
          }
          onSelectRegion={(code) => {
            if (page === "overview") {
              if (!mapSelectBusy) void controller.selectRegion(code);
            } else if (page === "nodes") {
              setNodesFocusRegion(code);
            }
          }}
        />
        <div className="hz2-stage-veil" aria-hidden="true" />
        <div className="hz0-atlas-veil" aria-hidden="true" />
      </div>

      <header
        className="app-topbar"
        onMouseDown={beginWindowDrag}
        onDoubleClick={isMac ? undefined : toggleWindowMaximize}
      >
        <div className="topbar-left">
          <div className="app-title">
            <BrandMark className="title-brand" />
            <span>VELA</span>
          </div>
          {!snapshot.coreAvailable && (
            <span className="topbar-dot">
              <i /> 内核缺失
            </span>
          )}
          {snapshot.connection.helperInstalled &&
            snapshot.connection.helperOutdated && (
              <span className="topbar-dot">
                <i /> TUN 可升级
              </span>
            )}
          {snapshot.connectionMode === "tun" &&
            !snapshot.connection.helperInstalled && (
              <span className="topbar-dot">
                <i /> TUN 待授权
              </span>
            )}
          {snapshot.connection.connected &&
            snapshot.allowLan &&
            snapshot.lanEndpoint && (
              <span className="topbar-dot ready" title={snapshot.lanEndpoint}>
                <i /> 局域网共享
              </span>
            )}
        </div>

        <div className="topbar-meta" data-no-drag>
          <RoutingPolicySwitch
            variant="topbar"
            value={policy}
            disabled={mapSelectBusy}
            onChange={controller.setRoutingPolicy}
          />
          <TopbarModeSwitch
            value={snapshot.connectionMode}
            disabled={mapSelectBusy}
            onChange={controller.setConnectionMode}
          />
          <div className="hz4-topbar-tools">
            <button
              type="button"
              className={cx("hz4-topbar-icon-btn", testingDelays && "active")}
              aria-label="快速测速"
              title="快速测试全部可用节点延迟"
              disabled={mapSelectBusy || scanning || !hasAvailableNodes}
              onClick={() => void controller.testNodeDelays()}
            >
              {testingDelays ? (
                <Spinner size={12.5} />
              ) : (
                <Gauge size={13} aria-hidden="true" />
              )}
            </button>
            <button
              type="button"
              className="hz4-topbar-icon-btn"
              aria-label="切换外观主题"
              title={themeTooltip}
              disabled={controller.busy === "theme"}
              onClick={() => void controller.setTheme(nextTheme)}
            >
              <ThemeIcon size={13} aria-hidden="true" />
            </button>
            <span className="hz4-topbar-tool-sep" aria-hidden="true" />
            <TerminalCopyControl
              platform={snapshot.platform}
              endpoint={terminalEndpoint}
              port={proxyPort}
              allowLan={snapshot.allowLan}
              disabled={starting}
              onOpenSettings={() => {
                controller.setRegionsOpen(false);
                setSettingsSectionReq((prev) => ({
                  section: "proxy",
                  seq: (prev?.seq ?? 0) + 1,
                }));
                setPage("settings");
              }}
              onToast={controller.showToast}
            />
          </div>
          {!isMac && (
            <div
              className="hz5-window-controls"
              role="group"
              aria-label="窗口控制"
            >
              <button
                type="button"
                className="hz5-win-btn"
                aria-label="最小化窗口"
                title="最小化"
                onClick={() =>
                  void getCurrentWindow()
                    .minimize()
                    .catch(() => {})
                }
              >
                <Minus size={12.5} aria-hidden="true" />
              </button>
              <button
                type="button"
                className="hz5-win-btn"
                aria-label={windowMaximized ? "还原窗口" : "最大化窗口"}
                title={windowMaximized ? "还原" : "最大化"}
                onClick={() =>
                  void getCurrentWindow()
                    .toggleMaximize()
                    .catch(() => {})
                }
              >
                {windowMaximized ? (
                  <Copy size={11} aria-hidden="true" />
                ) : (
                  <Square size={11} aria-hidden="true" />
                )}
              </button>
              <button
                type="button"
                className="hz5-win-btn close"
                aria-label="关闭窗口"
                title="关闭窗口（隐藏到托盘）"
                onClick={() =>
                  void getCurrentWindow()
                    .close()
                    .catch(() => {})
                }
              >
                <X size={13} aria-hidden="true" />
              </button>
            </div>
          )}
        </div>
      </header>

      <motion.main
        ref={mainRef}
        className="app-main"
        data-page={page}
        id="main-content"
        tabIndex={-1}
        aria-label="页面内容"
        animate={
          chainActive
            ? { scale: 0.968, y: 26, x: 0, opacity: 0 }
            : isRecessed
              ? { scale: 0.974, y: 0, x: -12, opacity: 0.52 }
              : { scale: 1, y: 0, x: 0, opacity: 1 }
        }
        transition={SPRING_GENTLE}
        style={{
          pointerEvents: chainActive ? "none" : undefined,
        }}
      >
        {!overviewShowsNotice &&
          (connectionError || controller.startupError) && (
            <div className="app-banner error">
              <AlertTriangle size={16} />
              <span
                title={connectionError || controller.startupError || undefined}
              >
                {connectionError || controller.startupError}
              </span>
              <button
                type="button"
                onClick={() => {
                  if (connectionError)
                    controller.setDismissedError(connectionError);
                  else controller.setStartupError(null);
                }}
                aria-label="关闭错误提示"
              >
                <X size={14} />
              </button>
            </div>
          )}
        {!overviewShowsNotice && warning && (
          <div className="app-banner warning">
            <AlertTriangle size={16} />
            <span title={warning}>{warning}</span>
            {snapshot.connection.routingWarning &&
              page !== routingNoticeDestination(snapshot) && (
                <button
                  type="button"
                  onClick={() => setPage(routingNoticeDestination(snapshot))}
                >
                  查看
                  {routingNoticeDestination(snapshot) === "rules"
                    ? "规则"
                    : "线路"}
                </button>
              )}
          </div>
        )}

        <div className="aura-page-stage">
          <KernelLiveProvider
            connected={snapshot.connection.connected}
            sessionId={snapshot.connection.startedAt}
            page={page}
          >
            <AnimatePresence
              mode="popLayout"
              custom={direction}
              initial={false}
            >
              <motion.div
                key={page}
                ref={pageScrollRef}
                className="page-scroll aura-page-slot"
                custom={direction}
                variants={pageStageVariants}
                initial="enter"
                animate="center"
                exit="exit"
                onScroll={(event) => {
                  scrollPositions.current[page] = event.currentTarget.scrollTop;
                }}
              >
                {page === "overview" && (
                  <Overview
                    snapshot={snapshot}
                    busy={controller.busy}
                    regionsOpen={controller.regionsOpen}
                    hoveredRegion={hoveredRegion}
                    onHoverRegion={setHoveredRegion}
                    onSelectRegion={controller.selectRegion}
                    onNavigate={setPage}
                    onSetRoutingPolicy={controller.setRoutingPolicy}
                    onSetConnectionMode={controller.setConnectionMode}
                    onRefreshNetworkExit={controller.refreshNetworkExit}
                    onToast={controller.showToast}
                    onActiveLatencyChange={setOverviewExitLatencyMs}
                    notice={
                      connectionError || controller.startupError || warning
                    }
                    noticeTone={
                      connectionError || controller.startupError
                        ? "error"
                        : "warning"
                    }
                  />
                )}
                {page === "nodes" && (
                  <NodesPage
                    snapshot={snapshot}
                    busy={controller.busy}
                    focusRegion={nodesFocusRegion}
                    onFocusRegionChange={setNodesFocusRegion}
                    onHoverRegion={setHoveredRegion}
                    onSetRegionPin={controller.setRegionPin}
                    onScan={controller.scanAll}
                    onVerifyNodes={controller.verifyNodes}
                    onTestNodeDelays={controller.testNodeDelays}
                    onCancelScan={controller.cancelScan}
                    onSaveNodeConfig={controller.saveNodeConfig}
                    onSaveChain={controller.saveProxyChain}
                    onUseChain={controller.useChain}
                    onUseNodeExit={controller.useChain}
                    onNavigateSubscriptions={navigateSubscriptions}
                    onToast={controller.showToast}
                  />
                )}
                {page === "connections" && (
                  <ConnectionsPage
                    snapshot={snapshot}
                    busy={controller.busy}
                    onConnect={controller.requestConnect}
                    onSaveRule={controller.saveRule}
                    onToast={controller.showToast}
                    onHoverRegion={setHoveredRegion}
                    onLiveRegionsChange={setLiveExitCodes}
                  />
                )}
                {page === "rules" && (
                  <RulesPage
                    resourceFilter={controller.resourceRules}
                    onResourceFilterUsed={() =>
                      controller.setResourceRules(null)
                    }
                    snapshot={snapshot}
                    busy={controller.busy}
                    onHoverRegion={setHoveredRegion}
                    onSetFallback={controller.setFallback}
                    onSaveRule={controller.saveRule}
                    onDeleteRule={controller.deleteRule}
                    onReorderRule={controller.reorderRule}
                    onMoveRule={controller.moveRule}
                    onBatchUpdateRules={controller.batchUpdateRules}
                    onApplyRulePreset={controller.applyRulePreset}
                    onToast={controller.showToast}
                  />
                )}
                {page === "subscriptions" && (
                  <SubscriptionsPage
                    snapshot={snapshot}
                    busy={controller.busy}
                    onHoverRegions={setHoveredSubRegions}
                    onRefreshSubscription={controller.refreshSubscription}
                    onDeleteSubscription={controller.deleteSubscription}
                    onSetSubscriptionRuleImport={
                      controller.setSubscriptionRuleImport
                    }
                    onSetSubscriptionEnabled={
                      controller.setSubscriptionEnabled
                    }
                    onSetSubscriptionAutoUpdate={
                      controller.setSubscriptionAutoUpdate
                    }
                    onSetSubscriptionFetchMode={
                      controller.setSubscriptionFetchMode
                    }
                    onSetSubscriptionNodeFilter={
                      controller.setSubscriptionNodeFilter
                    }
                    onSaveNodeConfig={controller.saveNodeConfig}
                    onAddManualLinks={controller.addManualLinks}
                    onDeleteManualNode={controller.deleteManualNode}
                    onToast={controller.showToast}
                  />
                )}
                {page === "settings" && (
                  <SettingsPage
                    onResourceRules={openResourceRules}
                    requestedSection={settingsSectionReq}
                    snapshot={snapshot}
                    busy={controller.busy}
                    coreUpdating={controller.coreUpdating}
                    globalErrorShown={Boolean(connectionError)}
                    onAction={controller.runAction}
                    onInstallHelper={controller.installHelper}
                    onUninstallHelper={controller.uninstallHelper}
                    onLoadLogs={controller.loadLogs}
                    onCheckHelper={controller.checkHelper}
                    onSetAllowLan={controller.setAllowLan}
                    onSetDnsEnhanced={controller.setDnsEnhanced}
                    onSetIpv6Enabled={controller.setIpv6Enabled}
                    onSetTheme={controller.setTheme}
                    onCheckCoreUpdate={controller.checkCoreUpdate}
                    onInstallCoreUpdate={controller.installCoreUpdate}
                    onRecheckCore={controller.recheckCore}
                    onSetCoreUpdatePreferences={
                      controller.setCoreUpdatePreferences
                    }
                    onToast={controller.showToast}
                  />
                )}
              </motion.div>
            </AnimatePresence>
          </KernelLiveProvider>
        </div>
      </motion.main>

      <CommandBar
        snapshot={snapshot}
        page={page}
        busyAction={controller.busy}
        onNavigate={setPage}
        onConnect={controller.requestConnect}
        onDisconnect={controller.disconnect}
        regionsOpen={controller.regionsOpen}
        onRegionsOpenChange={controller.setRegionsOpen}
        onSelectRegion={controller.selectRegion}
        onSelectAuto={controller.selectAutoExit}
        onTestDelays={controller.testNodeDelays}
        hoveredRegion={hoveredRegion}
        onHoverRegion={setHoveredRegion}
      />

      {controller.toast && (
        <Toast
          key={controller.toast.id}
          message={controller.toast.message}
          tone={controller.toast.tone}
          onClose={() => controller.setToast(null)}
        />
      )}

      {isLinux && !windowMaximized && (
        <>
          {LINUX_RESIZE_EDGES.map(({ edge, className }) => (
            <div
              key={edge}
              className={cx("hz5-resize-edge", className)}
              aria-hidden="true"
              onMouseDown={(event) => {
                if (event.button !== 0) return;
                event.preventDefault();
                void getCurrentWindow()
                  .startResizeDragging(edge)
                  .catch(() => {});
              }}
            />
          ))}
        </>
      )}
    </div>
  );
}

function TopbarModeSwitch({
  value,
  disabled,
  onChange,
}: {
  value: ConnectionMode;
  disabled?: boolean;
  onChange: (mode: ConnectionMode) => void;
}) {
  return (
    <div
      className="hz4-topbar-seg mode-switch"
      role="group"
      aria-label="接管方式"
    >
      {(
        [
          {
            id: "systemProxy",
            label: "系统代理",
            title: "为支持系统代理的应用接管 HTTP/SOCKS 流量",
          },
          {
            id: "tun",
            label: "TUN",
            title: "使用虚拟网卡全局接管（支持终端与全部应用）",
          },
        ] as const
      ).map((item) => {
        const active = value === item.id;
        return (
          <button
            key={item.id}
            type="button"
            className={cx(active && "active")}
            aria-pressed={active}
            disabled={disabled}
            title={item.title}
            onClick={() => onChange(item.id)}
          >
            {active && (
              <motion.i
                layoutId="aura-topbar-mode-pill"
                className="hz4-topbar-pill"
                aria-hidden="true"
                transition={SPRING_SNAPPY}
              />
            )}
            <span>{item.label}</span>
          </button>
        );
      })}
    </div>
  );
}
