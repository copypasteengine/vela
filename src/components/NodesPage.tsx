import { interactionState, maintenanceMessage } from "../experience";
import { handleListKeyDown, handleSearchArrowDown } from "../hooks/useListKeyboard";
import { usePageState } from "../usePageState";
import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import { motion } from "motion/react";
import { FLIP_LAYOUT_LIMIT, VELA_SPRING_TACTILE } from "../motion";
import {
  ArrowRightCircle,
  Copy,
  Gauge,
  Link2,
  Network,
  Pencil,
  Pin,
  QrCode,
  RefreshCw,
  Search,
  Server,
  X,
  Zap,
} from "lucide-react";
import type {
  ActionErrorHandler,
  NodeConfig,
  NodeView,
  Snapshot,
  StabilityGrade,
} from "../types";
import {
  countryName,
  cx,
  countryMark,
  formatRelative,
  isDirectNode,
  latencyLabel,
  latencyTone,
  locationLine,
  protocolLabel,
} from "../utils";
import NodeRegionFilter from "./NodeRegionFilter";
import { GlidingGroup, SearchInput, Select, Spinner } from "./ui";
import ProxyChainDialog, { type SaveProxyChain } from "./ProxyChainDialog";
import NodeProbeDrawer from "./NodeProbeDrawer";
import NodeShareDrawer from "./NodeShareDrawer";
import LocalInterfaceOverrideModal from "./LocalInterfaceOverrideModal";
import { api } from "../api";
import type { NetworkInterfaceView } from "../types";

const NodeEditor = lazy(() => import("./NodeEditor"));

const INFO_PSEUDO_NODE_RE = /^(到期|重置|获取|流量|剩余|过期|官网|套餐|距离|下次重置)[:：\s]/i;

type NodeSortMode = "latency" | "stability" | "name" | "default";
type NodeStatusFilter = "all" | "healthy" | "failed" | "unscanned" | "pinned" | "chain";
type NodeUnlockFilter = "all" | "chatgpt" | "claude" | "gemini" | "netflix" | "youtube";

const GRADE_LABELS: Record<StabilityGrade, string> = {
  steady: "稳健",
  fluctuating: "波动",
  unstable: "不稳定",
};

const UNLOCK_FILTER_OPTIONS: { value: NodeUnlockFilter; label: string }[] = [
  { value: "all", label: "全部解锁" },
  { value: "chatgpt", label: "ChatGPT" },
  { value: "claude", label: "Claude" },
  { value: "gemini", label: "Gemini" },
  { value: "netflix", label: "Netflix" },
  { value: "youtube", label: "YouTube" },
];

function latencyBars(ms?: number | null, failed?: boolean): number {
  if (failed || ms == null || ms <= 0) return 0;
  if (ms < 85) return 4;
  if (ms < 165) return 3;
  if (ms < 260) return 2;
  return 1;
}

export default function NodesPage({
  snapshot,
  busy,
  focusRegion,
  onFocusRegionChange,
  onHoverRegion,
  onSetRegionPin,
  onScan,
  onVerifyNodes,
  onTestNodeDelays,
  onCancelScan,
  onNavigateSubscriptions,
  onSaveNodeConfig,
  onSaveChain,
  onUseChain,
  onUseNodeExit,
  onSetNodeInterfaceOverride,
  onToast,
}: {
  snapshot: Snapshot;
  busy: string | null;
  focusRegion?: string;
  onFocusRegionChange?: (code: string) => void;
  onHoverRegion?: (code: string | null) => void;
  onSetRegionPin: (region: string, nodeId: string | null) => void;
  onScan: () => void;
  onVerifyNodes: (nodeIds: string[]) => void;
  onTestNodeDelays: (nodeIds?: string[]) => Promise<boolean>;
  onCancelScan: () => void;
  onNavigateSubscriptions: () => void;
  onSaveNodeConfig: (id: string | null, value: NodeConfig, onError?: ActionErrorHandler) => Promise<boolean>;
  onSaveChain: SaveProxyChain;
  onUseChain: (nodeId: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onUseNodeExit: (nodeId: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onSetNodeInterfaceOverride?: (
    nodeId: string,
    interfaceName: string | null,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
  onToast?: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [query, setQuery] = usePageState("nodes.query", "");
  const [filter, setFilter] = usePageState<string>("nodes.filter", "all");
  const [statusFilter, setStatusFilter] = usePageState<NodeStatusFilter>("nodes.statusFilter", "all");
  const [unlockFilter, setUnlockFilter] = usePageState<NodeUnlockFilter>("nodes.unlockFilter", "all");
  const [sortBy, setSortBy] = usePageState<NodeSortMode>("nodes.sortBy", "latency");
  const [, setExpanded] = usePageState<Record<string, boolean>>("nodes.expanded", {});
  const [pages, setPages] = usePageState<Record<string, number>>("nodes.pages", {});
  const lastFocusRef = useRef<string | undefined>(focusRegion);
  const listRef = useRef<HTMLDivElement>(null);

  const chooseFilter = (code: string) => {
    lastFocusRef.current = code;
    setFilter(code);
    setPages({});
    if (code !== "all") setExpanded((current) => ({ ...current, [code]: true }));
    onFocusRegionChange?.(code);
  };

  useEffect(() => {
    onFocusRegionChange?.(filter);
  }, [filter, onFocusRegionChange]);

  useEffect(() => {
    if (focusRegion !== undefined && focusRegion !== lastFocusRef.current) {
      lastFocusRef.current = focusRegion;
      setFilter(focusRegion);
      setPages({});
    }
  }, [focusRegion, setFilter, setPages]);
  const [editor, setEditor] = useState<string | null>(null);
  const [chainDialog, setChainDialog] = useState<{ node?: NodeView } | null>(null);
  const [probingNodeId, setProbingNodeId] = useState<string | null>(null);
  const [sharingNodeId, setSharingNodeId] = useState<string | null>(null);
  const [mappingNodeId, setMappingNodeId] = useState<string | null>(null);
  const [networkInterfaces, setNetworkInterfaces] = useState<NetworkInterfaceView[] | null>(null);
  useEffect(() => {
    if (!mappingNodeId) return;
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
  }, [mappingNodeId]);
  const onlineInterfaces = useMemo(
    () =>
      networkInterfaces
        ? new Set(networkInterfaces.filter((item) => item.usable).map((item) => item.name))
        : null,
    [networkInterfaces],
  );
  const mappingNode = useMemo(
    () => (mappingNodeId ? snapshot.nodes.find((n) => n.id === mappingNodeId) ?? null : null),
    [mappingNodeId, snapshot.nodes],
  );
  const probingNode = useMemo(
    () => (probingNodeId ? snapshot.nodes.find((n) => n.id === probingNodeId) ?? null : null),
    [probingNodeId, snapshot.nodes],
  );
  const sharingNode = useMemo(
    () => (sharingNodeId ? snapshot.nodes.find((n) => n.id === sharingNodeId) ?? null : null),
    [sharingNodeId, snapshot.nodes],
  );
  const scanning = snapshot.scan.running;
  const testingDelays = busy === "delay-test";
  const { foregroundScan, routingBusy: controlsDisabled, backgroundScan } =
    interactionState(snapshot, busy);
  const availableNodeCount = useMemo(
    () => snapshot.nodes.filter((node) => node.available && !isDirectNode(node)).length,
    [snapshot.nodes],
  );
  const hasAvailableNodes = availableNodeCount > 0;
  const attentionNodeIds = useMemo(
    () =>
      snapshot.nodes
        .filter((node) => !isDirectNode(node) && node.available && (Boolean(node.probeError) || !node.geo))
        .map((node) => node.id),
    [snapshot.nodes],
  );
  const regions = useMemo(
    () =>
      [...snapshot.regions].sort(
        (left, right) =>
          (left.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) -
            (right.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) ||
          countryName(left.code).localeCompare(
            countryName(right.code),
            "zh-CN",
          ),
      ),
    [snapshot.regions],
  );

  useEffect(() => {
    if (
      filter !== "all" &&
      filter !== "unscanned" &&
      !regions.some((r) => r.code === filter)
    ) {
      setFilter("all");
      setPages({});
    }
  }, [filter, regions, setFilter, setPages]);

  const filtered = useMemo(() => {
    const normalized = query.trim().toLowerCase();
    return snapshot.nodes.filter((node) => {
      const direct = isDirectNode(node);
      if (filter === "unscanned" && (direct || node.geo)) return false;
      if (
        filter !== "all" &&
        filter !== "unscanned" &&
        node.geo?.countryCode !== filter
      ) {
        return false;
      }
      if (
        statusFilter === "healthy" &&
        (!node.available ||
          (direct ? node.interfaceOnline === false : !node.geo || Boolean(node.probeError)))
      ) {
        return false;
      }
      if (
        statusFilter === "failed" &&
        !node.probeError &&
        !(direct && node.interfaceOnline === false)
      ) {
        return false;
      }
      if (statusFilter === "unscanned" && (direct || Boolean(node.geo) || Boolean(node.probeError))) {
        return false;
      }
      if (statusFilter === "pinned" && !node.regionPinned) return false;
      if (statusFilter === "chain" && !node.dialerProxy) return false;
      if (
        unlockFilter !== "all" &&
        (direct ||
          !node.probeCache?.unlock?.services.some(
            (item) => item.service === unlockFilter && item.status === "unlocked",
          ))
      ) {
        return false;
      }
      if (!normalized) return true;
      const unlockedLabels =
        node.probeCache?.unlock?.services
          .filter((item) => item.status === "unlocked")
          .flatMap((item) => [item.service, item.label]) ?? [];
      return [
        node.name,
        node.server,
        node.interfaceName,
        node.geo?.ip,
        node.geo?.city,
        node.geo?.country,
        node.geo?.countryCode,
        node.geo ? countryName(node.geo.countryCode) : null,
        ...unlockedLabels,
      ]
        .filter(Boolean)
        .some((value) => String(value).toLowerCase().includes(normalized));
    });
  }, [filter, query, snapshot.nodes, statusFilter, unlockFilter]);

  const hasUnlockCache = useMemo(
    () =>
      snapshot.nodes.some((node) =>
        Boolean(node.probeCache?.unlock?.services.some((s) => s.status === "unlocked")),
      ),
    [snapshot.nodes],
  );

  const bestLatency = regions.find((r) => r.bestLatencyMs != null)?.bestLatencyMs ?? null;
  const unscannedCount = useMemo(
    () => snapshot.nodes.filter((node) => !isDirectNode(node) && !node.geo).length,
    [snapshot.nodes],
  );
  const displayedNodes = useMemo(() => {
    if (sortBy === "default") return filtered;
    return [...filtered].sort((left, right) => {
      if (sortBy === "name") {
        return left.name.localeCompare(right.name, "zh-CN");
      }
      const leftInfo = INFO_PSEUDO_NODE_RE.test(left.name);
      const rightInfo = INFO_PSEUDO_NODE_RE.test(right.name);
      if (leftInfo !== rightInfo) return leftInfo ? 1 : -1;
      const leftLatency =
        left.probeError ? Number.MAX_SAFE_INTEGER : (left.latencyMs ?? Number.MAX_SAFE_INTEGER);
      const rightLatency =
        right.probeError ? Number.MAX_SAFE_INTEGER : (right.latencyMs ?? Number.MAX_SAFE_INTEGER);
      if (sortBy === "stability") {
        const leftFailed = Boolean(left.probeError);
        const rightFailed = Boolean(right.probeError);
        if (leftFailed !== rightFailed) return leftFailed ? 1 : -1;
        const leftScore = left.stability?.score ?? -1;
        const rightScore = right.stability?.score ?? -1;
        if (leftScore !== rightScore) return rightScore - leftScore;
      }
      return (
        leftLatency - rightLatency ||
        left.name.localeCompare(right.name, "zh-CN")
      );
    });
  }, [filtered, sortBy]);

  const pageSize = 100;
  const pageCount = Math.max(1, Math.ceil(displayedNodes.length / pageSize));
  const nodePage = Math.min(pages[filter] || 0, pageCount - 1);
  const pagedNodes = displayedNodes.slice(nodePage * pageSize, (nodePage + 1) * pageSize);
  const activeRegion =
    filter !== "all" && filter !== "unscanned"
      ? regions.find((region) => region.code === filter)
      : undefined;
  const activeRegionNodes = useMemo(() => {
    if (filter === "all") return [] as NodeView[];
    return snapshot.nodes.filter((node) =>
      filter === "unscanned" ? !isDirectNode(node) && !node.geo : node.geo?.countryCode === filter,
    );
  }, [filter, snapshot.nodes]);
  const activeRegionAvailableIds = useMemo(
    () => activeRegionNodes.filter((node) => node.available && !isDirectNode(node)).map((node) => node.id),
    [activeRegionNodes],
  );
  const activeLabel =
    filter === "unscanned" ? "等待识别" : countryName(filter);
  const activeVerifying =
    scanning && activeRegionNodes.some((node) => node.name === snapshot.scan.current);

  const changePage = (page: number) => {
    setPages((current) => ({ ...current, [filter]: page }));
    document.querySelector(".nodes-deck-scroll")?.scrollTo({ top: 0 });
  };

  return (
    <div className="page nodes-page">
      <div className="hz-panorama-head nodes-panorama-head">
        <div className="hz-hero-bar nodes-hero-bar">
          <div className="hz-hero-left">
            <div className="hz-hero-kicker">
              <i className={cx("hz-kicker-dot", scanning ? "warn" : "live")} aria-hidden="true" />
              {filter === "all" ? (
                <span>
                  {snapshot.nodes.length > 0
                    ? `${snapshot.nodes.length} 个节点 · ${regions.length} 地区${bestLatency != null ? ` · 最快 ${bestLatency} ms` : ""}`
                    : "导入订阅或手动添加节点以启用智能路由"}
                </span>
              ) : (
                <span>
                  {activeRegionNodes.length} 个节点
                  {activeRegion?.bestLatencyMs != null ? ` · 最佳 ${activeRegion.bestLatencyMs} ms` : ""}
                </span>
              )}
              {filter !== "all" && activeRegion?.pinnedNodeName && (
                <small className={cx("nodes-hero-pin", activeRegion.pinnedNodeUnavailable && "unavailable")}>
                  <Pin size={10.5} aria-hidden="true" />
                  {activeRegion.pinnedNodeUnavailable
                    ? `${activeRegion.pinnedNodeName}（不可用）`
                    : activeRegion.pinnedNodeName}
                </small>
              )}
              {filter !== "all" && filter !== "unscanned" && activeRegion?.pinnedNodeUnavailable && (
                <button
                  type="button"
                  className="button subtle tiny"
                  disabled={controlsDisabled}
                  onClick={() => onSetRegionPin(filter, null)}
                  title={`取消 ${activeLabel} 的固定节点，恢复自动选择`}
                >
                  {busy === `pin:${filter}:auto` ? <Spinner size={12} /> : null}
                  恢复自动
                </button>
              )}
            </div>

            <div className="hz-hero-headline">
              <h1>节点</h1>
              {filter !== "all" && (
                <button
                  type="button"
                  className="hz-hero-filter-pill"
                  onClick={() => chooseFilter("all")}
                  title="恢复查看全部地区节点"
                >
                  <span>
                    {filter === "unscanned"
                      ? "待识别"
                      : `${activeLabel} ${countryMark(filter)}`}
                  </span>
                  <X size={11.5} aria-hidden="true" />
                </button>
              )}
            </div>
          </div>

          <div className="hz-hero-actions nodes-hero-actions">
            {snapshot.nodes.length > 0 && filter !== "all" && (
              <>
                <div className="nodes-region-actions">
                  <span className="nodes-region-actions-tag" aria-hidden="true">
                    {filter === "unscanned" ? "待识" : countryMark(filter)}
                  </span>
                  <button
                    type="button"
                    className="icon-button region-icon-button"
                    disabled={controlsDisabled || scanning || activeRegionAvailableIds.length === 0}
                    onClick={() => void onTestNodeDelays(activeRegionAvailableIds)}
                    title={`快速测速 ${activeLabel} 地区节点`}
                    aria-label={`测速 ${activeLabel} 地区节点`}
                  >
                    <Gauge size={14} />
                  </button>
                  <button
                    type="button"
                    className="icon-button region-icon-button"
                    disabled={controlsDisabled || activeRegionAvailableIds.length === 0}
                    onClick={() => onVerifyNodes(activeRegionAvailableIds)}
                    title={filter === "unscanned" ? "重新检测等待识别的节点" : `核验 ${activeLabel} 地区全部节点`}
                    aria-label={filter === "unscanned" ? "重新检测等待识别的节点" : `核验 ${activeLabel} 地区全部节点`}
                  >
                    {activeVerifying ? <Spinner size={14} /> : <RefreshCw size={14} />}
                  </button>
                </div>
                <span className="nodes-actions-sep" aria-hidden="true" />
              </>
            )}
            <button
              className="button subtle"
              type="button"
              disabled={controlsDisabled || scanning || !hasAvailableNodes}
              onClick={() => void onTestNodeDelays()}
              title="使用内核测速接口快速刷新延迟"
            >
              {testingDelays ? <Spinner size={15} /> : <Gauge size={16} aria-hidden="true" />}
              {testingDelays ? "测速中…" : "快速测速"}
            </button>
            <button
              className="button subtle"
              type="button"
              disabled={controlsDisabled || availableNodeCount < 2}
              onClick={() => setChainDialog({})}
            >
              <Link2 size={16} aria-hidden="true" />
              链式代理
            </button>
            {!foregroundScan && attentionNodeIds.length > 0 && (
              <button
                className="button subtle"
                type="button"
                disabled={controlsDisabled}
                onClick={() => onVerifyNodes(attentionNodeIds)}
                title="仅重新核验失败或尚未识别真实出口的节点"
              >
                <RefreshCw size={15} aria-hidden="true" />
                重检异常 ({attentionNodeIds.length})
              </button>
            )}
            {foregroundScan ? (
              <button
                className="button subtle"
                type="button"
                onClick={onCancelScan}
                title="停止核验"
                aria-label="停止核验"
              >
                <X size={15} aria-hidden="true" />
                停止核验
              </button>
            ) : (
              <button
                className="button subtle"
                type="button"
                onClick={onScan}
                disabled={controlsDisabled || !hasAvailableNodes}
                title="核验全部节点"
                aria-label="核验全部节点"
              >
                <RefreshCw size={15} aria-hidden="true" />
                核验全部
              </button>
            )}
          </div>
        </div>
      </div>

      <div className="hz0-float-bar nodes-utility-strip">
        <SearchInput
          value={query}
          onChange={(val) => { setQuery(val); setPages({}); }}
          onClear={() => { setQuery(""); setPages({}); }}
          placeholder="搜索名称、IP、服务器或地区"
          ariaLabel="搜索节点"
          clearLabel="清除搜索"
          className="node-search-pill"
          onKeyDown={(event) => handleSearchArrowDown(event, listRef.current)}
        />

        {snapshot.nodes.length > 0 && (
          <NodeRegionFilter
            regions={regions}
            totalNodes={snapshot.nodes.length}
            unscannedCount={unscannedCount}
            selectedRegion={snapshot.selectedRegion}
            defaultExitMode={snapshot.defaultExitMode}
            value={filter}
            onChange={chooseFilter}
            onHoverRegion={onHoverRegion}
          />
        )}

        <GlidingGroup
          activeKey={statusFilter}
          className="segmented compact-mode nodes-status-glide"
          role="group"
          ariaLabel="节点状态"
        >
          <button
            type="button"
            className={cx(statusFilter === "all" && "active")}
            aria-pressed={statusFilter === "all"}
            onClick={() => { setStatusFilter("all"); setPages({}); }}
          >
            全部
          </button>
          <button
            type="button"
            className={cx(statusFilter === "healthy" && "active")}
            aria-pressed={statusFilter === "healthy"}
            onClick={() => { setStatusFilter("healthy"); setPages({}); }}
          >
            可用
          </button>
          <button
            type="button"
            className={cx(statusFilter === "failed" && "active")}
            aria-pressed={statusFilter === "failed"}
            onClick={() => { setStatusFilter("failed"); setPages({}); }}
          >
            异常
          </button>
          <button
            type="button"
            className={cx(statusFilter === "pinned" && "active")}
            aria-pressed={statusFilter === "pinned"}
            onClick={() => { setStatusFilter("pinned"); setPages({}); }}
          >
            已固定
          </button>
          <button
            type="button"
            className={cx(statusFilter === "chain" && "active")}
            aria-pressed={statusFilter === "chain"}
            onClick={() => { setStatusFilter("chain"); setPages({}); }}
          >
            链式
          </button>
        </GlidingGroup>

        <div className="nodes-float-right">
          {(hasUnlockCache || unlockFilter !== "all") && (
            <div className="node-unlock-control">
              <Select
                ariaLabel="按解锁服务筛选"
                value={unlockFilter}
                onChange={(value) => {
                  setUnlockFilter(value as NodeUnlockFilter);
                  setPages({});
                }}
                options={UNLOCK_FILTER_OPTIONS}
              />
            </div>
          )}
          <div className="node-sort-control">
            <Select
              ariaLabel="节点排序"
              value={sortBy}
              onChange={(value) => {
                setSortBy(value as NodeSortMode);
                setPages({});
              }}
              options={[
                { value: "latency", label: "延迟优先" },
                { value: "stability", label: "稳定优先" },
                { value: "name", label: "按名称" },
                { value: "default", label: "默认顺序" },
              ]}
            />
          </div>
          {(filter !== "all" || statusFilter !== "all" || unlockFilter !== "all" || Boolean(query.trim())) && (
            <span className="node-filter-count">
              {displayedNodes.length} / {snapshot.nodes.length}
            </span>
          )}
        </div>
      </div>

      <div className="nodes-deck-scroll">
        {scanning && (
          <div className={cx("scan-strip", backgroundScan && "background-maintenance")} role="status">
            {backgroundScan ? <RefreshCw size={16} /> : <Spinner size={16} />}
            <div>
              <strong>{backgroundScan ? "正在后台更新节点资料" : snapshot.scan.current || snapshot.scan.message}</strong>
              <span>{backgroundScan ? "已核验节点可继续使用，操作时会自动暂停维护。" : "正在通过节点自身验证真实出口"}</span>
            </div>
            <div className="scan-count">
              {snapshot.scan.done}/{snapshot.scan.total}
            </div>
            <div className="scan-progress">
              <span
                style={{
                  width: `${snapshot.scan.total ? (snapshot.scan.done / snapshot.scan.total) * 100 : 0}%`,
                }}
              />
            </div>
          </div>
        )}

        {!scanning && attentionNodeIds.length === 0 && maintenanceMessage(snapshot) && (
          <div className="maintenance-note" role="status">
            <RefreshCw size={14} aria-hidden="true" />
            <span>{maintenanceMessage(snapshot)}</span>
          </div>
        )}

        {snapshot.nodes.length === 0 ? (
          <button
            className="node-book-empty"
            type="button"
            onClick={onNavigateSubscriptions}
          >
            <Server size={26} />
            <strong>还没有节点</strong>
            <span>导入订阅，或者手动添加第一个节点。</span>
            <em className="node-empty-cta" aria-hidden="true">
              导入订阅
            </em>
          </button>
        ) : displayedNodes.length === 0 ? (
          statusFilter === "chain" && !query.trim() && filter === "all" ? (
            <div className="node-book-empty">
              <Link2 size={24} />
              <strong>暂无链式代理</strong>
              <span>将高速中转入口与目标地区落地节点串联为双跳链路，兼顾稳定延迟与纯净出口。</span>
              <div className="node-empty-actions">
                {availableNodeCount >= 2 && (
                  <button
                    className="button primary"
                    type="button"
                    disabled={controlsDisabled}
                    onClick={() => setChainDialog({})}
                  >
                    <Link2 size={14} aria-hidden="true" />
                    创建链式代理
                  </button>
                )}
                <button
                  className="button subtle"
                  type="button"
                  onClick={() => {
                    setStatusFilter("all");
                    setPages({});
                  }}
                >
                  查看全部节点
                </button>
              </div>
            </div>
          ) : statusFilter === "pinned" && !query.trim() && filter === "all" ? (
            <div className="node-book-empty">
              <Pin size={24} />
              <strong>暂无已固定节点</strong>
              <span>在节点卡片右侧点击图钉图标，即可将该地区出口固定为指定节点。</span>
              <div className="node-empty-actions">
                <button
                  className="button subtle"
                  type="button"
                  onClick={() => {
                    setStatusFilter("all");
                    setPages({});
                  }}
                >
                  查看全部节点
                </button>
              </div>
            </div>
          ) : (
            <div className="node-book-empty">
              <Search size={24} />
              <strong>没有匹配的节点</strong>
              <span>换个关键词、地区或状态试试。</span>
              <div className="node-empty-actions">
                {query && <button className="button subtle" onClick={() => { setQuery(""); setPages({}); }}>清空关键词</button>}
                {filter !== "all" && <button className="button subtle" onClick={() => chooseFilter("all")}>查看全部地区</button>}
                {statusFilter !== "all" && <button className="button subtle" onClick={() => { setStatusFilter("all"); setPages({}); }}>查看全部状态</button>}
                {unlockFilter !== "all" && <button className="button subtle" onClick={() => { setUnlockFilter("all"); setPages({}); }}>清空解锁筛选</button>}
              </div>
            </div>
          )
        ) : (
          <>
            <div
              ref={listRef}
              className="nodes-card-grid"
              onKeyDown={(event) =>
                handleListKeyDown(event, {
                  onEnter: (row) => {
                    const targetNode = pagedNodes.find(
                      (item) => item.id === row.dataset.rowId,
                    );
                    if (
                      targetNode &&
                      !controlsDisabled &&
                      !isDirectNode(targetNode) &&
                      targetNode.available &&
                      targetNode.geo &&
                      !targetNode.probeError &&
                      !targetNode.selected
                    ) {
                      void onUseNodeExit(targetNode.id);
                    }
                  },
                })
              }
            >
              {pagedNodes.map((node, rowIndex) => (
                <NodeCard
                  key={node.id}
                  node={node}
                  rowIndex={rowIndex}
                  regionCode={node.geo?.countryCode || "unscanned"}
                  showRegionMark={filter === "all"}
                  enableFlip={pagedNodes.length <= FLIP_LAYOUT_LIMIT}
                  busy={busy}
                  disabled={controlsDisabled}
                  verifying={scanning && snapshot.scan.current === node.name}
                  onHoverRegion={onHoverRegion}
                  onEdit={() => setEditor(node.id)}
                  onChain={() => setChainDialog({ node })}
                  canCreateChain={availableNodeCount >= 2 || Boolean(node.manual && node.dialerProxy)}
                  onProbe={() => setProbingNodeId(node.id)}
                  onShare={() => setSharingNodeId(node.id)}
                  onMapInterface={
                    onSetNodeInterfaceOverride &&
                    (isDirectNode(node) || Boolean(node.interfaceName || node.configuredInterfaceName))
                      ? () => setMappingNodeId(node.id)
                      : undefined
                  }
                  onSetRegionPin={onSetRegionPin}
                  onUseNodeExit={onUseNodeExit}
                  onVerifyNodes={onVerifyNodes}
                  onToast={onToast}
                />
              ))}
            </div>
            {pageCount > 1 && (
              <nav className="list-pagination" aria-label="节点分页">
                <span>第 {nodePage + 1} / {pageCount} 页 · 共 {displayedNodes.length} 条</span>
                <button className="button subtle tiny" disabled={nodePage === 0} onClick={() => changePage(nodePage - 1)}>上一页</button>
                <button className="button subtle tiny" disabled={nodePage + 1 === pageCount} onClick={() => changePage(nodePage + 1)}>下一页</button>
              </nav>
            )}
          </>
        )}
      </div>

      {editor && <Suspense fallback={<span role="status">正在打开节点编辑器…</span>}>
        <NodeEditor nodeId={editor} busy={busy === "manual"} onClose={() => setEditor(null)} onSave={async (value, onError) => {
          const ok = await onSaveNodeConfig(editor, value, onError);
          if (ok) setEditor(null);
          return ok;
        }} />
      </Suspense>}
      {chainDialog && (
        <ProxyChainDialog
          snapshot={snapshot}
          busy={busy}
          initialNode={chainDialog.node}
          onClose={() => setChainDialog(null)}
          onSave={onSaveChain}
          onUse={onUseChain}
          onVerify={onVerifyNodes}
        />
      )}
      {probingNode && (
        <NodeProbeDrawer
          node={probingNode}
          onClose={() => setProbingNodeId(null)}
        />
      )}
      {sharingNode && (
        <NodeShareDrawer
          node={sharingNode}
          onClose={() => setSharingNodeId(null)}
          onToast={onToast}
        />
      )}
      {mappingNode && onSetNodeInterfaceOverride && (
        <LocalInterfaceOverrideModal
          title="节点本机网卡映射"
          subjectLabel={mappingNode.name}
          configuredInterface={mappingNode.configuredInterfaceName ?? mappingNode.interfaceName}
          effectiveInterface={mappingNode.interfaceName}
          isOverridden={Boolean(mappingNode.interfaceOverridden)}
          allowFollowDefault={!isDirectNode(mappingNode)}
          onlineInterfaces={onlineInterfaces}
          busy={busy === "node-nic-override"}
          onClose={() => setMappingNodeId(null)}
          onSave={(interfaceName, onError) =>
            onSetNodeInterfaceOverride(mappingNode.id, interfaceName, onError)
          }
        />
      )}
    </div>
  );
}

function NodeCard({
  node,
  rowIndex,
  regionCode,
  showRegionMark = false,
  enableFlip = false,
  busy,
  disabled,
  verifying,
  onHoverRegion,
  onEdit,
  onChain,
  canCreateChain = true,
  onProbe,
  onShare,
  onMapInterface,
  onSetRegionPin,
  onUseNodeExit,
  onVerifyNodes,
  onToast,
}: {
  node: NodeView;
  rowIndex: number;
  regionCode: string;
  showRegionMark?: boolean;
  enableFlip?: boolean;
  busy: string | null;
  disabled: boolean;
  verifying: boolean;
  onHoverRegion?: (code: string | null) => void;
  onEdit: () => void;
  onChain: () => void;
  canCreateChain?: boolean;
  onProbe: () => void;
  onShare: () => void;
  onMapInterface?: () => void;
  onSetRegionPin: (region: string, nodeId: string | null) => void;
  onUseNodeExit: (nodeId: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onVerifyNodes: (nodeIds: string[]) => void;
  onToast?: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const exitIp = node.geo?.ip?.trim();
  const copyExitIp = async () => {
    if (!exitIp) return;
    try {
      await navigator.clipboard.writeText(exitIp);
      onToast?.(`已复制出口 IP：${exitIp}`, "success");
    } catch {
      onToast?.("复制失败", "error");
    }
  };
  const isDirect = isDirectNode(node);
  const pinRegion = node.pinnedRegion || regionCode;
  const pinningRegion =
    busy === `pin:${pinRegion}:${node.regionPinned ? "auto" : node.id}`;
  const networkMeta = isDirect
    ? node.interfaceName
      ? `出站网卡：${node.interfaceName}${node.interfaceOverridden ? "（本机覆盖）" : ""}`
      : "未指定网卡"
    : node.geo?.asn
      ? `AS${node.geo.asn}${node.geo.organization ? ` · ${node.geo.organization}` : ""}`
      : `${node.server}:${node.port}`;
  const bars = latencyBars(node.latencyMs, Boolean(node.probeError));
  const tone = latencyTone(node.probeError ? null : node.latencyMs);
  const stability = node.stability;
  const stabilityTitle = stability
    ? [
        `近 24h 可用率 ${(stability.uptimePct24h ?? 0).toFixed(0)}%（${stability.successCount24h}/${stability.sampleCount24h}）`,
        stability.p50LatencyMs != null ? `P50 ${stability.p50LatencyMs} ms` : null,
        stability.jitterMs != null ? `抖动 ±${stability.jitterMs} ms` : null,
      ]
        .filter(Boolean)
        .join(" · ")
    : undefined;
  const cachedSpeed = isDirect ? null : (node.probeCache?.speed ?? null);
  const unlockedServices = isDirect
    ? []
    : (node.probeCache?.unlock?.services.filter((item) => item.status === "unlocked") ?? []);

  return (
    <motion.article
      layout={enableFlip ? "position" : false}
      transition={VELA_SPRING_TACTILE}
      className={cx(
        "node-pass",
        node.regionPinned && "region-pinned",
        node.selected && "is-selected",
        !node.available && "source-paused",
      )}
      data-list-row=""
      data-row-id={node.id}
      tabIndex={rowIndex === 0 ? 0 : -1}
      onFocus={() => {
        if (!isDirect && regionCode !== "unscanned") onHoverRegion?.(regionCode);
      }}
      onMouseEnter={() => {
        if (!isDirect && regionCode !== "unscanned") onHoverRegion?.(regionCode);
      }}
      onMouseLeave={() => onHoverRegion?.(null)}
    >
      <div className="node-pass-main">
        <div className="node-name-row">
          {showRegionMark && (
            <span
              className="node-region-pill"
              title={
                isDirect
                  ? "指定网卡直连"
                  : regionCode === "unscanned"
                    ? "等待识别"
                    : countryName(regionCode)
              }
            >
              {isDirect ? "NIC" : regionCode === "unscanned" ? "··" : countryMark(regionCode)}
            </span>
          )}
          <strong title={node.name}>{node.name}</strong>
          {!isDirect && stability?.score != null && stability.grade && (
            <span
              className={cx("node-stability-pill", stability.grade)}
              title={stabilityTitle}
            >
              {GRADE_LABELS[stability.grade]} {stability.score}
            </span>
          )}
          {isDirect && node.interfaceOnline === false && (
            <em className="node-status-tag">网卡离线</em>
          )}
          {node.selected && <em className="node-status-tag current">当前出口</em>}
          {node.regionPinned && !node.selected && <em className="node-status-tag pinned">已固定</em>}
        </div>
        <div className="node-pass-telemetry">
          <span className="node-pass-loc" title={node.geo ? locationLine(node) : undefined}>
            {isDirect
              ? node.interfaceOnline === false
                ? "网卡未在线"
                : "直连出口"
              : node.geo
                ? `${locationLine(node)}${node.probeError ? " · 历史" : ""}`
                : node.probeError
                  ? "核验失败"
                  : "等待检测"}
          </span>
          <span className="node-pass-sep" aria-hidden="true">·</span>
          <span
            className="node-pass-meta"
            title={node.checkedAt ? `最近核验：${formatRelative(node.checkedAt)}` : undefined}
          >
            {protocolLabel(node.protocol)} · {node.subscriptionName || "手动节点"}
            {!node.available ? " · 来源已停用" : ""}
          </span>
          <span className="node-pass-sep" aria-hidden="true">·</span>
          <span
            className="node-asn"
            title={
              isDirect
                ? node.interfaceName || undefined
                : node.geo?.organization || `${node.server}:${node.port}`
            }
          >
            {networkMeta}
          </span>
          {!isDirect && exitIp && (
            <button
              type="button"
              className="node-pass-ip-btn"
              title={`点击复制出口 IP：${exitIp}`}
              aria-label={`复制出口 IP ${exitIp}`}
              onClick={() => void copyExitIp()}
            >
              <code>{exitIp}</code>
              <Copy size={10.5} aria-hidden="true" />
            </button>
          )}
          {node.dialerProxy && (
            <span className="node-chain-summary" title={`经 ${node.dialerProxy} → ${node.name}`}>
              <Link2 size={12} aria-hidden="true" />
              经 {node.dialerProxy}
            </span>
          )}
          {cachedSpeed && (
            <button
              type="button"
              className="node-probe-chip"
              onClick={onProbe}
              title={`实测下行 ${cachedSpeed.downloadMbps.toFixed(1)} Mbps · ${formatRelative(cachedSpeed.testedAt)}`}
            >
              {cachedSpeed.downloadMbps.toFixed(1)} Mbps
            </button>
          )}
          {unlockedServices.length > 0 && (
            <button
              type="button"
              className="node-unlock-chip"
              onClick={onProbe}
              title={`已解锁：${unlockedServices.map((s) => (s.region ? `${s.label}(${s.region})` : s.label)).join("、")}${
                node.probeCache?.unlock ? ` · ${formatRelative(node.probeCache.unlock.checkedAt)}` : ""
              }`}
            >
              {unlockedServices
                .slice(0, 3)
                .map((s) => s.label)
                .join(" · ")}
              {unlockedServices.length > 3 ? ` +${unlockedServices.length - 3}` : ""}
            </button>
          )}
          {isDirect ? (
            node.interfaceOnline === false && (
              <span className="node-probe-note node-probe-error">
                当前设备未检测到该网卡在线，可编辑更换本地网卡
              </span>
            )
          ) : (
            (!node.geo || node.probeError) && (
              <span className={cx("node-probe-note", node.probeError && "node-probe-error")} title={node.probeError || undefined}>
                {node.probeError || "尚未核验真实归属地"}
              </span>
            )
          )}
        </div>
      </div>

        <div className="node-mode">
          {!isDirect && (
            <button
              type="button"
              className="node-icon-action"
              disabled={disabled || !node.available}
              onClick={onProbe}
              title="按需测速与解锁检测"
              aria-label={`测速与解锁 ${node.name}`}
            >
              <Zap size={13} aria-hidden="true" />
            </button>
          )}
          {onMapInterface && (isDirect || node.interfaceOnline === false || node.interfaceOverridden || node.interfaceName) && (
            <button
              type="button"
              className="node-icon-action"
              disabled={disabled}
              onClick={onMapInterface}
              title="设置本机网卡映射（不影响云同步）"
              aria-label={`映射网卡 ${node.name}`}
            >
              <Network size={13} aria-hidden="true" />
            </button>
          )}
          <button
            type="button"
            className="node-icon-action"
            onClick={onShare}
            title="分享节点与二维码"
            aria-label={`分享节点 ${node.name}`}
          >
            <QrCode size={13} aria-hidden="true" />
          </button>
          {node.manual && (
            <button
              type="button"
              className="node-icon-action"
              disabled={disabled}
              onClick={onEdit}
              title="编辑完整参数"
              aria-label={`编辑 ${node.name}`}
            >
              <Pencil size={13} />
            </button>
          )}
          {!isDirect && (
            <>
              <button
                type="button"
                className="node-icon-action"
                disabled={disabled || !node.available}
                onClick={() => onVerifyNodes([node.id])}
                title="核验此节点"
                aria-label={`核验节点 ${node.name}`}
              >
                {verifying ? <Spinner size={13} /> : <RefreshCw size={13} />}
              </button>
              <button
                type="button"
                className={cx("node-icon-action", Boolean(node.dialerProxy) && "active")}
                disabled={disabled || !node.available || !canCreateChain}
                onClick={onChain}
                title={
                  !canCreateChain
                    ? "至少需要 2 个可用节点才能创建链式代理"
                    : node.manual && node.dialerProxy
                      ? "编辑链式代理"
                      : "创建链式代理"
                }
                aria-label={`${node.manual && node.dialerProxy ? "编辑链路" : "创建链路"} ${node.name}`}
              >
                <Link2 size={14} aria-hidden="true" />
              </button>
            </>
          )}
          {!isDirect && node.available && node.geo && !node.probeError && (
            <button
              type="button"
              className={cx("node-icon-action", node.selected && "active")}
              disabled={disabled || node.selected}
              onClick={() => void onUseNodeExit(node.id)}
              title={node.selected ? "当前已是默认出口" : "设为默认出口"}
              aria-label={`将 ${node.name} 设为默认出口`}
            >
              <ArrowRightCircle size={14} aria-hidden="true" />
            </button>
          )}
          {!isDirect && (regionCode !== "unscanned" || node.regionPinned) && (
            <button
              type="button"
              className={cx("node-icon-action", node.regionPinned && "active")}
              disabled={disabled || ((!node.available || Boolean(node.probeError)) && !node.regionPinned)}
              onClick={() =>
                onSetRegionPin(pinRegion, node.regionPinned ? null : node.id)
              }
              title={
                node.regionPinned
                  ? `${pinRegion} 地区已固定到这个节点，点击恢复自动`
                  : `将 ${regionCode} 地区的自动选择锁定到这个节点`
              }
              aria-label={
                node.regionPinned
                  ? `取消 ${pinRegion} 地区固定节点`
                  : `将 ${node.name} 固定为 ${regionCode} 地区节点`
              }
            >
              {pinningRegion ? (
                <Spinner size={13} />
              ) : (
                <Pin
                  size={13}
                  fill={node.regionPinned ? "currentColor" : "none"}
                />
              )}
            </button>
          )}
        </div>
        {isDirect ? (
          <div className="node-pass-delay muted">
            <strong>{node.interfaceOnline === false ? "离线" : "直连"}</strong>
          </div>
        ) : (
          <div className={cx("node-pass-delay", tone)}>
            <span className="node-signal-bars" aria-hidden="true">
              {[1, 2, 3, 4].map((lv) => (
                <i key={lv} className={lv <= bars ? "lit" : undefined} />
              ))}
            </span>
            <strong>{node.probeError ? "异常" : latencyLabel(node.latencyMs)}</strong>
          </div>
        )}
    </motion.article>
  );
}
