import { interactionState, maintenanceMessage } from "../experience";
import { usePageState } from "../usePageState";
import PageHeader from "./PageHeader";
import { lazy, Suspense, useMemo, useState } from "react";
import {
  ArrowRightCircle,
  ChevronRight,
  ChevronsDownUp,
  ChevronsUpDown,
  Gauge,
  Link2,
  Pencil,
  Pin,
  RefreshCw,
  Search,
  Server,
  X,
} from "lucide-react";
import type { ActionErrorHandler, NodeConfig, NodeView, Snapshot } from "../types";
import {
  countryName,
  cx,
  countryMark,
  formatRelative,
  latencyLabel,
  latencyTone,
  locationLine,
  protocolLabel,
} from "../utils";
import { SearchClearButton, Select, Spinner, clearSearchOnEscape } from "./ui";
import NodeRegionFilter from "./NodeRegionFilter";
import type { SaveProxyChain } from "./ProxyChainDialog";

const NodeEditor = lazy(() => import("./NodeEditor"));
const ProxyChainDialog = lazy(() => import("./ProxyChainDialog"));

type NodeSortMode = "latency" | "name" | "default";
type NodeStatusFilter = "all" | "healthy" | "failed" | "unscanned" | "pinned" | "chain";

export default function NodesPage({
  snapshot,
  busy,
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
}: {
  snapshot: Snapshot;
  busy: string | null;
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
}) {
  const [query, setQuery] = usePageState("nodes.query", "");
  const [filter, setFilter] = usePageState<string>("nodes.filter", "all");
  const [statusFilter, setStatusFilter] = usePageState<NodeStatusFilter>("nodes.statusFilter", "all");
  const [sortBy, setSortBy] = usePageState<NodeSortMode>("nodes.sortBy", "latency");
  const [expanded, setExpanded] = usePageState<Record<string, boolean>>("nodes.expanded", {});
  const [pages, setPages] = usePageState<Record<string, number>>("nodes.pages", {});
  const chooseFilter = (code: string) => {
    setFilter(code);
    setPages({});
    if (code !== "all") setExpanded((current) => ({ ...current, [code]: true }));
  };
  const [editor, setEditor] = useState<string | null>(null);
  const [chainDialog, setChainDialog] = useState<{ node?: NodeView } | null>(null);
  const scanning = snapshot.scan.running;
  const testingDelays = busy === "delay-test";
  const { foregroundScan, routingBusy: controlsDisabled, backgroundScan } =
    interactionState(snapshot, busy);
  const hasAvailableNodes = snapshot.nodes.some((node) => node.available);
  const attentionNodeIds = useMemo(
    () =>
      snapshot.nodes
        .filter((node) => node.available && (Boolean(node.probeError) || !node.geo))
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

  const filtered = useMemo(() => {
    const normalized = query.trim().toLowerCase();
    return snapshot.nodes.filter((node) => {
      if (filter === "unscanned" && node.geo) return false;
      if (
        filter !== "all" &&
        filter !== "unscanned" &&
        node.geo?.countryCode !== filter
      ) {
        return false;
      }
      if (statusFilter === "healthy" && (!node.available || !node.geo || Boolean(node.probeError))) {
        return false;
      }
      if (statusFilter === "failed" && !node.probeError) return false;
      if (statusFilter === "unscanned" && (Boolean(node.geo) || Boolean(node.probeError))) {
        return false;
      }
      if (statusFilter === "pinned" && !node.regionPinned) return false;
      if (statusFilter === "chain" && !node.dialerProxy) return false;
      if (!normalized) return true;
      return [
        node.name,
        node.server,
        node.geo?.ip,
        node.geo?.city,
        node.geo?.country,
        node.geo?.countryCode,
        node.geo ? countryName(node.geo.countryCode) : null,
      ]
        .filter(Boolean)
        .some((value) => String(value).toLowerCase().includes(normalized));
    });
  }, [filter, query, snapshot.nodes, statusFilter]);

  const grouped = useMemo(() => {
    const groups = new Map<string, NodeView[]>();
    for (const node of filtered) {
      const key = node.geo?.countryCode || "unscanned";
      const items = groups.get(key) || [];
      items.push(node);
      groups.set(key, items);
    }
    return [...groups.entries()]
      .sort(([left], [right]) => {
        const leftGroup = regions.find((region) => region.code === left);
        const rightGroup = regions.find((region) => region.code === right);
        if (left === "unscanned") return 1;
        if (right === "unscanned") return -1;
        const leftLatency = leftGroup?.bestLatencyMs ?? Number.MAX_SAFE_INTEGER;
        const rightLatency =
          rightGroup?.bestLatencyMs ?? Number.MAX_SAFE_INTEGER;
        return (
          leftLatency - rightLatency ||
          countryName(left).localeCompare(countryName(right), "zh-CN")
        );
      })
      .map(([code, nodes]) => ({
        code,
        region: regions.find((region) => region.code === code),
        nodes:
          sortBy === "default"
            ? [...nodes]
            : [...nodes].sort((left, right) => {
                if (sortBy === "name") {
                  return left.name.localeCompare(right.name, "zh-CN");
                }
                const leftLatency =
                  left.probeError ? Number.MAX_SAFE_INTEGER : (left.latencyMs ?? Number.MAX_SAFE_INTEGER);
                const rightLatency =
                  right.probeError ? Number.MAX_SAFE_INTEGER : (right.latencyMs ?? Number.MAX_SAFE_INTEGER);
                return (
                  leftLatency - rightLatency ||
                  left.name.localeCompare(right.name, "zh-CN")
                );
              }),
      }));
  }, [filtered, regions, sortBy]);

  const allExpanded =
    grouped.length > 0 && grouped.every((group) => Boolean(expanded[group.code]));
  const toggleAllGroups = () => {
    if (!grouped.length) return;
    if (allExpanded) {
      setExpanded({});
      return;
    }
    const next: Record<string, boolean> = {};
    for (const group of grouped) next[group.code] = true;
    setExpanded(next);
  };

  return (
    <div className="page nodes-page">
      <PageHeader title="节点">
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
        <button className="button subtle" type="button" disabled={controlsDisabled || snapshot.nodes.filter(node => node.available).length < 2} onClick={() => setChainDialog({})}>
          <Link2 size={16} aria-hidden="true" />链式代理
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
            className="icon-button"
            type="button"
            onClick={onCancelScan}
            title="停止核验"
            aria-label="停止核验"
          >
            <X size={16} />
          </button>
        ) : (
          <button
            className="icon-button"
            type="button"
            onClick={onScan}
            disabled={controlsDisabled || !snapshot.nodes.some((node) => node.available)}
            title="核验全部节点"
            aria-label="核验全部节点"
          >
            <RefreshCw size={16} />
          </button>
        )}
      </PageHeader>

      <div className="node-book">
        <section className="node-toolbar">
          <div className="node-search">
            <NodeRegionFilter nodes={snapshot.nodes} value={filter} onChange={chooseFilter} />
            <Search size={16} aria-hidden="true" />
            <input
              type="search"
              value={query}
              onChange={(event) => { setQuery(event.target.value); setPages({}); }}
              onKeyDown={(event) => clearSearchOnEscape(event, query, () => { setQuery(""); setPages({}); })}
              placeholder="搜索名称、IP 或服务器"
              aria-label="搜索节点"
            />
            <SearchClearButton
              value={query}
              label="清除搜索"
              onClear={() => { setQuery(""); setPages({}); }}
            />
          </div>
          <div className="node-toolbar-controls">
            <div className="node-status-control">
              <Select
                ariaLabel="节点状态"
                value={statusFilter}
                onChange={(value) => {
                  setStatusFilter(value as NodeStatusFilter);
                  setPages({});
                }}
                options={[
                  { value: "all", label: "全部状态" },
                  { value: "healthy", label: "可用" },
                  { value: "failed", label: "核验失败" },
                  { value: "unscanned", label: "待核验" },
                  { value: "pinned", label: "已固定" },
                  { value: "chain", label: "链式代理" },
                ]}
              />
            </div>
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
                  { value: "name", label: "按名称" },
                  { value: "default", label: "默认顺序" },
                ]}
              />
            </div>
            {grouped.length > 0 && (
              <button
                type="button"
                className="button subtle small"
                onClick={toggleAllGroups}
              >
                {allExpanded ? <ChevronsDownUp size={14} aria-hidden="true" /> : <ChevronsUpDown size={14} aria-hidden="true" />}
                {allExpanded ? "全部折叠" : "全部展开"}
              </button>
            )}
            <span className="node-filter-count">
              {filter === "all" && statusFilter === "all" && !query.trim()
                ? `${snapshot.nodes.length} 个节点`
                : `${filtered.length} / ${snapshot.nodes.length} 个节点`}
            </span>
          </div>
        </section>

        {scanning && (
          <div className={cx("scan-strip", backgroundScan && "background-maintenance")} role="status">
            {backgroundScan ? <RefreshCw size={16} /> : <Spinner size={16} />}
            <div>
              <strong>{backgroundScan ? "正在后台更新线路资料" : snapshot.scan.current || snapshot.scan.message}</strong>
              <span>{backgroundScan ? "已核验线路可继续使用，操作时会自动暂停维护。" : "正在使用节点自身线路验证真实出口"}</span>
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

        {!scanning && maintenanceMessage(snapshot) && <div className="maintenance-note" role="status"><RefreshCw size={14} aria-hidden="true" /><span>{maintenanceMessage(snapshot)}</span></div>}

        <div className="node-book-scroll">
        {snapshot.nodes.length === 0 ? (
          <button
            className="node-book-empty"
            type="button"
            onClick={onNavigateSubscriptions}
          >
            <Server size={26} />
            <strong>还没有线路</strong>
            <span>导入订阅，或者手动添加第一个节点。</span>
            <em className="node-empty-cta" aria-hidden="true">
              导入订阅
              <ChevronRight size={13} aria-hidden="true" />
            </em>
          </button>
        ) : grouped.length === 0 ? (
          <div className="node-book-empty">
            <Search size={24} />
            <strong>没有匹配的节点</strong>
            <span>换个关键词、地区或状态试试。</span>
            <div className="node-empty-actions">
              {query && <button className="button subtle" onClick={() => { setQuery(""); setPages({}); }}>清空关键词</button>}
              {filter !== "all" && <button className="button subtle" onClick={() => chooseFilter("all")}>查看全部地区</button>}
              {statusFilter !== "all" && <button className="button subtle" onClick={() => { setStatusFilter("all"); setPages({}); }}>查看全部状态</button>}
            </div>
          </div>
        ) : (
          grouped.map((group) => {
            const open = Boolean(expanded[group.code]);
            const pageCount = Math.max(1, Math.ceil(group.nodes.length / 100));
            const nodePage = Math.min(pages[group.code] || 0, pageCount - 1);
            const changePage = (page: number) => {
              setPages(current => ({ ...current, [group.code]: page }));
              document.getElementById(`node-group-${group.code}`)?.closest("section")?.scrollIntoView({ block: "start" });
            };
            const label = group.code === "unscanned" ? "等待识别" : countryName(group.code);
            const verifyingRegion =
              scanning &&
              group.nodes.some((node) => node.name === snapshot.scan.current);
            return (
              <section
                className={cx("node-region", open && "expanded")}
                key={group.code}
              >
                <header className="region-row-head">
                  <button type="button" className="region-group-toggle"
                    aria-expanded={open} aria-controls={`node-group-${group.code}`}
                    aria-label={`${open ? "折叠" : "展开"}${label}节点`}
                    onClick={() => setExpanded((current) => ({ ...current, [group.code]: !open }))}>
                    <ChevronRight className="region-group-chevron" size={16} aria-hidden="true" />
                    <span className="region-sequence">{countryMark(group.code)}</span>
                    <span className="region-row-title"><strong>{label}<span>{group.nodes.length} 条</span></strong>
                      {group.code === "unscanned" ? (
                        <small>核验后归入真实地区</small>
                      ) : group.region?.pinnedNodeName && (
                        <small className={cx("pinned-region-node", group.region.pinnedNodeUnavailable && "unavailable")}>
                          <Pin size={11} />
                          {group.region.pinnedNodeUnavailable
                            ? `${group.region.pinnedNodeName}（不可用）`
                            : group.region.pinnedNodeName}
                        </small>
                      )}
                    </span>
                  </button>
                  <div className="region-actions">
                    {group.code !== "unscanned" && group.region?.pinnedNodeUnavailable && (
                      <button
                        type="button"
                        className="button subtle tiny"
                        disabled={controlsDisabled}
                        onClick={() => onSetRegionPin(group.code, null)}
                        title={`取消 ${label} 的固定线路，恢复自动选择`}
                      >
                        {busy === `pin:${group.code}:auto` ? <Spinner size={12} /> : null}
                        恢复自动
                      </button>
                    )}
                    {group.code !== "unscanned" && group.region?.bestLatencyMs != null && (
                      <span className={cx("region-latency-badge", latencyTone(group.region.bestLatencyMs))}>
                        {latencyLabel(group.region.bestLatencyMs)}
                      </span>
                    )}
                    <button
                      type="button"
                      className="icon-button small region-icon-button"
                      disabled={controlsDisabled || scanning || !group.nodes.some((node) => node.available)}
                      onClick={() =>
                        void onTestNodeDelays(
                          group.nodes.filter((node) => node.available).map((node) => node.id),
                        )
                      }
                      title={`快速测速 ${label} 地区节点`}
                      aria-label={`测速 ${label} 地区节点`}
                    >
                      <Gauge size={14} />
                    </button>
                    <button
                      type="button"
                      className="icon-button small region-icon-button"
                      disabled={controlsDisabled || !group.nodes.some((node) => node.available)}
                      onClick={() =>
                        onVerifyNodes(group.nodes.filter((node) => node.available).map((node) => node.id))
                      }
                      title={group.code === "unscanned" ? "重新检测等待识别的节点" : `核验 ${label} 地区全部节点`}
                      aria-label={group.code === "unscanned" ? "重新检测等待识别的节点" : `核验 ${label} 地区全部节点`}
                    >
                      {verifyingRegion ? (
                        <Spinner size={14} />
                      ) : (
                        <RefreshCw size={14} />
                      )}
                    </button>
                  </div>
                </header>

                {open && <div className="node-rows" id={`node-group-${group.code}`}>
                  <div className="node-rows-list">
                    {group.nodes.slice(nodePage * 100, (nodePage + 1) * 100).map((node) => (
                      <NodeRow
                        key={node.id}
                        node={node}
                        regionCode={group.code}
                        busy={busy}
                        disabled={controlsDisabled}
                        verifying={
                          scanning && snapshot.scan.current === node.name
                        }
                        onEdit={() => setEditor(node.id)}
                        onChain={() => setChainDialog({ node })}
                        onSetRegionPin={onSetRegionPin}
                        onUseNodeExit={onUseNodeExit}
                        onVerifyNodes={onVerifyNodes}
                      />
                    ))}
                  </div>
                  {pageCount > 1 && <nav className="list-pagination" aria-label={`${label}节点分页`}>
                    <span>第 {nodePage + 1} / {pageCount} 页 · 每页最多 100 条</span>
                    <button className="button subtle tiny" disabled={nodePage === 0} onClick={() => changePage(nodePage - 1)}>上一页</button>
                    <button className="button subtle tiny" disabled={nodePage + 1 === pageCount} onClick={() => changePage(nodePage + 1)}>下一页</button>
                  </nav>}
                </div>}
              </section>
            );
          })
        )}
        </div>
      </div>
      {editor && <Suspense fallback={<span role="status">正在打开节点编辑器…</span>}>
        <NodeEditor nodeId={editor} busy={busy === "manual"} onClose={() => setEditor(null)} onSave={async (value, onError) => {
          const ok = await onSaveNodeConfig(editor, value, onError);
          if (ok) setEditor(null);
          return ok;
        }} />
      </Suspense>}
      {chainDialog && <Suspense fallback={<span role="status">正在打开链式代理…</span>}>
        <ProxyChainDialog snapshot={snapshot} busy={busy} initialNode={chainDialog.node} onClose={() => setChainDialog(null)} onSave={onSaveChain} onUse={onUseChain} onVerify={onVerifyNodes} />
      </Suspense>}
    </div>
  );
}

function NodeRow({
  node,
  regionCode,
  busy,
  disabled,
  verifying,
  onEdit,
  onChain,
  onSetRegionPin,
  onUseNodeExit,
  onVerifyNodes,
}: {
  node: NodeView;
  regionCode: string;
  busy: string | null;
  disabled: boolean;
  verifying: boolean;
  onEdit: () => void;
  onChain: () => void;
  onSetRegionPin: (region: string, nodeId: string | null) => void;
  onUseNodeExit: (nodeId: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onVerifyNodes: (nodeIds: string[]) => void;
}) {
  const exitIp = node.geo?.ip?.trim();
  const pinRegion = node.pinnedRegion || regionCode;
  const pinningRegion =
    busy === `pin:${pinRegion}:${node.regionPinned ? "auto" : node.id}`;
  const networkMeta = node.geo?.asn
    ? `AS${node.geo.asn}${node.geo.organization ? ` · ${node.geo.organization}` : ""}`
    : `${node.server}:${node.port}`;

  return (
    <div className={cx("node-row", node.regionPinned && "region-pinned", node.selected && "is-selected", !node.available && "source-paused")}>
      <span className="node-line" />
      <div className="node-identity">
        <div className="node-name-row">
          <strong title={node.name}>{node.name}</strong>
          {node.selected && <em className="node-status-tag current">当前出口</em>}
          {node.regionPinned && !node.selected && <em className="node-status-tag pinned">已固定</em>}
        </div>
        <div className="node-meta-line">
          <span>
            {protocolLabel(node.protocol)} · {node.subscriptionName || "手动节点"}
            {!node.available && <em>来源已停用</em>}
          </span>
          {node.dialerProxy && (
            <span className="node-chain-summary" title={`经 ${node.dialerProxy} → ${node.name}`}>
              <Link2 size={12} aria-hidden="true" />
              经 {node.dialerProxy}
            </span>
          )}
        </div>
      </div>

      <div className="node-place">
        <div className="node-place-top">
          <strong title={node.geo ? locationLine(node) : undefined}>
            {node.geo ? `${locationLine(node)}${node.probeError ? " · 历史结果" : ""}` : node.probeError ? "核验失败" : "等待检测"}
          </strong>
          <span className="node-asn" title={node.geo?.organization || `${node.server}:${node.port}`}>
            {networkMeta}
          </span>
        </div>
        <div className="node-place-sub">
          <span
            className="node-exit-ip"
            title={
              exitIp && node.geo
                ? `最近成功核验的出口 IP：${exitIp}；核验于 ${formatRelative(node.geo.checkedAt)}。点击核验可更新。`
                : "通过此节点核验出口后显示 IP"
            }
          >
            {exitIp
              ? node.probeError || verifying
                ? `上次出口 IP：${exitIp}`
                : exitIp
              : verifying
                ? "核验中…"
                : node.probeError
                  ? "未获取 IP"
                  : "待核验"}
          </span>
          {node.geo && node.probeError && (
            <span className="node-history-time">上次成功：{formatRelative(node.geo.checkedAt)}</span>
          )}
          {(!node.geo || node.probeError) && (
            <span className={cx("node-probe-note", node.probeError && "node-probe-error")} title={node.probeError || undefined}>
              {node.probeError || "尚未核验真实归属地"}
            </span>
          )}
        </div>
      </div>

      <div className={cx("node-delay", latencyTone(node.probeError ? null : node.latencyMs))}>
        <strong>{node.probeError ? "核验失败" : latencyLabel(node.latencyMs)}</strong>
        <span>{node.probeError ? "最近尝试：" : ""}{formatRelative(node.checkedAt)}</span>
      </div>

      <div className="node-mode">
        {node.available && node.geo && !node.probeError && (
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
        <button
          type="button"
          className={cx("node-icon-action", Boolean(node.dialerProxy) && "active")}
          disabled={disabled || !node.available}
          onClick={onChain}
          title={node.manual && node.dialerProxy ? "编辑链式代理" : "创建链式代理"}
          aria-label={`${node.manual && node.dialerProxy ? "编辑链路" : "创建链路"} ${node.name}`}
        >
          <Link2 size={14} aria-hidden="true" />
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
        {(regionCode !== "unscanned" || node.regionPinned) && (
          <button
            type="button"
            className={cx("node-icon-action", node.regionPinned && "active")}
            disabled={disabled || ((!node.available || Boolean(node.probeError)) && !node.regionPinned)}
            onClick={() =>
              onSetRegionPin(pinRegion, node.regionPinned ? null : node.id)
            }
            title={
              node.regionPinned
                ? `${pinRegion} 地区已固定到这条线路，点击恢复自动`
                : `将 ${regionCode} 地区的自动选择锁定到这条线路`
            }
            aria-label={
              node.regionPinned
                ? `取消 ${pinRegion} 地区固定线路`
                : `将 ${node.name} 固定为 ${regionCode} 地区线路`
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
    </div>
  );
}
