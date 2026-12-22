import {
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { api } from "../api";
import type { Page } from "../components/CommandBar";
import type { ToastAction } from "../context/SpatialStageContext";
import type {
  ActionErrorHandler,
  ActionResult,
  ConnectionMode,
  DefaultFallback,
  NodeConfig,
  NodeView,
  RoutingPolicy,
  RuleInput,
  Snapshot,
  ThemePreference,
} from "../types";

export type ToastState = {
  id: number;
  message: string;
  tone: "success" | "error" | "neutral";
  action?: ToastAction;
};

type AsyncActionResult = Promise<ActionResult>;
type OptimisticPatch = (snapshot: Snapshot) => Snapshot;
type ActionMode = "queued" | "exclusive" | "disconnect";

const EXCLUSIVE_ACTIONS = new Set([
  "connect",
  "connection-mode",
  "scan",
  "helper",
  "apply-subscription",
  "delete",
  "restore",
  "delay-test",
  "helper-check",
  "core-check",
  "core-recheck",
  "network-exit",
]);

const SILENT_BUSY_PREFIXES = [
  "routing-policy",
  "fallback",
  "lan",
  "dns",
  "ipv6",
  "close-on-switch",
  "region:",
  "exit:auto",
  "pin:",
  "core-preferences",
  "maintenance",
  "subscription-rules:",
  "source-auto:",
  "source-fetch:",
];

function isSilentBusyLabel(label: string): boolean {
  return SILENT_BUSY_PREFIXES.some((prefix) =>
    prefix.endsWith(":") ? label.startsWith(prefix) : label === prefix,
  );
}

export function humanError(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
}

export function useAppController() {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const latestSnapshot = useRef<Snapshot | null>(null);
  const optimisticPatchesRef = useRef<Map<string, OptimisticPatch>>(new Map());
  const optimisticSeqRef = useRef<Map<string, number>>(new Map());

  const applyView = useCallback((base: Snapshot): Snapshot => {
    if (optimisticPatchesRef.current.size === 0) return base;
    let view = base;
    for (const patch of optimisticPatchesRef.current.values()) {
      view = patch(view);
    }
    return view;
  }, []);

  const acceptSnapshot = useCallback(
    (next: Snapshot) => {
      if (!latestSnapshot.current || next.revision >= latestSnapshot.current.revision) {
        latestSnapshot.current = next;
      }
      const base = latestSnapshot.current ?? next;
      setSnapshot((current) => {
        if (
          current &&
          current.revision > base.revision &&
          optimisticPatchesRef.current.size === 0
        ) {
          return current;
        }
        return applyView(base);
      });
    },
    [applyView],
  );

  const setOptimisticPatch = useCallback(
    (key: string, patch: OptimisticPatch): number => {
      const seq = (optimisticSeqRef.current.get(key) ?? 0) + 1;
      optimisticSeqRef.current.set(key, seq);
      optimisticPatchesRef.current.set(key, patch);
      setSnapshot((current) => {
        const base = latestSnapshot.current ?? current;
        return base ? applyView(base) : current;
      });
      return seq;
    },
    [applyView],
  );

  const clearOptimisticPatch = useCallback(
    (key: string, seq: number, syncView = true) => {
      if (optimisticSeqRef.current.get(key) !== seq) return;
      optimisticPatchesRef.current.delete(key);
      if (syncView && latestSnapshot.current) {
        setSnapshot(applyView(latestSnapshot.current));
      }
    },
    [applyView],
  );

  const [resourceRules, setResourceRules] = useState<string | null>(null);
  const [page, setPage] = useState<Page>("overview");
  const [regionsOpen, setRegionsOpen] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [coreUpdating, setCoreUpdating] = useState(false);
  const coreUpdateInFlight = useRef(false);
  const [toast, setToast] = useState<ToastState | null>(null);
  const [startupError, setStartupError] = useState<string | null>(null);
  const [dismissedError, setDismissedError] = useState<string | null>(null);
  const [dismissedWarning, setDismissedWarning] = useState<string | null>(null);
  const [permissionPrompt, setPermissionPrompt] = useState(false);
  const scanWasRunning = useRef(false);
  const exclusiveInFlight = useRef<string | null>(null);
  const dnsInFlightRef = useRef(false);
  const disconnectInFlight = useRef(false);
  const busyOwnerRef = useRef(0);
  const actionRevision = useRef(0);
  const mutationQueueRef = useRef<Promise<unknown>>(Promise.resolve());
  const themeChainRef = useRef<Promise<unknown>>(Promise.resolve());
  const themeSeqRef = useRef(0);

  useEffect(() => {
    setRegionsOpen(false);
  }, [page]);

  useEffect(() => {
    if (dismissedError && snapshot?.connection.error !== dismissedError) {
      setDismissedError(null);
    }
  }, [dismissedError, snapshot?.connection.error]);

  useEffect(() => {
    if (dismissedWarning && snapshot?.connection.warning !== dismissedWarning) {
      setDismissedWarning(null);
    }
  }, [dismissedWarning, snapshot?.connection.warning]);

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
        ?.setAttribute("content", resolved === "dark" ? "#0a0c10" : "#f6f5f1");
      // The backend owns the native window theme, including startup and
      // backup restore. Never overwrite it with an unloaded snapshot's default.
    };
    applyTheme();
    media.addEventListener("change", applyTheme);
    return () => media.removeEventListener("change", applyTheme);
  }, [snapshot?.theme]);

  const showToast = useCallback(
    (
      message: string,
      tone: "success" | "error" | "neutral" = "success",
      action?: ToastAction,
    ) => {
      setToast({ id: Date.now() + Math.random(), message, tone, action });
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
  }, [
    snapshot?.scan.message,
    snapshot?.scan.running,
    snapshot?.scan.background,
    showToast,
  ]);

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
        id: number;
        page: Page | null;
        message: string | null;
        error: boolean;
      } | null>("take_tray_notice");
      if (!active || !notice || notice.id <= latest) return;
      latest = notice.id;
      if (notice.page) setPage(notice.page);
      if (notice.message) showToast(notice.message, notice.error ? "error" : "success");
      await refresh();
    };
    const stop = listen("vela://tray", () => {
      void receive().catch(() => undefined);
    });
    // Drain after registering so an action during webview startup is retained.
    void stop.then(() => {
      if (active) return receive();
    }).catch(() => undefined);
    return () => {
      active = false;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, [refresh, showToast]);

  useEffect(() => {
    let active = true;
    let timer = 0;
    let inFlight = false;
    let again = false;
    const tick = async () => {
      if (!active || document.hidden) return;
      if (inFlight) {
        again = true;
        return;
      }
      window.clearTimeout(timer);
      inFlight = true;
      try {
        const update = await api.snapshotUpdate(
          latestSnapshot.current?.catalogueRevision ?? null,
        );
        if (active) {
          if (update.kind === "full") {
            acceptSnapshot(update.value);
          } else if (
            latestSnapshot.current &&
            update.value.revision >= latestSnapshot.current.revision
          ) {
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
    const wake = () => {
      void tick();
    };
    const stop = listen("vela://state", wake);
    void stop.then(wake).catch(wake);
    document.addEventListener("visibilitychange", wake);
    window.addEventListener("focus", wake);
    void api
      .checkHelper()
      .then((result) => {
        if (active) acceptSnapshot(result.snapshot);
      })
      .catch(() => undefined);
    return () => {
      active = false;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", wake);
      window.removeEventListener("focus", wake);
      void stop.then((fn) => fn()).catch(() => undefined);
    };
  }, [acceptSnapshot]);

  const runAction = useCallback(
    async (
      label: string,
      action: () => AsyncActionResult,
      options?: {
        silent?: boolean;
        onError?: ActionErrorHandler;
        mode?: ActionMode;
        optimistic?: { key: string; patch: OptimisticPatch };
      },
    ): Promise<boolean> => {
      const mode: ActionMode =
        options?.mode ??
        (label === "disconnect"
          ? "disconnect"
          : EXCLUSIVE_ACTIONS.has(label)
            ? "exclusive"
            : "queued");

      const isDnsDomain = label.startsWith("dns-");

      if (mode === "disconnect") {
        if (disconnectInFlight.current) return false;
      } else if (mode === "exclusive") {
        if (exclusiveInFlight.current || disconnectInFlight.current) return false;
      } else if (isDnsDomain) {
        if (dnsInFlightRef.current || disconnectInFlight.current) return false;
      }

      const revision = ++actionRevision.current;
      const shouldSetBusy =
        mode === "disconnect" || mode === "exclusive" || !isSilentBusyLabel(label);
      let ownerToken = 0;

      if (mode === "disconnect") {
        disconnectInFlight.current = true;
        ownerToken = ++busyOwnerRef.current;
        setBusy("disconnect");
      } else if (mode === "exclusive") {
        exclusiveInFlight.current = label;
        ownerToken = ++busyOwnerRef.current;
        setBusy(label);
      } else {
        if (isDnsDomain) dnsInFlightRef.current = true;
        if (shouldSetBusy && !disconnectInFlight.current && !exclusiveInFlight.current) {
          ownerToken = ++busyOwnerRef.current;
          setBusy(label);
        }
      }

      const optSeq = options?.optimistic
        ? setOptimisticPatch(options.optimistic.key, options.optimistic.patch)
        : 0;

      const execute = async (): Promise<boolean> => {
        try {
          const result = await action();
          if (options?.optimistic) {
            clearOptimisticPatch(options.optimistic.key, optSeq, false);
          }
          acceptSnapshot(result.snapshot);
          if (revision === actionRevision.current && result.message && !options?.silent) {
            showToast(result.message, "success");
          }
          return true;
        } catch (error) {
          if (options?.optimistic) {
            clearOptimisticPatch(options.optimistic.key, optSeq, true);
          }
          const message = humanError(error);
          options?.onError?.(message);
          if (revision === actionRevision.current) showToast(message, "error");
          await refresh();
          return false;
        } finally {
          if (mode === "disconnect") {
            disconnectInFlight.current = false;
          } else if (mode === "exclusive" && exclusiveInFlight.current === label) {
            exclusiveInFlight.current = null;
          }
          if (isDnsDomain) {
            dnsInFlightRef.current = false;
          }
          if (ownerToken !== 0 && ownerToken === busyOwnerRef.current) {
            setBusy(
              disconnectInFlight.current
                ? "disconnect"
                : exclusiveInFlight.current,
            );
          }
        }
      };

      // Disconnect bypasses queued slow preferences; normal switches queue FIFO
      if (mode === "queued") {
        const queued = mutationQueueRef.current.then(execute, execute);
        mutationQueueRef.current = queued.then(
          () => undefined,
          () => undefined,
        );
        return queued;
      }

      return execute();
    },
    [acceptSnapshot, clearOptimisticPatch, refresh, setOptimisticPatch, showToast],
  );

  const connect = useCallback(async () => {
    if (!latestSnapshot.current) return;
    setDismissedError(null);
    const result = await runAction("connect", api.connect);
    if (result) {
      await refresh();
    }
  }, [refresh, runAction]);

  const requestConnect = useCallback(() => {
    const current = latestSnapshot.current;
    if (!current) return;
    if (
      current.connectionMode === "tun" &&
      !current.connection.helperInstalled
    ) {
      setPermissionPrompt(true);
      return;
    }
    void connect();
  }, [connect]);

  const disconnect = useCallback(async () => {
    const ok = await runAction("disconnect", api.disconnect, { silent: true });
    if (ok) {
      showToast("已断开连接，系统代理已恢复", "neutral", {
        label: "重新连接",
        onClick: () => requestConnect(),
      });
    }
    await refresh();
  }, [refresh, requestConnect, runAction, showToast]);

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
        } else if (next.scan.message) {
          showToast(next.scan.message, "error");
        }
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
  const testNodeDelays = useCallback(
    async (nodeIds?: string[]) =>
      runAction("delay-test", () => api.testNodeDelays(nodeIds)),
    [runAction],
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
      const effective = latestSnapshot.current
        ? applyView(latestSnapshot.current)
        : snapshot;
      if (!effective) return;
      const current: RoutingPolicy = effective.directOnly
        ? "direct"
        : effective.globalProxy
          ? "global"
          : "split";
      if (current === policy) return true;
      return runAction("routing-policy", () => api.setRoutingPolicy(policy), {
        optimistic: {
          key: "routing-policy",
          patch: (s) => ({
            ...s,
            directOnly: policy === "direct",
            globalProxy: policy === "global",
          }),
        },
      });
    },
    [applyView, runAction, snapshot],
  );

  const setFallback = useCallback(
    async (fallback: DefaultFallback) => {
      const effective = latestSnapshot.current
        ? applyView(latestSnapshot.current)
        : snapshot;
      if (!effective || effective.fallback === fallback) return true;
      return runAction("fallback", () => api.setFallback(fallback), {
        optimistic: {
          key: "fallback",
          patch: (s) => ({ ...s, fallback }),
        },
      });
    },
    [applyView, runAction, snapshot],
  );

  const setConnectionMode = useCallback(
    async (mode: ConnectionMode) => {
      const effective = latestSnapshot.current
        ? applyView(latestSnapshot.current)
        : snapshot;
      if (!effective || effective.connectionMode === mode) return true;
      return runAction("connection-mode", () => api.setConnectionMode(mode), {
        optimistic: {
          key: "connection-mode",
          patch: (s) => ({ ...s, connectionMode: mode }),
        },
      });
    },
    [applyView, runAction, snapshot],
  );

  const setAllowLan = useCallback(
    async (allow: boolean) =>
      runAction("lan", () => api.setAllowLan(allow), {
        optimistic: {
          key: "lan",
          patch: (s) => ({ ...s, allowLan: allow }),
        },
      }),
    [runAction],
  );
  const setLanPreferences = useCallback(
    async (
      allowLan: boolean,
      listenInterfaces: string[],
      allowedIps: string[],
      onError?: ActionErrorHandler,
    ) =>
      runAction(
        "lan-preferences",
        () => api.setLanPreferences(allowLan, listenInterfaces, allowedIps),
        {
          onError,
          optimistic: {
            key: "lan-preferences",
            patch: (s) => ({
              ...s,
              allowLan,
              lanListenInterfaces: listenInterfaces,
            }),
          },
        },
      ),
    [runAction],
  );
  const setDnsEnhanced = useCallback(
    async (enabled: boolean) =>
      runAction("dns", () => api.setDnsEnhanced(enabled), {
        optimistic: {
          key: "dns",
          patch: (s) => ({ ...s, dnsEnhanced: enabled }),
        },
      }),
    [runAction],
  );
  const setIpv6Enabled = useCallback(
    async (enabled: boolean) =>
      runAction("ipv6", () => api.setIpv6Enabled(enabled), {
        optimistic: {
          key: "ipv6",
          patch: (s) => ({ ...s, ipv6Enabled: enabled }),
        },
      }),
    [runAction],
  );
  const setDefaultOutboundInterface = useCallback(
    async (interfaceName: string | null) =>
      runAction(
        "default-outbound-interface",
        () => api.setDefaultOutboundInterface(interfaceName),
        {
          optimistic: {
            key: "default-outbound-interface",
            patch: (s) => ({ ...s, defaultOutboundInterface: interfaceName }),
          },
        },
      ),
    [runAction],
  );
  const setTheme = useCallback(
    async (theme: ThemePreference) => {
      const seq = ++themeSeqRef.current;
      const optSeq = setOptimisticPatch("theme", (s) => ({ ...s, theme }));
      const task = themeChainRef.current.then(async () => {
        try {
          const result = await api.setTheme(theme);
          clearOptimisticPatch("theme", optSeq, false);
          acceptSnapshot(result.snapshot);
          if (seq === themeSeqRef.current && result.message) {
            showToast(result.message, "success");
          }
          return true;
        } catch (error) {
          clearOptimisticPatch("theme", optSeq, true);
          if (seq === themeSeqRef.current) {
            showToast(humanError(error), "error");
          }
          await refresh();
          return false;
        }
      });
      themeChainRef.current = task.then(
        () => undefined,
        () => undefined,
      );
      return task;
    },
    [acceptSnapshot, clearOptimisticPatch, refresh, setOptimisticPatch, showToast],
  );

  const checkCoreUpdate = useCallback(
    async () => runAction("core-check", api.checkCoreUpdate),
    [runAction],
  );
  const installCoreUpdate = useCallback(async () => {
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
  }, [acceptSnapshot, refresh, showToast]);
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
    async (code: string, onError?: ActionErrorHandler) =>
      runAction(`region:${code}`, () => api.selectRegion(code), { onError }),
    [runAction],
  );
  const selectAutoExit = useCallback(
    (onError?: ActionErrorHandler) =>
      runAction("exit:auto", () => api.setDefaultExitMode("auto"), { onError }),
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
      runAction("apply-subscription", () => api.applySubscriptionPreview(token), {
        onError,
      }),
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
  const setSubscriptionEnabled = useCallback(
    async (
      id: string,
      enabled: boolean,
      pauseProxy = false,
      onError?: ActionErrorHandler,
    ) =>
      runAction(
        `source:${id}`,
        () => api.setSubscriptionEnabled(id, enabled, pauseProxy),
        { onError },
      ),
    [runAction],
  );
  const setSubscriptionAutoUpdate = useCallback(
    async (id: string, enabled: boolean) =>
      runAction(`source-auto:${id}`, () =>
        api.setSubscriptionAutoUpdate(id, enabled),
      ),
    [runAction],
  );
  const setSubscriptionFetchMode = useCallback(
    async (id: string, mode: import("../types").SubscriptionFetchMode) =>
      runAction(`source-fetch:${id}`, () =>
        api.setSubscriptionFetchMode(id, mode),
      ),
    [runAction],
  );
  const setSubscriptionNodeFilter = useCallback(
    async (
      id: string,
      filter: import("../types").NodeFilter,
      onError?: ActionErrorHandler,
    ) =>
      runAction(
        `source-filter:${id}`,
        () => api.setSubscriptionNodeFilter(id, filter),
        { onError },
      ),
    [runAction],
  );

  const saveNodeConfig = useCallback(
    async (id: string | null, value: NodeConfig, onError?: ActionErrorHandler) =>
      runAction("manual", () => api.saveNodeConfig(id, value), { onError }),
    [runAction],
  );
  const saveProxyChain = useCallback(
    async (id: string | null, value: NodeConfig, onError?: ActionErrorHandler) => {
      const before = new Set(latestSnapshot.current?.nodes.map((node) => node.id));
      const findCreated = (nodes: NodeView[]) => {
        const trimmed = String(value.name).trim();
        return (
          nodes.find(
            (node) => !before.has(node.id) && node.manual && node.name === trimmed,
          ) ??
          nodes.find((node) => !before.has(node.id) && node.manual) ??
          null
        );
      };
      let saved: NodeView | null = null;
      const ok = await runAction(
        "chain",
        async () => {
          const result = await api.saveNodeConfig(id, value);
          saved = id
            ? (result.snapshot.nodes.find((node) => node.id === id) ?? null)
            : findCreated(result.snapshot.nodes);
          return result;
        },
        { onError },
      );
      if (!ok && !id && latestSnapshot.current) {
        saved = findCreated(latestSnapshot.current.nodes);
      }
      return saved;
    },
    [runAction],
  );
  const useChain = useCallback(
    async (nodeId: string, onError?: ActionErrorHandler) =>
      runAction("use-chain", () => api.useNodeExit(nodeId), { onError }),
    [runAction],
  );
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
    async (ruleId: string) =>
      runAction("rule", () => api.deleteRule(ruleId), { silent: true }),
    [runAction],
  );
  const reorderRule = useCallback(
    async (ruleId: string, direction: number) =>
      runAction("rule", () => api.reorderRule(ruleId, direction), {
        silent: true,
      }),
    [runAction],
  );
  const moveRule = useCallback(
    async (
      ruleId: string,
      options: { targetRuleId?: string | null; toTop?: boolean },
    ) =>
      runAction("rule", () => api.moveRule(ruleId, options), {
        silent: true,
      }),
    [runAction],
  );
  const batchUpdateRules = useCallback(
    async (
      input: import("../types").RuleBatchInput,
      onError?: ActionErrorHandler,
    ) => runAction("rule", () => api.batchUpdateRules(input), { onError }),
    [runAction],
  );
  const applyRulePreset = useCallback(
    async (
      presetId: string,
      target?: import("../types").RuleTarget | null,
      outboundInterface?: string | null,
      onError?: ActionErrorHandler,
    ) =>
      runAction(
        "rule",
        () => api.applyRulePreset(presetId, target, outboundInterface),
        { onError },
      ),
    [runAction],
  );
  const setNodeInterfaceOverride = useCallback(
    async (
      nodeId: string,
      interfaceName: string | null,
      onError?: ActionErrorHandler,
    ) =>
      runAction(
        "node-nic-override",
        () => api.setNodeInterfaceOverride(nodeId, interfaceName),
        { onError },
      ),
    [runAction],
  );
  const setRuleInterfaceOverride = useCallback(
    async (
      ruleId: string,
      interfaceName: string | null,
      onError?: ActionErrorHandler,
    ) =>
      runAction(
        "rule-nic-override",
        () => api.setRuleInterfaceOverride(ruleId, interfaceName),
        { onError },
      ),
    [runAction],
  );

  const installHelper = useCallback(
    async () =>
      runAction("helper", () => {
        showToast("等待系统管理员授权…", "neutral");
        return api.installHelper();
      }),
    [runAction, showToast],
  );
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

  return {
    snapshot,
    resourceRules,
    setResourceRules,
    page,
    setPage,
    regionsOpen,
    setRegionsOpen,
    busy,
    coreUpdating,
    toast,
    setToast,
    startupError,
    setStartupError,
    dismissedError,
    setDismissedError,
    dismissedWarning,
    setDismissedWarning,
    permissionPrompt,
    setPermissionPrompt,
    showToast,
    runAction,
    connect,
    requestConnect,
    disconnect,
    scanAll,
    verifyNodes,
    testNodeDelays,
    cancelScan,
    setRoutingPolicy,
    setFallback,
    setConnectionMode,
    setAllowLan,
    setLanPreferences,
    setDnsEnhanced,
    setDefaultOutboundInterface,
    setIpv6Enabled,
    setTheme,
    checkCoreUpdate,
    installCoreUpdate,
    recheckCore,
    setCoreUpdatePreferences,
    refreshNetworkExit,
    selectRegion,
    selectAutoExit,
    setRegionPin,
    refreshSubscription,
    deleteSubscription,
    setSubscriptionRuleImport,
    setSubscriptionEnabled,
    setSubscriptionAutoUpdate,
    setSubscriptionFetchMode,
    setSubscriptionNodeFilter,
    saveNodeConfig,
    saveProxyChain,
    useChain,
    addManualLinks,
    deleteManualNode,
    saveRule,
    deleteRule,
    reorderRule,
    moveRule,
    batchUpdateRules,
    applyRulePreset,
    setNodeInterfaceOverride,
    setRuleInterfaceOverride,
    installHelper,
    uninstallHelper,
    checkHelper,
    loadLogs,
  };
}
