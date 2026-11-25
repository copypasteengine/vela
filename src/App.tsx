import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { AlertTriangle, Power, ShieldCheck, X } from "lucide-react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import CommandBar, { type Page } from "./components/CommandBar";
import Overview from "./components/Overview";
import BrandMark from "./components/BrandMark";
import { Modal, Spinner, Toast } from "./components/ui";
import { KernelLiveProvider } from "./context/KernelLiveContext";
import { useAppController } from "./hooks/useAppController";
import { connectionNotice, routingNoticeDestination } from "./experience";

const loadNodesPage = () => import("./components/NodesPage");
const loadConnectionsPage = () => import("./components/ConnectionsPage");
const loadRulesPage = () => import("./components/RulesPage");
const loadSubscriptionsPage = () => import("./components/SubscriptionsPage");
const loadSettingsPage = () => import("./components/SettingsPage");

const NodesPage = lazy(loadNodesPage);
const ConnectionsPage = lazy(loadConnectionsPage);
const RulesPage = lazy(loadRulesPage);
const SubscriptionsPage = lazy(loadSubscriptionsPage);
const SettingsPage = lazy(loadSettingsPage);

export default function App() {
  const controller = useAppController();
  const { snapshot, page, setPage } = controller;
  const pageScrollRef = useRef<HTMLDivElement>(null);
  const mainRef = useRef<HTMLElement>(null);
  const lastPage = useRef<Page>(page);
  const scrollPositions = useRef<Partial<Record<Page, number>>>({});

  useLayoutEffect(() => {
    pageScrollRef.current?.scrollTo({ top: scrollPositions.current[page] || 0 });
  }, [page]);

  useEffect(() => {
    if (lastPage.current === page) return;
    lastPage.current = page;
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
      if (event.defaultPrevented || event.altKey || event.shiftKey || !(event.metaKey || event.ctrlKey)) {
        return;
      }
      if (document.querySelector(".modal-backdrop")) return;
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
  useEffect(() => {
    if (!ready) return;
    const preload = () => {
      void loadNodesPage().catch(() => {});
      void loadRulesPage().catch(() => {});
      void loadConnectionsPage().catch(() => {});
      void loadSubscriptionsPage().catch(() => {});
      void loadSettingsPage().catch(() => {});
    };
    if (typeof window.requestIdleCallback === "function") {
      const id = window.requestIdleCallback(preload, { timeout: 600 });
      return () => window.cancelIdleCallback(id);
    }
    const timer = window.setTimeout(preload, 300);
    return () => window.clearTimeout(timer);
  }, [ready]);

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

  return (
    <div className="app-shell">
      <header className="app-topbar" onMouseDown={beginWindowDrag}>
        <div className="topbar-spacer" aria-hidden="true" />
        <div className="app-title">
          <BrandMark className="title-brand" />
          <span>VELA</span>
        </div>
        <div className="topbar-meta">
          {!snapshot.coreAvailable && (
            <span className="topbar-dot">
              <i /> 内核缺失
            </span>
          )}
          {snapshot.connection.helperInstalled && snapshot.connection.helperOutdated && (
            <span className="topbar-dot">
              <i /> TUN 可升级
            </span>
          )}
          {snapshot.connectionMode === "tun" && !snapshot.connection.helperInstalled && (
            <span className="topbar-dot">
              <i /> TUN 待授权
            </span>
          )}
          {snapshot.connection.connected && snapshot.allowLan && snapshot.lanEndpoint && (
            <span className="topbar-dot ready" title={snapshot.lanEndpoint}>
              <i /> 局域网共享
            </span>
          )}
          <span className="topbar-version">v{snapshot.version}</span>
        </div>
      </header>

      <main
        ref={mainRef}
        className="app-main"
        data-page={page}
        id="main-content"
        tabIndex={-1}
        aria-label="页面内容"
      >
        {!overviewShowsNotice && (connectionError || controller.startupError) && (
          <div className="app-banner error">
            <AlertTriangle size={16} />
            <span title={connectionError || controller.startupError || undefined}>{connectionError || controller.startupError}</span>
            <button
              type="button"
              onClick={() => {
                if (connectionError) controller.setDismissedError(connectionError);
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
                  查看{routingNoticeDestination(snapshot) === "rules" ? "规则" : "线路"}
                </button>
              )}
          </div>
        )}
        <div
          className="page-scroll"
          ref={pageScrollRef}
          onScroll={(event) => {
            scrollPositions.current[page] = event.currentTarget.scrollTop;
          }}
        >
          <KernelLiveProvider
            connected={snapshot.connection.connected}
            sessionId={snapshot.connection.startedAt}
            page={page}
          >
            <div key={page} className="page-transition">
              <Suspense
                fallback={
                  <div className="page page-loading" aria-busy="true">
                    <Spinner size={18} />
                  </div>
                }
              >
                {page === "overview" && (
                  <Overview
                    snapshot={snapshot}
                    busy={controller.busy}
                    onNavigate={setPage}
                    onSetRoutingPolicy={controller.setRoutingPolicy}
                    onSetConnectionMode={controller.setConnectionMode}
                    onRefreshNetworkExit={controller.refreshNetworkExit}
                    onToast={controller.showToast}
                    notice={connectionError || controller.startupError || warning}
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
                  />
                )}
                {page === "connections" && (
                  <ConnectionsPage
                    snapshot={snapshot}
                    busy={controller.busy}
                    onConnect={controller.requestConnect}
                    onSaveRule={controller.saveRule}
                    onToast={controller.showToast}
                  />
                )}
                {page === "rules" && (
                  <RulesPage
                    resourceFilter={controller.resourceRules}
                    onResourceFilterUsed={() => controller.setResourceRules(null)}
                    snapshot={snapshot}
                    busy={controller.busy}
                    onSetFallback={controller.setFallback}
                    onSaveRule={controller.saveRule}
                    onDeleteRule={controller.deleteRule}
                    onReorderRule={controller.reorderRule}
                    onMoveRule={controller.moveRule}
                  />
                )}
                {page === "subscriptions" && (
                  <SubscriptionsPage
                    snapshot={snapshot}
                    busy={controller.busy}
                    onRefreshSubscription={controller.refreshSubscription}
                    onDeleteSubscription={controller.deleteSubscription}
                    onSetSubscriptionRuleImport={controller.setSubscriptionRuleImport}
                    onSetSubscriptionEnabled={controller.setSubscriptionEnabled}
                    onSetSubscriptionAutoUpdate={controller.setSubscriptionAutoUpdate}
                    onSetSubscriptionNodeFilter={controller.setSubscriptionNodeFilter}
                    onSaveNodeConfig={controller.saveNodeConfig}
                    onAddManualLinks={controller.addManualLinks}
                    onDeleteManualNode={controller.deleteManualNode}
                  />
                )}
                {page === "settings" && (
                  <SettingsPage
                    onResourceRules={openResourceRules}
                    snapshot={snapshot}
                    busy={controller.busy}
                    coreUpdating={controller.coreUpdating}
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
                    onSetCoreUpdatePreferences={controller.setCoreUpdatePreferences}
                    onToast={controller.showToast}
                  />
                )}
              </Suspense>
            </div>
          </KernelLiveProvider>
        </div>
      </main>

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
      />

      {controller.toast && (
        <Toast
          key={controller.toast.id}
          message={controller.toast.message}
          tone={controller.toast.tone}
          onClose={() => controller.setToast(null)}
        />
      )}

      {controller.permissionPrompt && (
        <Modal
          title="需要安装 TUN 助手"
          description="只有 TUN 模式需要管理员权限创建虚拟网卡。Vela 会安装一个只用于启动和停止 Mihomo 的本地助手。"
          onClose={() => controller.setPermissionPrompt(false)}
          footer={
            <>
              <button
                className="button ghost"
                type="button"
                onClick={() => controller.setPermissionPrompt(false)}
              >
                取消
              </button>
              <button
                className="button primary"
                type="button"
                onClick={() => {
                  controller.setPermissionPrompt(false);
                  void controller.connect();
                }}
              >
                <ShieldCheck size={16} />
                继续并授权
              </button>
            </>
          }
        >
          <div className="permission-body">
            <div className="permission-row">
              <Power size={17} />
              <div>
                <strong>只安装一次</strong>
                <span>
                  系统会弹出一次管理员授权，后续切换节点不会重复询问。
                </span>
              </div>
            </div>
            <div className="permission-row">
              <ShieldCheck size={17} />
              <div>
                <strong>权限边界固定</strong>
                <span>助手不接受任意命令，只能操作内置的 Mihomo 内核。</span>
              </div>
            </div>
            <div className="permission-note">
              如果系统要求输入密码，请输入当前系统管理员账户密码。
            </div>
          </div>
        </Modal>
      )}
    </div>
  );
}
