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
  onSelect,
  onSelectRegion,
  onScan,
  onCancelScan,
  onNavigateSubscriptions,
}: {
  snapshot: Snapshot;
  busy: string | null;
  onSelect: (nodeId: string) => void;
  onSelectRegion: (code: string) => void;
  onScan: () => void;
  onCancelScan: () => void;
  onNavigateSubscriptions: () => void;
}) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<string>("all");
  const scanning = snapshot.scan.running;
  const connected = snapshot.connection.connected;
  const activeCode =
    snapshot.selectedRegion ||
    snapshot.nodes.find((node) => node.selected)?.geo?.countryCode ||
    "";

  const regions = useMemo(
    () =>
      [...snapshot.regions].sort(
        (left, right) =>
          Number(right.code === activeCode) - Number(left.code === activeCode) ||
          (left.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) -
            (right.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) ||
          countryName(left.code).localeCompare(countryName(right.code), "zh-CN"),
      ),
    [activeCode, snapshot.regions],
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
        const leftSelected =
          Boolean(leftGroup?.selected) ||
          Boolean(groups.get(left)?.some((node) => node.selected));
        const rightSelected =
          Boolean(rightGroup?.selected) ||
          Boolean(groups.get(right)?.some((node) => node.selected));
        if (leftSelected !== rightSelected) return leftSelected ? -1 : 1;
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
        nodes: nodes.sort((left, right) => {
          if (left.selected !== right.selected) return left.selected ? -1 : 1;
          return (
            (left.latencyMs ?? Number.MAX_SAFE_INTEGER) -
            (right.latencyMs ?? Number.MAX_SAFE_INTEGER)
          );
        }),
      }));
  }, [filtered, regions]);

  return (
    <div className="page nodes-page">
      <header className="page-heading">
        <div>
          <span className="tiny-index">02 / 线路库</span>
          <h1>节点</h1>
          <p>按真实归属地归档。选地区就是自动组，固定节点才是锁定单条线路。</p>
        </div>
        <div className="page-actions">
          {scanning ? (
            <button className="button ghost" type="button" onClick={onCancelScan}>
              <X size={16} /> 停止测速
            </button>
          ) : (
            <button
              className="button ghost"
              type="button"
              onClick={onScan}
              disabled={snapshot.nodes.length === 0}
            >
              <RefreshCw size={16} /> 核验全部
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
                        : `最快 ${latencyLabel(group.region?.bestLatencyMs)} · ${group.region?.fastestNodeName || "等待测速"}`}
                    </small>
                  </div>
                  {group.code !== "unscanned" && (
                    <button
                      type="button"
                      className={cx("region-auto", selected && "active")}
                      disabled={selectingRegion || scanning}
                      title={scanning ? "测速结束后可切换地区" : "按地区自动选择最快节点"}
                      onClick={() => onSelectRegion(group.code)}
                    >
                      {selectingRegion ? (
                        <Spinner size={14} />
                      ) : selected ? (
                        <Check size={15} />
                      ) : (
                        <Gauge size={14} />
                      )}
                      {selected ? (connected ? "地区自动中" : "已选地区") : "用这个地区"}
                    </button>
                  )}
                </header>

                <div className="node-rows">
                  {group.nodes.map((node) => (
                    <NodeRow
                      key={node.id}
                      node={node}
                      fastestNodeId={group.region?.fastestNodeId}
                      busy={busy}
                      scanning={scanning}
                      connected={connected}
                      onSelect={onSelect}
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
  fastestNodeId,
  busy,
  scanning,
  connected,
  onSelect,
}: {
  node: NodeView;
  fastestNodeId?: string | null;
  busy: string | null;
  scanning: boolean;
  connected: boolean;
  onSelect: (nodeId: string) => void;
}) {
  const selecting = busy === `select:${node.id}`;
  const canSelect = Boolean(node.geo);
  const isFastest = node.id === fastestNodeId;

  return (
    <div className={cx("node-row", node.selected && "fixed")}>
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
        {node.selected ? (
          <span className="fixed-tag"><Pin size={12} /> {connected ? "固定中" : "已固定"}</span>
        ) : (
          <button
            type="button"
            className="fix-node"
            disabled={!canSelect || selecting || scanning}
            onClick={() => onSelect(node.id)}
            title={
              scanning
                ? "测速结束后可固定节点"
                : !canSelect
                  ? "检测出真实归属地后才能固定"
                  : "把默认出口固定到这个节点"
            }
          >
            {selecting ? <Spinner size={14} /> : <Pin size={14} />}
            固定节点
          </button>
        )}
        {isFastest && !node.selected && <span className="fastest-mark">最快</span>}
      </div>
    </div>
  );
}
