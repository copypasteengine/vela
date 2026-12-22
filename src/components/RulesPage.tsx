import { interactionState } from "../experience";
import { usePageState, usePageScroll } from "../usePageState";
import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal } from "react-dom";
import { motion } from "motion/react";
import { FLIP_LAYOUT_LIMIT, VELA_SPRING_TACTILE } from "../motion";
import {
  ArrowDown,
  ArrowRight,
  ArrowUp,
  ArrowUpToLine,
  Check,
  CheckSquare,
  ChevronLeft,
  ChevronRight,
  Copy,
  CopyPlus,
  FlaskConical,
  Gauge,
  GripVertical,
  ListFilter,
  LockKeyhole,
  Network,
  Pencil,
  Plus,
  Search,
  ShieldOff,
  Sparkles,
  Square,
  Trash2,
  TriangleAlert,
  X,
} from "lucide-react";
import { api } from "../api";
import type {
  ActionErrorHandler,
  DefaultFallback,
  MatchType,
  NetworkInterfaceView,
  RouteRule,
  RuleBatchInput,
  RuleInput,
  RuleListItem,
  RulePage,
  RuleSourceFilter,
  RuleTarget,
  RuleTestResult,
  Snapshot,
  StrategyExitSnapshot,
  StrategyExitView,
  TargetKind,
  TargetRouteProbeResult,
} from "../types";
import InterfacePicker from "./InterfacePicker";
import RulePresetsDrawer from "./RulePresetsDrawer";
import {
  countryName,
  cx,
  countryMark,
  formatRelative,
  isDirectNode,
  latencyTone,
  matchTypeLabels,
  outboundInterfaceSourceLabel,
  targetLabel,
} from "../utils";
import type { ToastAction } from "../context/SpatialStageContext";
import {
  focusListRow,
  focusListRowById,
  handleListKeyDown,
  handleSearchArrowDown,
} from "../hooks/useListKeyboard";
import { ConfirmDialog, GlidingGroup, Modal, ModalDismissButton, SearchInput, Select, Spinner, Switch } from "./ui";
import LocalInterfaceOverrideModal from "./LocalInterfaceOverrideModal";

const matchTypes: MatchType[] = [
  "domainSuffix",
  "domain",
  "domainKeyword",
  "domainRegex",
  "ipCidr",
  "ipCidr6",
  "srcIpCidr",
  "geoIp",
  "geoSite",
  "ruleSet",
  "processName",
  "processPath",
  "dstPort",
  "inName",
  "inPort",
  "network",
];

const placeholders: Record<MatchType, string> = {
  domain: "example.com",
  domainSuffix: "google.com",
  domainKeyword: "openai",
  domainRegex: "^(ads?|track)\\\\.",
  ipCidr: "10.0.0.0/8",
  ipCidr6: "2001:db8::/32",
  srcIpCidr: "192.168.1.0/24 或 fd00::/8",
  geoIp: "JP",
  geoSite: "cn 或 geolocation-!cn",
  ruleSet: "从已导入资源中选择",
  processName: "firefox",
  processPath: "/usr/bin/firefox",
  dstPort: "443、8000-8080 或 80/443",
  inName: "vela-lan-0",
  inPort: "7890 或 7890/7891",
  network: "tcp 或 udp",
};

const RULE_PAGE_SIZE = 50;

type EnabledFilter = "all" | "enabled" | "disabled";

type RuleModalState =
  | { mode: "new" }
  | { mode: "edit"; rule: RuleListItem }
  | { mode: "fromRule"; source: RuleListItem };

export default function RulesPage({
  resourceFilter, onResourceFilterUsed,
  snapshot,
  busy,
  onHoverRegion,
  onSetFallback,
  onSaveRule,
  onDeleteRule,
  onReorderRule,
  onMoveRule,
  onBatchUpdateRules,
  onApplyRulePreset,
  onSetRuleInterfaceOverride,
  onToast,
}: {
  resourceFilter: string | null;
  onResourceFilterUsed: () => void;
  snapshot: Snapshot;
  busy: string | null;
  onHoverRegion?: (code: string | null) => void;
  onSetFallback: (fallback: DefaultFallback) => void;
  onSaveRule: (
    ruleId: string | null,
    input: RuleInput,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
  onDeleteRule: (ruleId: string) => Promise<boolean>;
  onReorderRule: (ruleId: string, direction: number) => Promise<boolean>;
  onMoveRule: (
    ruleId: string,
    options: { targetRuleId?: string | null; toTop?: boolean },
  ) => Promise<boolean>;
  onBatchUpdateRules?: (
    input: RuleBatchInput,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
  onApplyRulePreset?: (
    presetId: string,
    target?: RuleTarget | null,
    outboundInterface?: string | null,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
  onSetRuleInterfaceOverride?: (
    ruleId: string,
    interfaceName: string | null,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
  onToast?: (
    message: string,
    tone?: "success" | "error" | "neutral",
    action?: ToastAction,
  ) => void;
}) {
  const [editing, setEditing] = useState<RuleModalState | null>(null);
  const [rulePage, setRulePage] = useState<RulePage | null>(null);
  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);
  const listScroll = usePageScroll("rules.list", Boolean(rulePage));
  const [query, setQuery] = usePageState("rules.query", "");
  const [sourceFilter, setSourceFilter] = usePageState<RuleSourceFilter>("rules.source", "all");
  const [enabledFilter, setEnabledFilter] = usePageState<EnabledFilter>("rules.enabled", "all");
  const [matchTypeFilter, setMatchTypeFilter] = usePageState<"all" | MatchType>("rules.match", "all");
  const [offset, setOffset] = usePageState("rules.offset", 0);
  useEffect(() => {
    if (!resourceFilter) return;
    setQuery(resourceFilter.replace(/^geosite-/, "")); setSourceFilter("all"); setEnabledFilter("all"); setMatchTypeFilter(resourceFilter.startsWith("geosite-") ? "geoSite" : "ruleSet"); setOffset(0);
    onResourceFilterUsed();
  }, [resourceFilter, onResourceFilterUsed, setQuery, setSourceFilter, setEnabledFilter, setMatchTypeFilter, setOffset]);
  const [loadingRules, setLoadingRules] = useState(false);
  const [loadedSource, setLoadedSource] = useState<RuleSourceFilter>(sourceFilter);
  const [rulesError, setRulesError] = useState<string | null>(null);
  const [strategyExits, setStrategyExits] =
    useState<StrategyExitSnapshot | null>(null);
  const [strategyError, setStrategyError] = useState<string | null>(null);
  const [testerOpen, setTesterOpen] = useState(false);
  const [presetsOpen, setPresetsOpen] = useState(false);
  const [batchMode, setBatchMode] = useState(false);
  const [selectedRuleIds, setSelectedRuleIds] = useState<string[]>([]);
  const [batchTargetKind, setBatchTargetKind] = useState<TargetKind>("default");
  const [batchRegionCode, setBatchRegionCode] = useState(
    snapshot.selectedRegion || snapshot.regions[0]?.code || "",
  );
  const batchSelectableNodes = useMemo(
    () =>
      snapshot.nodes.filter(
        (node) => node.available && (isDirectNode(node) || Boolean(node.geo)),
      ),
    [snapshot.nodes],
  );
  const [batchNodeId, setBatchNodeId] = useState(
    () => batchSelectableNodes[0]?.id || "",
  );
  const [batchOutboundInterface, setBatchOutboundInterface] = useState("");
  const [networkInterfaces, setNetworkInterfaces] = useState<
    NetworkInterfaceView[] | null
  >(null);
  useEffect(() => {
    let active = true;
    void api
      .listNetworkInterfaces(false)
      .then((list) => {
        if (active) setNetworkInterfaces(list);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [
    snapshot.defaultOutboundInterface,
    snapshot.osOutboundInterface,
    snapshot.rulesRevision,
    editing,
  ]);
  const onlineInterfaces = useMemo(
    () =>
      networkInterfaces
        ? new Set(networkInterfaces.filter((i) => i.usable).map((i) => i.name))
        : null,
    [networkInterfaces],
  );
  useEffect(() => {
    if (
      batchSelectableNodes.length > 0 &&
      !batchSelectableNodes.some((n) => n.id === batchNodeId)
    ) {
      setBatchNodeId(batchSelectableNodes[0].id);
    }
  }, [batchNodeId, batchSelectableNodes]);
  const [confirmBatchDelete, setConfirmBatchDelete] = useState(false);
  const [testQuery, setTestQuery] = useState("");
  const [testIp, setTestIp] = useState("");
  const [testProcess, setTestProcess] = useState("");
  const [testPort, setTestPort] = useState("");
  const [testNetwork, setTestNetwork] = useState<"" | "tcp" | "udp">("");
  const [testSrcIp, setTestSrcIp] = useState("");
  const [testInboundName, setTestInboundName] = useState("");
  const [testInboundPort, setTestInboundPort] = useState("");
  const [overrideRule, setOverrideRule] = useState<RuleListItem | null>(null);
  const [showTestExtras, setShowTestExtras] = useState(false);
  const [testingMatch, setTestingMatch] = useState(false);
  const [testResult, setTestResult] = useState<RuleTestResult | null>(null);
  const [testError, setTestError] = useState<string | null>(null);
  const testerInputRef = useRef<HTMLInputElement>(null);
  const [dragSession, setDragSession] = useState<{
    rule: RuleListItem;
    fromIdx: number;
    width: number;
    height: number;
    initX: number;
    initY: number;
  } | null>(null);
  const [dragOver, setDragOver] = useState<{
    id: string;
    position: "before" | "after";
    targetPriority: number;
  } | null>(null);
  const gridRef = useRef<HTMLDivElement>(null);
  const ghostRef = useRef<HTMLDivElement>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const requestSequence = useRef(0);
  const globalProxy = snapshot.globalProxy;
  const directOnly = snapshot.directOnly;
  const { routingBusy: controlsDisabled } = interactionState(snapshot, busy);
  const fallbackDirect = snapshot.fallback === "direct";
  const visibleRules = rulePage?.items || [];
  const strategyKey = [
    snapshot.fallback,
    snapshot.directOnly,
    snapshot.globalProxy,
    snapshot.selectedRegion, snapshot.defaultExitMode,
    ...snapshot.regions.map(
      (region) =>
        `${region.code}:${region.pinnedNodeId || ""}:${region.pinnedNodeUnavailable}`,
    ),
    ...visibleRules.map(
      (rule) =>
        `${rule.id}:${rule.enabled}:${rule.target.kind}:${rule.target.value || ""}:${rule.outboundInterface || ""}`,
    ),
  ].join("|");
  const dropdownFilterCount =
    Number(sourceFilter !== "all") +
    Number(enabledFilter !== "all") +
    Number(matchTypeFilter !== "all");
  const nonSourceFilterCount =
    Number(Boolean(query.trim())) +
    Number(enabledFilter !== "all") +
    Number(matchTypeFilter !== "all");
  const activeFilterCount =
    Number(Boolean(query.trim())) + dropdownFilterCount;
  const canDragRules =
    !batchMode &&
    !controlsDisabled &&
    nonSourceFilterCount === 0 &&
    (rulePage?.items.length ?? 0) > 1;
  const visibleLocalIds = useMemo(
    () => visibleRules.filter((rule) => !rule.subscriptionId).map((rule) => rule.id),
    [visibleRules],
  );
  const selectedLocalSet = useMemo(() => new Set(selectedRuleIds), [selectedRuleIds]);

  const localRuleTotal = rulePage?.localTotal ?? snapshot.localRuleCount;

  useEffect(() => {
    if ((sourceFilter === "subscription" || localRuleTotal === 0) && batchMode) {
      setBatchMode(false);
    }
  }, [sourceFilter, localRuleTotal, batchMode]);

  useEffect(() => {
    if (!batchMode) {
      setSelectedRuleIds([]);
      setConfirmBatchDelete(false);
    }
  }, [batchMode]);

  useEffect(() => {
    if (!batchRegionCode && snapshot.regions.length > 0) {
      setBatchRegionCode(snapshot.selectedRegion || snapshot.regions[0].code);
    }
  }, [batchRegionCode, snapshot.regions, snapshot.selectedRegion]);

  useEffect(() => {
    if (!batchMode) return;
    const valid = new Set(visibleLocalIds);
    setSelectedRuleIds((prev) => {
      const next = prev.filter((id) => valid.has(id));
      return next.length === prev.length ? prev : next;
    });
  }, [batchMode, visibleLocalIds]);

  const toggleRuleSelection = (ruleId: string) => {
    setSelectedRuleIds((prev) =>
      prev.includes(ruleId) ? prev.filter((id) => id !== ruleId) : [...prev, ruleId],
    );
  };

  const runBatchAction = async (action: RuleBatchInput["action"]) => {
    if (!onBatchUpdateRules || selectedRuleIds.length === 0) return;
    const ok = await onBatchUpdateRules({
      ruleIds: selectedRuleIds,
      action,
    });
    if (ok) {
      if (action.kind === "delete") {
        setSelectedRuleIds([]);
        setConfirmBatchDelete(false);
      }
      await refreshCurrentPage();
    }
  };

  useEffect(() => () => {
    dragCleanupRef.current?.();
  }, []);

  useEffect(() => {
    if (!canDragRules) {
      dragCleanupRef.current?.();
    }
  }, [canDragRules]);

  useEffect(() => {
    dragCleanupRef.current?.();
  }, [sourceFilter, enabledFilter, matchTypeFilter, query, offset]);

  const runRuleTest = async () => {
    const hasAnyInput =
      Boolean(testQuery.trim()) ||
      Boolean(testIp.trim()) ||
      Boolean(testProcess.trim()) ||
      Boolean(testPort.trim()) ||
      Boolean(testNetwork) ||
      Boolean(testSrcIp.trim()) ||
      Boolean(testInboundName.trim()) ||
      Boolean(testInboundPort.trim());
    if (testingMatch || !hasAnyInput) {
      return;
    }
    let parsedPort: number | null = null;
    if (testPort.trim()) {
      const num = Number(testPort.trim());
      if (!/^\d+$/.test(testPort.trim()) || !Number.isInteger(num) || num < 1 || num > 65535) {
        setTestError("端口需为 1–65535 的整数");
        return;
      }
      parsedPort = num;
    }
    let parsedInboundPort: number | null = null;
    if (testInboundPort.trim()) {
      const num = Number(testInboundPort.trim());
      if (!/^\d+$/.test(testInboundPort.trim()) || !Number.isInteger(num) || num < 1 || num > 65535) {
        setTestError("入站端口需为 1–65535 的整数");
        return;
      }
      parsedInboundPort = num;
    }
    setTestingMatch(true);
    setTestError(null);
    try {
      const result = await api.testRuleMatch({
        query: testQuery,
        ip: testIp.trim() || null,
        process: testProcess.trim() || null,
        port: parsedPort,
        network: testNetwork || null,
        srcIp: testSrcIp.trim() || null,
        inboundName: testInboundName.trim() || null,
        inboundPort: parsedInboundPort,
      });
      setTestResult(result);
    } catch (error) {
      setTestResult(null);
      setTestError(errorText(error));
    } finally {
      setTestingMatch(false);
    }
  };
  const pageCount = Math.max(
    1,
    Math.ceil((rulePage?.filteredTotal || 0) / RULE_PAGE_SIZE),
  );
  const pageNumber = Math.floor(offset / RULE_PAGE_SIZE) + 1;
  const runtimeByRule = useMemo(
    () =>
      new Map((strategyExits?.rules || []).map((item) => [item.ruleId, item])),
    [strategyExits],
  );

  const fetchRules = useCallback(
    async (nextOffset: number) => {
      const sequence = ++requestSequence.current;
      setLoadingRules(true);
      try {
        const next = await api.rules({
          query,
          source: sourceFilter,
          enabled: enabledFilter === "all" ? null : enabledFilter === "enabled",
          matchType: matchTypeFilter === "all" ? null : matchTypeFilter,
          offset: nextOffset,
          limit: RULE_PAGE_SIZE,
        });
        if (sequence !== requestSequence.current) return null;
        if (next.items.length === 0 && next.filteredTotal > 0 && nextOffset > 0) {
          const lastOffset = Math.max(
            0,
            Math.floor((next.filteredTotal - 1) / RULE_PAGE_SIZE) * RULE_PAGE_SIZE,
          );
          if (lastOffset !== nextOffset) {
            setOffset(lastOffset);
            return await fetchRules(lastOffset);
          }
        }
        setRulePage(next);
        setLoadedSource(sourceFilter);
        if (next.offset !== nextOffset) setOffset(next.offset);
        setRulesError(null);
        return next;
      } catch (error) {
        if (sequence === requestSequence.current) {
          setRulesError(errorText(error));
        }
        return null;
      } finally {
        if (sequence === requestSequence.current) setLoadingRules(false);
      }
    },
    [enabledFilter, matchTypeFilter, query, sourceFilter],
  );

  const previousFilters = useRef(fetchRules);
  useEffect(() => {
    if (previousFilters.current !== fetchRules) {
      previousFilters.current = fetchRules;
      setOffset(0);
    }
  }, [fetchRules, setOffset]);

  useEffect(() => {
    const timer = window.setTimeout(
      () => {
        void fetchRules(offset);
      },
      query.trim() ? 240 : 0,
    );
    return () => { window.clearTimeout(timer); requestSequence.current += 1; };
  }, [fetchRules, query, offset, snapshot.rulesRevision]);

  useEffect(() => {
    if (!snapshot.connection.connected) {
      setStrategyExits(null);
      setStrategyError(null);
      return;
    }
    let cancelled = false;
    let timer = 0;
    const load = async () => {
      try {
        const next = await api.strategyExits(
          visibleRules.map((rule) => rule.id),
        );
        if (!cancelled) {
          setStrategyExits(next);
          setStrategyError(null);
        }
      } catch (error) {
        if (!cancelled) {
          setStrategyExits(null);
          setStrategyError(errorText(error));
        }
      } finally {
        if (!cancelled) timer = window.setTimeout(load, 5000);
      }
    };
    void load();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [snapshot.connection.connected, snapshot.connection.startedAt, strategyKey]);

  const refreshCurrentPage = async () => {
    if (!mountedRef.current) return;
    const next = await fetchRules(offset);
    if (next && next.items.length === 0 && next.filteredTotal > 0) {
      const lastPageOffset =
        Math.floor((next.filteredTotal - 1) / RULE_PAGE_SIZE) * RULE_PAGE_SIZE;
      setOffset(lastPageOffset);
      await fetchRules(lastPageOffset);
    }
  };

  // Single-rule delete skips the confirmation dialog and offers one-click undo.
  const handleDeleteRule = async (rule: RuleListItem, rowIndex: number) => {
    const beforeRuleId = rulePage?.items[rowIndex + 1]?.id ?? null;
    const insertFirst = rule.priority === 1 && !beforeRuleId;
    setRulePage((prev) =>
      prev
        ? {
            ...prev,
            items: prev.items.filter((item) => item.id !== rule.id),
            total: Math.max(0, prev.total - 1),
            filteredTotal: Math.max(0, prev.filteredTotal - 1),
            localTotal: Math.max(0, prev.localTotal - 1),
          }
        : prev,
    );
    const ok = await onDeleteRule(rule.id);
    if (!ok) {
      await refreshCurrentPage();
      return;
    }
    void refreshCurrentPage();
    onToast?.(`已删除规则「${rule.value}」`, "neutral", {
      label: "撤销",
      onClick: async () => {
        const restored = await onSaveRule(rule.id, {
          matchType: rule.matchType,
          noResolve: rule.noResolve,
          value: rule.value,
          target: rule.target,
          outboundInterface: rule.outboundInterface ?? null,
          enabled: rule.enabled,
          beforeRuleId,
          insertFirst,
        });
        if (restored) {
          if (mountedRef.current) await refreshCurrentPage();
          onToast?.(`已恢复规则「${rule.value}」`, "success");
        }
      },
    });
  };

  const startRulePointerDrag = useCallback(
    (
      event: ReactPointerEvent<HTMLElement>,
      rule: RuleListItem,
      rowIndex: number,
    ) => {
      if (!canDragRules || !rulePage) return;
      if (event.button !== 0 || !event.isPrimary) return;
      const target = event.target as HTMLElement;
      const fromHandle = Boolean(target.closest(".rule-drag-handle"));
      if (
        !fromHandle &&
        target.closest("button, a, input, select, textarea, [role='switch']")
      ) {
        return;
      }
      const cardEl = event.currentTarget.closest<HTMLElement>("[data-draggable-rule-id]");
      if (!cardEl) return;

      dragCleanupRef.current?.();

      const cardRect = cardEl.getBoundingClientRect();
      const startX = event.clientX;
      const startY = event.clientY;
      const offsetX = startX - cardRect.left;
      const offsetY = startY - cardRect.top;
      const items = rulePage.items;
      const ruleById = new Map(items.map((item, idx) => [item.id, { item, idx }]));

      let active = false;
      let lastClientX = startX;
      let lastClientY = startY;
      let currentTarget: {
        id: string;
        position: "before" | "after";
        targetPriority: number;
      } | null = null;
      let scrollRaf = 0;

      const updateHitTarget = (clientX: number, clientY: number) => {
        const grid = gridRef.current;
        if (!grid) return;
        const cards = grid.querySelectorAll<HTMLElement>("[data-draggable-rule-id]");
        let hitId: string | null = null;
        const pad = 7;
        for (const el of cards) {
          const r = el.getBoundingClientRect();
          if (
            clientX >= r.left - pad &&
            clientX <= r.right + pad &&
            clientY >= r.top - pad &&
            clientY <= r.bottom + pad
          ) {
            hitId = el.dataset.draggableRuleId || null;
            break;
          }
        }
        if (!hitId || hitId === rule.id) {
          if (currentTarget !== null) {
            currentTarget = null;
            setDragOver(null);
          }
          return;
        }
        const entry = ruleById.get(hitId);
        if (!entry) return;
        const position: "before" | "after" = rowIndex > entry.idx ? "before" : "after";
        if (
          currentTarget?.id !== hitId ||
          currentTarget.position !== position
        ) {
          currentTarget = {
            id: hitId,
            position,
            targetPriority: entry.item.priority,
          };
          setDragOver(currentTarget);
        }
      };

      const stepAutoScroll = () => {
        if (!active) {
          scrollRaf = 0;
          return;
        }
        const scroller = listScroll.ref.current;
        if (scroller) {
          const rect = scroller.getBoundingClientRect();
          const edge = 46;
          let delta = 0;
          if (lastClientY < rect.top + edge) {
            const ratio = Math.min(1, (rect.top + edge - lastClientY) / edge);
            delta = -Math.ceil(ratio * 11);
          } else if (lastClientY > rect.bottom - edge) {
            const ratio = Math.min(1, (lastClientY - (rect.bottom - edge)) / edge);
            delta = Math.ceil(ratio * 11);
          }
          if (delta !== 0) {
            const prev = scroller.scrollTop;
            scroller.scrollTop += delta;
            if (scroller.scrollTop !== prev) {
              updateHitTarget(lastClientX, lastClientY);
            }
          }
        }
        scrollRaf = window.requestAnimationFrame(stepAutoScroll);
      };

      const cleanup = () => {
        if (scrollRaf) {
          window.cancelAnimationFrame(scrollRaf);
          scrollRaf = 0;
        }
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onCancel);
        window.removeEventListener("keydown", onKeyDown, true);
        document.body.classList.remove("is-dragging-rule");
        if (active) {
          active = false;
          setDragSession(null);
          setDragOver(null);
        }
        if (dragCleanupRef.current === cleanup) {
          dragCleanupRef.current = null;
        }
      };

      const onMove = (moveEvent: PointerEvent) => {
        lastClientX = moveEvent.clientX;
        lastClientY = moveEvent.clientY;
        if (!active) {
          if (Math.hypot(lastClientX - startX, lastClientY - startY) < 5) {
            return;
          }
          active = true;
          document.body.classList.add("is-dragging-rule");
          window.getSelection()?.removeAllRanges();
          const initX = lastClientX - offsetX;
          const initY = lastClientY - offsetY;
          setDragSession({
            rule,
            fromIdx: rowIndex,
            width: cardRect.width,
            height: cardRect.height,
            initX,
            initY,
          });
          scrollRaf = window.requestAnimationFrame(stepAutoScroll);
        }
        moveEvent.preventDefault();
        if (ghostRef.current) {
          const x = Math.round(lastClientX - offsetX);
          const y = Math.round(lastClientY - offsetY);
          ghostRef.current.style.transform = `translate3d(${x}px, ${y}px, 0) scale(1.018)`;
        }
        updateHitTarget(lastClientX, lastClientY);
      };

      const onUp = () => {
        const dropTarget = active ? currentTarget : null;
        cleanup();
        if (dropTarget && dropTarget.id !== rule.id) {
          void (async () => {
            const ok = await onMoveRule(rule.id, { targetRuleId: dropTarget.id });
            if (ok) {
              await refreshCurrentPage();
              onToast?.(
                `已移至 #${String(dropTarget.targetPriority).padStart(2, "0")}`,
                "success",
              );
            }
          })();
        }
      };

      const onCancel = () => cleanup();

      const onKeyDown = (keyEvent: KeyboardEvent) => {
        if (keyEvent.key === "Escape") {
          keyEvent.preventDefault();
          keyEvent.stopPropagation();
          cleanup();
        }
      };

      dragCleanupRef.current = cleanup;
      window.addEventListener("pointermove", onMove, { passive: false });
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onCancel);
      window.addEventListener("keydown", onKeyDown, true);
    },
    [canDragRules, listScroll.ref, onMoveRule, onToast, refreshCurrentPage, rulePage],
  );

  useEffect(() => {
    if (!testerOpen) return;
    const id = window.requestAnimationFrame(() => {
      testerInputRef.current?.focus({ preventScroll: true });
    });
    return () => window.cancelAnimationFrame(id);
  }, [testerOpen]);

  const resetFilters = () => {
    setQuery("");
    setSourceFilter("all");
    setEnabledFilter("all");
    setMatchTypeFilter("all");
  };

  return (
    <div className="page rules-page">
      <div className="hz-panorama-head rules-panorama-head">
        <div className="hz-hero-bar">
          <div className="hz-hero-left">
            <div className="hz-hero-kicker">
              <i className={cx("hz-kicker-dot", !directOnly && !globalProxy && "live")} aria-hidden="true" />
              <span>
                {directOnly
                  ? "全部直连模式 · 规则已暂停"
                  : globalProxy
                    ? "全局代理模式 · 规则已暂停"
                    : `分流生效 · 本地 ${rulePage ? rulePage.localTotal : snapshot.localRuleCount} · 订阅 ${rulePage ? rulePage.subscriptionTotal : snapshot.subscriptionRuleCount}`}
              </span>
            </div>

            <div className="hz-hero-headline">
              <h1>规则</h1>
            </div>
          </div>

          <div className="hz-hero-actions">
            {onBatchUpdateRules &&
              sourceFilter !== "subscription" &&
              (batchMode || localRuleTotal > 0) && (
              <button
                className={cx("button subtle", batchMode && "active")}
                type="button"
                aria-pressed={batchMode}
                disabled={controlsDisabled}
                onClick={() => setBatchMode((open) => !open)}
              >
                <CheckSquare size={15} aria-hidden="true" />
                {batchMode ? "退出批量" : "批量管理"}
              </button>
            )}
            {onApplyRulePreset && (
              <button
                className="button subtle"
                type="button"
                disabled={controlsDisabled}
                onClick={() => setPresetsOpen(true)}
              >
                <Sparkles size={15} aria-hidden="true" /> 场景预设
              </button>
            )}
            <button
              className={cx("button subtle rule-tester-toggle", testerOpen && "active")}
              type="button"
              aria-expanded={testerOpen}
              onClick={() => setTesterOpen((open) => !open)}
            >
              <FlaskConical size={15} aria-hidden="true" /> 命中测试
            </button>
            <button
              className="button primary"
              type="button"
              onClick={() => setEditing({ mode: "new" })}
              disabled={controlsDisabled}
            >
              <Plus size={16} /> 添加规则
            </button>
          </div>
        </div>
      </div>

      <div className="hz0-float-bar rules-filter-strip">
        <SearchInput
          value={query}
          onChange={setQuery}
          placeholder="搜索域名、IP、网卡或订阅来源"
          ariaLabel="搜索规则"
          className="rule-search-pill"
          onKeyDown={(event) => handleSearchArrowDown(event, gridRef.current)}
        />

        <GlidingGroup
          activeKey={sourceFilter}
          className="segmented compact-mode rule-source-glide"
          role="group"
          ariaLabel="规则来源"
        >
          <button
            type="button"
            className={cx(sourceFilter === "all" && "active")}
            aria-label="全部规则"
            aria-pressed={sourceFilter === "all"}
            onClick={() => {
              setSourceFilter("all");
              setOffset(0);
            }}
          >
            全部
          </button>
          <button
            type="button"
            className={cx(sourceFilter === "local" && "active")}
            aria-label="本地规则"
            aria-pressed={sourceFilter === "local"}
            onClick={() => {
              setSourceFilter("local");
              setOffset(0);
            }}
          >
            本地
          </button>
          <button
            type="button"
            className={cx(sourceFilter === "subscription" && "active")}
            aria-label="订阅规则"
            aria-pressed={sourceFilter === "subscription"}
            onClick={() => {
              setSourceFilter("subscription");
              setOffset(0);
            }}
          >
            订阅
          </button>
        </GlidingGroup>

        <div className="rule-filter-control">
          <Select
            value={enabledFilter}
            onChange={setEnabledFilter}
            ariaLabel="规则状态"
            options={[
              { value: "all", label: "全部状态" },
              { value: "enabled", label: "已启用" },
              { value: "disabled", label: "已停用" },
            ]}
          />
        </div>
        <div className="rule-filter-control">
          <Select
            value={matchTypeFilter}
            onChange={setMatchTypeFilter}
            ariaLabel="匹配方式"
            options={[
              { value: "all", label: "全部类型" },
              ...matchTypes.map((type) => ({
                value: type,
                label: matchTypeLabels[type],
              })),
            ]}
          />
        </div>
        {dropdownFilterCount > 0 && (
          <button
            className="rule-filter-reset"
            type="button"
            onClick={resetFilters}
          >
            重置
          </button>
        )}

        <div className="rule-fallback-inline" title="本地规则优先；同条件仅首条生效，订阅刷新不改变优先级">
          <span>未命中</span>
          <GlidingGroup
            activeKey={fallbackDirect ? "direct" : "proxy"}
            className="segmented compact-mode"
            role="group"
            ariaLabel="未命中规则时的出口"
          >
            <button type="button" className={cx(fallbackDirect && "active")} aria-pressed={fallbackDirect} onClick={() => onSetFallback("direct")} disabled={controlsDisabled || directOnly || globalProxy}>直连</button>
            <button type="button" className={cx(!fallbackDirect && "active")} aria-pressed={!fallbackDirect} onClick={() => onSetFallback("proxy")} disabled={controlsDisabled || directOnly || globalProxy}>代理</button>
          </GlidingGroup>
        </div>
      </div>

      <div
        className={cx("rule-tester-collapse", testerOpen && "open")}
        inert={!testerOpen}
        aria-hidden={!testerOpen}
      >
        <div className="rule-tester-collapse-inner">
          <div className="rules-pipeline-wrap">
            <div className="rules-pipeline">
              <form
                className="rules-spotlight-tester"
                onSubmit={(event) => {
                  event.preventDefault();
                  void runRuleTest();
                }}
              >
                <FlaskConical size={14} className="rules-tester-icon" aria-hidden="true" />
                <input
                  ref={testerInputRef}
                  type="text"
                  value={testQuery}
                  onChange={(event) => {
                    setTestQuery(event.target.value);
                    setTestError(null);
                  }}
                  onKeyDown={(event) => {
                    if (event.key === "Escape") {
                      event.preventDefault();
                      event.stopPropagation();
                      if (testQuery) {
                        setTestQuery("");
                        setTestResult(null);
                        setTestError(null);
                      } else {
                        setTesterOpen(false);
                      }
                    }
                  }}
                  placeholder="输入域名、URL、IP 或进程即时测命中，如 api.github.com"
                  aria-label="测试目标"
                />
                <button
                  type="button"
                  className={cx("button subtle tiny", showTestExtras && "active")}
                  onClick={() => setShowTestExtras((v) => !v)}
                >
                  高级条件
                </button>
                <button
                  type="submit"
                  className="button primary tiny"
                  disabled={
                    testingMatch ||
                    (!testQuery.trim() &&
                      !testIp.trim() &&
                      !testProcess.trim() &&
                      !testPort.trim() &&
                      !testNetwork &&
                      !testSrcIp.trim() &&
                      !testInboundName.trim() &&
                      !testInboundPort.trim())
                  }
                >
                  {testingMatch ? <Spinner size={12} /> : null}
                  测试
                </button>
                <button
                  type="button"
                  className="icon-button small"
                  aria-label="收起命中测试"
                  title="收起命中测试"
                  onClick={() => setTesterOpen(false)}
                >
                  <X size={13} />
                </button>
              </form>
            </div>

            {showTestExtras && (
              <div className="rule-tester-extras">
                <input
                  type="text"
                  value={testIp}
                  onChange={(event) => {
                    setTestIp(event.target.value);
                    setTestError(null);
                  }}
                  placeholder="附加目标 IP（可选），例如 1.1.1.1"
                  aria-label="附加测试 IP"
                />
                <input
                  type="text"
                  value={testProcess}
                  onChange={(event) => {
                    setTestProcess(event.target.value);
                    setTestError(null);
                  }}
                  placeholder="附加进程名或路径（可选），例如 curl"
                  aria-label="附加测试进程"
                />
                <input
                  type="number"
                  min={1}
                  max={65535}
                  value={testPort}
                  onChange={(event) => {
                    setTestPort(event.target.value);
                    setTestError(null);
                  }}
                  placeholder="目标端口（可选），例如 443"
                  aria-label="附加测试端口"
                />
                <div className="rule-tester-network-select">
                  <Select
                    value={testNetwork}
                    onChange={(value) => {
                      setTestNetwork(value as "" | "tcp" | "udp");
                      setTestError(null);
                    }}
                    ariaLabel="附加测试传输协议"
                    options={[
                      { value: "", label: "协议：不限" },
                      { value: "tcp", label: "TCP" },
                      { value: "udp", label: "UDP" },
                    ]}
                  />
                </div>
                <input
                  type="text"
                  value={testSrcIp}
                  onChange={(event) => {
                    setTestSrcIp(event.target.value);
                    setTestError(null);
                  }}
                  placeholder="来源 IP（可选），如 192.168.1.50"
                  aria-label="附加测试来源 IP"
                />
                <input
                  type="text"
                  value={testInboundName}
                  onChange={(event) => {
                    setTestInboundName(event.target.value);
                    setTestError(null);
                  }}
                  placeholder="入站名称（可选），如 vela-lan-0"
                  aria-label="附加测试入站名称"
                />
                <input
                  type="number"
                  min={1}
                  max={65535}
                  value={testInboundPort}
                  onChange={(event) => {
                    setTestInboundPort(event.target.value);
                    setTestError(null);
                  }}
                  placeholder="入站端口（可选），如 7890"
                  aria-label="附加测试入站端口"
                />
              </div>
            )}
            {testError && (
              <p className="rule-tester-error" role="alert">
                <TriangleAlert size={13} aria-hidden="true" />
                {testError}
              </p>
            )}
            {testResult && (
              <div className="rule-tester-result" role="status">
                <div className="rule-tester-summary">
                  <span className="rule-tester-outcome">
                    <strong
                      className={cx(
                        testResult.effectiveTarget.kind === "reject"
                          ? "reject"
                          : testResult.effectiveTarget.kind !== "direct" &&
                              testResult.resolvedNodeProtocol !== "direct" &&
                              "proxy",
                      )}
                    >
                      {targetLabel(testResult.effectiveTarget, snapshot)}
                    </strong>
                    <small>{testResult.effectiveReason}</small>
                  </span>
                  {testResult.outboundInterface && (
                    <span
                      className="rule-tester-chip"
                      title={`出站来源：${outboundInterfaceSourceLabel(testResult.outboundInterfaceSource)}`}
                    >
                      网卡 {testResult.outboundInterface} ·{" "}
                      {outboundInterfaceSourceLabel(testResult.outboundInterfaceSource)}
                    </span>
                  )}
                  {testResult.geoipCountry && (
                    <span className="rule-tester-chip">GeoIP {testResult.geoipCountry}</span>
                  )}
                  {testResult.normalizedPort != null && (
                    <span className="rule-tester-chip">端口 {testResult.normalizedPort}</span>
                  )}
                  {testResult.normalizedNetwork && (
                    <span className="rule-tester-chip">
                      {testResult.normalizedNetwork.toUpperCase()}
                    </span>
                  )}
                  {testResult.matchedRule && (
                    <span className="rule-tester-hit">
                      <em>#{testResult.matchedRule.priority}</em>
                      <span>{matchTypeLabels[testResult.matchedRule.matchType]}</span>
                      <code>{testResult.matchedRule.value}</code>
                      {testResult.matchedRule.matchedEntry && (
                        <code title={testResult.matchedRule.matchedEntry}>
                          ↳ {testResult.matchedRule.matchedEntry}
                        </code>
                      )}
                      {testResult.matchedRule.sourceName && (
                        <small>（{testResult.matchedRule.sourceName}）</small>
                      )}
                      <button
                        type="button"
                        className="text-button"
                        onClick={() => {
                          setSourceFilter("all");
                          setEnabledFilter("all");
                          setMatchTypeFilter("all");
                          setQuery(testResult.matchedRule!.value);
                          setOffset(0);
                        }}
                      >
                        定位
                      </button>
                    </span>
                  )}
                  <button
                    type="button"
                    className="icon-button tiny rule-tester-dismiss"
                    aria-label="收起测试结果"
                    onClick={() => setTestResult(null)}
                  >
                    <X size={13} />
                  </button>
                </div>
                {testResult.notes.length > 0 && (
                  <div className="rule-tester-notes">
                    {testResult.notes.map((note, idx) => (
                      <small key={idx}>{note}</small>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      </div>

      {(directOnly || globalProxy) && snapshot.ruleCount > 0 && (
        <div className="rules-floating-notice">
          <TriangleAlert size={14} />
          <span>
            {directOnly
              ? "当前为全部直连模式，以下规则暂时休眠。"
              : "当前为全局代理模式，以下规则暂不参与分流。"}
          </span>
        </div>
      )}

      {batchMode && (
        <div className="rules-batch-bar" role="region" aria-label="本地规则批量操作">
          <div className="rules-batch-left">
            <strong>已选 {selectedRuleIds.length} 条本地规则</strong>
            <button
              type="button"
              className="text-button small"
              disabled={visibleLocalIds.length === 0 || controlsDisabled}
              onClick={() =>
                setSelectedRuleIds(
                  selectedRuleIds.length === visibleLocalIds.length ? [] : [...visibleLocalIds],
                )
              }
            >
              {selectedRuleIds.length > 0 && selectedRuleIds.length === visibleLocalIds.length
                ? "取消全选"
                : `全选本页本地 (${visibleLocalIds.length})`}
            </button>
          </div>
          <div className="rules-batch-actions">
            <button
              type="button"
              className="button subtle tiny"
              disabled={selectedRuleIds.length === 0 || controlsDisabled}
              onClick={() => void runBatchAction({ kind: "enable" })}
            >
              批量启用
            </button>
            <button
              type="button"
              className="button subtle tiny"
              disabled={selectedRuleIds.length === 0 || controlsDisabled}
              onClick={() => void runBatchAction({ kind: "disable" })}
            >
              批量停用
            </button>
            <div className="rules-batch-target-group">
              <Select
                value={batchTargetKind}
                onChange={(value) => setBatchTargetKind(value as TargetKind)}
                disabled={selectedRuleIds.length === 0 || controlsDisabled}
                ariaLabel="批量修改目标类型"
                options={[
                  { value: "default", label: "目标：默认出口" },
                  ...(snapshot.regions.length > 0
                    ? [{ value: "region", label: "目标：指定地区" }]
                    : []),
                  ...(batchSelectableNodes.length > 0
                    ? [{ value: "node", label: "目标：指定节点" }]
                    : []),
                  { value: "direct", label: "目标：直连" },
                  { value: "reject", label: "目标：拒绝" },
                ]}
              />
              {batchTargetKind === "region" && snapshot.regions.length > 0 && (
                <Select
                  value={batchRegionCode}
                  onChange={setBatchRegionCode}
                  disabled={selectedRuleIds.length === 0 || controlsDisabled}
                  ariaLabel="批量修改目标地区"
                  options={snapshot.regions.map((region) => ({
                    value: region.code,
                    label: `${countryMark(region.code)} ${countryName(region.code)}`,
                  }))}
                />
              )}
              {batchTargetKind === "node" && batchSelectableNodes.length > 0 && (
                <Select
                  value={batchNodeId}
                  onChange={setBatchNodeId}
                  disabled={selectedRuleIds.length === 0 || controlsDisabled}
                  ariaLabel="批量修改目标节点"
                  options={batchSelectableNodes.map((node) => ({
                    value: node.id,
                    label: isDirectNode(node)
                      ? `直连 · ${node.name}${node.interfaceName ? ` (${node.interfaceName})` : ""}`
                      : `${countryMark(node.geo?.countryCode)} ${node.name}`,
                  }))}
                />
              )}
              <button
                type="button"
                className="button subtle tiny"
                disabled={
                  selectedRuleIds.length === 0 ||
                  controlsDisabled ||
                  (batchTargetKind === "region" && !batchRegionCode) ||
                  (batchTargetKind === "node" && !batchNodeId)
                }
                onClick={() =>
                  void runBatchAction({
                    kind: "setTarget",
                    target:
                      batchTargetKind === "region"
                        ? { kind: "region", value: batchRegionCode }
                        : batchTargetKind === "node"
                          ? { kind: "node", value: batchNodeId }
                          : { kind: batchTargetKind, value: null },
                  })
                }
              >
                应用目标
              </button>
            </div>
            <div className="rules-batch-nic-group">
              <InterfacePicker
                allowAuto
                autoLabel="网卡：跟随默认"
                osDefaultInterface={snapshot.osOutboundInterface}
                interfaces={networkInterfaces ?? undefined}
                value={batchOutboundInterface}
                onChange={setBatchOutboundInterface}
                disabled={selectedRuleIds.length === 0 || controlsDisabled}
                ariaLabel="批量修改出站网卡"
              />
              <button
                type="button"
                className="button subtle tiny"
                disabled={selectedRuleIds.length === 0 || controlsDisabled}
                onClick={() =>
                  void runBatchAction({
                    kind: "setOutboundInterface",
                    outboundInterface: batchOutboundInterface.trim() || null,
                  })
                }
              >
                应用网卡
              </button>
            </div>
            <button
              type="button"
              className="button ghost tiny danger-text"
              disabled={selectedRuleIds.length === 0 || controlsDisabled}
              onClick={() => setConfirmBatchDelete(true)}
            >
              <Trash2 size={12.5} aria-hidden="true" />
              批量删除
            </button>
          </div>
        </div>
      )}

      {rulesError && (
        <div className="rules-floating-notice error" role="alert">
          <TriangleAlert size={14} />
          <span>读取规则失败：{rulesError}</span>
        </div>
      )}

      <div
        className={cx(
          "rules-deck-scroll",
          (directOnly || globalProxy) && "muted",
        )}
        {...listScroll}
      >
        {snapshot.ruleCount === 0 ? (
          <div className="rule-empty-card">
            <ListFilter size={24} />
            <strong>还没有分流规则</strong>
            <p>
              本地规则始终优先，也可以从 Clash/Mihomo 订阅中选择导入规则。
            </p>
            <button
              className="button subtle"
              type="button"
              disabled={controlsDisabled}
              onClick={() => setEditing({ mode: "new" })}
            >
              <Plus size={15} /> 添加第一条规则
            </button>
          </div>
        ) : rulePage && rulePage.filteredTotal === 0 ? (
          sourceFilter === "local" &&
          !query.trim() &&
          enabledFilter === "all" &&
          matchTypeFilter === "all" &&
          (rulePage.localTotal ?? snapshot.localRuleCount) === 0 ? (
            <div className="rule-empty-card">
              <ListFilter size={23} />
              <strong>暂无本地自定义规则</strong>
              <p>本地规则始终优先于订阅规则；可手动添加，或一键导入常用场景预设。</p>
              <div className="rule-empty-actions">
                <button
                  className="button primary"
                  type="button"
                  disabled={controlsDisabled}
                  onClick={() => setEditing({ mode: "new" })}
                >
                  <Plus size={14} /> 添加规则
                </button>
                {onApplyRulePreset && (
                  <button
                    className="button subtle"
                    type="button"
                    disabled={controlsDisabled}
                    onClick={() => setPresetsOpen(true)}
                  >
                    <Sparkles size={14} /> 场景预设
                  </button>
                )}
                <button
                  className="button ghost"
                  type="button"
                  onClick={resetFilters}
                >
                  查看全部规则
                </button>
              </div>
            </div>
          ) : (
            <div className="rule-empty-card">
              <Search size={23} />
              <strong>没有匹配的规则</strong>
              <p>调整搜索内容或来源、状态、类型筛选。</p>
              <button
                className="button subtle"
                type="button"
                onClick={resetFilters}
              >
                <X size={14} /> 清除筛选
              </button>
            </div>
          )
        ) : !rulePage ? (
          <div className="rule-empty-card">
            <Spinner />
            <strong>正在读取规则</strong>
          </div>
        ) : (
          <div
            ref={gridRef}
            className={cx("rules-card-grid", dragSession && "is-dragging")}
            data-rules-source={loadedSource}
            data-rules-loading={loadingRules ? "true" : "false"}
            onKeyDown={(event) =>
              handleListKeyDown(event, {
                onEnter: (row) => {
                  if (controlsDisabled) return;
                  const targetRule = rulePage.items.find(
                    (item) => item.id === row.dataset.rowId,
                  );
                  if (!targetRule) return;
                  if (targetRule.subscriptionId) {
                    setEditing({ mode: "fromRule", source: targetRule });
                  } else {
                    setEditing({ mode: "edit", rule: targetRule });
                  }
                },
                onSpace: (row) => {
                  if (controlsDisabled) return;
                  const targetRule = rulePage.items.find(
                    (item) => item.id === row.dataset.rowId,
                  );
                  if (!targetRule) return;
                  void (async () => {
                    const ok = await onSaveRule(targetRule.id, {
                      matchType: targetRule.matchType,
                      noResolve: targetRule.noResolve,
                      value: targetRule.value,
                      target: targetRule.target,
                      outboundInterface: targetRule.outboundInterface ?? null,
                      enabled: !targetRule.enabled,
                    });
                    if (ok) await refreshCurrentPage();
                  })();
                },
                onDelete: (row, index) => {
                  if (controlsDisabled) return;
                  const targetRule = rulePage.items.find(
                    (item) => item.id === row.dataset.rowId,
                  );
                  if (!targetRule || targetRule.subscriptionId) return;
                  void handleDeleteRule(targetRule, index);
                  const nextIndex = Math.min(index, rulePage.items.length - 2);
                  window.requestAnimationFrame(() =>
                    focusListRow(gridRef.current, nextIndex),
                  );
                },
                onAltMove: (row, _index, direction) => {
                  if (controlsDisabled) return;
                  const targetRule = rulePage.items.find(
                    (item) => item.id === row.dataset.rowId,
                  );
                  if (!targetRule) return;
                  if (direction < 0 && !targetRule.canMoveUp) return;
                  if (direction > 0 && !targetRule.canMoveDown) return;
                  void (async () => {
                    const ok = await onReorderRule(targetRule.id, direction);
                    if (ok) {
                      await refreshCurrentPage();
                      window.requestAnimationFrame(() =>
                        focusListRowById(gridRef.current, targetRule.id),
                      );
                    }
                  })();
                },
              })
            }
          >
            {rulePage.items.map((rule, rowIndex) => (
              <RulePassCard
                key={rule.id}
                rule={rule}
                rowIndex={rowIndex}
                snapshot={snapshot}
                onlineInterfaces={onlineInterfaces}
                disabled={directOnly || globalProxy}
                controlsDisabled={controlsDisabled}
                runtime={runtimeByRule.get(rule.id)}
                connected={snapshot.connection.connected}
                strategyError={strategyError}
                onHoverRegion={onHoverRegion}
                batchMode={batchMode}
                selected={selectedLocalSet.has(rule.id)}
                onToggleSelect={() => toggleRuleSelection(rule.id)}
                canDrag={canDragRules}
                isDragging={dragSession?.rule.id === rule.id}
                enableFlip={
                  !dragSession && rulePage.items.length <= FLIP_LAYOUT_LIMIT
                }
                dragPosition={dragOver?.id === rule.id ? dragOver.position : null}
                onPointerDragStart={(event) => startRulePointerDrag(event, rule, rowIndex)}
                onEdit={() => setEditing({ mode: "edit", rule })}
                onDerive={() => setEditing({ mode: "fromRule", source: rule })}
                onDelete={() => void handleDeleteRule(rule, rowIndex)}
                onToggle={async () => {
                  const ok = await onSaveRule(rule.id, {
                    matchType: rule.matchType,
                    noResolve: rule.noResolve,
                    value: rule.value,
                    target: rule.target,
                    outboundInterface: rule.outboundInterface ?? null,
                    enabled: !rule.enabled,
                  });
                  if (ok) await refreshCurrentPage();
                }}
                onMove={async (direction) => {
                  const ok = await onReorderRule(rule.id, direction);
                  if (ok) await refreshCurrentPage();
                }}
                onPinTop={async () => {
                  const ok = await onMoveRule(rule.id, { toTop: true });
                  if (ok) await refreshCurrentPage();
                }}
                onMapInterface={
                  onSetRuleInterfaceOverride && rule.target.kind !== "reject"
                    ? () => setOverrideRule(rule)
                    : undefined
                }
                onToast={onToast}
              />
            ))}
          </div>
        )}
      </div>

      {rulePage && (
        <footer className="hz-floating-pager rules-floating-pager">
          <div className="hz-floating-pager-stats">
            <span>
              {activeFilterCount > 0
                ? `筛选 ${rulePage.filteredTotal} / ${rulePage.total} 条`
                : `共 ${snapshot.ruleCount} 条规则`}
              {directOnly || globalProxy
                ? ` · 已暂停（${directOnly ? "直连模式" : "全局模式"}）`
                : rulePage.enabledTotal !== rulePage.total
                  ? ` · 启用 ${rulePage.enabledTotal}`
                  : ""}
              {canDragRules ? " · 拖拽行或按钮可调整全部规则优先级" : ""}
            </span>
            {loadingRules && <small>更新中</small>}
          </div>
          {pageCount > 1 && (
            <div className="hz-floating-pager-controls">
              <span className="hz-floating-pager-indicator">
                {pageNumber} / {pageCount}
              </span>
              <button
                type="button"
                className="hz-floating-pager-btn"
                disabled={pageNumber <= 1 || loadingRules}
                onClick={() => {
                  const nextOffset = Math.max(0, offset - RULE_PAGE_SIZE);
                  setOffset(nextOffset);
                }}
                aria-label="上一页"
              >
                <ChevronLeft size={13} />
              </button>
              <button
                type="button"
                className="hz-floating-pager-btn"
                disabled={pageNumber >= pageCount || loadingRules}
                onClick={() => {
                  const nextOffset = offset + RULE_PAGE_SIZE;
                  setOffset(nextOffset);
                }}
                aria-label="下一页"
              >
                <ChevronRight size={13} />
              </button>
            </div>
          )}
        </footer>
      )}

      {dragSession &&
        createPortal(
          <div
            ref={ghostRef}
            className="rule-drag-ghost"
            aria-hidden="true"
            style={{
              width: `${dragSession.width}px`,
              minHeight: `${dragSession.height}px`,
              transform: `translate3d(${Math.round(dragSession.initX)}px, ${Math.round(dragSession.initY)}px, 0) scale(1.018)`,
            }}
          >
            <div className="rule-pass-head">
              <div className="rule-pass-badges">
                <span className="rule-drag-ghost-rank">
                  <GripVertical size={13} aria-hidden="true" />
                  #{String(dragSession.rule.priority).padStart(2, "0")}
                  {dragOver && (
                    <>
                      <ArrowRight size={11} aria-hidden="true" />
                      <strong>#{String(dragOver.targetPriority).padStart(2, "0")}</strong>
                    </>
                  )}
                </span>
                <span className="match-kind-badge">
                  {matchTypeLabels[dragSession.rule.matchType]}
                </span>
                {dragSession.rule.subscriptionId ? (
                  <em className="subscription-rule-tag">
                    <LockKeyhole size={10} /> {dragSession.rule.sourceName || "订阅"}
                  </em>
                ) : (
                  <em className="local-rule-tag">本地规则</em>
                )}
              </div>
              <span className="rule-drag-ghost-tip">
                {dragOver ? "松开调整优先级" : "拖至目标规则上"}
              </span>
            </div>
            <div className="rule-pass-flow">
              <strong className="rule-pass-pattern">{dragSession.rule.value}</strong>
              <ArrowRight size={13} className="rule-flow-arrow" aria-hidden="true" />
              <span className="rule-target-pill proxy">
                <span>{targetLabel(dragSession.rule.target, snapshot)}</span>
              </span>
              {dragSession.rule.outboundInterface &&
                dragSession.rule.target.kind !== "reject" && (
                  <span className="rule-nic-pill">
                    <Network size={11} aria-hidden="true" />
                    <span>{dragSession.rule.outboundInterface}</span>
                  </span>
                )}
            </div>
          </div>,
          document.body,
        )}

      {editing && (
        <RuleModal
          snapshot={snapshot}
          existing={editing.mode === "edit" ? editing.rule : null}
          sourceRule={editing.mode === "fromRule" ? editing.source : null}
          busy={busy === "rule"}
          onClose={() => setEditing(null)}
          onSubmit={async (ruleId, input, onError, options) => {
            const ok = await onSaveRule(ruleId, input, onError);
            if (!ok) return false;
            if (options?.disableSource && options.disableSource.enabled) {
              const src = options.disableSource;
              await onSaveRule(src.id, {
                matchType: src.matchType,
                noResolve: src.noResolve,
                value: src.value,
                target: src.target,
                outboundInterface: src.outboundInterface ?? null,
                enabled: false,
              });
            }
            setEditing(null);
            await refreshCurrentPage();
            return true;
          }}
        />
      )}

      {presetsOpen && onApplyRulePreset && (
        <RulePresetsDrawer
          snapshot={snapshot}
          interfaces={networkInterfaces ?? undefined}
          busy={controlsDisabled}
          onClose={() => setPresetsOpen(false)}
          onApply={async (presetId, target, outboundInterface, onError) => {
            const ok = await onApplyRulePreset(
              presetId,
              target,
              outboundInterface,
              onError,
            );
            if (ok) await refreshCurrentPage();
            return ok;
          }}
        />
      )}

      {confirmBatchDelete && selectedRuleIds.length > 0 && (
        <ConfirmDialog
          title={`删除选中的 ${selectedRuleIds.length} 条本地规则？`}
          description="此操作仅删除勾选的本地自定义规则，订阅规则不受影响。"
          confirmLabel="确认删除"
          danger
          busy={busy === "rule"}
          onClose={() => setConfirmBatchDelete(false)}
          onConfirm={() => void runBatchAction({ kind: "delete" })}
        />
      )}
      {overrideRule && onSetRuleInterfaceOverride && (
        <LocalInterfaceOverrideModal
          title="本机网卡映射"
          subjectLabel={`${matchTypeLabels[overrideRule.matchType]} · ${overrideRule.value}`}
          configuredInterface={overrideRule.outboundInterface}
          effectiveInterface={overrideRule.effectiveOutboundInterface ?? overrideRule.outboundInterface}
          isOverridden={Boolean(overrideRule.interfaceOverridden)}
          allowFollowDefault
          onlineInterfaces={onlineInterfaces}
          busy={busy === "rule-nic-override"}
          onClose={() => setOverrideRule(null)}
          onSave={async (interfaceName, onError) => {
            const ok = await onSetRuleInterfaceOverride(overrideRule.id, interfaceName, onError);
            if (ok) await refreshCurrentPage();
            return ok;
          }}
        />
      )}
    </div>
  );
}

function RulePassCard({
  rule,
  rowIndex,
  snapshot,
  onlineInterfaces,
  disabled,
  controlsDisabled,
  runtime,
  connected,
  strategyError,
  onHoverRegion,
  batchMode = false,
  selected = false,
  onToggleSelect,
  canDrag,
  isDragging,
  enableFlip,
  dragPosition,
  onPointerDragStart,
  onEdit,
  onDerive,
  onDelete,
  onToggle,
  onMove,
  onPinTop,
  onMapInterface,
  onToast,
}: {
  rule: RuleListItem;
  rowIndex: number;
  snapshot: Snapshot;
  onlineInterfaces: Set<string> | null;
  disabled: boolean;
  controlsDisabled: boolean;
  runtime?: StrategyExitView;
  connected: boolean;
  strategyError: string | null;
  onHoverRegion?: (code: string | null) => void;
  batchMode?: boolean;
  selected?: boolean;
  onToggleSelect?: () => void;
  canDrag: boolean;
  isDragging: boolean;
  enableFlip: boolean;
  dragPosition: "before" | "after" | null;
  onPointerDragStart: (event: ReactPointerEvent<HTMLElement>) => void;
  onEdit: () => void;
  onDerive: () => void;
  onDelete: () => void;
  onToggle: () => unknown;
  onMove: (direction: number) => void;
  onPinTop: () => void;
  onMapInterface?: () => void;
  onToast?: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const imported = Boolean(rule.subscriptionId);
  const sourceLabel = rule.sourceName || "订阅";
  const targetNode =
    rule.target.kind === "node"
      ? snapshot.nodes.find((node) => node.id === rule.target.value)
      : undefined;
  const brokenRegion =
    rule.target.kind === "region" &&
    !snapshot.regions.some((region) => region.code === rule.target.value);
  const brokenNode =
    rule.target.kind === "node" &&
    (!targetNode || (!isDirectNode(targetNode) && !targetNode.geo));
  const offlineDirectNode =
    Boolean(targetNode && isDirectNode(targetNode) && targetNode.interfaceOnline === false);
  const isOverridden = Boolean(rule.interfaceOverridden);
  const ruleNic =
    rule.target.kind === "reject"
      ? null
      : (isOverridden ? rule.effectiveOutboundInterface : rule.outboundInterface)?.trim() || null;
  const offlineRuleNic = Boolean(
    ruleNic && onlineInterfaces && !onlineInterfaces.has(ruleNic),
  );
  const broken = brokenRegion || brokenNode;
  const code =
    rule.target.kind === "region" ? rule.target.value?.toUpperCase() || "" : "";
  const target = targetLabel(rule.target, snapshot);
  const targetTone = broken
    ? "broken"
    : rule.target.kind === "direct" ||
        (targetNode && isDirectNode(targetNode))
      ? "direct"
      : rule.target.kind === "reject"
        ? "reject"
        : "proxy";
  const caption = ruleRuntimeCaption(
    rule,
    runtime,
    connected,
    strategyError,
    disabled,
  );
  const copyPattern = async () => {
    try {
      await navigator.clipboard.writeText(rule.value);
      onToast?.("规则内容已复制", "success");
    } catch {
      onToast?.("复制失败", "error");
    }
  };

  return (
    <motion.article
      layout={enableFlip ? "position" : false}
      transition={VELA_SPRING_TACTILE}
      className={cx(
        "rule-pass",
        (disabled || !rule.effective) && "inactive",
        !rule.enabled && "off",
        batchMode && !imported && "batch-selectable",
        batchMode && selected && "batch-selected",
        canDrag && "draggable",
        isDragging && "dragging",
        dragPosition === "before" && "drag-over-before",
        dragPosition === "after" && "drag-over-after",
      )}
      data-draggable-rule-id={canDrag ? rule.id : undefined}
      data-list-row=""
      data-row-id={rule.id}
      tabIndex={rowIndex === 0 ? 0 : -1}
      onFocus={() => {
        if (code) onHoverRegion?.(code);
      }}
      onClick={
        batchMode && !imported
          ? (event) => {
              const target = event.target as HTMLElement;
              if (target.closest("button, a, input, select, [role='switch']")) return;
              onToggleSelect?.();
            }
          : undefined
      }
      onPointerDown={canDrag ? onPointerDragStart : undefined}
      onMouseEnter={() => {
        if (code) onHoverRegion?.(code);
      }}
      onMouseLeave={() => onHoverRegion?.(null)}
    >
      <div className="rule-pass-lead">
        {batchMode && !imported && (
          <button
            type="button"
            className={cx("rule-batch-check", selected && "checked")}
            aria-pressed={selected}
            aria-label={`选择规则 ${rule.value}`}
            onClick={() => onToggleSelect?.()}
          >
            {selected && <Check size={11} aria-hidden="true" />}
          </button>
        )}
        {canDrag ? (
          <span
            className="rule-drag-handle"
            title="按住拖拽调整优先级排序"
            aria-hidden="true"
          >
            <GripVertical size={13} className="rule-drag-grip" />
          </span>
        ) : (
          <span className="rule-drag-spacer" aria-hidden="true" />
        )}
        <span className="rule-number">
          #{String(rule.priority).padStart(2, "0")}
        </span>
        <span className="match-kind-badge">{matchTypeLabels[rule.matchType]}</span>
      </div>

      <div className="rule-pass-flow">
        <strong className="rule-pass-pattern" title={rule.value}>
          {rule.value}
        </strong>
        {imported && (
          <em className="subscription-rule-tag" title={`${sourceLabel}（订阅规则 · 可调整优先级，内容只读）`}>
            <LockKeyhole size={10} /> {sourceLabel}
          </em>
        )}
      </div>

      <div className="rule-pass-route">
        <ArrowRight size={13} className="rule-flow-arrow" aria-hidden="true" />
        <span
          className={cx("rule-target-pill", targetTone)}
          title={runtimeTitle(runtime) || target}
        >
          {code && <span className="rule-target-code">{countryMark(code)}</span>}
          <span>{target}</span>
          {broken ? (
            <span className="broken-target" title="目标已失效">
              <ShieldOff size={12} />
            </span>
          ) : offlineDirectNode && !ruleNic ? (
            <span className="broken-target" title="指定网卡当前未在线">
              <TriangleAlert size={12} />
            </span>
          ) : null}
        </span>
        {(ruleNic || isOverridden) && (
          onMapInterface ? (
            <button
              type="button"
              className={cx("rule-nic-pill", offlineRuleNic && "offline", isOverridden && "overridden")}
              aria-label={`调整规则 ${rule.value} 的本机网卡映射`}
              disabled={controlsDisabled}
              onClick={onMapInterface}
              title={
                offlineRuleNic
                  ? `网卡「${ruleNic}」当前未检测到在线状态，点击调整本机网卡映射（不影响云同步）`
                  : isOverridden
                    ? ruleNic
                      ? `本机映射网卡：${ruleNic}（原配置：${rule.outboundInterface || "默认"}），点击修改`
                      : `当前设备覆盖为跟随默认（原配置：${rule.outboundInterface || "默认"}），点击修改`
                    : `规则指定出站网卡：${ruleNic}，点击可设置本机网卡映射`
              }
            >
              <Network size={11} aria-hidden="true" />
              <span>
                {ruleNic
                  ? isOverridden
                    ? `${ruleNic} · 本机映射`
                    : ruleNic
                  : "本机跟随默认"}
              </span>
              {offlineRuleNic && <TriangleAlert size={11} aria-hidden="true" />}
            </button>
          ) : (
            <span
              className={cx("rule-nic-pill", offlineRuleNic && "offline")}
              title={
                offlineRuleNic
                  ? `规则指定网卡「${ruleNic}」当前未检测到在线状态`
                  : `规则指定出站网卡：${ruleNic}（独立于目标出口）`
              }
            >
              <Network size={11} aria-hidden="true" />
              <span>{ruleNic || "本机跟随默认"}</span>
              {offlineRuleNic && <TriangleAlert size={11} aria-hidden="true" />}
            </span>
          )
        )}
      </div>

      <div className="rule-pass-detail">
        {caption ? (
          <span
            className={cx("rule-runtime", runtime?.error && "has-error")}
            title={rule.pauseReason || runtimeTitle(runtime)}
          >
            {caption}
          </span>
        ) : null}
        <div className="rule-actions">
          <button
            className="icon-button small"
            type="button"
            onClick={() => void copyPattern()}
            aria-label="复制规则内容"
            title="复制规则内容"
          >
            <Copy size={12.5} />
          </button>
          <button
            className="icon-button small"
            type="button"
            disabled={!rule.canMoveUp || controlsDisabled}
            onClick={onPinTop}
            aria-label="置顶规则"
            title="置顶到最前"
          >
            <ArrowUpToLine size={13} />
          </button>
          <button
            className="icon-button small"
            type="button"
            disabled={!rule.canMoveUp || controlsDisabled}
            onClick={() => onMove(-1)}
            aria-label="上移规则"
            title="上移优先级"
          >
            <ArrowUp size={13} />
          </button>
          <button
            className="icon-button small"
            type="button"
            disabled={!rule.canMoveDown || controlsDisabled}
            onClick={() => onMove(1)}
            aria-label="下移规则"
            title="下移优先级"
          >
            <ArrowDown size={13} />
          </button>
          {imported ? (
            <button
              className="icon-button small"
              type="button"
              onClick={onDerive}
              aria-label="修改或基于此订阅规则新建"
              title="覆盖或基于此规则创建本地规则（订阅更新不会冲掉）"
              disabled={controlsDisabled}
            >
              <Pencil size={13} />
            </button>
          ) : (
            <>
              <button
                className="icon-button small"
                type="button"
                onClick={onDerive}
                aria-label="基于此规则新建"
                title="基于此规则新建，可置于其前方或首位"
                disabled={controlsDisabled}
              >
                <CopyPlus size={13} />
              </button>
              <button
                className="icon-button small"
                type="button"
                onClick={onEdit}
                aria-label="编辑规则"
                title="编辑规则"
                disabled={controlsDisabled}
              >
                <Pencil size={13} />
              </button>
              <button
                className="icon-button small danger-hover"
                type="button"
                onClick={onDelete}
                aria-label="删除规则"
                title="删除规则"
                disabled={controlsDisabled}
              >
                <Trash2 size={13} />
              </button>
            </>
          )}
        </div>
      </div>

      <div className="rule-head-controls">
        <Switch
          checked={rule.enabled}
          onChange={onToggle}
          disabled={controlsDisabled}
          label={`${rule.value} 规则开关`}
        />
      </div>
    </motion.article>
  );
}

export function RuleModal({
  snapshot,
  existing,
  initial,
  sourceRule,
  busy,
  onClose,
  onSubmit,
}: {
  snapshot: Snapshot;
  existing: RouteRule | null;
  initial?: RuleInput;
  sourceRule?: RuleListItem | null;
  busy: boolean;
  onClose: () => void;
  onSubmit: (
    ruleId: string | null,
    input: RuleInput,
    onError?: ActionErrorHandler,
    options?: { disableSource?: RuleListItem | null },
  ) => Promise<boolean>;
}) {
  const [resources, setResources] = useState<import("../types").RuleResource[]>([]);
  const [resourceError, setResourceError] = useState<string | null>(null);
  useEffect(() => { let active = true; void api.ruleResources().then(value => { if (active) setResources(value); }).catch(cause => { if (active) setResourceError(String(cause)); }); return () => { active = false; }; }, []);
  const seed = existing || sourceRule || initial;
  const isSubscriptionSource = Boolean(!existing && sourceRule?.subscriptionId);
  const isLocalSource = Boolean(!existing && sourceRule && !sourceRule.subscriptionId);
  const [placement, setPlacement] = useState<"before" | "first" | "end">(
    isLocalSource
      ? "before"
      : isSubscriptionSource
        ? "end"
        : initial?.insertFirst ? "first" : "end",
  );
  const [insertFirst, setInsertFirst] = useState(initial?.insertFirst ?? false);
  const [disableOriginal, setDisableOriginal] = useState(Boolean(sourceRule?.subscriptionId && sourceRule.enabled));
  const regions = useMemo(() => snapshot.regions, [snapshot.regions]);
  const verifiedNodes = useMemo(() => {
    const INFO_PSEUDO_NODE_RE =
      /^(?:剩余)?流量[:：\s]|^到期[:：\s]|^重置[:：\s]|^获取[:：\s]|^套餐[:：\s]|^(?:官网|最新网址|更新订阅|通知|群组)/i;
    const tierOf = (node: Snapshot["nodes"][number]) => {
      if (!node.available) return 4;
      if (isDirectNode(node)) return node.interfaceOnline === false ? 3 : 0;
      if (INFO_PSEUDO_NODE_RE.test(node.name.trim())) return 2;
      if (!node.probeError) return 0;
      return 1;
    };
    return snapshot.nodes
      .filter(
        (node) =>
          (isDirectNode(node) || Boolean(node.geo)) &&
          (node.available || node.id === existing?.target.value),
      )
      .sort((a, b) => {
        const ta = tierOf(a);
        const tb = tierOf(b);
        if (ta !== tb) return ta - tb;
        const da = a.latencyMs ?? Number.POSITIVE_INFINITY;
        const db = b.latencyMs ?? Number.POSITIVE_INFINITY;
        if (da !== db) return da - db;
        return a.name.localeCompare(b.name, "zh-CN");
      });
  }, [snapshot.nodes, existing?.target.value]);
  const [matchType, setMatchType] = useState<MatchType>(
    seed?.matchType ?? "domainSuffix",
  );
  const [value, setValue] = useState(seed?.value ?? "");
  const [probeUrlOverride, setProbeUrlOverride] = useState<string | null>(null);
  const [targetProbe, setTargetProbe] = useState<{
    scope: "regions" | "nodes";
    url: string;
    result: TargetRouteProbeResult;
  } | null>(null);
  const [targetProbing, setTargetProbing] = useState(false);
  const [targetProbeError, setTargetProbeError] = useState<string | null>(null);
  const targetProbeSeqRef = useRef(0);
  const targetProbeCancelRef = useRef(false);

  const modalMatchTypes: MatchType[] = [
    "domainSuffix",
    "domain",
    "ipCidr",
    "srcIpCidr",
    "processName",
    "domainKeyword",
    "domainRegex",
    "ipCidr6",
    "geoIp",
    "geoSite",
    "dstPort",
    "inName",
    "inPort",
    "network",
    "processPath",
    "ruleSet",
  ];

  const derivedProbeUrl = useMemo(() => {
    const raw = value.trim();
    if (!raw) return "";
    if (matchType === "domain" || matchType === "domainSuffix") {
      if (/^https?:\/\//i.test(raw)) {
        try {
          const u = new URL(raw);
          return u.hostname ? `https://${u.hostname}/` : "";
        } catch {
          return "";
        }
      }
      const cleaned = raw.replace(/^(?:\+\.|\*\.|\.)+/, "").split("/")[0];
      return cleaned.includes(".") && !/\s/.test(cleaned) ? `https://${cleaned}/` : "";
    }
    if (matchType === "domainKeyword" && raw.includes(".") && !/\s/.test(raw)) {
      return `https://${raw}/`;
    }
    return "";
  }, [matchType, value]);

  const effectiveProbeUrl = probeUrlOverride ?? derivedProbeUrl;

  useEffect(
    () => () => {
      void api.cancelNodeProbe().catch(() => undefined);
    },
    [],
  );
  const normalizedValue = (input = value) => {
    const text = input.trim();
    if (["domain", "domainSuffix"].includes(matchType) && /^https?:\/\//i.test(text)) {
      try { const url = new URL(text); if (!url.username && !url.password) return url.hostname; } catch { /* validation below explains invalid input */ }
    }
    if ((matchType === "ipCidr" || matchType === "srcIpCidr") && text.split(".").length === 4 && text.split(".").every(part => /^\d+$/.test(part) && String(Number(part)) === part && Number(part) <= 255)) return `${text}/32`;
    if ((matchType === "ipCidr6" || matchType === "srcIpCidr") && !text.includes("/") && text.includes(":")) {
      try { new URL(`http://[${text}]/`); return `${text}/128`; } catch { /* preserve input for validation */ }
    }
    return text;
  };
  const [noResolve, setNoResolve] = useState(seed
    ? seed.noResolve ?? ["ipCidr", "ipCidr6"].includes(seed.matchType)
    : false);
  const isResolutionType = ["ipCidr", "ipCidr6", "geoIp", "ruleSet"].includes(matchType);
  const normalizedInput = normalizedValue();
  const foldCase = ["domain", "domainSuffix", "domainKeyword", "geoSite", "geoIp"].includes(matchType);
  const sameAsSourceCondition = Boolean(
    sourceRule &&
    matchType === sourceRule.matchType &&
    (foldCase
      ? normalizedInput.toLowerCase() === sourceRule.value.trim().toLowerCase()
      : normalizedInput === sourceRule.value.trim()) &&
    (!isResolutionType ||
      noResolve === Boolean(sourceRule.noResolve ?? ["ipCidr", "ipCidr6"].includes(sourceRule.matchType))),
  );
  const isOverridingSubscription = isSubscriptionSource && sameAsSourceCondition;
  const [targetKind, setTargetKind] = useState<TargetKind>(
    seed?.target.kind ??
      (snapshot.selectedRegion
        ? "default"
        : regions.length
          ? "region"
          : "direct"),
  );
  const [regionCode, setRegionCode] = useState(
    seed?.target.kind === "region"
      ? seed.target.value || regions[0]?.code || ""
      : snapshot.selectedRegion || regions[0]?.code || "",
  );
  const [nodeId, setNodeId] = useState(
    seed?.target.kind === "node"
      ? seed.target.value || ""
      : verifiedNodes[0]?.id || "",
  );
  const [outboundInterface, setOutboundInterface] = useState(
    seed?.outboundInterface ?? "",
  );
  const [enabled, setEnabled] = useState(seed?.enabled ?? true);
  const [localError, setLocalError] = useState<{
    field: "value" | "target" | "outboundInterface" | "form";
    message: string;
  } | null>(null);
  const errorId = useId();
  const valueRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!existing && regionCode && !regions.some((region) => region.code === regionCode)) {
      setRegionCode(regions[0]?.code || "");
    }
  }, [regions, regionCode, existing]);
  const selectedRegionOption = regions.find(
    (region) => region.code === regionCode,
  );

  const submit = async () => {
    setLocalError(null);
    if (!value.trim()) {
      setLocalError({ field: "value", message: "请输入要匹配的内容" });
      valueRef.current?.focus();
      return;
    }
    if (targetKind === "region" && !regionCode) {
      setLocalError({
        field: "target",
        message: "还没有已识别地区，请先在节点页完成核验",
      });
      return;
    }
    if (targetKind === "node" && !nodeId) {
      setLocalError({ field: "target", message: "请选择目标节点" });
      return;
    }
    const target =
      targetKind === "region"
        ? { kind: targetKind, value: regionCode }
        : targetKind === "node"
          ? { kind: targetKind, value: nodeId }
          : { kind: targetKind, value: null };
    const resolvedInsertFirst = sourceRule ? placement === "first" : insertFirst;
    const resolvedBeforeRuleId =
      isLocalSource && placement === "before" && sourceRule
        ? sourceRule.id
        : null;
    await onSubmit(
      existing?.id ?? null,
      {
        matchType,
        insertFirst: resolvedInsertFirst,
        beforeRuleId: resolvedBeforeRuleId,
        noResolve: isResolutionType && noResolve,
        value: normalizedInput,
        target,
        outboundInterface:
          targetKind === "reject" ? null : outboundInterface.trim() || null,
        enabled,
      },
      (message) => {
        const field = /域名|IP-CIDR|GEOIP|进程|规则内容/.test(message)
          ? "value"
          : /出站网卡|网卡|TUN 接口/.test(message)
            ? "outboundInterface"
            : /地区|节点|目标/.test(message)
              ? "target"
              : "form";
        setLocalError({ field, message });
        if (field === "value") valueRef.current?.focus();
      },
      isOverridingSubscription && disableOriginal && sourceRule?.enabled
        ? { disableSource: sourceRule }
        : undefined,
    );
  };

  const modalTitle = existing
    ? "编辑分流规则"
    : isOverridingSubscription
      ? "覆盖订阅规则"
      : sourceRule
        ? "基于规则快速新建"
        : "添加分流规则";
  const modalDescription = existing
    ? "为指定网站或应用指定出口；填写域名后再选地区或直连。"
    : isOverridingSubscription
      ? "订阅规则为只读。保持条件不变将创建优先本地规则覆盖它；修改匹配内容则会基于此模板派生新规则。"
      : isSubscriptionSource
        ? "匹配条件已变更，将作为独立本地规则创建，原订阅规则保持不受影响。"
        : isLocalSource
          ? "已预填规则条件，可微调后精准插入到目标规则之前或首位。"
          : "为指定网站或应用指定出口；填写域名后再选地区或直连。";
  const submitLabel = existing
    ? "保存规则"
    : isOverridingSubscription
      ? "保存覆盖规则"
      : "添加规则";

  return (
    <Modal
      title={modalTitle}
      description={modalDescription}
      onClose={onClose}
      canClose={!busy && !targetProbing}
      footer={
        <>
          <ModalDismissButton onFallback={onClose} disabled={busy || targetProbing}>
            取消
          </ModalDismissButton>
          <button
            className="button primary"
            type="button"
            disabled={busy || targetProbing}
            onClick={submit}
          >
            {busy ? <Spinner /> : <Plus size={16} />}
            {submitLabel}
          </button>
        </>
      }
    >
      <div className="form-grid">
        {isSubscriptionSource && sourceRule && (
          <div className="rule-override-banner field full">
            <LockKeyhole size={14} aria-hidden="true" />
            <span>
              {isOverridingSubscription
                ? `来源：${sourceRule.sourceName || "订阅"} · #${sourceRule.priority}（${sourceRule.value}）`
                : `参考：${sourceRule.sourceName || "订阅"} · #${sourceRule.priority}（${sourceRule.value}）· 条件已变更，不覆盖原规则`}
            </span>
          </div>
        )}
        {matchType === "geoIp" && <p className="form-note field full">IP 归属国规则依赖 GeoIP 数据库。请在设置 → 规则与地理库下载或导入；关闭 GeoIP 时规则保留并暂停。保存和连接前会检查资源。</p>}
        {localError && localError.field !== "value" && (
          <div className="form-error" role="alert">
            {localError.message}
          </div>
        )}
        <div className="field">
          <span>匹配方式</span>
          <Select
            value={matchType}
            onChange={(nextType) => {
              const prevType = matchType;
              setMatchType(nextType);
              setLocalError(null);
              if (nextType === "network") {
                if (!["tcp", "udp"].includes(value.trim().toLowerCase())) {
                  setValue("tcp");
                }
              } else if (prevType === "network" && ["tcp", "udp"].includes(value.trim().toLowerCase())) {
                setValue("");
              } else if (nextType === "ruleSet" && !resources.some((r) => r.id === value)) {
                setValue("");
              }
            }}
            ariaLabel="匹配方式"
            options={modalMatchTypes.map((type) => ({
              value: type,
              label:
                ({
                  domainSuffix: "网站及其子域名 · 常用",
                  domain: "仅这个网站",
                  ipCidr: "IP 地址或网段",
                  processName: "指定应用",
                } as Partial<Record<MatchType, string>>)[type] ||
                matchTypeLabels[type],
            }))}
          />
        </div>
        <label className="field">
          <span>匹配内容</span>
          {matchType === "ruleSet" ? <Select value={value} onChange={setValue} disabled={busy} options={[{ value: "", label: "选择规则集资源" }, ...resources.map(resource => ({ value: resource.id, label: `${resource.name} · ${resource.entries} 条` }))]} /> : matchType === "network" ? <Select value={value.trim().toLowerCase() === "udp" ? "udp" : "tcp"} onChange={setValue} disabled={busy} ariaLabel="选择传输协议" options={[{ value: "tcp", label: "TCP" }, { value: "udp", label: "UDP" }]} /> : (
          <input
            ref={valueRef}
            aria-invalid={localError?.field === "value"}
            aria-describedby={
              localError?.field === "value" ? errorId : undefined
            }
            value={value}
            onChange={(event) => {
              setValue(event.target.value);
              if (localError?.field === "value") setLocalError(null);
            }}
            placeholder={matchType === "processPath" && snapshot.platform.startsWith("windows") ? "C:\\Program Files\\Mozilla Firefox\\firefox.exe" : matchType === "processName" && snapshot.platform.startsWith("windows") ? "firefox.exe" : placeholders[matchType]}
            autoFocus
            onBlur={event => setValue(normalizedValue(event.currentTarget.value))}
          />
          )}
          {matchType === "ruleSet" && resourceError && <small role="alert">{resourceError}</small>}
          {localError?.field === "value" && (
            <small className="field-error" role="alert" id={errorId}>
              {localError.message}
            </small>
          )}
          <small>{hintFor(matchType)}</small>
        </label>

        {["processName", "processPath"].includes(matchType) && <p className="form-note field full">仅匹配本机可识别的进程；局域网客户端不适用。无法识别进程时继续匹配后续规则。不同设备的可执行文件名与路径可能不同。</p>}
        {["ipCidr", "ipCidr6", "geoIp", "ruleSet"].includes(matchType) && <div className="field full inline-field">
          <div><span>仅匹配已有 IP</span><small>开启后不为这条规则解析域名；尚无真实 IP 的请求会继续匹配后续规则。</small></div>
          <Switch checked={noResolve} onChange={setNoResolve} disabled={busy} label="仅匹配已有 IP" />
        </div>}
        <div className="field full">
          <span>目标出口</span>
          <GlidingGroup activeKey={`${targetKind}:${verifiedNodes.length > 0}`} className="target-tabs" role="group" ariaLabel="目标出口">
            <button
              type="button"
              className={cx(targetKind === "default" && "active")}
              aria-pressed={targetKind === "default"}
              onClick={() => setTargetKind("default")}
            >
              默认出口
            </button>
            <button
              type="button"
              className={cx(targetKind === "region" && "active")}
              aria-pressed={targetKind === "region"}
              onClick={() => setTargetKind("region")}
            >
              按地区
            </button>
            {verifiedNodes.length > 0 && (
              <button
                type="button"
                className={cx(targetKind === "node" && "active")}
                aria-pressed={targetKind === "node"}
                onClick={() => setTargetKind("node")}
              >
                指定节点
              </button>
            )}
            <button
              type="button"
              className={cx(targetKind === "direct" && "active")}
              aria-pressed={targetKind === "direct"}
              onClick={() => setTargetKind("direct")}
            >
              直连
            </button>
            <button
              type="button"
              className={cx(targetKind === "reject" && "active")}
              aria-pressed={targetKind === "reject"}
              onClick={() => setTargetKind("reject")}
            >
              拒绝
            </button>
          </GlidingGroup>
          {targetKind === "default" && (
            <small>
              跟随底部工具栏选择的默认地区；地区固定节点后也会使用该节点。
            </small>
          )}
        </div>

        {snapshot.nodes.some((n) => n.available && !isDirectNode(n)) && (
          <div className="field full rule-target-probe-box">
            <div className="rule-target-probe-head">
              <span>按目标实测最快节点</span>
              <small>按实际访问目标 URL 并发测速，点击结果即可选用</small>
            </div>
            <div className="rule-target-probe-bar">
              <input
                type="url"
                value={effectiveProbeUrl}
                disabled={busy || targetProbing}
                aria-label="目标测速地址"
                placeholder="https://openai.com（留空将按域名自动预填）"
                onChange={(event) => {
                  setProbeUrlOverride(event.target.value);
                  setTargetProbeError(null);
                }}
              />
              {targetProbing ? (
                <button
                  type="button"
                  className="button subtle small"
                  onClick={() => {
                    targetProbeCancelRef.current = true;
                    void api.cancelNodeProbe().catch(() => undefined);
                  }}
                >
                  <Square size={12} aria-hidden="true" />
                  停止
                </button>
              ) : (
                <button
                  type="button"
                  className="button subtle small"
                  disabled={busy || !effectiveProbeUrl.trim()}
                  onClick={async () => {
                    const url = effectiveProbeUrl.trim();
                    if (!url) return;
                    const scope: "regions" | "nodes" =
                      targetKind === "node" ? "nodes" : "regions";
                    const seq = ++targetProbeSeqRef.current;
                    targetProbeCancelRef.current = false;
                    setTargetProbing(true);
                    setTargetProbeError(null);
                    try {
                      const res = await api.probeTargetRoutes({
                        targetUrl: url,
                        scope,
                        regionCode: null,
                      });
                      if (seq !== targetProbeSeqRef.current) return;
                      setTargetProbe({ scope, url, result: res });
                    } catch (cause) {
                      if (seq !== targetProbeSeqRef.current) return;
                      if (!targetProbeCancelRef.current) {
                        setTargetProbeError(
                          cause instanceof Error ? cause.message : String(cause),
                        );
                      }
                    } finally {
                      if (seq === targetProbeSeqRef.current) {
                        setTargetProbing(false);
                      }
                    }
                  }}
                >
                  <Gauge size={13.5} aria-hidden="true" />
                  按目标测速
                </button>
              )}
            </div>
            {targetProbeError && (
              <small className="field-error" role="alert">
                {targetProbeError}
              </small>
            )}
            {targetProbe &&
              targetProbe.url === effectiveProbeUrl.trim() &&
              targetProbe.scope === (targetKind === "node" ? "nodes" : "regions") && (
              <div className="rule-target-probe-results" role="list" aria-label="目标测速推荐节点">
                <button
                  type="button"
                  className={cx(
                    "rule-probe-chip",
                    targetKind === "direct" && "selected",
                    targetProbe.result.directMs == null && "failed",
                  )}
                  onClick={() => setTargetKind("direct")}
                  title={
                    targetProbe.result.directMs != null
                      ? `直连访问 ${targetProbe.result.targetUrl} 实测 ${targetProbe.result.directMs} ms，点击选用直连`
                      : targetProbe.result.directError || "直连不可达或超时"
                  }
                >
                  <span>直连</span>
                  <em
                    className={
                      targetProbe.result.directMs != null
                        ? latencyTone(targetProbe.result.directMs)
                        : "bad"
                    }
                  >
                    {targetProbe.result.directMs != null ? `${targetProbe.result.directMs}ms` : "超时"}
                  </em>
                </button>
                {targetKind === "node"
                  ? targetProbe.result.nodes.slice(0, 8).map((item) => (
                      <button
                        key={item.nodeId}
                        type="button"
                        className={cx(
                          "rule-probe-chip",
                          targetKind === "node" && nodeId === item.nodeId && "selected",
                          item.delayMs == null && "failed",
                        )}
                        disabled={!verifiedNodes.some((n) => n.id === item.nodeId)}
                        onClick={() => {
                          setTargetKind("node");
                          setNodeId(item.nodeId);
                        }}
                        title={
                          item.delayMs != null
                            ? `${item.nodeName} 实测 ${item.delayMs} ms，点击选用此节点`
                            : item.error || "连接超时"
                        }
                      >
                        <span>
                          {item.regionCode ? `${countryMark(item.regionCode)} ` : ""}
                          {item.nodeName}
                        </span>
                        <em
                          className={
                            item.delayMs != null ? latencyTone(item.delayMs) : "bad"
                          }
                        >
                          {item.delayMs != null ? `${item.delayMs}ms` : "超时"}
                        </em>
                      </button>
                    ))
                  : targetProbe.result.regions.length > 0
                    ? targetProbe.result.regions.slice(0, 8).map((item, idx) => (
                      <button
                        key={item.regionCode}
                        type="button"
                        className={cx(
                          "rule-probe-chip",
                          targetKind === "region" &&
                            regionCode === item.regionCode &&
                            "selected",
                          item.bestMs == null && "failed",
                        )}
                        onClick={() => {
                          setTargetKind("region");
                          setRegionCode(item.regionCode);
                        }}
                        title={
                          item.bestMs != null
                            ? `${countryName(item.regionCode)} 最快节点 ${item.bestNodeName || ""} 实测 ${item.bestMs} ms，点击按此地区分流`
                            : item.error || "该地区代表节点超时"
                        }
                      >
                        {idx === 0 && item.bestMs != null && <i>最快</i>}
                        <span>
                          {countryMark(item.regionCode)} {countryName(item.regionCode)}
                        </span>
                        <em
                          className={
                            item.bestMs != null ? latencyTone(item.bestMs) : "bad"
                          }
                        >
                          {item.bestMs != null ? `${item.bestMs}ms` : "超时"}
                        </em>
                      </button>
                    ))
                    : (
                      <small className="rule-probe-empty-hint">
                        暂无已识别地区，请先在节点页完成出口核验，或切换「指定节点」测速。
                      </small>
                    )}
              </div>
            )}
          </div>
        )}

        {targetKind === "region" && (
          <div className="field full">
            <span>地区</span>
            {regions.length === 0 ? (
              <div className="field-warning">
                <TriangleAlert size={15} />
                还没有已识别地区。先到节点页完成核验，再添加地区规则。
              </div>
            ) : (
              <Select
                value={regionCode}
                onChange={setRegionCode}
                ariaLabel="规则目标地区"
                options={regions.map((region) => ({
                  value: region.code,
                  label: region.pinnedNodeUnavailable
                    ? `${countryMark(region.code)} ${countryName(region.code)} · 固定不可用 ${region.pinnedNodeName || ""}`.trim()
                    : region.pinnedNodeName
                      ? `${countryMark(region.code)} ${countryName(region.code)} · 固定 ${region.pinnedNodeName}`
                      : `${countryMark(region.code)} ${countryName(region.code)} · ${region.nodeCount} 节点 · 自动最快`,
                }))}
              />
            )}
            <small>
              {selectedRegionOption?.pinnedNodeUnavailable
                ? `该地区固定节点「${selectedRegionOption.pinnedNodeName || "已选节点"}」暂不可用，命中该地区的请求将被阻断；可在节点页重新核验或取消固定。`
                : selectedRegionOption?.pinnedNodeName
                  ? `该地区已固定到「${selectedRegionOption.pinnedNodeName}」，命中后不会自动切换。`
                  : "命中后只使用该真实归属地的节点；最快节点变化或掉线时自动切换。"}
            </small>
          </div>
        )}

        {targetKind === "node" && (
          <div className="field full">
            <span>节点</span>
            {verifiedNodes.length === 0 ? (
              <div className="field-warning">
                <TriangleAlert size={15} />
                还没有已验证归属地的节点，请先完成节点核验。
              </div>
            ) : (
              <Select
                value={nodeId}
                onChange={setNodeId}
                ariaLabel="规则目标节点"
                options={verifiedNodes.map((node) => ({
                  value: node.id,
                  label: isDirectNode(node)
                    ? `直连 · ${node.name}${node.interfaceName ? ` (${node.interfaceName})` : ""}${node.interfaceOnline === false ? " · 离线" : ""}`
                    : `${countryMark(node.geo?.countryCode)} ${node.name}`,
                }))}
              />
            )}
            <small>
              指定节点会固定这条规则的出口；需要地区内自动选择时请使用“按地区”。
            </small>
          </div>
        )}

        <div className="field full rule-nic-field">
          <div className="rule-nic-field-head">
            <span>出站网卡</span>
            <em className="field-optional-tag">可选 · 与目标出口平级</em>
          </div>
          <InterfacePicker
            allowAuto
            autoLabel={
              snapshot.defaultOutboundInterface
                ? `跟随默认出站网卡（${snapshot.defaultOutboundInterface}）`
                : snapshot.osOutboundInterface
                  ? `跟随默认出站网卡（系统默认：${snapshot.osOutboundInterface}）`
                  : "跟随默认出站网卡"
            }
            osDefaultInterface={snapshot.osOutboundInterface}
            value={targetKind === "reject" ? "" : outboundInterface}
            onChange={(value) => {
              setOutboundInterface(value);
              if (localError?.field === "outboundInterface") {
                setLocalError(null);
              }
            }}
            disabled={busy || targetKind === "reject"}
            ariaLabel="规则出站网卡"
          />
          {localError?.field === "outboundInterface" && (
            <small className="field-error" role="alert">
              {localError.message}
            </small>
          )}
          <small>
            {targetKind === "reject"
              ? "拒绝规则直接拦截请求，不经过任何出站网卡。"
              : "决定命中的流量从本机哪张网卡发出：直连规则直接从该网卡出站，代理/地区/节点规则通过该网卡连接目标代理服务器。"}
          </small>
        </div>

        {!existing && sourceRule ? (
          <div className="field full">
            <span>插入位置</span>
            <GlidingGroup activeKey={`${placement}:${isLocalSource}`} className="target-tabs rule-placement-tabs" role="group" ariaLabel="插入位置">
              {isLocalSource ? (
                <>
                  <button
                    type="button"
                    className={cx(placement === "before" && "active")}
                    aria-pressed={placement === "before"}
                    onClick={() => setPlacement("before")}
                  >
                    置于 #{sourceRule.priority} 之前
                  </button>
                  <button
                    type="button"
                    className={cx(placement === "first" && "active")}
                    aria-pressed={placement === "first"}
                    onClick={() => setPlacement("first")}
                  >
                    置于首位
                  </button>
                  <button
                    type="button"
                    className={cx(placement === "end" && "active")}
                    aria-pressed={placement === "end"}
                    onClick={() => setPlacement("end")}
                  >
                    本地末尾
                  </button>
                </>
              ) : (
                <>
                  <button
                    type="button"
                    className={cx(placement === "end" && "active")}
                    aria-pressed={placement === "end"}
                    onClick={() => setPlacement("end")}
                  >
                    本地末尾（仍优先于订阅）
                  </button>
                  <button
                    type="button"
                    className={cx(placement === "first" && "active")}
                    aria-pressed={placement === "first"}
                    onClick={() => setPlacement("first")}
                  >
                    置于首位
                  </button>
                </>
              )}
            </GlidingGroup>
            <small>
              {placement === "before" && isLocalSource
                ? `将精准插入到「${sourceRule.value}」之前，优先生效。`
                : placement === "first"
                  ? "置于全部本地规则与订阅规则最前面。"
                  : "添加到所有本地规则最后，依然优先于所有订阅规则。"}
            </small>
          </div>
        ) : !existing ? (
          <div className="field full inline-field">
            <div><span>置于本地规则首位</span><small>优先于已有本地与订阅规则；关闭则添加到本地规则末尾。</small></div>
            <Switch checked={insertFirst} onChange={setInsertFirst} label="置于本地规则首位" disabled={busy} />
          </div>
        ) : null}
        {isOverridingSubscription && sourceRule?.enabled && (
          <div className="field full inline-field">
            <div>
              <span>同时停用原订阅规则</span>
              <small>停用源规则 #{sourceRule.priority}，后续订阅刷新也会保持停用状态。</small>
            </div>
            <Switch checked={disableOriginal} onChange={setDisableOriginal} label="同时停用原订阅规则" disabled={busy} />
          </div>
        )}
        {(snapshot.directOnly || snapshot.globalProxy) && <p className="form-note field full">当前模式暂停分流规则，保存后需切换到“分流”才能生效。已有连接保持原出口，可在连接页结束后重新建立。</p>}
        <div className="field full inline-field">
          <div>
            <span>启用规则</span>
            <small>保存后立即应用；连接中会热更新配置，无需断开。</small>
          </div>
          <Switch checked={enabled} onChange={setEnabled} label="启用规则" />
        </div>
      </div>
    </Modal>
  );
}

function hintFor(type: MatchType) {
  switch (type) {
    case "domain":
      return "只匹配完整域名，不含子域名。";
    case "domainSuffix":
      return "例如 example.com 会包含 www.example.com。可以粘贴网址，离开输入框时会提取域名。";
    case "domainKeyword":
      return "域名中包含该关键词时匹配。";
    case "domainRegex":
      return "使用正则表达式匹配目标域名。";
    case "ipCidr":
      return "可填写单个 IP（如 8.8.8.8）或网段（如 8.8.8.0/24）。";
    case "ipCidr6":
      return "例如 2001:db8::/32。需要先启用 IPv6 才能命中。";
    case "srcIpCidr":
      return "按发起请求的来源 IPv4 或 IPv6 地址 / 网段匹配，例如 192.168.1.0/24 或 fd00::/8（适合局域网共享分流）。";
    case "processName":
      return "填写可执行文件名，例如 firefox.exe；保留大小写，不支持通配符。";
    case "processPath":
      return "填写可执行文件的完整绝对路径，不支持通配符。";
    case "geoSite":
      return "保存时下载并验证 MetaCubeX GEOSITE 分类，支持如 google@cn 的属性筛选。";
    case "ruleSet":
      return "可在设置 → 规则与地理库中导入和刷新规则集。";
    case "geoIp":
      return "按目标 IP 的两位国家代码匹配，例如 JP、US。";
    case "dstPort":
      return "按目标端口匹配，支持单端口（443）、范围（8000-8080）或斜杠组合（80/443）。";
    case "inName":
      return "按 Mihomo 入站监听器名称匹配（例如 vela-lan-0），区分大小写且不能包含空格或逗号。";
    case "inPort":
      return "按请求进入的本地监听端口匹配，支持单端口（7890）、范围或斜杠组合（7890/7891）。";
    case "network":
      return "按传输层协议匹配（TCP 或 UDP），例如拦截 UDP 可强制浏览器回退至 TCP。";
  }
}

function ruleRuntimeCaption(
  rule: RouteRule,
  runtime: StrategyExitView | undefined,
  connected: boolean,
  strategyError: string | null,
  routingSuspended: boolean,
): string | null {
  if (routingSuspended) return null;
  if ("pauseReason" in rule && typeof rule.pauseReason === "string") return rule.pauseReason;
  if (!rule.enabled) return "已停用";
  if (!connected) return null;
  if (runtime?.error) return runtime.error;
  if (rule.target.kind === "direct" || rule.target.kind === "reject" || rule.target.kind === "node") {
    return null;
  }
  if (strategyError) return "内核策略读取失败";
  if (!runtime) return "正在读取内核策略";
  if (!runtime.activeNode) return "内核尚未选出节点";
  return runtime.activeNode;
}

function runtimeTitle(runtime?: StrategyExitView) {
  if (!runtime) return undefined;
  return [
    runtime.groupName ? `策略组：${runtime.groupName}` : null,
    runtime.activeNode ? `内核当前节点：${runtime.activeNode}` : null,
    runtime.countryCode
      ? `核验地区：${countryName(runtime.countryCode)}`
      : null,
    runtime.lastVerifiedAt
      ? `核验时间：${formatRelative(runtime.lastVerifiedAt)}`
      : null,
    runtime.delayMs ? `内核最近延迟：${runtime.delayMs} ms` : null,
    runtime.error,
  ]
    .filter(Boolean)
    .join("\n");
}

function errorText(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}
