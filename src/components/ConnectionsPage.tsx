import { api } from "../api";
import { usePageState, usePageScroll } from "../usePageState";
import { useEffect, useMemo, useState } from "react";
import PageHeader from "./PageHeader";
import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  CircleSlash2,
  RadioTower,
  Search,
  ShieldCheck,
  Waypoints,
} from "lucide-react";
import type { KernelLive } from "../useKernelLive";
import type {
  ConnectionExitKind,
  LiveConnectionView,
  Snapshot,
} from "../types";
import { countryMark, countryName, cx, formatRelative } from "../utils";

type ConnectionFilter = "all" | "proxy" | "direct";

const MAX_RENDERED = 200;

const ruleLabels: Record<string, string> = {
  Match: "默认规则",
  Domain: "完整域名",
  DomainSuffix: "域名后缀",
  DomainKeyword: "域名关键词",
  DomainRegex: "域名正则",
  GeoIP: "IP 归属国",
  GeoIPCIDR: "归属国网段",
  IPCIDR: "IP 段",
  IPCIDR6: "IPv6 段",
  ProcessName: "进程名",
  ProcessPath: "进程路径",
  RuleSet: "规则集",
  Network: "网络类型",
  DSTPort: "目标端口",
  SrcIPCIDR: "来源 IP 段",
};

export default function ConnectionsPage({
  snapshot,
  live,
}: {
  snapshot: Snapshot;
  live: KernelLive;
}) {
  const data = live.connections;
  const connected = snapshot.connection.connected;
  const error =
    live.error ||
    (connected && data && !live.connectionsFresh
      ? "连接推送暂时中断，正在重连"
      : null);
  const [query, setQuery] = usePageState("connections.query", "");
  const [filter, setFilter] = usePageState<ConnectionFilter>("connections.filter", "all");
  const listScroll = usePageScroll("connections.list", connected);
  const [closing, setClosing] = useState<string | null>(null);
  const [closeError, setCloseError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const pageContext = JSON.stringify([query, filter, snapshot.connection.startedAt]);
  const [pagination, setPagination] = usePageState("connections.pagination", { context: pageContext, page: 0 });
  const page = pagination.context === pageContext ? pagination.page : 0;
  useEffect(() => {
    if (pagination.context !== pageContext) {
      setPagination({ context: pageContext, page: 0 });
      setExpanded(null);
    }
  }, [pageContext, pagination.context, setPagination]);

  const connections = useMemo(
    () =>
      [...(data?.connections || [])].sort((left, right) => {
        const leftStart = left.startedAt ? Date.parse(left.startedAt) : 0;
        const rightStart = right.startedAt ? Date.parse(right.startedAt) : 0;
        return rightStart - leftStart;
      }),
    [data?.connections],
  );
  const proxyCount = connections.filter(
    (item) => item.exitKind === "proxy",
  ).length;
  const directCount = connections.filter(
    (item) => item.exitKind === "direct",
  ).length;
  const normalizedQuery = query.trim().toLowerCase();
  const filtered = useMemo(
    () =>
      connections.filter((connection) => {
        if (filter === "proxy" && connection.exitKind !== "proxy") return false;
        if (filter === "direct" && connection.exitKind !== "direct")
          return false;
        if (!normalizedQuery) return true;
        return connectionSearchText(connection).includes(normalizedQuery);
      }),
    [connections, filter, normalizedQuery],
  );
  const pageCount = Math.max(1, Math.ceil(filtered.length / MAX_RENDERED));
  const currentPage = Math.min(page, pageCount - 1);
  const rendered = filtered.slice(currentPage * MAX_RENDERED, (currentPage + 1) * MAX_RENDERED);
  const changePage = (next: number) => { setPagination({ context: pageContext, page: next }); setExpanded(null); listScroll.ref.current?.scrollTo({ top: 0 }); };

  useEffect(() => {
    if (
      expanded &&
      data &&
      !data.connections.some((item) => item.id === expanded)
    ) {
      setExpanded(null);
    }
  }, [data, expanded]);

  return (
    <div className="page connections-page">
      <PageHeader title="连接" description="查看请求命中的规则与实际出口。">
        <div className="connection-live-state">
          <span
            className={cx(
              "connection-live-badge",
              connected && live.connectionsFresh && !error && "active",
              error && "error",
            )}
          >
            <i />
            {!connected
              ? "内核未连接"
              : error
                ? "推送中断"
                : !data
                  ? "等待内核推送"
                  : `${connections.length} 个活动连接`}
          </span>
          <small>{connected ? "内核实时推送" : "连接后查看实时出口"}</small>
        </div>
      </PageHeader>

      <div className="connection-toolbar">
        <label className="connection-search">
          <Search size={15} />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="搜索进程、域名、IP、节点或规则"
            aria-label="搜索活动连接"
          />
        </label>

        <div className="connection-filters" aria-label="连接类型">
          <FilterButton
            active={filter === "all"}
            label="全部"
            count={connections.length}
            onClick={() => setFilter("all")}
          />
          <FilterButton
            active={filter === "proxy"}
            label="代理"
            count={proxyCount}
            onClick={() => setFilter("proxy")}
          />
          <FilterButton
            active={filter === "direct"}
            label="直连"
            count={directCount}
            onClick={() => setFilter("direct")}
          />
        </div>

        <div className="connection-session">
          <span>会话流量</span>
          <strong>
            ↑ {formatBytes(data?.uploadTotal || 0)}
            <i>·</i>↓ {formatBytes(data?.downloadTotal || 0)}
          </strong>
        </div>
      </div>

      {error && connected && (
        <div className="connection-warning">
          内核连接推送暂时不可用，当前显示上次收到的结果：{error}
        </div>
      )}

      {closeError && <div className="connection-warning" role="alert">{closeError}</div>}
      {!connected ? (
        <div className="connection-empty">
          <CircleSlash2 size={26} />
          <strong>当前没有经过代理内核的连接</strong>
          <p>连接后，网页、应用和后台请求会按真实路由出现在这里。</p>
        </div>
      ) : (
        <>
          <div className="connection-register">
            <div className="connection-register-head" aria-hidden="true">
              <span>来源</span>
              <span>目标</span>
              <span>实际出口</span>
              <span>命中规则</span>
              <span>累计流量</span>
              <span />
            </div>

            {!data ? (
              <div className="connection-loading">
                <RadioTower size={22} />
                <strong>正在等待内核连接推送</strong>
                <span>不会向目标站点发送探测请求</span>
              </div>
            ) : rendered.length === 0 ? (
              <div className="connection-empty inline">
                <Waypoints size={24} />
                <strong>
                  {connections.length ? "没有匹配的连接" : "当前没有活动连接"}
                </strong>
                <p>
                  {connections.length
                    ? "换一个进程名、域名或 IP 搜索。"
                    : "打开网页或应用后，连接会自动出现。"}
                </p>
              </div>
            ) : (
              <div className="connection-list" {...listScroll}>
                {rendered.map((connection) => (
                  <ConnectionRow
                    key={connection.id}
                    connection={connection}
                    snapshot={snapshot}
                    expanded={expanded === connection.id}
                    closing={closing === connection.id}
                    onClose={async () => {
                      const session = snapshot.connection.startedAt;
                      if (!session || closing) return;
                      setClosing(connection.id); setCloseError(null);
                      try { await api.closeConnection(connection.id, session); setExpanded(null); }
                      catch (error) { setCloseError(String(error)); }
                      finally { setClosing(null); }
                    }}
                    onToggle={() =>
                      setExpanded((current) =>
                        current === connection.id ? null : connection.id,
                      )
                    }
                  />
                ))}
              </div>
            )}
          </div>

          {filtered.length > MAX_RENDERED && (
            <nav className="list-pagination" aria-label="连接分页">
              <span>共 {filtered.length} 条 · 第 {currentPage + 1} / {pageCount} 页</span>
              <button className="button subtle tiny" disabled={currentPage === 0} onClick={() => changePage(currentPage - 1)}><ChevronLeft size={14} />上一页</button>
              <button className="button subtle tiny" disabled={currentPage + 1 === pageCount} onClick={() => changePage(currentPage + 1)}>下一页<ChevronRight size={14} /></button>
            </nav>
          )}
        </>
      )}
    </div>
  );
}

function FilterButton({
  active,
  label,
  count,
  onClick,
}: {
  active: boolean;
  label: string;
  count: number;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className={cx("connection-filter", active && "active")}
      aria-pressed={active}
      onClick={onClick}
    >
      {label}
      <em>{count}</em>
    </button>
  );
}

function ConnectionRow({
  connection,
  snapshot,
  expanded,
  onToggle,
  closing,
  onClose,
}: {
  connection: LiveConnectionView;
  snapshot: Snapshot;
  expanded: boolean;
  onToggle: () => void;
  closing: boolean;
  onClose: () => void;
}) {
  const sourceName = connection.process || inboundLabel(connection.inbound);
  const exit = exitDescription(connection, snapshot.directExit);
  const rule = ruleLabels[connection.rule] || connection.rule || "未知规则";
  const target = targetText(connection);

  return (
    <div className={cx("connection-entry", expanded && "expanded")}>
      <button
        type="button"
        className="connection-row"
        onClick={onToggle}
        aria-expanded={expanded}
      >
        <span className="connection-process">
          <span className="process-mark">
            {sourceName === "未知来源"
              ? "?"
              : sourceName.slice(0, 1).toUpperCase()}
          </span>
          <span>
            <strong title={connection.processPath || sourceName}>
              {sourceName}
            </strong>
            <small>
              {connection.source || connection.network.toUpperCase()}
            </small>
          </span>
        </span>

        <span className="connection-destination">
          <strong title={target}>{target}</strong>
          <small>
            {connection.destinationIp && connection.destinationIp !== target
              ? `${connection.destinationIp}${connection.destinationPort ? `:${connection.destinationPort}` : ""}`
              : `${connection.network.toUpperCase()} · ${connection.source || "本机"}`}
          </small>
        </span>

        <span className={cx("connection-exit", exit.tone)}>
          <span className="exit-mark">{exit.mark}</span>
          <span>
            <strong title={exit.node}>{exit.node}</strong>
            <small title={exit.detail}>{exit.detail}</small>
          </span>
        </span>

        <span className="connection-rule">
          <strong>{rule}</strong>
          <small title={connection.rulePayload}>
            {connection.rulePayload || "未附加条件"}
          </small>
        </span>

        <span className="connection-traffic">
          <strong>↑ {formatBytes(connection.upload)}</strong>
          <small>↓ {formatBytes(connection.download)}</small>
        </span>

        <ChevronDown
          size={15}
          className={cx("connection-chevron", expanded && "open")}
        />
      </button>

      {expanded && (
        <div className="connection-detail">
          <div className="connection-chain">
            <span>内核代理链</span>
            <strong>
              {connection.chains.length
                ? connection.chains.join(" → ")
                : "未提供"}
            </strong>
          </div>
          <div className="connection-facts">
            <DetailFact label="来源" value={connection.source || "—"} />
            <DetailFact
              label="入站 / 网络"
              value={`${inboundLabel(connection.inbound)} / ${connection.network.toUpperCase()}`}
            />
            <DetailFact
              label="目标地址"
              value={destinationAddress(connection)}
            />
            <DetailFact
              label="建立时间"
              value={
                connection.startedAt
                  ? formatRelative(connection.startedAt)
                  : "—"
              }
            />
            <DetailFact
              label="节点核验"
              value={
                connection.exitKind === "proxy"
                  ? connection.lastVerifiedAt
                    ? formatRelative(connection.lastVerifiedAt)
                    : "尚未核验"
                  : exit.detail
              }
            />
            <DetailFact
              label="进程路径"
              value={connection.processPath || "—"}
            />
          </div>
          <div className="connection-detail-note">
            <button className="button subtle tiny" type="button" disabled={closing} onClick={onClose}>{closing ? "正在结束…" : "结束此连接"}</button>
            <span>应用可能自动重连，新请求将按当前路由建立。</span>
          </div>
          <div className="connection-detail-note">
            <ShieldCheck size={14} />
            代理节点取自此连接的内核链路；当前网络出口 IP 在概览核验。
          </div>
        </div>
      )}
    </div>
  );
}

function DetailFact({ label, value }: { label: string; value: string }) {
  return (
    <span className="connection-fact">
      <small>{label}</small>
      <strong title={value}>{value}</strong>
    </span>
  );
}

function exitDescription(
  connection: LiveConnectionView,
  directExit: Snapshot["directExit"],
) {
  if (connection.exitKind === "proxy") {
    return {
      mark: countryMark(connection.countryCode),
      node: connection.exitNode || "代理节点",
      detail: connection.countryCode
        ? countryName(connection.countryCode)
        : "该节点尚未核验归属地",
      tone: "proxy" as const,
    };
  }
  if (connection.exitKind === "direct") {
    return {
      mark: directExit ? countryMark(directExit.countryCode) : "DIR",
      node: "直连",
      detail: directExit
        ? `${countryName(directExit.countryCode)} · ${directExit.ip}`
        : "不经过代理节点",
      tone: "direct" as const,
    };
  }
  if (connection.exitKind === "reject") {
    return {
      mark: "REJ",
      node: "拒绝",
      detail: "内核阻断",
      tone: "reject" as const,
    };
  }
  return {
    mark: "?",
    node: connection.exitNode || "未知出口",
    detail: connection.chains.join(" → ") || "内核未返回代理链",
    tone: "unknown" as ConnectionExitKind,
  };
}

function targetText(connection: LiveConnectionView) {
  const host = connection.host || connection.destinationIp;
  if (!host) return "未知目标";
  if (
    connection.destinationPort &&
    !host.includes(":") &&
    !host.endsWith(`:${connection.destinationPort}`)
  ) {
    return `${host}:${connection.destinationPort}`;
  }
  return host;
}

function destinationAddress(connection: LiveConnectionView) {
  if (connection.destinationIp) {
    return `${connection.destinationIp}${
      connection.destinationPort ? `:${connection.destinationPort}` : ""
    }`;
  }
  return targetText(connection);
}

function connectionSearchText(connection: LiveConnectionView) {
  return [
    connection.host,
    connection.inbound,
    connection.source,
    connection.network,
    connection.destinationIp,
    connection.destinationPort,
    connection.process,
    connection.processPath,
    connection.rule,
    connection.rulePayload,
    connection.exitNode,
    connection.countryCode,
    ...connection.chains,
  ]
    .filter(Boolean)
    .join(" ")
    .toLowerCase();
}

function inboundLabel(inbound: string) {
  const value = inbound.toLowerCase();
  if (value.includes("mix")) return "系统代理";
  if (value.includes("tun")) return "TUN 流量";
  if (value.includes("socks")) return "SOCKS 入站";
  if (value.includes("http")) return "HTTP 入站";
  return "未知来源";
}

function formatBytes(value: number) {
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`;
  if (value < 1024 * 1024 * 1024) {
    return `${(value / (1024 * 1024)).toFixed(1)} MB`;
  }
  return `${(value / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}
