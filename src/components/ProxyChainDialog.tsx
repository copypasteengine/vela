import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "motion/react";
import {
  ArrowLeft,
  ArrowLeftRight,
  Check,
  Compass,
  Gauge,
  Link2,
  RotateCcw,
  Server,
  ShieldCheck,
  Sparkles,
  Square,
  TriangleAlert,
  Zap,
} from "lucide-react";
import { api } from "../api";
import {
  useOptionalSpatialStage,
  type ChainSlot,
} from "../context/SpatialStageContext";
import { interactionState } from "../experience";
import {
  VELA_EASE_DRAWER,
  VELA_EASE_OUT,
  VELA_SPRING_TACTILE,
} from "../motion";
import { chainDependents, traceProxyChain } from "../proxyChain";
import type {
  ActionErrorHandler,
  ChainCandidateLatency,
  ChainProbeResult,
  NodeConfig,
  NodeView,
  Snapshot,
} from "../types";
import {
  countryMark,
  countryName,
  cx,
  isDirectNode,
  latencyTone,
  protocolLabel,
} from "../utils";
import { SearchInput, Spinner } from "./ui";

export type SaveProxyChain = (
  id: string | null,
  value: NodeConfig,
  onError?: ActionErrorHandler,
) => Promise<NodeView | null>;

export default function ProxyChainDialog({
  snapshot,
  busy,
  initialNode,
  onClose,
  onSave,
  onUse,
  onVerify,
}: {
  snapshot: Snapshot;
  busy: string | null;
  initialNode?: NodeView;
  onClose: () => void;
  onSave: SaveProxyChain;
  onUse: (nodeId: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onVerify: (nodeIds: string[]) => void;
}) {
  const stage = useOptionalSpatialStage();
  const setChainStage = stage?.setChainStage;
  const editing = Boolean(initialNode?.manual && initialNode.dialerProxy);
  const [exitId, setExitId] = useState(initialNode?.id ?? "");
  const [entryId, setEntryId] = useState(() =>
    editing
      ? snapshot.nodes.find((node) => node.name === initialNode?.dialerProxy)
          ?.id ?? "missing"
      : "",
  );
  const [activeSlot, setActiveSlot] = useState<ChainSlot>(() =>
    editing ? "entry" : entryId && !exitId ? "exit" : "entry",
  );
  const [hoverEntryCode, setHoverEntryCode] = useState<string | null>(null);
  const [hoverExitCode, setHoverExitCode] = useState<string | null>(null);
  const [customName, setCustomName] = useState<string | null>(null);
  const [swapSpin, setSwapSpin] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [exiting, setExiting] = useState(false);
  const savingRef = useRef(false);
  const closingRef = useRef(false);
  const closeTimerRef = useRef<number | null>(null);
  const entrySearchRef = useRef<HTMLInputElement>(null);
  const exitSearchRef = useRef<HTMLInputElement>(null);
  const [saved, setSaved] = useState<NodeView | null>(null);
  const [pairProbe, setPairProbe] = useState<ChainProbeResult | null>(null);
  const [probingPair, setProbingPair] = useState(false);
  const [probingSlot, setProbingSlot] = useState<"entry" | "exit" | null>(null);
  const [candidateProbes, setCandidateProbes] = useState<{
    scope: string;
    items: Record<string, ChainCandidateLatency>;
  } | null>(null);
  const [probeError, setProbeError] = useState<string | null>(null);
  const anyProbing = probingPair || probingSlot !== null;

  const nodes = snapshot.nodes;
  const exitNodes = useMemo(
    () => snapshot.nodes.filter((node) => !isDirectNode(node)),
    [snapshot.nodes],
  );
  const exit = nodes.find((node) => node.id === exitId);
  const entry = nodes.find((node) => node.id === entryId);
  const blocked = useMemo(
    () => chainDependents(editing ? initialNode?.name : undefined, nodes),
    [editing, initialNode?.name, nodes],
  );
  const entryChain = useMemo(
    () => traceProxyChain(entry, nodes),
    [entry, nodes],
  );
  const autoName = exit && entry ? `${exit.name} · 经 ${entry.name}` : "";
  const name = editing ? initialNode!.name : (customName ?? autoName);
  const { routingBusy } = interactionState(snapshot, busy);
  const disabled = routingBusy || saving;
  const canClose = !saving && busy === null;
  const canCloseRef = useRef(canClose);
  const onCloseRef = useRef(onClose);
  canCloseRef.current = canClose;
  onCloseRef.current = onClose;

  const validation =
    saving || saved
      ? null
      : !exit
        ? "请选择落地节点。"
        : !exit.available
          ? "落地节点的来源已停用，请先启用来源。"
          : isDirectNode(exit)
            ? "直连网卡节点不能作为落地节点。"
            : !entryId && !editing
            ? "请选择入口节点。"
            : entryId && !entry
              ? "原入口节点已不存在，请重新选择。"
              : entry && (entry.id === exit.id || blocked.has(entry.name))
                ? "入口不能是落地节点自身，也不能经过这条链路。"
                : (entryChain.error ??
                  (!name.trim()
                    ? "请填写链路名称。"
                    : !editing && nodes.some((node) => node.name === name.trim())
                      ? "已有同名链路，请换一个名称。"
                      : null));

  const savedNode = saved
    ? nodes.find((node) => node.id === saved.id)
    : undefined;
  const savedChain = traceProxyChain(savedNode, nodes);
  const ready = Boolean(
    savedNode?.available &&
      savedNode.geo &&
      !savedNode.probeError &&
      !savedChain.error,
  );
  const hops = savedNode
    ? savedChain.hops
    : [...entryChain.hops, ...(exit ? [exit] : [])];
  const displayEntry = savedNode
    ? savedChain.hops.length > 1
      ? savedChain.hops[savedChain.hops.length - 2]
      : undefined
    : entry;
  const displayExit = savedNode ? savedNode : exit;
  const upstreamHops = savedNode
    ? savedChain.hops.slice(0, Math.max(0, savedChain.hops.length - 2))
    : entryChain.hops.slice(0, Math.max(0, entryChain.hops.length - 1));
  const upstreamCount = upstreamHops.length;
  const errorId = useId();

  const requestClose = useCallback(() => {
    if (!canCloseRef.current || closingRef.current) return;
    if (
      typeof window !== "undefined" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
    ) {
      onCloseRef.current();
      return;
    }
    closingRef.current = true;
    setExiting(true);
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = null;
      onCloseRef.current();
    }, 170);
  }, []);

  const dialogRef = useRef<HTMLDivElement>(null);
  const probeSeqRef = useRef(0);
  const probeCancelledRef = useRef(false);
  const mountedRef = useRef(true);
  const [previousFocus] = useState(() =>
    document.activeElement instanceof HTMLElement ? document.activeElement : null,
  );

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (closeTimerRef.current) window.clearTimeout(closeTimerRef.current);
      probeSeqRef.current += 1;
      probeCancelledRef.current = true;
      void api.cancelNodeProbe().catch(() => undefined);
    };
  }, []);

  useEffect(() => {
    probeSeqRef.current += 1;
    probeCancelledRef.current = true;
    void api.cancelNodeProbe().catch(() => undefined);
    setProbingPair(false);
    setProbingSlot(null);
    setPairProbe(null);
    setProbeError(null);
  }, [entryId, exitId]);

  useEffect(() => {
    const focusable = () =>
      [
        ...(dialogRef.current?.querySelectorAll<HTMLElement>(
          'button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), a[href], [tabindex]:not([tabindex="-1"])',
        ) ?? []),
      ].filter((el) => el.tabIndex >= 0 && el.getClientRects().length > 0);
    if (!dialogRef.current?.contains(document.activeElement)) {
      (entrySearchRef.current ?? focusable()[0] ?? dialogRef.current)?.focus({
        preventScroll: true,
      });
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (event.defaultPrevented || event.isComposing || event.keyCode === 229) {
          return;
        }
        event.preventDefault();
        requestClose();
        return;
      }
      if (event.key !== "Tab") return;
      const items = focusable();
      const first = items[0];
      const last = items[items.length - 1];
      if (!first) {
        event.preventDefault();
        return;
      }
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last?.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      if (previousFocus?.isConnected) {
        previousFocus.focus({ preventScroll: true });
      }
    };
  }, [requestClose, previousFocus]);

  // Direct World Map click handler: pick best healthy node in clicked country for active slot!
  const handleSelectMapRegion = useCallback(
    (countryCode: string) => {
      if (disabled || saved) return;
      const upper = countryCode.toUpperCase();
      const targetSlot: ChainSlot = editing ? "entry" : activeSlot;
      const candidates = nodes
        .filter((node) => {
          if (!node.available) return false;
          if (node.geo?.countryCode?.toUpperCase() !== upper) return false;
          if (targetSlot === "entry") {
            if (node.id === exitId || blocked.has(node.name)) return false;
          } else {
            if (node.id === entryId) return false;
          }
          return true;
        })
        .sort((a, b) => {
          const aHealthy = !a.probeError ? 0 : 1;
          const bHealthy = !b.probeError ? 0 : 1;
          if (aHealthy !== bHealthy) return aHealthy - bHealthy;
          return (
            (a.latencyMs ?? Number.POSITIVE_INFINITY) -
            (b.latencyMs ?? Number.POSITIVE_INFINITY)
          );
        });
      const best = candidates[0];
      if (!best) return;
      setError(null);
      if (targetSlot === "entry") {
        setEntryId(best.id);
        if (!editing && !exitId) setActiveSlot("exit");
      } else {
        setExitId(best.id);
        if (!entryId) setActiveSlot("entry");
      }
    },
    [activeSlot, blocked, disabled, editing, entryId, exitId, nodes, saved],
  );

  // Drive the live persistent World Map 2D Camera Rig & dual-hop flight arcs!
  const upstreamCodesKey = upstreamHops
    .map((h) => h.geo?.countryCode ?? "")
    .filter(Boolean)
    .join(",");

  useEffect(() => {
    if (!setChainStage) return;
    if (exiting) {
      setChainStage(null);
      return;
    }
    setChainStage({
      active: true,
      entryCode: displayEntry?.geo?.countryCode ?? null,
      exitCode: displayExit?.geo?.countryCode ?? null,
      hoverEntryCode: saved ? null : hoverEntryCode,
      hoverExitCode: saved ? null : hoverExitCode,
      upstreamCodes: upstreamCodesKey ? upstreamCodesKey.split(",") : [],
      entryLabel: displayEntry?.name ?? null,
      exitLabel: displayExit?.name ?? null,
      entryLatencyMs: pairProbe?.entryMs ?? displayEntry?.latencyMs ?? null,
      exitLatencyMs: pairProbe?.chainMs ?? displayExit?.latencyMs ?? null,
      activeSlot: editing ? "entry" : activeSlot,
      verifying: Boolean(saved && snapshot.scan.running),
      verified: Boolean(saved && ready),
      failed: Boolean(saved && (savedNode?.probeError || savedChain.error)),
      onSelectMapRegion: handleSelectMapRegion,
    });
  }, [
    setChainStage,
    exiting,
    displayEntry?.geo?.countryCode,
    displayEntry?.name,
    displayEntry?.latencyMs,
    displayExit?.geo?.countryCode,
    displayExit?.name,
    displayExit?.latencyMs,
    pairProbe?.entryMs,
    pairProbe?.chainMs,
    hoverEntryCode,
    hoverExitCode,
    upstreamCodesKey,
    editing,
    activeSlot,
    saved,
    snapshot.scan.running,
    ready,
    savedNode?.probeError,
    savedChain.error,
    handleSelectMapRegion,
  ]);

  useEffect(() => {
    return () => {
      setChainStage?.(null);
    };
  }, [setChainStage]);

  const canProbePair =
    !saved &&
    !disabled &&
    !anyProbing &&
    Boolean(entry && exit && entry.available && exit.available && entry.id !== exit.id && !blocked.has(entry.name) && !entryChain.error);

  const runPairProbe = async () => {
    if (!canProbePair || !entry || !exit) return;
    const seq = ++probeSeqRef.current;
    probeCancelledRef.current = false;
    setProbingPair(true);
    setProbeError(null);
    try {
      const res = await api.probeChainLatency({
        entryId: entry.id,
        exitId: exit.id,
      });
      if (!mountedRef.current || seq !== probeSeqRef.current) return;
      setPairProbe(res);
      if (res.error) setProbeError(res.error);
    } catch (cause) {
      if (!mountedRef.current || seq !== probeSeqRef.current) return;
      if (!probeCancelledRef.current) {
        setProbeError(cause instanceof Error ? cause.message : String(cause));
      }
    } finally {
      if (mountedRef.current && seq === probeSeqRef.current) {
        setProbingPair(false);
      }
    }
  };

  const runCandidatesProbe = async (
    slotToTest: "entry" | "exit",
    candidateIds: string[],
  ) => {
    if (disabled || anyProbing || !candidateIds.length) return;
    const fixedSlot = slotToTest === "entry" ? "exit" : "entry";
    const fixedNodeId = fixedSlot === "exit" ? exitId : entryId;
    if (!fixedNodeId) return;
    const scope = `${fixedSlot}:${fixedNodeId}`;
    const seq = ++probeSeqRef.current;
    probeCancelledRef.current = false;
    setProbingSlot(slotToTest);
    setProbeError(null);
    try {
      const res = await api.probeChainCandidates({
        fixedSlot,
        fixedNodeId,
        candidateIds: candidateIds.slice(0, 12),
      });
      if (!mountedRef.current || seq !== probeSeqRef.current) return;
      const map: Record<string, ChainCandidateLatency> = {};
      for (const item of res.results) {
        map[item.nodeId] = item;
      }
      setCandidateProbes({ scope, items: map });
    } catch (cause) {
      if (!mountedRef.current || seq !== probeSeqRef.current) return;
      if (!probeCancelledRef.current) {
        setProbeError(cause instanceof Error ? cause.message : String(cause));
      }
    } finally {
      if (mountedRef.current && seq === probeSeqRef.current) {
        setProbingSlot(null);
      }
    }
  };

  const cancelProbe = () => {
    probeCancelledRef.current = true;
    void api.cancelNodeProbe().catch(() => undefined);
  };

  const canSwap = !editing && !saved && Boolean(entryId || exitId) && !disabled;
  const handleSwap = () => {
    if (!canSwap) return;
    setSwapSpin(true);
    window.setTimeout(() => setSwapSpin(false), 320);
    setEntryId(exitId);
    setExitId(entryId);
    setError(null);
  };

  const save = async () => {
    if (disabled || savingRef.current || validation || !exit) return;
    savingRef.current = true;
    setSaving(true);
    setError(null);
    try {
      const value = await api.nodeConfig(exit.id);
      value.name = name.trim();
      if (entry) value["dialer-proxy"] = entry.name;
      else delete value["dialer-proxy"];
      const result = await onSave(editing ? exit.id : null, value, setError);
      if (result) setSaved(result);
    } catch (cause) {
      setError(String(cause));
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  };

  const entryComplete = Boolean(displayEntry);
  const exitComplete = Boolean(displayExit);
  const routeComplete = entryComplete && exitComplete;
  const routeStatusText = saved
    ? snapshot.scan.running
      ? "正在核验整条链路"
      : ready
        ? `核验通过 · 出口 ${countryName(savedNode!.geo!.countryCode)}`
        : savedNode?.probeError || savedChain.error
          ? "核验未通过"
          : "已保存待核验"
    : routeComplete
      ? `${hops.length} 跳链路已就绪`
      : entryComplete
        ? "已选入口 · 点地图或列表选落地"
        : exitComplete
          ? "已选落地 · 点地图或列表选入口"
          : "点击上方世界地图国家，或在下方选择双跳节点";

  return createPortal(
    <div
      ref={dialogRef}
      tabIndex={-1}
      className={cx(
        "chain-flight-studio proxy-chain-dialog",
        saved && "result-mode",
        exiting && "exiting",
      )}
      role="dialog"
      aria-modal="true"
      aria-label={
        saved
          ? "链式航线已保存"
          : editing
            ? "编辑链式代理"
            : "链式代理航线台"
      }
    >
      {/* Floating Upper Map HUD — passes pointer events straight through to the live World Map */}
      <motion.div
        className="chain-studio-hud"
        initial={{ opacity: 0, y: -14 }}
        animate={exiting ? { opacity: 0, y: -12 } : { opacity: 1, y: 0 }}
        transition={{ duration: exiting ? 0.16 : 0.24, ease: VELA_EASE_OUT }}
      >
        <div className="chain-hud-left">
          <button
            type="button"
            className="spatial-back-pill chain-hud-back"
            disabled={!canClose}
            onClick={requestClose}
            aria-label="关闭"
          >
            <ArrowLeft size={14} aria-hidden="true" />
            <span>返回节点</span>
          </button>
          <div className="chain-hud-pill">
            <span
              className={cx(
                "chain-hud-dot",
                (routeComplete || ready) && "live",
                saved && (savedNode?.probeError || savedChain.error) && "error",
              )}
              aria-hidden="true"
            />
            <strong>
              {saved
                ? "链式航线已保存"
                : editing
                  ? "编辑链式代理"
                  : "链式代理航线台"}
            </strong>
            <span className="chain-hud-sep" aria-hidden="true">
              ·
            </span>
            <span className="chain-hud-status">{routeStatusText}</span>
          </div>
        </div>

        {!saved && (
          <div
            className="chain-hud-slot-switch"
            role="group"
            aria-label="地图点选目标"
          >
            <Compass size={12.5} aria-hidden="true" />
            <span className="chain-hud-slot-label">地图点选</span>
            <button
              type="button"
              className={cx(
                "chain-hud-slot-btn entry",
                (editing || activeSlot === "entry") && "active",
              )}
              onClick={() => setActiveSlot("entry")}
            >
              {(editing || activeSlot === "entry") && (
                <motion.i
                  layoutId="vela-chain-slot-pill"
                  className="chain-hud-slot-pill entry"
                  transition={VELA_SPRING_TACTILE}
                />
              )}
              <span>01 入口</span>
            </button>
            {!editing && (
              <button
                type="button"
                className={cx(
                  "chain-hud-slot-btn exit",
                  activeSlot === "exit" && "active",
                )}
                onClick={() => setActiveSlot("exit")}
              >
                {activeSlot === "exit" && (
                  <motion.i
                    layoutId="vela-chain-slot-pill"
                    className="chain-hud-slot-pill exit"
                    transition={VELA_SPRING_TACTILE}
                  />
                )}
                <span>02 落地</span>
              </button>
            )}
          </div>
        )}
      </motion.div>

      {/* Lower Satin Glass Flight Console */}
      <motion.section
        className={cx("chain-studio-console", saved && "compact")}
        initial={{ opacity: 0, y: 32 }}
        animate={
          exiting
            ? { opacity: 0, y: 28 }
            : { opacity: 1, y: 0 }
        }
        transition={{ duration: exiting ? 0.2 : 0.32, ease: VELA_EASE_DRAWER }}
      >
        {/* Integrated Route Summary + Inline Name + Primary Actions */}
        <header className="chain-studio-bar">
          <div className="chain-route chain-studio-ribbon" aria-label="流量经过顺序">
            <span className="chain-ribbon-origin">本机</span>
            <span className="chain-ribbon-arrow" aria-hidden="true">
              →
            </span>
            {upstreamCount > 0 && (
              <>
                <span
                  className="chain-upstream-pill"
                  title={`入口已串联 ${upstreamCount} 跳前置节点`}
                >
                  <Link2 size={10.5} aria-hidden="true" />+{upstreamCount}
                </span>
                <span className="chain-ribbon-arrow" aria-hidden="true">
                  →
                </span>
              </>
            )}

            <button
              type="button"
              className={cx(
                "chain-ribbon-hop entry",
                entryComplete ? "filled" : "empty",
                !saved && (editing || activeSlot === "entry") && "focused",
              )}
              disabled={Boolean(saved)}
              onClick={() => {
                setActiveSlot("entry");
                entrySearchRef.current?.focus({ preventScroll: true });
              }}
              title={displayEntry ? displayEntry.name : "点击选择入口中继"}
            >
              <em>01</em>
              {displayEntry?.geo?.countryCode && (
                <b>{countryMark(displayEntry.geo.countryCode)}</b>
              )}
              <strong>
                {displayEntry
                  ? displayEntry.name
                  : editing
                    ? "不使用前置入口"
                    : "选择入口节点"}
              </strong>
            </button>

            {!editing && !saved ? (
              <button
                type="button"
                className={cx("chain-swap-btn", swapSpin && "spinning")}
                disabled={!canSwap}
                onClick={handleSwap}
                title="互换入口与落地节点"
                aria-label="互换入口与落地节点"
              >
                <ArrowLeftRight size={12} aria-hidden="true" />
              </button>
            ) : (
              <span className="chain-ribbon-arrow" aria-hidden="true">
                →
              </span>
            )}

            <button
              type="button"
              className={cx(
                "chain-ribbon-hop exit",
                exitComplete ? "filled" : "empty",
                !saved && !editing && activeSlot === "exit" && "focused",
              )}
              disabled={Boolean(saved) || editing}
              onClick={() => {
                setActiveSlot("exit");
                exitSearchRef.current?.focus({ preventScroll: true });
              }}
              title={displayExit ? displayExit.name : "点击选择落地出口"}
            >
              <em>02</em>
              {displayExit?.geo?.countryCode && (
                <b>{countryMark(displayExit.geo.countryCode)}</b>
              )}
              <strong>
                {displayExit ? displayExit.name : "选择落地节点"}
              </strong>
            </button>
          </div>

          {!saved && (
            <div className="chain-studio-name-inline">
              <input
                value={name}
                readOnly={editing}
                aria-label="链路名称"
                placeholder="选定双跳后自动命名，也可自定义"
                onChange={(event) => setCustomName(event.target.value)}
              />
              {!editing && customName !== null && autoName && (
                <button
                  type="button"
                  className="chain-name-reset"
                  onClick={() => setCustomName(null)}
                  title="恢复自动命名"
                  aria-label="恢复自动命名"
                >
                  <RotateCcw size={12} aria-hidden="true" />
                </button>
              )}
            </div>
          )}

          <div className="chain-studio-actions modal-footer">
            <button
              type="button"
              className="button ghost"
              disabled={!canClose}
              onClick={requestClose}
            >
              {saved ? "完成" : "取消"}
            </button>
            {saved ? (
              <button
                type="button"
                className="button primary"
                disabled={disabled || !ready}
                onClick={async () => {
                  setError(null);
                  if (savedNode && (await onUse(savedNode.id, setError))) {
                    onClose();
                  }
                }}
              >
                {busy === "use-chain" ? (
                  <Spinner size={14} />
                ) : (
                  <ShieldCheck size={15} />
                )}
                设为默认出口
              </button>
            ) : (
              <>
                {anyProbing ? (
                  <button
                    type="button"
                    className="button subtle"
                    onClick={cancelProbe}
                  >
                    <Square size={12.5} aria-hidden="true" />
                    停止测速
                  </button>
                ) : (
                  <button
                    type="button"
                    className="button subtle"
                    disabled={!canProbePair}
                    onClick={() => void runPairProbe()}
                    title="通过隔离临时通道实测入口、入口→落地与全链路端到端延迟"
                  >
                    <Gauge size={14.5} aria-hidden="true" />
                    实测链路
                  </button>
                )}
                <button
                  type="button"
                  className="button primary"
                  disabled={disabled || Boolean(validation)}
                  onClick={() => void save()}
                >
                  {saving ? <Spinner size={14} /> : <Sparkles size={15} />}
                  保存并核验
                </button>
              </>
            )}
          </div>
        </header>

        {/* Body: Dual Picker Deck OR Panoramic Verification Strip */}
        <AnimatePresence mode="wait" initial={false}>
          {saved ? (
            <motion.div
              key="chain-result"
              className="chain-result"
              role="status"
              initial={{ opacity: 0, y: 8 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: -6 }}
              transition={{ duration: 0.2, ease: VELA_EASE_OUT }}
            >
              <div className="chain-result-card">
                <div className="chain-result-heading">
                  <span
                    className={cx(
                      "chain-result-orb",
                      snapshot.scan.running
                        ? "scanning"
                        : ready
                          ? "ready"
                          : savedNode?.probeError || savedChain.error
                            ? "error"
                            : "idle",
                    )}
                  >
                    {snapshot.scan.running ? (
                      <Spinner size={16} />
                    ) : savedNode?.probeError || savedChain.error ? (
                      <TriangleAlert size={16} aria-hidden="true" />
                    ) : (
                      <Check size={16} aria-hidden="true" />
                    )}
                  </span>
                  <div className="chain-result-copy">
                    <strong>{saved.name}</strong>
                    {snapshot.scan.running ? (
                      <p>
                        正在沿上方真实航线核验出口与连通性，也可先返回稍后查看。
                      </p>
                    ) : savedChain.error ? (
                      <p className="chain-failure">{savedChain.error}</p>
                    ) : savedNode?.probeError ? (
                      <p className="chain-failure">
                        核验失败：{savedNode.probeError}
                      </p>
                    ) : ready ? (
                      <p>
                        核验通过 · 真实出口位于{" "}
                        {countryName(savedNode!.geo!.countryCode)}
                        {savedNode?.geo?.ip ? `（${savedNode.geo.ip}）` : ""}
                        {savedNode?.latencyMs != null
                          ? ` · ${savedNode.latencyMs} ms`
                          : ""}
                      </p>
                    ) : (
                      <p>链路已保存，尚未完成真实出口核验。</p>
                    )}
                  </div>
                  {!snapshot.scan.running && !ready && !savedChain.error && (
                    <button
                      type="button"
                      className="button subtle small"
                      disabled={disabled}
                      onClick={() => onVerify([saved.id])}
                    >
                      {savedNode?.probeError ? "重新核验" : "立即核验"}
                    </button>
                  )}
                </div>
                <p className="chain-result-footnote">
                  设为默认出口会固定对应地区的节点，使用该地区的规则也会跟随。
                  {snapshot.directOnly
                    ? "当前为全部直连，使用后将切换为分流。"
                    : "分流时，直连规则继续生效。"}
                </p>
                {error && (
                  <p className="form-error" role="alert">
                    {error}
                  </p>
                )}
              </div>
            </motion.div>
          ) : (
            <motion.div
              key="chain-deck"
              className="chain-studio-deck-wrap"
              initial={{ opacity: 0, y: 8 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: 6 }}
              transition={{ duration: 0.2, ease: VELA_EASE_OUT }}
            >
              {(pairProbe || probingPair || probeError) && (
                <div className="chain-probe-strip" role="status">
                  {probingPair ? (
                    <span className="chain-probe-loading">
                      <Spinner size={13} />
                      正在实测「入口 → 落地」及整条链路延迟…
                    </span>
                  ) : pairProbe ? (
                    <>
                      <span className="chain-probe-metric">
                        <small>入口单跳</small>
                        <strong
                          className={
                            pairProbe.entryMs != null
                              ? latencyTone(pairProbe.entryMs)
                              : "muted"
                          }
                        >
                          {pairProbe.entryMs != null ? `${pairProbe.entryMs} ms` : "不可达"}
                        </strong>
                      </span>
                      <i className="chain-probe-sep" aria-hidden="true">→</i>
                      <span
                        className="chain-probe-metric"
                        title={
                          pairProbe.hopTcpNote ||
                          "通过入口代理发起至落地节点 TCP 端口的连接握手实测"
                        }
                      >
                        <small>入口→落地</small>
                        <strong
                          className={
                            pairProbe.hopTcpMs != null
                              ? latencyTone(pairProbe.hopTcpMs)
                              : "muted"
                          }
                        >
                          {pairProbe.hopTcpMs != null
                            ? `${pairProbe.hopTcpMs} ms`
                            : pairProbe.hopTcpNote || "—"}
                        </strong>
                      </span>
                      <i className="chain-probe-sep" aria-hidden="true">·</i>
                      <span className="chain-probe-metric primary">
                        <small>全链路实测</small>
                        <strong
                          className={
                            pairProbe.chainMs != null
                              ? latencyTone(pairProbe.chainMs)
                              : "bad"
                          }
                        >
                          {pairProbe.chainMs != null ? `${pairProbe.chainMs} ms` : "连接失败"}
                        </strong>
                      </span>
                      {(pairProbe.error || probeError) && (
                        <span className="chain-probe-err">{pairProbe.error || probeError}</span>
                      )}
                    </>
                  ) : probeError ? (
                    <span className="chain-probe-err">{probeError}</span>
                  ) : null}
                </div>
              )}

              <fieldset className="chain-fields" disabled={disabled}>
                <div className="chain-picker-grid">
                  <ChainNodePicker
                    step="01"
                    tone="entry"
                    title="入口节点"
                    hint="高速中转跳 · 悬停可在地图实时预览"
                    active={editing || activeSlot === "entry"}
                    nodes={nodes}
                    value={entryId}
                    allowNone={editing}
                    searchRef={entrySearchRef}
                    showProbeCandidates={Boolean(exit?.available)}
                    canProbeCandidates={Boolean(exit?.available) && !anyProbing}
                    probingCandidates={probingSlot === "entry"}
                    candidateProbes={
                      candidateProbes?.scope === `exit:${exitId}`
                        ? candidateProbes.items
                        : undefined
                    }
                    onProbeCandidates={(ids) => void runCandidatesProbe("entry", ids)}
                    onFocusDeck={() => setActiveSlot("entry")}
                    onHoverCode={setHoverEntryCode}
                    onChange={(id) => {
                      setEntryId(id);
                      setError(null);
                      if (!editing && !exitId && id) setActiveSlot("exit");
                    }}
                    unavailable={(node) =>
                      !node.available
                        ? "来源已停用"
                        : node.id === exitId
                          ? "已选为落地"
                          : blocked.has(node.name)
                            ? "会形成循环"
                            : null
                    }
                  />
                  {editing ? (
                    <section className="chain-fixed-exit">
                      <div className="chain-picker-head">
                        <span className="chain-step-badge exit">02</span>
                        <div>
                          <h3>落地节点</h3>
                          <p>最后一跳，决定目标服务看到的出口</p>
                        </div>
                      </div>
                      <div className="chain-fixed-exit-card">
                        <span className="chain-fixed-orb">
                          <Server size={20} aria-hidden="true" />
                        </span>
                        <strong title={exit?.name}>
                          {exit?.name ?? "节点已不存在"}
                        </strong>
                        <div className="chain-fixed-meta">
                          {exit?.geo?.countryCode && (
                            <span className="chain-fixed-chip">
                              {countryMark(exit.geo.countryCode)}{" "}
                              {countryName(exit.geo.countryCode)}
                            </span>
                          )}
                          {exit && (
                            <span className="chain-fixed-chip">
                              {protocolLabel(exit.protocol)}
                            </span>
                          )}
                          {exit?.latencyMs != null && (
                            <span
                              className={cx(
                                "chain-fixed-chip",
                                latencyTone(exit.latencyMs),
                              )}
                            >
                              {exit.latencyMs}ms
                            </span>
                          )}
                        </div>
                        <small>
                          修改前置入口后，系统会自动重新核验这条链路的真实出口。
                        </small>
                      </div>
                    </section>
                  ) : (
                    <ChainNodePicker
                      step="02"
                      tone="exit"
                      title="落地节点"
                      hint="最终出口跳 · 目标站点仅看到此节点 IP"
                      active={activeSlot === "exit"}
                      nodes={exitNodes}
                      value={exitId}
                      searchRef={exitSearchRef}
                      showProbeCandidates={Boolean(entry?.available)}
                      canProbeCandidates={Boolean(entry?.available) && !anyProbing}
                      probingCandidates={probingSlot === "exit"}
                      candidateProbes={
                        candidateProbes?.scope === `entry:${entryId}`
                          ? candidateProbes.items
                          : undefined
                      }
                      onProbeCandidates={(ids) => void runCandidatesProbe("exit", ids)}
                      onFocusDeck={() => setActiveSlot("exit")}
                      onHoverCode={setHoverExitCode}
                      onChange={(id) => {
                        setExitId(id);
                        setError(null);
                      }}
                      unavailable={(node) =>
                        !node.available
                          ? "来源已停用"
                          : node.id === entryId
                            ? "已选为入口"
                            : null
                      }
                    />
                  )}
                </div>
              </fieldset>

              {(entryChain.hops.length > 1 ||
                (!editing && exit?.dialerProxy) ||
                (editing && !entryId) ||
                (validation && exitId && entryId) ||
                error) && (
                <div className="chain-studio-foot-notes">
                  {entryChain.hops.length > 1 && (
                    <p className="chain-hint">
                      入口已有前置节点，流量将按上方世界地图航线依次串联经过。
                    </p>
                  )}
                  {!editing && exit?.dialerProxy && (
                    <p className="chain-hint">
                      新链路将使用本次选择的入口替代落地节点原有的前置链路。
                    </p>
                  )}
                  {editing && !entryId && (
                    <p className="chain-hint">
                      保存后将移除前置入口，作为普通直达节点连接。
                    </p>
                  )}
                  {validation && exitId && entryId && (
                    <p className="chain-failure" role="status">
                      {validation}
                    </p>
                  )}
                  {error && (
                    <p id={errorId} className="form-error" role="alert">
                      {error}
                    </p>
                  )}
                </div>
              )}
            </motion.div>
          )}
        </AnimatePresence>
      </motion.section>
    </div>,
    document.body,
  );
}

function ChainNodePicker({
  step,
  tone,
  title,
  hint,
  active,
  nodes,
  value,
  allowNone,
  searchRef,
  showProbeCandidates,
  canProbeCandidates,
  probingCandidates,
  candidateProbes,
  onProbeCandidates,
  unavailable,
  onFocusDeck,
  onHoverCode,
  onChange,
}: {
  step: string;
  tone: "entry" | "exit";
  title: string;
  hint: string;
  active: boolean;
  nodes: NodeView[];
  value: string;
  allowNone?: boolean;
  searchRef?: RefObject<HTMLInputElement | null>;
  showProbeCandidates?: boolean;
  canProbeCandidates?: boolean;
  probingCandidates?: boolean;
  candidateProbes?: Record<string, ChainCandidateLatency>;
  onProbeCandidates?: (candidateIds: string[]) => void;
  unavailable: (node: NodeView) => string | null;
  onFocusDeck: () => void;
  onHoverCode: (code: string | null) => void;
  onChange: (value: string) => void;
}) {
  const [query, setQuery] = useState("");
  const [regionCode, setRegionCode] = useState("all");
  const id = useId();

  const quickRegions = useMemo(() => {
    const stats = new Map<string, { count: number; bestMs: number }>();
    for (const node of nodes) {
      const code = node.geo?.countryCode?.toUpperCase();
      if (!code || !node.available) continue;
      const prev = stats.get(code) ?? {
        count: 0,
        bestMs: Number.POSITIVE_INFINITY,
      };
      prev.count += 1;
      if (
        node.latencyMs != null &&
        !node.probeError &&
        node.latencyMs < prev.bestMs
      ) {
        prev.bestMs = node.latencyMs;
      }
      stats.set(code, prev);
    }
    if (stats.size < 3) return [];
    return [...stats.entries()]
      .sort((a, b) => a[1].bestMs - b[1].bestMs || b[1].count - a[1].count)
      .slice(0, 4)
      .map(([code]) => code);
  }, [nodes]);

  const matches = useMemo(() => {
    const INFO_PSEUDO_NODE_RE =
      /^(?:剩余)?流量[:：\s]|^到期[:：\s]|^重置[:：\s]|^获取[:：\s]|^套餐[:：\s]|^(?:官网|最新网址|更新订阅|通知|群组)/i;
    const needle = query.trim().toLocaleLowerCase();
    const filtered = nodes.filter((node) => {
      if (
        regionCode !== "all" &&
        node.geo?.countryCode?.toUpperCase() !== regionCode
      ) {
        return false;
      }
      if (!needle) return true;
      return `${node.name} ${node.subscriptionName ?? "手动节点"} ${node.geo?.countryCode ?? ""} ${node.geo ? countryName(node.geo.countryCode) : ""} ${node.protocol}`
        .toLocaleLowerCase()
        .includes(needle);
    });
    const tierFor = (node: NodeView) => {
      if (!node.available) return 4;
      if (INFO_PSEUDO_NODE_RE.test(node.name.trim())) return 3;
      if (Boolean(node.geo) && !node.probeError) return 0;
      if (Boolean(node.geo)) return 1;
      return 2;
    };
    return [...filtered].sort((a, b) => {
      const pa = candidateProbes?.[a.id];
      const pb = candidateProbes?.[b.id];
      const aTestedOk = pa?.chainMs != null;
      const bTestedOk = pb?.chainMs != null;
      if (aTestedOk !== bTestedOk) return aTestedOk ? -1 : 1;
      if (aTestedOk && bTestedOk && pa!.chainMs !== pb!.chainMs) {
        return pa!.chainMs! - pb!.chainMs!;
      }
      const ta = tierFor(a);
      const tb = tierFor(b);
      if (ta !== tb) return ta - tb;
      if (ta <= 1) {
        const da = a.latencyMs ?? Number.POSITIVE_INFINITY;
        const db = b.latencyMs ?? Number.POSITIVE_INFINITY;
        if (da !== db) return da - db;
      }
      return 0;
    });
  }, [candidateProbes, nodes, query, regionCode]);

  const probeableIds = useMemo(
    () => matches.filter((node) => !unavailable(node)).slice(0, 12).map((n) => n.id),
    [matches, unavailable],
  );

  const MAX_SHOWN = 150;
  const selected = nodes.find((node) => node.id === value);
  const shown = matches.slice(0, MAX_SHOWN);
  if (selected && !shown.some((node) => node.id === value)) {
    shown.unshift(selected);
  }
  const hiddenCount = Math.max(0, matches.length - MAX_SHOWN);

  return (
    <section
      className={cx("chain-picker", tone, active && "slot-focused")}
      aria-labelledby={`${id}-title`}
      onMouseDown={onFocusDeck}
    >
      <div className="chain-picker-head">
        <span className={cx("chain-step-badge", tone)}>{step}</span>
        <div>
          <h3 id={`${id}-title`}>{title}</h3>
          <p>{hint}</p>
        </div>
        <div className="chain-picker-head-right">
          {onProbeCandidates && (showProbeCandidates || canProbeCandidates || probingCandidates) && (
            <button
              type="button"
              className="chain-picker-probe-btn"
              disabled={!canProbeCandidates || probeableIds.length === 0}
              onClick={() => onProbeCandidates(probeableIds)}
              title={
                tone === "entry"
                  ? "对当前列表前 12 个候选入口并发实测直达已选落地的真实链路延迟"
                  : "对当前列表前 12 个候选落地并发实测经已选入口的真实链路延迟"
              }
            >
              {probingCandidates ? (
                <Spinner size={11.5} />
              ) : (
                <Zap size={11.5} aria-hidden="true" />
              )}
              {probingCandidates
                ? "测速中…"
                : tone === "entry"
                  ? "优选入口"
                  : "优选落地"}
            </button>
          )}
          <span
            className="chain-picker-total"
            title={
              hiddenCount > 0
                ? `共 ${matches.length} 个匹配节点，当前显示前 ${MAX_SHOWN} 个，可搜索或按地区缩小范围`
                : `共 ${matches.length} 个节点`
            }
          >
            {hiddenCount > 0 ? `${MAX_SHOWN} / ${matches.length}` : matches.length}
          </span>
        </div>
      </div>

      <div className="chain-picker-controls">
        <SearchInput
          size="sm"
          className="chain-search-input"
          inputRef={searchRef}
          value={query}
          onFocus={onFocusDeck}
          onChange={setQuery}
          ariaLabel={`搜索${title}`}
          placeholder="搜索名称、来源或地区"
        />

        {quickRegions.length > 0 && (
          <div
            className="chain-region-pills"
            role="group"
            aria-label={`${title}地区快筛`}
          >
            <button
              type="button"
              className={cx(
                "chain-region-pill",
                regionCode === "all" && "active",
              )}
              onClick={() => setRegionCode("all")}
            >
              全部
            </button>
            {quickRegions.map((code) => (
              <button
                key={code}
                type="button"
                className={cx(
                  "chain-region-pill",
                  regionCode === code && "active",
                )}
                onClick={() =>
                  setRegionCode((prev) => (prev === code ? "all" : code))
                }
              >
                {countryName(code)}
              </button>
            ))}
          </div>
        )}
      </div>

      <div
        className="chain-options"
        role="radiogroup"
        aria-label={title}
        onMouseLeave={() => onHoverCode(null)}
      >
        {allowNone && (
          <label className={cx("chain-option", !value && "selected")}>
            <input
              type="radio"
              className="sr-only"
              name={id}
              aria-label={`${title}：不使用前置节点`}
              checked={!value}
              onChange={() => onChange("")}
            />
            <span className="chain-opt-code">—</span>
            <span className="chain-opt-body">
              <strong>不使用前置节点</strong>
              <small>移除这条链路的入口</small>
            </span>
            <span className={cx("chain-opt-check", !value && "checked")}>
              <Check size={11} aria-hidden="true" />
            </span>
          </label>
        )}
        {shown.map((node) => {
          const reason = unavailable(node);
          const isSelected = value === node.id;
          return (
            <label
              className={cx(
                "chain-option",
                isSelected && "selected",
                Boolean(reason) && "unavailable",
              )}
              key={node.id}
              onMouseEnter={() => {
                if (!reason && node.geo?.countryCode) {
                  onHoverCode(node.geo.countryCode);
                }
              }}
            >
              <input
                type="radio"
                className="sr-only"
                name={id}
                aria-label={`${title}：${node.name}`}
                value={node.id}
                checked={isSelected}
                disabled={Boolean(reason)}
                onChange={() => onChange(node.id)}
              />
              <span className="chain-opt-code">
                {node.geo?.countryCode ? countryMark(node.geo.countryCode) : "··"}
              </span>
              <span className="chain-opt-body">
                <strong title={node.name}>{node.name}</strong>
                <small>
                  {reason ??
                    `${node.subscriptionName || "手动节点"} · ${protocolLabel(node.protocol)}`}
                </small>
              </span>
              <span className="chain-opt-tail">
                {node.dialerProxy && (
                  <Link2
                    size={12}
                    className="chain-opt-link"
                    aria-label="已有前置节点"
                  />
                )}
                {!reason && candidateProbes?.[node.id] ? (
                  candidateProbes[node.id].chainMs != null ? (
                    <em
                      className={cx(
                        "chain-opt-chain-ms",
                        latencyTone(candidateProbes[node.id].chainMs!),
                      )}
                      title="经本次双跳链路实测延迟"
                    >
                      链 {candidateProbes[node.id].chainMs}ms
                    </em>
                  ) : (
                    <em
                      className="chain-opt-chain-ms bad"
                      title={candidateProbes[node.id].error || "链路连接超时"}
                    >
                      链超时
                    </em>
                  )
                ) : !reason && node.latencyMs != null && !node.probeError ? (
                  <em className={cx("chain-opt-ms", latencyTone(node.latencyMs))}>
                    {node.latencyMs}ms
                  </em>
                ) : null}
                <span className={cx("chain-opt-check", isSelected && "checked")}>
                  <Check size={11} aria-hidden="true" />
                </span>
              </span>
            </label>
          );
        })}
        {hiddenCount > 0 && (
          <p className="chain-picker-empty">
            仅展示前 {MAX_SHOWN} 条，可输入关键词或切换地区查看其余 {hiddenCount} 条。
          </p>
        )}
        {!matches.length && (
          <p className="chain-picker-empty">
            没有匹配的节点，试试其他名称或切换地区。
          </p>
        )}
      </div>
    </section>
  );
}
