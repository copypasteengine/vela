import { RuleModal } from "./RulesPage";
import { ConfirmDialog, SearchClearButton, Select, clearSearchOnEscape } from "./ui";
import { interactionState } from "../experience";
import { api } from "../api";
import { useKernelLiveContext } from "../context/KernelLiveContext";
import { usePageState, usePageScroll } from "../usePageState";
import { useEffect, useMemo, useRef, useState } from "react";
import PageHeader from "./PageHeader";
import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  CircleSlash2,
  Copy,
  Pause,
  Play,
  RadioTower,
  Search,
  ShieldCheck,
  Waypoints,
} from "lucide-react";
import type {
  ActionErrorHandler,
  ClosePreview,
  CloseScope,
  ConnectionExitKind,
  ConnectionsSnapshot,
  LiveConnectionView,
  RuleInput,
  Snapshot,
} from "../types";
import { countryMark, countryName, cx, formatBytes, formatRelative } from "../utils";

type ConnectionFilter = "all" | "proxy" | "direct";
type ConnectionSort = "recent" | "traffic" | "host";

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
  busy,
  onConnect,
  onSaveRule,
  onToast,
}: {
  snapshot: Snapshot;
  busy: string | null;
  onConnect?: () => void;
  onSaveRule: (id: string | null, input: RuleInput, onError?: ActionErrorHandler) => Promise<boolean>;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const live = useKernelLiveContext();
  const [ruleDraft, setRuleDraft] = useState<RuleInput | null>(null);
  const [selected, setSelected] = useState<string[]>([]);
  const [preview, setPreview] = useState<ClosePreview | null>(null);
  const [batchBusy, setBatchBusy] = useState(false);
  const [paused, setPaused] = useState(false);
  const [frozenConnections, setFrozenConnections] = useState<ConnectionsSnapshot | null>(null);
  const { routingBusy } = interactionState(snapshot, busy);
  const createRule = (matchType: RuleInput["matchType"], value: string) => setRuleDraft({ matchType, value, noResolve: false, enabled: true, insertFirst: true, target: { kind: "default", value: null } });
  const prepareClose = async (scope: CloseScope) => {
    const session = snapshot.connection.startedAt;
    if (!session || batchBusy) return;
    setBatchBusy(true); setCloseError(null);
    try { const next = await api.previewCloseConnections(scope, session); if (!next.count) onToast("匹配的连接已结束", "neutral"); else setPreview(next); }
    catch (error) { setCloseError(String(error)); }
    finally { setBatchBusy(false); }
  };
  const closeBatch = async () => {
    if (!preview || batchBusy) return;
    setBatchBusy(true); setCloseError(null);
    try {
      const result = await api.applyCloseConnections(preview.token);
      onToast(`已处理 ${result.closed} 条连接${result.failed ? `，${result.failed} 条未完成，请重新选择后重试` : ""}`, result.failed ? "neutral" : "success");
      setPreview(null); setSelected([]);
    } catch (error) { setCloseError(String(error)); setPreview(null); }
    finally { setBatchBusy(false); }
  };
  const connected = snapshot.connection.connected;
  useEffect(() => {
    setPreview(null);
    setSelected([]);
    setCloseError(null);
    setPaused(false);
    setFrozenConnections(null);
  }, [snapshot.connection.startedAt, connected]);
  const data = paused ? frozenConnections : live.connections;
  const error =
    live.error ||
    (connected && data && !paused && !live.connectionsFresh
      ? "连接推送暂时中断，正在重连"
      : null);
  const [query, setQuery] = usePageState("connections.query", "");
  const [filter, setFilter] = usePageState<ConnectionFilter>("connections.filter", "all");
  const [sortBy, setSortBy] = usePageState<ConnectionSort>("connections.sortBy", "recent");
  const listScroll = usePageScroll("connections.list", connected);
  const [closing, setClosing] = useState<string | null>(null);
  const [closeError, setCloseError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const pageContext = JSON.stringify([query, filter, sortBy, snapshot.connection.startedAt]);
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
        if (sortBy === "traffic") {
          return (
            right.upload +
            right.download -
            (left.upload + left.download)
          );
        }
        if (sortBy === "host") {
          return (left.host || left.destinationIp || "").localeCompare(
            right.host || right.destinationIp || "",
            "zh-CN",
          );
        }
        const leftStart = left.startedAt ? Date.parse(left.startedAt) : 0;
        const rightStart = right.startedAt ? Date.parse(right.startedAt) : 0;
        return rightStart - leftStart;
      }),
    [data?.connections, sortBy],
  );
  useEffect(() => {
    if (paused || !live.connections) return;
    const liveIds = new Set(live.connections.connections.map((item) => item.id));
    setSelected((current) => {
      const next = current.filter((id) => liveIds.has(id));
      return next.length === current.length ? current : next;
    });
  }, [live.connections, paused]);
  const togglePaused = () => {
    if (paused) {
      setPaused(false);
      setFrozenConnections(null);
    } else {
      setFrozenConnections(live.connections);
      setPaused(true);
    }
  };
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
        <div className="connection-header-meta">
          <div className="connection-session">
            <span>会话流量</span>
            <strong>
              ↑ {formatBytes(data?.uploadTotal || 0)}
              <i>·</i>↓ {formatBytes(data?.downloadTotal || 0)}
            </strong>
          </div>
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
        </div>
      </PageHeader>

      <section className="connection-register">
        <div className="connection-toolbar">
          <label className="connection-search">
            <Search size={15} />
            <input
              type="search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => clearSearchOnEscape(event, query, () => setQuery(""))}
              placeholder="搜索进程、域名、IP、节点或规则"
              aria-label="搜索活动连接"
            />
            <SearchClearButton value={query} onClear={() => setQuery("")} />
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

          <div className="connection-toolbar-actions">
            <div className="connection-sort-control">
              <Select
                ariaLabel="连接排序"
                value={sortBy}
                onChange={(value) => setSortBy(value as ConnectionSort)}
                options={[
                  { value: "recent", label: "最新连接" },
                  { value: "traffic", label: "流量降序" },
                  { value: "host", label: "按目标主机" },
                ]}
              />
            </div>
            {connected && (
              <button
                type="button"
                className="button subtle small"
                onClick={togglePaused}
              >
                {paused ? <Play size={13} aria-hidden="true" /> : <Pause size={13} aria-hidden="true" />}
                {paused ? "恢复推送" : "暂停画面"}
              </button>
            )}
          </div>
        </div>

        {error && connected && (
          <div className="connection-warning">
            内核连接推送暂时不可用，当前显示上次收到的结果：{error}
          </div>
        )}

        {connected && (
          <div className="connection-batch-toolbar">
            <label><input type="checkbox" aria-label="选中本页连接" checked={rendered.length > 0 && rendered.every(item => selected.includes(item.id))} disabled={(!paused && !live.connectionsFresh) || batchBusy || !rendered.length}
              onChange={event => setSelected(current => event.target.checked ? [...new Set([...current, ...rendered.map(item => item.id)])].slice(0, 1000) : current.filter(id => !rendered.some(item => item.id === id)))} />选中本页</label>
            <span title="单次最多批量结束 1000 条连接">已选 {selected.length} 条</span>
            {selected.length > 0 ? (
              <>
                <button className="button subtle tiny" disabled={batchBusy} onClick={() => setSelected([])}>清除选择</button>
                <button className="button subtle tiny destructive" disabled={batchBusy || (!paused && !live.connectionsFresh)} onClick={() => void prepareClose({ kind: "selected", value: selected })}>{batchBusy ? "正在处理…" : "结束选中连接"}</button>
              </>
            ) : (
              <span className="connection-selection-hint">勾选后可批量结束连接</span>
            )}
            {connections.length > 0 && (
              <button
                type="button"
                className="button subtle tiny destructive"
                disabled={batchBusy || (!paused && !live.connectionsFresh)}
                onClick={() => void prepareClose({ kind: "selected", value: connections.slice(0, 1000).map((item) => item.id) })}
              >
                结束全部
              </button>
            )}
          </div>
        )}
        {closeError && <div className="connection-warning" role="alert">{closeError}</div>}
        {!connected ? (
          <div className="connection-empty inline">
            <CircleSlash2 size={26} />
            <strong>当前没有经过代理内核的连接</strong>
            <p>连接后，网页、应用和后台请求会按真实路由出现在这里。</p>
            {onConnect && snapshot.coreAvailable && (
              <button
                type="button"
                className="button subtle small"
                disabled={routingBusy}
                onClick={onConnect}
              >
                立即连接
              </button>
            )}
          </div>
        ) : (
          <>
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
                    selected={selected.includes(connection.id)}
                    selectDisabled={batchBusy || (!paused && !live.connectionsFresh)}
                    actionsDisabled={routingBusy || batchBusy}
                    onSelect={() => setSelected(current => current.includes(connection.id) ? current.filter(id => id !== connection.id) : [...current, connection.id].slice(0, 1000))}
                    onCreateRule={createRule}
                    onCloseGroup={scope => void prepareClose(scope)}
                    snapshot={snapshot}
                    expanded={expanded === connection.id}
                    closing={closing === connection.id}
                    onClose={async () => {
                      const session = snapshot.connection.startedAt;
                      if (!session || closing) return;
                      setClosing(connection.id); setCloseError(null);
                      try {
                        await api.closeConnection(connection.id, session);
                        setExpanded(null);
                        setSelected((current) =>
                          current.filter((id) => id !== connection.id),
                        );
                      }
                      catch (error) { setCloseError(String(error)); }
                      finally { setClosing(null); }
                    }}
                    onToggle={() =>
                      setExpanded((current) =>
                        current === connection.id ? null : connection.id,
                      )
                    }
                    onToast={onToast}
                  />
                ))}
              </div>
            )}

            {filtered.length > MAX_RENDERED && (
              <nav className="list-pagination" aria-label="连接分页">
                <span>共 {filtered.length} 条 · 第 {currentPage + 1} / {pageCount} 页</span>
                <button className="button subtle tiny" disabled={currentPage === 0} onClick={() => changePage(currentPage - 1)}><ChevronLeft size={14} />上一页</button>
                <button className="button subtle tiny" disabled={currentPage + 1 === pageCount} onClick={() => changePage(currentPage + 1)}>下一页<ChevronRight size={14} /></button>
              </nav>
            )}
          </>
        )}
      </section>
      {ruleDraft && <RuleModal snapshot={snapshot} existing={null} initial={ruleDraft} busy={busy === "rule"} onClose={() => setRuleDraft(null)} onSubmit={async (id, input, onError) => { const ok = await onSaveRule(id, input, onError); if (ok) { setRuleDraft(null); onToast("规则已保存；新连接按当前分流规则生效"); } return ok; }} />}
      {preview && <ConfirmDialog title={`结束这 ${preview.count} 条连接？`} description={`例如：${preview.examples.join("、")}。只结束本次预览中的连接；下载和通话可能中断，应用可能自动重连。预览 60 秒内有效。`} confirmLabel="结束连接" danger busy={batchBusy} error={closeError} onClose={() => { if (!batchBusy) setPreview(null); }} onConfirm={() => void closeBatch()} />}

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
  onClose, selected, selectDisabled, actionsDisabled, onSelect, onCreateRule, onCloseGroup, onToast,
}: {
  selected: boolean; selectDisabled: boolean; actionsDisabled: boolean;
  onSelect: () => void;
  onCreateRule: (type: RuleInput["matchType"], value: string) => void;
  onCloseGroup: (scope: CloseScope) => void;
  connection: LiveConnectionView;
  snapshot: Snapshot;
  expanded: boolean;
  onToggle: () => void;
  closing: boolean;
  onClose: () => void;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const sourceName = connection.process || inboundLabel(connection.inbound);
  const exit = exitDescription(connection, snapshot.directExit);
  const rule = ruleLabels[connection.rule] || connection.rule || "未知规则";
  const target = targetText(connection);
  const entryRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!expanded) return;
    const frame = requestAnimationFrame(() => {
      entryRef.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    });
    return () => cancelAnimationFrame(frame);
  }, [expanded]);

  return (
    <div ref={entryRef} className={cx("connection-entry selectable", expanded && "expanded")}>
      <label className="connection-select"><input type="checkbox" aria-label={`选择连接 ${target}`} checked={selected} disabled={selectDisabled} onChange={onSelect} /></label>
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
            <strong title={connection.chains.length ? connection.chains.join(" → ") : undefined}>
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
          </div>
          <ConnectionPath path={connection.processPath} onToast={onToast} />
          <div className="connection-detail-note">
            <button className="button subtle tiny destructive" type="button" disabled={closing} onClick={onClose}>{closing ? "正在结束…" : "结束此连接"}</button>
            <span>应用可能自动重连，新请求将按当前路由建立。</span>
          </div>
          <div className="connection-detail-actions">
            {connection.host && !connection.host.includes(":") && !/^\d+\.\d+\.\d+\.\d+$/.test(connection.host) && <button className="button subtle tiny" disabled={actionsDisabled} onClick={() => onCreateRule("domain", connection.host)}>按域名创建规则</button>}
            {connection.destinationIp && <button className="button subtle tiny" disabled={actionsDisabled} onClick={() => onCreateRule(connection.destinationIp.includes(":") ? "ipCidr6" : "ipCidr", `${connection.destinationIp}/${connection.destinationIp.includes(":") ? 128 : 32}`)}>按 IP 创建规则</button>}
            {(connection.processPath || connection.process) && <><button className="button subtle tiny" disabled={actionsDisabled} onClick={() => onCreateRule(connection.processPath ? "processPath" : "processName", connection.processPath || connection.process!)}>按进程创建规则</button>
              <button className="button subtle tiny destructive" disabled={actionsDisabled} onClick={() => onCloseGroup({kind: connection.processPath ? "processPath" : "processName", value: connection.processPath || connection.process!})}>结束此进程的连接</button></>}
            {connection.exitNode && <button className="button subtle tiny destructive" disabled={actionsDisabled} onClick={() => onCloseGroup({kind: "node", value: connection.exitNode!})}>结束此节点的连接</button>}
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

function ConnectionPath({
  path,
  onToast,
}: {
  path?: string | null;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  if (!path) return null;
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(path);
      onToast("进程路径已复制");
    } catch {
      onToast("复制失败", "error");
    }
  };
  return (
    <div className="connection-path">
      <span>进程路径</span>
      <code title={path}>{path}</code>
      <button
        type="button"
        className="icon-button small"
        onClick={() => void copy()}
        aria-label="复制进程路径"
        title="复制完整路径"
      >
        <Copy size={13} />
      </button>
    </div>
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
