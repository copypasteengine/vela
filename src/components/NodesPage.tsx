import { interactionState, maintenanceMessage } from "../experience";
import { usePageState } from "../usePageState";
import PageHeader from "./PageHeader";
import { lazy, Suspense, useMemo, useState } from "react";
import { ChevronRight, Link2, Pencil, Pin, RefreshCw, Search, Server, X } from "lucide-react";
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
import { Spinner } from "./ui";
import type { SaveProxyChain } from "./ProxyChainDialog";

const NodeEditor = lazy(() => import("./NodeEditor"));
const ProxyChainDialog = lazy(() => import("./ProxyChainDialog"));

export default function NodesPage({
  snapshot,
  busy,
  onSetRegionPin,
  onScan,
  onVerifyNodes,
  onCancelScan,
  onNavigateSubscriptions,
  onSaveNodeConfig,
  onSaveChain,
  onUseChain,
}: {
  snapshot: Snapshot;
  busy: string | null;
  onSetRegionPin: (region: string, nodeId: string | null) => void;
  onScan: () => void;
  onVerifyNodes: (nodeIds: string[]) => void;
  onCancelScan: () => void;
  onNavigateSubscriptions: () => void;
  onSaveNodeConfig: (id: string | null, value: NodeConfig, onError?: ActionErrorHandler) => Promise<boolean>;
  onSaveChain: SaveProxyChain;
  onUseChain: (nodeId: string, onError?: ActionErrorHandler) => Promise<boolean>;
}) {
  const [query, setQuery] = usePageState("nodes.query", "");
  const [filter, setFilter] = usePageState<string>("nodes.filter", "all");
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
  const { routingBusy: controlsDisabled, backgroundScan } = interactionState(snapshot, busy);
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
      if (!normalized) return true;
      return [
        node.name,
        node.server,
        node.geo?.city,
        node.geo?.country,
        node.geo?.countryCode,
        node.geo ? countryName(node.geo.countryCode) : null,
      ]
        .filter(Boolean)
        .some((value) => String(value).toLowerCase().includes(normalized));
    });
  }, [filter, query, snapshot.nodes]);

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
        nodes: nodes.sort(
          (left, right) =>
            (left.latencyMs ?? Number.MAX_SAFE_INTEGER) -
              (right.latencyMs ?? Number.MAX_SAFE_INTEGER) ||
            left.name.localeCompare(right.name, "zh-CN"),
        ),
      }));
  }, [filtered, regions]);

  return (
    <div className="page nodes-page">
      <PageHeader
        title="节点"
        description="管理线路、核验真实归属地与固定地区节点。"
      >
        <button className="button subtle" type="button" disabled={controlsDisabled || snapshot.nodes.filter(node => node.available).length < 2} onClick={() => setChainDialog({})}>
          <Link2 size={16} aria-hidden="true" />链式代理
        </button>
        {scanning ? (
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

      <section className="node-toolbar">
        <label className="node-search">
          <Search size={16} />
          <input
            value={query}
            onChange={(event) => { setQuery(event.target.value); setPages({}); }}
            placeholder="搜索名称、城市或服务器"
            aria-label="搜索节点"
          />
          {query && (
            <button
              type="button"
              onClick={() => { setQuery(""); setPages({}); }}
              aria-label="清除搜索"
            >
              <X size={14} />
            </button>
          )}
        </label>
        <span className="node-filter-count">
          {filtered.length} / {snapshot.nodes.length} 个节点
        </span>
        <div
          className="filter-chips node-filters"
          role="group"
          aria-label="按地区筛选"
        >
          <button
            type="button"
            aria-pressed={filter === "all"}
            className={cx("filter-chip", filter === "all" && "active")}
            onClick={() => chooseFilter("all")}
          >
            全部<span>{snapshot.nodes.length}</span>
          </button>
          {regions.map((region) => (
            <button
              type="button"
              key={region.code}
              aria-pressed={filter === region.code}
              className={cx("filter-chip", filter === region.code && "active")}
              onClick={() => chooseFilter(region.code)}
            >
              {countryName(region.code)}
              <span>{region.nodeCount}</span>
            </button>
          ))}
          {snapshot.nodes.some((node) => !node.geo) && (
            <button
              type="button"
              aria-pressed={filter === "unscanned"}
              className={cx("filter-chip", filter === "unscanned" && "active")}
              onClick={() => chooseFilter("unscanned")}
            >
              未识别
              <span>{snapshot.nodes.filter((node) => !node.geo).length}</span>
            </button>
          )}
        </div>
      </section>

      <div className="node-book">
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
            <span>换个关键词或地区试试。</span>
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
                      {group.code === "unscanned" ? <small>核验后归入真实地区</small> : group.region?.pinnedNodeName && <small className="pinned-region-node"><Pin size={11} />{group.region.pinnedNodeName}</small>}
                    </span>
                  </button>
                  <div className="region-actions">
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
                  <div className="node-column-head" aria-hidden="true"><span>节点 / 来源</span><span>真实归属地</span><span className="node-network-column">网络</span><span>延迟 / 核验</span><span>操作</span></div>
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
                      onVerifyNodes={onVerifyNodes}
                    />
                  ))}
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
  onVerifyNodes: (nodeIds: string[]) => void;
}) {
  const pinningRegion =
    busy === `pin:${regionCode}:${node.regionPinned ? "auto" : node.id}`;

  return (
    <div className={cx("node-row", node.regionPinned && "region-pinned", !node.available && "source-paused")}>
      <span className="node-line" />
      <div className="node-identity">
        <strong title={node.name}>{node.name}</strong>
        <span>
          {protocolLabel(node.protocol)} · {node.subscriptionName || "手动节点"}
          {!node.available && <em>来源已停用</em>}
        </span>
        {node.dialerProxy && <span className="node-chain-summary" title={`经 ${node.dialerProxy} → ${node.name}`}><Link2 size={12} aria-hidden="true" />经 {node.dialerProxy}</span>}
      </div>
      <div className="node-place">
        <strong title={node.geo ? locationLine(node) : undefined}>
          {node.geo ? `${locationLine(node)}${node.probeError ? " · 历史结果" : ""}` : node.probeError ? "核验失败" : "等待检测"}
        </strong>
        {(!node.geo || node.probeError) && <span title={node.probeError || undefined}>
          {node.probeError || "尚未核验真实归属地"}
        </span>}
        {node.geo && node.probeError && <span>上次成功：{formatRelative(node.geo.checkedAt)}</span>}
      </div>
      <div className="node-network">
        <span>{node.geo?.asn ? `AS${node.geo.asn}` : "—"}</span>
        <small>{node.geo?.organization || `${node.server}:${node.port}`}</small>
      </div>
      <div className={cx("node-delay", latencyTone(node.probeError ? null : node.latencyMs))}>
        <strong>{node.probeError ? "核验失败" : latencyLabel(node.latencyMs)}</strong>
        <span>{node.probeError ? "最近尝试：" : ""}{formatRelative(node.checkedAt)}</span>
      </div>
      <div className="node-mode">
        <button type="button" className={cx("node-icon-action", Boolean(node.dialerProxy) && "active")} disabled={disabled || !node.available} onClick={onChain}
          title={node.manual && node.dialerProxy ? "编辑链式代理" : "创建链式代理"} aria-label={`${node.manual && node.dialerProxy ? "编辑链路" : "创建链路"} ${node.name}`}>
          <Link2 size={14} aria-hidden="true" />
        </button>
        {node.manual && <button type="button" className="node-icon-action" disabled={disabled} onClick={onEdit} title="编辑完整参数" aria-label={`编辑 ${node.name}`}>
          <Pencil size={13} />
        </button>}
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
              onSetRegionPin(node.pinnedRegion || regionCode, node.regionPinned ? null : node.id)
            }
            title={
              node.regionPinned
                ? `${node.pinnedRegion || regionCode} 地区已固定到这条线路，点击恢复自动`
                : `将 ${regionCode} 地区的自动选择锁定到这条线路`
            }
            aria-label={
              node.regionPinned
                ? `取消 ${node.pinnedRegion || regionCode} 地区固定线路`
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
