import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { AlertTriangle, Power, ShieldCheck, X } from "lucide-react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { api } from "./api";
import type {
  ActionResult,
  ActionErrorHandler,
  ConnectionMode,
  DefaultFallback,
  NodeConfig,
  NodeView,
  RoutingPolicy,
  RuleInput,
  Snapshot,
  ThemePreference,
} from "./types";
import CommandBar, { type Page } from "./components/CommandBar";
import ConnectionsPage from "./components/ConnectionsPage";
import Overview from "./components/Overview";
import NodesPage from "./components/NodesPage";
import RulesPage from "./components/RulesPage";
import SubscriptionsPage from "./components/SubscriptionsPage";
import SettingsPage from "./components/SettingsPage";
import BrandMark from "./components/BrandMark";
import { Modal, Toast } from "./components/ui";
import { cx } from "./utils";
import { useKernelLive } from "./useKernelLive";
import { connectionNotice, routingNoticeDestination } from "./experience";

type ToastState = {
  id: number;
  message: string;
  tone: "success" | "error" | "neutral";
};

type AsyncActionResult = Promise<ActionResult>;
type AsyncVoidResult = Promise<void>;

export default function App() {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const latestSnapshot = useRef<Snapshot | null>(null);
  const acceptSnapshot = useCallback((next: Snapshot) => {
    if (!latestSnapshot.current || next.revision >= latestSnapshot.current.revision) latestSnapshot.current = next;
    setSnapshot((current) => current && current.revision > next.revision ? current : next);
  }, []);
  const [resourceRules, setResourceRules] = useState<string | null>(null);
  const [page, setPage] = useState<Page>("overview");
  const [regionsOpen, setRegionsOpen] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [coreUpdating, setCoreUpdating] = useState(false);
  const coreUpdateInFlight = useRef(false);
  const [toast, setToast] = useState<ToastState | null>(null);
  const [startupError, setStartupError] = useState<string | null>(null);
  const [dismissedError, setDismissedError] = useState<string | null>(null);
  const [permissionPrompt, setPermissionPrompt] = useState(false);
  const pageScrollRef = useRef<HTMLDivElement>(null);
  const mainRef = useRef<HTMLElement>(null);
  const lastPage = useRef<Page>(page);
  const scrollPositions = useRef<Partial<Record<Page, number>>>({});
  const scanWasRunning = useRef(false);
  const actionInFlight = useRef<string | null>(null);
  const actionRevision = useRef(0);
  const live = useKernelLive(
    snapshot?.connection.connected ?? false,
    snapshot?.connection.startedAt,
    page,
  );

  useEffect(() => {
    setRegionsOpen(false);
  }, [page]);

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
    const preference = snapshot?.theme ?? "system";
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const applyTheme = () => {
      const resolved =
        preference === "system"
          ? media.matches
            ? "dark"
            : "light"
          : preference;
      document.documentElement.dataset.theme = resolved;
      document.documentElement.style.colorScheme = resolved;
      document
        .querySelector('meta[name="theme-color"]')
        ?.setAttribute("content", resolved === "dark" ? "#0b0e0c" : "#f4f2eb");
      // The backend owns the native window theme, including startup and
      // backup restore. Never overwrite it with an unloaded snapshot's default.
    };
    applyTheme();
    media.addEventListener("change", applyTheme);
    return () => media.removeEventListener("change", applyTheme);
  }, [snapshot?.theme]);

  const showToast = useCallback(
    (message: string, tone: "success" | "error" | "neutral" = "success") => {
      setToast({ id: Date.now() + Math.random(), message, tone });
    },
    [],
  );

  useEffect(() => {
    const running = Boolean(snapshot?.scan.running && !snapshot.scan.background);
    if (scanWasRunning.current && !running) {
      const message = snapshot?.scan.message || "节点检测已结束";
      const tone = message.includes("取消")
        ? "neutral"
        : message.includes("检测失败")
          ? "error"
          : message.includes("检测完成") && message.includes("失败 0 个")
            ? "success"
            : "neutral";
      showToast(message, tone);
    }
    scanWasRunning.current = running;
  }, [snapshot?.scan.message, snapshot?.scan.running, snapshot?.scan.background, showToast]);

  const refresh = useCallback(async () => {
    try {
      const next = await api.snapshot();
      acceptSnapshot(next);
      setStartupError(null);
      return next;
    } catch (error) {
      setStartupError(humanError(error));
      return null;
    }
  }, [acceptSnapshot]);

  useEffect(() => {
    let active = true;
    let latest = 0;
    const receive = async () => {
      const notice = await invoke<{
        id: number; page: Page | null; message: string | null; error: boolean;
      } | null>("take_tray_notice");
      if (!active || !notice || notice.id <= latest) return;
      latest = notice.id;
      if (notice.page) setPage(notice.page);
      if (notice.message) showToast(notice.message, notice.error ? "error" : "success");
      await refresh();
    };
    const stop = listen("vela://tray", () => { void receive().catch(() => undefined); });
    // Drain after registering so an action during webview startup is retained.
    void stop.then(() => { if (active) return receive(); }).catch(() => undefined);
    return () => { active = false; void stop.then(unlisten => unlisten()).catch(() => undefined); };
  }, [refresh, showToast]);

  useEffect(() => {
    let active = true;
    let timer = 0;
    let inFlight = false;
    let again = false;
    const tick = async () => {
      if (!active || document.hidden) return;
      if (inFlight) { again = true; return; }
      window.clearTimeout(timer);
      inFlight = true;
      try {
        const update = await api.snapshotUpdate(latestSnapshot.current?.catalogueRevision ?? null);
        if (active) {
          if (update.kind === "full") acceptSnapshot(update.value);
          else if (latestSnapshot.current && update.value.revision >= latestSnapshot.current.revision) {
            acceptSnapshot({ ...latestSnapshot.current, ...update.value });
          }
          setStartupError(null);
        }
      } catch (error) {
        if (active) setStartupError(humanError(error));
      } finally {
        inFlight = false;
        if (active && !document.hidden) {
          timer = window.setTimeout(tick, again ? 0 : 1800);
          again = false;
        }
      }
    };
    const wake = () => { void tick(); };
    const stop = listen("vela://state", wake);
    void stop.then(wake).catch(wake);
    document.addEventListener("visibilitychange", wake);
    window.addEventListener("focus", wake);
    void api.checkHelper().then((result) => { if (active) acceptSnapshot(result.snapshot); }).catch(() => undefined);
    return () => {
      active = false;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", wake);
      window.removeEventListener("focus", wake);
      void stop.then(fn => fn()).catch(() => undefined);
    };
  }, [acceptSnapshot]);

  const runAction = useCallback(
    async (
      label: string,
      action: () => AsyncActionResult,
      options?: { silent?: boolean; onError?: ActionErrorHandler },
    ): Promise<boolean> => {
      if (actionInFlight.current && (label !== "disconnect" || actionInFlight.current === "disconnect")) return false;
      const revision = ++actionRevision.current;
      actionInFlight.current = label;
      setBusy(label);
      try {
        const result = await action();
        acceptSnapshot(result.snapshot);
        if (revision === actionRevision.current && result.message && !options?.silent)
          showToast(result.message, "success");
        return true;
      } catch (error) {
        const message = humanError(error);
        options?.onError?.(message);
        if (revision === actionRevision.current) showToast(message, "error");
        await refresh();
        return false;
      } finally {
        if (revision === actionRevision.current) {
          actionInFlight.current = null;
          setBusy(null);
        }
      }
    },
    [acceptSnapshot, refresh, showToast],
  );

  const connect = useCallback(async () => {
    if (!snapshot) return;
    const result = await runAction("connect", api.connect);
    if (result) {
      await refresh();
    }
  }, [refresh, runAction, snapshot]);

  const requestConnect = useCallback(() => {
    if (!snapshot) return;
    if (
      snapshot.connectionMode === "tun" &&
      !snapshot.connection.helperInstalled
    ) {
      setPermissionPrompt(true);
      return;
    }
    void connect();
  }, [connect, snapshot]);

  const disconnect = useCallback(async () => {
    await runAction("disconnect", api.disconnect);
    await refresh();
  }, [refresh, runAction]);

  const runScan = useCallback(
    async (nodeIds?: string[]): Promise<boolean> => {
      return runAction("scan", async () => {
        const next = await api.startScan(nodeIds);
        if (next.scan.running) {
          showToast(
            nodeIds?.length
              ? `已开始核验 ${nodeIds.length} 个节点`
              : "已开始核验全部节点",
            "neutral",
          );
        } else if (next.scan.message) showToast(next.scan.message, "error");
        return { snapshot: next, message: null };
      });
    },
    [runAction, showToast],
  );
  const scanAll = useCallback(() => runScan(), [runScan]);
  const verifyNodes = useCallback(
    (nodeIds: string[]) => runScan(nodeIds),
    [runScan],
  );

  const cancelScan = useCallback(async () => {
    try {
      await api.cancelScan();
      showToast("正在停止检测…", "neutral");
      await refresh();
    } catch (error) {
      showToast(humanError(error), "error");
    }
  }, [refresh, showToast]);

  const setRoutingPolicy = useCallback(
    async (policy: RoutingPolicy) => {
      const current: RoutingPolicy = snapshot?.directOnly
        ? "direct"
        : snapshot?.globalProxy
          ? "global"
          : "split";
      if (!snapshot || current === policy) return;
      if (snapshot.connection.connected) {
        showToast("正在应用分流设置…", "neutral");
      }
      await runAction("routing-policy", () => api.setRoutingPolicy(policy));
    },
    [runAction, showToast, snapshot],
  );

  const setFallback = useCallback(
    async (fallback: DefaultFallback) => {
      if (!snapshot || snapshot.fallback === fallback) return;
      await runAction("fallback", () => api.setFallback(fallback));
    },
    [runAction, snapshot],
  );

  const setConnectionMode = useCallback(
    async (mode: ConnectionMode) => {
      if (!snapshot || snapshot.connectionMode === mode) return;
      await runAction("connection-mode", () => api.setConnectionMode(mode));
    },
    [runAction, snapshot],
  );

  const setAllowLan = useCallback(
    async (allow: boolean) => runAction("lan", () => api.setAllowLan(allow)),
    [runAction],
  );
  const setDnsEnhanced = useCallback(
    async (enabled: boolean) =>
      runAction("dns", () => api.setDnsEnhanced(enabled)),
    [runAction],
  );
  const setIpv6Enabled = useCallback(
    async (enabled: boolean) =>
      runAction("ipv6", () => api.setIpv6Enabled(enabled)),
    [runAction],
  );

  const setTheme = useCallback(
    async (theme: ThemePreference) =>
      runAction("theme", () => api.setTheme(theme)),
    [runAction],
  );

  const checkCoreUpdate = useCallback(
    async () => runAction("core-check", api.checkCoreUpdate),
    [runAction],
  );
  const installCoreUpdate = useCallback(
    async () => {
      if (coreUpdateInFlight.current) return false;
      coreUpdateInFlight.current = true;
      setCoreUpdating(true);
      try {
        const result = await api.installCoreUpdate();
        acceptSnapshot(result.snapshot);
        if (result.message) showToast(result.message);
        return true;
      } catch (error) {
        showToast(humanError(error), "error");
        await refresh();
        return false;
      } finally {
        coreUpdateInFlight.current = false;
        setCoreUpdating(false);
      }
    },
    [acceptSnapshot, refresh, showToast],
  );
  const recheckCore = useCallback(
    async () => runAction("core-recheck", api.recheckCore),
    [runAction],
  );
  const setCoreUpdatePreferences = useCallback(
    async (autoCheck: boolean, autoUpdate: boolean) =>
      runAction("core-preferences", () =>
        api.setCoreUpdatePreferences(autoCheck, autoUpdate),
      ),
    [runAction],
  );

  const refreshNetworkExit = useCallback(async () => {
    await runAction("network-exit", async () => ({
      snapshot: await api.refreshNetworkExit(),
      message: "当前网络出口已刷新",
    }));
  }, [runAction]);

  const selectRegion = useCallback(
    async (code: string) => {
      return runAction(`region:${code}`, () => api.selectRegion(code));
    },
    [runAction],
  );

  const selectAutoExit = useCallback(
    () => runAction("exit:auto", () => api.setDefaultExitMode("auto")),
    [runAction],
  );

  const setRegionPin = useCallback(
    async (region: string, nodeId: string | null) => {
      await runAction(`pin:${region}:${nodeId || "auto"}`, () =>
        api.setRegionPin(region, nodeId),
      );
    },
    [runAction],
  );

  const refreshSubscription = useCallback(
    async (token: string, onError?: ActionErrorHandler) =>
      runAction("apply-subscription", () => api.applySubscriptionPreview(token), { onError }),
    [runAction],
  );
  const deleteSubscription = useCallback(
    async (id: string, onError?: ActionErrorHandler) =>
      runAction("delete", () => api.deleteSubscription(id), { onError }),
    [runAction],
  );
  const setSubscriptionRuleImport = useCallback(
    async (id: string, enabled: boolean) =>
      runAction(`subscription-rules:${id}`, () =>
        api.setSubscriptionRuleImport(id, enabled),
      ),
    [runAction],
  );
  const setSubscriptionEnabled = useCallback(async (id: string, enabled: boolean, pauseProxy = false) => runAction(`source:${id}`, () => api.setSubscriptionEnabled(id, enabled, pauseProxy)), [runAction]);
  const setSubscriptionAutoUpdate = useCallback(async (id: string, enabled: boolean) => runAction(`source-auto:${id}`, () => api.setSubscriptionAutoUpdate(id, enabled)), [runAction]);
  const saveNodeConfig = useCallback(async (id: string | null, value: NodeConfig, onError?: ActionErrorHandler) => runAction("manual", () => api.saveNodeConfig(id, value), { onError }), [runAction]);
  const saveProxyChain = useCallback(async (id: string | null, value: NodeConfig, onError?: ActionErrorHandler) => {
    const before = new Set(latestSnapshot.current?.nodes.map(node => node.id));
    let saved: NodeView | null = null;
    const ok = await runAction("chain", async () => {
      const result = await api.saveNodeConfig(id, value);
      saved = result.snapshot.nodes.find(node => id ? node.id === id : !before.has(node.id) && node.manual && node.name === String(value.name).trim()) ?? null;
      return result;
    }, { onError });
    // Saving can persist the new node before a network safety check refuses
    // verification. Keep the saved result visible so retrying cannot duplicate it.
    if (!ok && !id) {
      saved = latestSnapshot.current?.nodes.find(node => !before.has(node.id) && node.manual && node.name === String(value.name).trim()) ?? null;
    }
    return saved;
  }, [runAction]);
  const useChain = useCallback(async (nodeId: string, onError?: ActionErrorHandler) =>
    runAction("use-chain", () => api.useNodeExit(nodeId), { onError }), [runAction]);
  const addManualLinks = useCallback(
    async (links: string, name?: string, onError?: ActionErrorHandler) =>
      runAction("manual", () => api.addManualLinks(links, name), { onError }),
    [runAction],
  );
  const deleteManualNode = useCallback(
    async (id: string, onError?: ActionErrorHandler) =>
      runAction("delete", () => api.deleteManualNode(id), { onError }),
    [runAction],
  );
  const saveRule = useCallback(
    async (
      ruleId: string | null,
      input: RuleInput,
      onError?: ActionErrorHandler,
    ) => runAction("rule", () => api.saveRule(ruleId, input), { onError }),
    [runAction],
  );
  const deleteRule = useCallback(
    async (ruleId: string) => runAction("rule", () => api.deleteRule(ruleId)),
    [runAction],
  );
  const reorderRule = useCallback(
    async (ruleId: string, direction: number) =>
      runAction("rule", () => api.reorderRule(ruleId, direction), {
        silent: true,
      }),
    [runAction],
  );
  const installHelper = useCallback(async () => {
    showToast("等待系统管理员授权…", "neutral");
    return runAction("helper", api.installHelper);
  }, [runAction, showToast]);
  const uninstallHelper = useCallback(
    async () => runAction("helper", api.uninstallHelper),
    [runAction],
  );
  const checkHelper = useCallback(async () => {
    return runAction(
      "helper-check",
      async () => {
        const result = await api.checkHelper();
        const helperOutdated = result.snapshot.connection.helperOutdated;
        showToast(
          helperOutdated
            ? "TUN 助手可更新，连接时将自动升级"
            : result.snapshot.connection.helperInstalled
              ? "TUN 助手运行正常"
              : "未安装 TUN 助手",
          result.snapshot.connection.helperInstalled ? "success" : "neutral",
        );
        return result;
      },
      { silent: true },
    );
  }, [runAction, showToast]);
  const loadLogs = useCallback(async () => {
    try {
      return await api.helperLogs();
    } catch (error) {
      showToast(humanError(error), "error");
      return null;
    }
  }, [showToast]);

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

  if (!snapshot) {
    return (
      <div className="splash">
        <BrandMark className="splash-brand" />
        <h1>Vela</h1>
        <p>正在读取本地路由配置</p>
        <span className="splash-loader" />
        {startupError && <div className="splash-error">{startupError}</div>}
      </div>
    );
  }

  const connectionError =
    snapshot.connection.error && snapshot.connection.error !== dismissedError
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
        <div className="app-title"><BrandMark className="title-brand" />Vela</div>
        <div className="topbar-readouts">
          <span
            className={cx("topbar-chip", snapshot.coreAvailable && "ready")}
          >
            <i /> {snapshot.coreAvailable ? "内核就绪" : "内核缺失"}
          </span>
          {snapshot.connection.helperInstalled && (
            <span
              className={cx(
                "topbar-chip",
                !snapshot.connection.helperOutdated && "ready",
              )}
            >
              <i />{" "}
              {snapshot.connection.helperOutdated ? "TUN 可升级" : "TUN 就绪"}
            </span>
          )}
          {snapshot.connectionMode === "tun" &&
            !snapshot.connection.helperInstalled && (
              <span className="topbar-chip">
                <i /> TUN 待授权
              </span>
            )}
          {snapshot.connection.connected &&
            snapshot.allowLan &&
            snapshot.lanEndpoint && (
              <span className="topbar-chip ready" title={snapshot.lanEndpoint}>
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
        {!overviewShowsNotice && (connectionError || startupError) && (
          <div className="app-banner error">
            <AlertTriangle size={16} />
            <span>{connectionError || startupError}</span>
            <button
              type="button"
              onClick={() => {
                if (connectionError) setDismissedError(connectionError);
                else setStartupError(null);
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
            <span>{warning}</span>
            {snapshot.connection.routingWarning && page !== routingNoticeDestination(snapshot) && <button type="button" onClick={() => setPage(routingNoticeDestination(snapshot))}>查看{routingNoticeDestination(snapshot) === "rules" ? "规则" : "线路"}</button>}
          </div>
        )}
        <div className="page-scroll" ref={pageScrollRef} onScroll={(event) => { scrollPositions.current[page] = event.currentTarget.scrollTop; }}>
          <div key={page} className="page-transition">
            {page === "overview" && (
              <Overview
                snapshot={snapshot}
                live={live}
                busy={busy}
                onNavigate={setPage}
                onSetRoutingPolicy={setRoutingPolicy}
                onSetConnectionMode={setConnectionMode}
                onSetTheme={setTheme}
                onRefreshNetworkExit={refreshNetworkExit}
                onToast={showToast}
                notice={
                  connectionError || startupError || warning
                }
                noticeTone={
                  connectionError || startupError ? "error" : "warning"
                }
              />
            )}
            {page === "nodes" && (
              <NodesPage
                snapshot={snapshot}
                busy={busy}
                onSetRegionPin={setRegionPin}
                onScan={scanAll}
                onVerifyNodes={verifyNodes}
                onCancelScan={cancelScan}
                onSaveNodeConfig={saveNodeConfig}
                onSaveChain={saveProxyChain}
                onUseChain={useChain}
                onNavigateSubscriptions={() => setPage("subscriptions")}
              />
            )}
            {page === "connections" && (
              <ConnectionsPage snapshot={snapshot} live={live} busy={busy} onSaveRule={saveRule} onToast={showToast} />
            )}
            {page === "rules" && (
              <RulesPage
                resourceFilter={resourceRules}
                onResourceFilterUsed={() => setResourceRules(null)}
                snapshot={snapshot}
                busy={busy}
                onSetFallback={setFallback}
                onSaveRule={saveRule}
                onDeleteRule={deleteRule}
                onReorderRule={reorderRule}
              />
            )}
            {page === "subscriptions" && (
              <SubscriptionsPage
                snapshot={snapshot}
                busy={busy}
                onRefreshSubscription={refreshSubscription}
                onDeleteSubscription={deleteSubscription}
                onSetSubscriptionRuleImport={setSubscriptionRuleImport}
                onSetSubscriptionEnabled={setSubscriptionEnabled}
                onSetSubscriptionAutoUpdate={setSubscriptionAutoUpdate}
                onSaveNodeConfig={saveNodeConfig}
                onAddManualLinks={addManualLinks}
                onDeleteManualNode={deleteManualNode}
              />
            )}
            {page === "settings" && (
              <SettingsPage
                onResourceRules={id => { setResourceRules(id); setPage("rules"); }}
                snapshot={snapshot}
                busy={busy}
                coreUpdating={coreUpdating}
                onAction={runAction}
                onInstallHelper={installHelper}
                onUninstallHelper={uninstallHelper}
                onLoadLogs={loadLogs}
                onCheckHelper={checkHelper}
                onSetAllowLan={setAllowLan}
                onSetDnsEnhanced={setDnsEnhanced}
                onSetIpv6Enabled={setIpv6Enabled}
                onCheckCoreUpdate={checkCoreUpdate}
                onInstallCoreUpdate={installCoreUpdate}
                onRecheckCore={recheckCore}
                onSetCoreUpdatePreferences={setCoreUpdatePreferences}
                onToast={showToast}
              />
            )}
          </div>
        </div>
      </main>

      <CommandBar
        snapshot={snapshot}
        page={page}
        busyAction={busy}
        onNavigate={setPage}
        onConnect={requestConnect}
        onDisconnect={disconnect}
        regionsOpen={regionsOpen}
        onRegionsOpenChange={setRegionsOpen}
        onSelectRegion={selectRegion}
        onSelectAuto={selectAutoExit}
      />

      {toast && (
        <Toast
          key={toast.id}
          message={toast.message}
          tone={toast.tone}
          onClose={() => setToast(null)}
        />
      )}

      {permissionPrompt && (
        <Modal
          title="需要安装 TUN 助手"
          description="只有 TUN 模式需要管理员权限创建虚拟网卡。Vela 会安装一个只用于启动和停止 Mihomo 的本地助手。"
          onClose={() => setPermissionPrompt(false)}
          footer={
            <>
              <button
                className="button ghost"
                type="button"
                onClick={() => setPermissionPrompt(false)}
              >
                取消
              </button>
              <button
                className="button primary"
                type="button"
                onClick={() => {
                  setPermissionPrompt(false);
                  void connect();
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

function humanError(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
}
