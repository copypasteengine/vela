import { useMemo, useState } from "react";
import {
  Check,
  Gauge,
  Pin,
  RefreshCw,
  Search,
  Server,
  X,
} from "lucide-react";
import type { NodeView, Snapshot } from "../types";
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

export default function NodesPage({
  snapshot,
  busy,
  onSelectRegion,
  onSetRegionPin,
  onScan,
  onVerifyNodes,
  onCancelScan,
  onNavigateSubscriptions,
}: {
  snapshot: Snapshot;
  busy: string | null;
  onSelectRegion: (code: string) => void;
  onSetRegionPin: (region: string, nodeId: string | null) => void;
  onScan: () => void;
  onVerifyNodes: (nodeIds: string[]) => void;
  onCancelScan: () => void;
  onNavigateSubscriptions: () => void;
}) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<string>("all");
  const scanning = snapshot.scan.running;
  const regions = useMemo(
    () =>
      [...snapshot.regions].sort(
        (left, right) =>
          (left.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) -
            (right.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) ||
          countryName(left.code).localeCompare(countryName(right.code), "zh-CN"),
      ),
    [snapshot.regions],
  );

  const filtered = useMemo(() => {
    const normalized = query.trim().toLowerCase();
    return snapshot.nodes.filter((node) => {
      if (filter === "unscanned" && node.geo) return false;
      if (filter !== "all" && filter !== "unscanned" && node.geo?.countryCode !== filter) {
        return false;
      }
      if (!normalized) return true;
      return [node.name, node.server, node.geo?.ip, node.geo?.city, node.geo?.country]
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
        const rightLatency = rightGroup?.bestLatencyMs ?? Number.MAX_SAFE_INTEGER;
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
      <header className="page-heading">
        <div>
          <span className="tiny-index">02 / 线路库</span>
          <h1>节点</h1>
        </div>
        <div className="page-actions">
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
              disabled={snapshot.nodes.length === 0}
              title="核验全部节点"
              aria-label="核验全部节点"
            >
              <RefreshCw size={16} />
            </button>
          )}
        </div>
      </header>

      {scanning && (
        <div className="scan-strip">
          <Spinner size={16} />
          <div>
            <strong>{snapshot.scan.current || snapshot.scan.message}</strong>
            <span>正在使用节点自身线路验证真实出口</span>
          </div>
          <div className="scan-count">{snapshot.scan.done}/{snapshot.scan.total}</div>
          <div className="scan-progress">
            <span
              style={{
                width: `${snapshot.scan.total ? (snapshot.scan.done / snapshot.scan.total) * 100 : 0}%`,
              }}
            />
          </div>
        </div>
      )}

      <section className="node-toolbar">
        <label className="node-search">
          <Search size={16} />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="搜索名称、城市、IP 或服务器"
            aria-label="搜索节点"
          />
          {query && (
            <button type="button" onClick={() => setQuery("")} aria-label="清除搜索">
              <X size={14} />
            </button>
          )}
        </label>
        <div className="node-filters" aria-label="按地区筛选">
          <button
            type="button"
            className={cx("filter-pill", filter === "all" && "active")}
            onClick={() => setFilter("all")}
          >
            全部 <span>{snapshot.nodes.length}</span>
          </button>
          {regions.map((region) => (
            <button
              type="button"
              key={region.code}
              className={cx("filter-pill", filter === region.code && "active")}
              onClick={() => setFilter(region.code)}
            >
              <span>{countryMark(region.code)}</span>
              {countryName(region.code)}
              <em>{region.nodeCount}</em>
            </button>
          ))}
          {snapshot.nodes.some((node) => !node.geo) && (
            <button
              type="button"
              className={cx("filter-pill", filter === "unscanned" && "active")}
              onClick={() => setFilter("unscanned")}
            >
              未识别 <span>{snapshot.nodes.filter((node) => !node.geo).length}</span>
            </button>
          )}
        </div>
      </section>

      <div className="node-book">
        {snapshot.nodes.length === 0 ? (
          <button className="node-book-empty" type="button" onClick={onNavigateSubscriptions}>
            <Server size={26} />
            <strong>还没有线路</strong>
            <span>导入订阅，或者手动添加第一个节点。</span>
          </button>
        ) : grouped.length === 0 ? (
          <div className="node-book-empty">
            <Search size={24} />
            <strong>没有匹配的节点</strong>
            <span>换个关键词或地区试试。</span>
          </div>
        ) : (
          grouped.map((group) => {
            const selected = Boolean(group.region?.selected);
            const selectingRegion = busy === `region:${group.code}`;
            const verifyingRegion =
              scanning && group.nodes.some((node) => node.name === snapshot.scan.current);
            return (
              <section className={cx("node-region", selected && "active-region")} key={group.code}>
                <header className="region-row-head">
                  <span className="region-sequence">
                    {countryMark(group.code)}
                  </span>
                  <div className="region-row-title">
                    <h2>
                      {group.code === "unscanned" ? "等待识别" : countryName(group.code)}
                      <span>{group.nodes.length} 条</span>
                    </h2>
                    <small>
                      {group.code === "unscanned"
                        ? "完成测速后会归入真实地区"
                        : group.region?.pinnedNodeName && (
                            <span className="pinned-region-node">
                              {group.region.pinnedNodeName}
                              <Pin size={10} fill="currentColor" />
                            </span>
                          )}
                    </small>
                  </div>
                  {group.code !== "unscanned" && (
                    <div className="region-actions">
                      <button
                        type="button"
                        className="icon-button small region-icon-button"
                        disabled={scanning}
                        onClick={() => onVerifyNodes(group.nodes.map((node) => node.id))}
                        title={`核验 ${countryName(group.code)} 地区全部节点`}
                        aria-label={`核验 ${countryName(group.code)} 地区全部节点`}
                      >
                        {verifyingRegion ? <Spinner size={14} /> : <RefreshCw size={14} />}
                      </button>
                      <button
                        type="button"
                        className={cx("region-select-button", selected && "active")}
                        disabled={selectingRegion || scanning}
                        title={selected ? "当前默认出口地区" : "设为默认出口地区"}
                        aria-label={
                          selected
                            ? "当前默认出口地区"
                            : `选择 ${countryName(group.code)} 为默认出口`
                        }
                        onClick={() => onSelectRegion(group.code)}
                      >
                        {selectingRegion ? (
                          <Spinner size={14} />
                        ) : selected ? (
                          <Check size={14} />
                        ) : (
                          <Gauge size={14} />
                        )}
                      </button>
                    </div>
                  )}
                </header>

                <div className="node-rows">
                  {group.nodes.map((node) => (
                    <NodeRow
                      key={node.id}
                      node={node}
                      regionCode={group.code}
                      busy={busy}
                      scanning={scanning}
                      verifying={scanning && snapshot.scan.current === node.name}
                      onSetRegionPin={onSetRegionPin}
                      onVerifyNodes={onVerifyNodes}
                    />
                  ))}
                </div>
              </section>
            );
          })
        )}
      </div>
    </div>
  );
}

function NodeRow({
  node,
  regionCode,
  busy,
  scanning,
  verifying,
  onSetRegionPin,
  onVerifyNodes,
}: {
  node: NodeView;
  regionCode: string;
  busy: string | null;
  scanning: boolean;
  verifying: boolean;
  onSetRegionPin: (region: string, nodeId: string | null) => void;
  onVerifyNodes: (nodeIds: string[]) => void;
}) {
  const pinningRegion = busy === `pin:${regionCode}:${node.id || "auto"}`;

  return (
    <div className={cx("node-row", node.regionPinned && "region-pinned")}>
      <span className="node-line" />
      <div className="node-identity">
        <strong>{node.name}</strong>
        <span>
          {protocolLabel(node.protocol)} · {node.subscriptionName || "手动节点"}
          {node.manual && <em>手动</em>}
        </span>
      </div>
      <div className="node-place">
        <strong>{node.geo ? locationLine(node) : "等待检测"}</strong>
        <span>{node.geo?.ip || node.probeError || "尚未验证真实出口"}</span>
      </div>
      <div className="node-network">
        <span>{node.geo?.asn ? `AS${node.geo.asn}` : "—"}</span>
        <small>{node.geo?.organization || `${node.server}:${node.port}`}</small>
      </div>
      <div className={cx("node-delay", latencyTone(node.latencyMs))}>
        <strong>{latencyLabel(node.latencyMs)}</strong>
        <span>{formatRelative(node.checkedAt)}</span>
      </div>
      <div className="node-mode">
        <button
          type="button"
          className="node-icon-action"
          disabled={scanning}
          onClick={() => onVerifyNodes([node.id])}
          title="核验此节点"
          aria-label={`核验节点 ${node.name}`}
        >
          {verifying ? <Spinner size={13} /> : <RefreshCw size={13} />}
        </button>
        {regionCode !== "unscanned" && (
          <button
            type="button"
            className={cx("node-icon-action", node.regionPinned && "active")}
            disabled={pinningRegion || scanning}
            onClick={() => onSetRegionPin(regionCode, node.regionPinned ? null : node.id)}
            title={
              node.regionPinned
                ? `${regionCode} 地区已固定到这条线路，点击恢复自动`
                : `将 ${regionCode} 地区的自动选择锁定到这条线路`
            }
            aria-label={
              node.regionPinned
                ? `取消 ${regionCode} 地区固定线路`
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
