import { RuleModal } from "./RulesPage";
import { ConfirmDialog, GlidingGroup, SearchInput, Select } from "./ui";
import { interactionState } from "../experience";
import { handleListKeyDown, handleSearchArrowDown } from "../hooks/useListKeyboard";
import { api } from "../api";
import { useKernelLiveContext } from "../context/KernelLiveContext";
import { usePageState, usePageScroll } from "../usePageState";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowRight,
  BarChart3,
  CheckSquare,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Copy,
  Globe2,
  History,
  Pause,
  Play,
  Plus,
  RadioTower,
  Search,
  Trash2,
  Waypoints,
} from "lucide-react";
import type {
  ActionErrorHandler,
  ClosePreview,
  CloseScope,
  ClosedConnectionView,
  ConnectionExitKind,
  ConnectionsSnapshot,
  LiveConnectionView,
  RuleInput,
  Snapshot,
  TrafficHistoryReport,
  TrafficRankingItem,
} from "../types";
import {
  countryMark,
  countryName,
  cx,
  formatBytes,
  formatRelative,
  outboundInterfaceSourceLabel,
} from "../utils";

type ConnectionFilter = "all" | "proxy" | "direct" | "reject";
type ConnectionSort = "recent" | "traffic" | "host";
type ConnectionViewTab = "active" | "closed" | "ranking";
type RankingRange = "session" | "1d" | "7d" | "30d";
type RankingDimension = "process" | "host" | "node" | "subscription" | "interface";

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
  onHoverRegion,
  onLiveRegionsChange,
}: {
  snapshot: Snapshot;
  busy: string | null;
  onConnect?: () => void;
  onSaveRule: (id: string | null, input: RuleInput, onError?: ActionErrorHandler) => Promise<boolean>;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
  onHoverRegion?: (code: string | null) => void;
  onLiveRegionsChange?: (codes: string[]) => void;
}) {
  const live = useKernelLiveContext();
  const [ruleDraft, setRuleDraft] = useState<RuleInput | null>(null);
  const [selected, setSelected] = useState<string[]>([]);
  const [batchMode, setBatchMode] = useState(false);
  const [preview, setPreview] = useState<ClosePreview | null>(null);
  const [batchBusy, setBatchBusy] = useState(false);
  const [paused, setPaused] = useState(false);
  const [frozenConnections, setFrozenConnections] = useState<ConnectionsSnapshot | null>(null);
  const { routingBusy } = interactionState(snapshot, busy);
  const createRule = (matchType: RuleInput["matchType"], value: string) =>
    setRuleDraft({
      matchType,
      value,
      noResolve: false,
      enabled: true,
      insertFirst: true,
      target: { kind: "default", value: null },
    });
  const prepareClose = async (scope: CloseScope) => {
    const session = snapshot.connection.startedAt;
    if (!session || batchBusy) return;
    setBatchBusy(true);
    setCloseError(null);
    try {
      const next = await api.previewCloseConnections(scope, session);
      if (!next.count) onToast("匹配的连接已结束", "neutral");
      else setPreview(next);
    } catch (error) {
      setCloseError(String(error));
    } finally {
      setBatchBusy(false);
    }
  };
  const closeBatch = async () => {
    if (!preview || batchBusy) return;
    setBatchBusy(true);
    setCloseError(null);
    try {
      const result = await api.applyCloseConnections(preview.token);
      onToast(
        `已处理 ${result.closed} 条连接${result.failed ? `，${result.failed} 条未完成，请重新选择后重试` : ""}`,
        result.failed ? "neutral" : "success",
      );
      if (paused && result.closed > 0) {
        const closedSet = new Set(selected);
        setFrozenConnections((prev) =>
          prev
            ? {
                ...prev,
                connections: prev.connections.filter((item) => !closedSet.has(item.id)),
              }
            : prev,
        );
      }
      setPreview(null);
      setSelected([]);
    } catch (error) {
      setCloseError(String(error));
      setPreview(null);
    } finally {
      setBatchBusy(false);
    }
  };

  const connected = snapshot.connection.connected;

  useEffect(() => {
    setPreview(null);
    setSelected([]);
    setBatchMode(false);
    setCloseError(null);
    setPaused(false);
    setFrozenConnections(null);
  }, [snapshot.connection.startedAt, connected]);

  const data = paused ? frozenConnections : live.connections;
  const isFresh = live.connectionsFresh;
  const error =
    live.error ||
    (connected && data && !paused && !live.connectionsFresh
      ? "连接推送暂时中断，正在重连"
      : null);

  const [query, setQuery] = usePageState("connections.query", "");
  const [viewTab, setViewTab] = usePageState<ConnectionViewTab>("connections.viewTab", "active");
  const [rankingRange, setRankingRange] = usePageState<RankingRange>("connections.rankingRange", "session");
  const [rankingBy, setRankingBy] = usePageState<RankingDimension>("connections.rankingBy", "process");
  const [historyReport, setHistoryReport] = useState<TrafficHistoryReport | null>(null);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [filter, setFilter] = usePageState<ConnectionFilter>("connections.filter", "all");
  const [regionFilter, setRegionFilter] = usePageState<string>("connections.region", "all");
  const [interfaceFilter, setInterfaceFilter] = usePageState<string>("connections.interface", "all");
  const [sortBy, setSortBy] = usePageState<ConnectionSort>("connections.sortBy", "recent");
  const listScroll = usePageScroll("connections.list", connected);
  const [closing, setClosing] = useState<string | null>(null);
  const [closeError, setCloseError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const pageContext = JSON.stringify([query, filter, regionFilter, interfaceFilter, sortBy, snapshot.connection.startedAt]);
  const [pagination, setPagination] = usePageState("connections.pagination", {
    context: pageContext,
    page: 0,
  });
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
          return right.upload + right.download - (left.upload + left.download);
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
    } else if (live.connections) {
      setFrozenConnections(live.connections);
      setPaused(true);
    }
  };

  useEffect(() => {
    if (viewTab !== "active") {
      setBatchMode(false);
      setSelected([]);
    }
  }, [viewTab]);

  useEffect(() => {
    if (rankingRange === "session" && (rankingBy === "node" || rankingBy === "subscription")) {
      setRankingBy("process");
    }
  }, [rankingBy, rankingRange, setRankingBy]);

  const historyDays =
    rankingRange === "1d" ? 1 : rankingRange === "7d" ? 7 : rankingRange === "30d" ? 30 : 0;

  useEffect(() => {
    if (viewTab !== "ranking" || historyDays === 0) return;
    let active = true;
    setHistoryLoading(true);
    const load = () => {
      void api
        .getTrafficHistory(historyDays)
        .then((report) => {
          if (active) {
            setHistoryReport(report);
            setHistoryLoading(false);
          }
        })
        .catch(() => {
          if (active) setHistoryLoading(false);
        });
    };
    load();
    if (!connected) {
      return () => {
        active = false;
      };
    }
    const timer = window.setInterval(load, 15_000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [connected, historyDays, viewTab]);

  const viewingHistoricalRanking = !connected && viewTab === "ranking" && rankingRange !== "session";

  const proxyCount = connections.filter((item) => item.exitKind === "proxy").length;
  const directCount = connections.filter((item) => item.exitKind === "direct").length;
  const rejectCount = connections.filter((item) => item.exitKind === "reject").length;

  const liveExitRegions = useMemo(() => {
    const counts = new Map<string, number>();
    for (const item of connections) {
      if (item.exitKind === "proxy" && item.countryCode) {
        const code = item.countryCode.toUpperCase();
        counts.set(code, (counts.get(code) ?? 0) + 1);
      }
    }
    return [...counts.entries()]
      .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
      .map(([code, count]) => ({ code, count }));
  }, [connections]);

  const lastReportedCodesRef = useRef<string>("");
  useEffect(() => {
    const codes = connected ? liveExitRegions.map((item) => item.code) : [];
    const serialized = codes.join(",");
    if (serialized !== lastReportedCodesRef.current) {
      lastReportedCodesRef.current = serialized;
      onLiveRegionsChange?.(codes);
    }
  }, [connected, liveExitRegions, onLiveRegionsChange]);

  useEffect(
    () => () => {
      onLiveRegionsChange?.([]);
      onHoverRegion?.(null);
    },
    [onLiveRegionsChange, onHoverRegion],
  );

  const liveOutboundInterfaces = useMemo(() => {
    const counts = new Map<string, number>();
    for (const item of connections) {
      const iface = item.outboundInterface?.trim();
      if (iface) {
        counts.set(iface, (counts.get(iface) ?? 0) + 1);
      }
    }
    return [...counts.entries()]
      .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
      .map(([name, count]) => ({ name, count }));
  }, [connections]);

  useEffect(() => {
    if (
      regionFilter !== "all" &&
      !liveExitRegions.some((item) => item.code === regionFilter)
    ) {
      setRegionFilter("all");
    }
  }, [liveExitRegions, regionFilter, setRegionFilter]);

  useEffect(() => {
    if (
      interfaceFilter !== "all" &&
      !liveOutboundInterfaces.some((item) => item.name === interfaceFilter)
    ) {
      setInterfaceFilter("all");
    }
  }, [interfaceFilter, liveOutboundInterfaces, setInterfaceFilter]);

  const normalizedQuery = query.trim().toLowerCase();
  const filtered = useMemo(
    () =>
      connections.filter((connection) => {
        if (filter === "proxy" && connection.exitKind !== "proxy") return false;
        if (filter === "direct" && connection.exitKind !== "direct") return false;
        if (filter === "reject" && connection.exitKind !== "reject") return false;
        if (
          regionFilter !== "all" &&
          (connection.exitKind !== "proxy" ||
            connection.countryCode?.toUpperCase() !== regionFilter)
        ) {
          return false;
        }
        if (
          interfaceFilter !== "all" &&
          connection.outboundInterface !== interfaceFilter
        ) {
          return false;
        }
        if (!normalizedQuery) return true;
        return connectionSearchText(connection).includes(normalizedQuery);
      }),
    [connections, filter, regionFilter, interfaceFilter, normalizedQuery],
  );

  const pageCount = Math.max(1, Math.ceil(filtered.length / MAX_RENDERED));
  const currentPage = Math.min(page, pageCount - 1);
  const rendered = filtered.slice(
    currentPage * MAX_RENDERED,
    (currentPage + 1) * MAX_RENDERED,
  );
  const changePage = (next: number) => {
    setPagination({ context: pageContext, page: next });
    setExpanded(null);
    listScroll.ref.current?.scrollTo({ top: 0 });
  };

  const recentClosed = useMemo<ClosedConnectionView[]>(
    () => data?.recentClosed ?? [],
    [data?.recentClosed],
  );
  const filteredClosed = useMemo(
    () =>
      recentClosed.filter((connection) => {
        if (filter === "proxy" && connection.exitKind !== "proxy") return false;
        if (filter === "direct" && connection.exitKind !== "direct") return false;
        if (filter === "reject" && connection.exitKind !== "reject") return false;
        if (!normalizedQuery) return true;
        return connectionSearchText(connection).includes(normalizedQuery);
      }),
    [filter, normalizedQuery, recentClosed],
  );
  const closedProxyCount = useMemo(
    () => recentClosed.filter((item) => item.exitKind === "proxy").length,
    [recentClosed],
  );
  const closedDirectCount = useMemo(
    () => recentClosed.filter((item) => item.exitKind === "direct").length,
    [recentClosed],
  );
  const closedRejectCount = useMemo(
    () => recentClosed.filter((item) => item.exitKind === "reject").length,
    [recentClosed],
  );
  const activeHistoryReport =
    historyReport && historyReport.days === historyDays ? historyReport : null;

  const rankingItems = useMemo<TrafficRankingItem[]>(() => {
    const base =
      rankingRange === "session"
        ? rankingBy === "host"
          ? (data?.hostStats ?? [])
          : rankingBy === "interface"
            ? (data?.interfaceStats ?? [])
            : (data?.processStats ?? [])
        : rankingBy === "host"
          ? (activeHistoryReport?.hosts ?? [])
          : rankingBy === "interface"
            ? (activeHistoryReport?.interfaces ?? [])
            : rankingBy === "node"
              ? (activeHistoryReport?.nodes ?? [])
              : rankingBy === "subscription"
                ? (activeHistoryReport?.subscriptions ?? [])
                : (activeHistoryReport?.processes ?? []);
    if (!normalizedQuery) return base;
    return base.filter((item) => item.label.toLowerCase().includes(normalizedQuery));
  }, [
    activeHistoryReport,
    data?.hostStats,
    data?.interfaceStats,
    data?.processStats,
    normalizedQuery,
    rankingBy,
    rankingRange,
  ]);
  const maxRankingTotal = useMemo(
    () => Math.max(1, ...rankingItems.map((item) => item.total)),
    [rankingItems],
  );
  const maxDailyTotal = useMemo(
    () =>
      Math.max(
        1,
        ...(activeHistoryReport?.daily ?? []).map((item) => item.uploadBytes + item.downloadBytes),
      ),
    [activeHistoryReport],
  );

  useEffect(() => {
    if (
      expanded &&
      data &&
      !data.connections.some((item) => item.id === expanded) &&
      !(data.recentClosed ?? []).some((item) => `${item.id}:${item.closedAt}` === expanded)
    ) {
      setExpanded(null);
    }
  }, [data, expanded]);

  return (
    <div className="page connections-page">
      <div className="hz-panorama-head conn-panorama-head">
        <div className="hz-hero-bar">
          <div className="hz-hero-left">
            <div className="hz-hero-kicker">
              <i className={cx("hz-kicker-dot", connected && "live")} aria-hidden="true" />
              {connected ? (
                <span>
                  {connections.length} 条活跃连接 · 代理 {proxyCount} · 直连 {directCount}
                  {liveExitRegions.length > 0 ? ` · ${liveExitRegions.length} 个出站地区` : ""}
                </span>
              ) : (
                <span>待命 · 未接入代理内核</span>
              )}
            </div>
            <div className="hz-hero-headline">
              <h1>连接</h1>
            </div>
          </div>

          {connected && (
            <div className="hz-hero-actions conn-hero-telemetry">
              <div
                className="conn-telemetry-pill"
                title={`代理 ${proxyCount} · 直连 ${directCount}`}
              >
                <div className="conn-session">
                  <span>本次流量</span>
                  <strong>
                    ↑ {formatBytes(data?.uploadTotal || 0)}
                    <i>·</i>↓ {formatBytes(data?.downloadTotal || 0)}
                  </strong>
                </div>
                <div className="conn-ratio-wrap">
                  <div className="conn-ratio-bar" aria-hidden="true">
                    <i
                      style={{
                        width: connections.length
                          ? `${Math.round((proxyCount / connections.length) * 100)}%`
                          : "50%",
                      }}
                    />
                  </div>
                </div>
              </div>

              {error && (
                <span className="connection-live-badge error">
                  <i />
                  推送中断
                </span>
              )}

              <button
                type="button"
                className="button subtle"
                aria-label={paused ? "继续实时刷新" : "暂停实时刷新"}
                disabled={!paused && !live.connections}
                onClick={togglePaused}
              >
                {paused ? <Play size={14} aria-hidden="true" /> : <Pause size={14} aria-hidden="true" />}
                {paused ? "继续" : "暂停"}
              </button>

              {connections.length > 0 && (
                <>
                  {viewTab === "active" && (
                    <button
                      type="button"
                      className={cx("button subtle", (batchMode || selected.length > 0) && "active")}
                      aria-pressed={batchMode || selected.length > 0}
                      onClick={() => {
                        if (batchMode || selected.length > 0) {
                          setBatchMode(false);
                          setSelected([]);
                        } else {
                          setBatchMode(true);
                        }
                      }}
                    >
                      <CheckSquare size={14} aria-hidden="true" />
                      批量
                    </button>
                  )}
                  <button
                    type="button"
                    className="button subtle destructive"
                    disabled={
                      batchBusy || (!paused && !isFresh) || filtered.length === 0
                    }
                    title={
                      filtered.length === connections.length
                        ? "结束全部活跃连接"
                        : `仅结束当前筛选出的 ${filtered.length} 条连接`
                    }
                    onClick={() =>
                      void prepareClose({
                        kind: "selected",
                        // Respect the active filters: never end connections
                        // the user cannot see.
                        value: filtered.slice(0, 1000).map((item) => item.id),
                      })
                    }
                  >
                    <Trash2 size={14} aria-hidden="true" />
                    {filtered.length === connections.length
                      ? "结束全部"
                      : `结束 ${filtered.length} 条`}
                  </button>
                </>
              )}
            </div>
          )}
        </div>
      </div>

      {!connected && !viewingHistoricalRanking ? (
        <div className="conn-standby-stage">
          <div className="conn-sonar" aria-hidden="true">
            <span className="conn-sonar-ring r3" />
            <span className="conn-sonar-ring r2" />
            <span className="conn-sonar-ring r1" />
            <span className="conn-sonar-core">
              <RadioTower size={24} />
            </span>
          </div>
          <h2>雷达静默待命</h2>
          <p>接入代理后，实时连接与出站路径将呈现在此。</p>
          <div className="conn-standby-actions">
            {onConnect && snapshot.coreAvailable && (
              <button
                type="button"
                className="button primary"
                disabled={routingBusy}
                onClick={onConnect}
              >
                立即连接
              </button>
            )}
            <button
              type="button"
              className="button subtle"
              onClick={() => {
                setViewTab("ranking");
                setRankingRange("7d");
              }}
            >
              <BarChart3 size={14} aria-hidden="true" />
              查看历史流量
            </button>
          </div>
        </div>
      ) : (
        <>
          <div className="conn-filter-strip">
            <div className="conn-view-tabs-row">
              {connected ? (
                <GlidingGroup
                  activeKey={`${viewTab}:${connections.length}:${recentClosed.length}`}
                  className="segmented compact-mode conn-view-tabs"
                  role="tablist"
                  ariaLabel="连接视图"
                >
                  <button
                    type="button"
                    role="tab"
                    aria-selected={viewTab === "active"}
                    className={cx(viewTab === "active" && "active")}
                    onClick={() => setViewTab("active")}
                  >
                    <RadioTower size={12.5} aria-hidden="true" />
                    活跃连接
                    <em>{connections.length}</em>
                  </button>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={viewTab === "closed"}
                    className={cx(viewTab === "closed" && "active")}
                    onClick={() => {
                      setViewTab("closed");
                      setBatchMode(false);
                      setSelected([]);
                    }}
                  >
                    <History size={12.5} aria-hidden="true" />
                    最近已结束
                    <em>{recentClosed.length}</em>
                  </button>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={viewTab === "ranking"}
                    className={cx(viewTab === "ranking" && "active")}
                    onClick={() => {
                      setViewTab("ranking");
                      setBatchMode(false);
                      setSelected([]);
                    }}
                  >
                    <BarChart3 size={12.5} aria-hidden="true" />
                    流量排行
                  </button>
                </GlidingGroup>
              ) : (
                <button
                  type="button"
                  className="button subtle tiny"
                  onClick={() => setViewTab("active")}
                >
                  <ChevronLeft size={13} aria-hidden="true" />
                  返回待命
                </button>
              )}

              {viewTab === "ranking" && (
                <GlidingGroup
                  activeKey={`${rankingRange === "session" ? "session" : "hist"}:${rankingBy}`}
                  className="segmented compact-mode"
                  role="group"
                  ariaLabel="流量排行维度"
                >
                  <button
                    type="button"
                    className={cx(rankingBy === "process" && "active")}
                    aria-pressed={rankingBy === "process"}
                    onClick={() => setRankingBy("process")}
                  >
                    按应用
                  </button>
                  <button
                    type="button"
                    className={cx(rankingBy === "host" && "active")}
                    aria-pressed={rankingBy === "host"}
                    onClick={() => setRankingBy("host")}
                  >
                    按域名
                  </button>
                  <button
                    type="button"
                    className={cx(rankingBy === "interface" && "active")}
                    aria-pressed={rankingBy === "interface"}
                    onClick={() => setRankingBy("interface")}
                  >
                    按网卡
                  </button>
                  {rankingRange !== "session" && (
                    <>
                      <button
                        type="button"
                        className={cx(rankingBy === "node" && "active")}
                        aria-pressed={rankingBy === "node"}
                        onClick={() => setRankingBy("node")}
                      >
                        按节点
                      </button>
                      <button
                        type="button"
                        className={cx(rankingBy === "subscription" && "active")}
                        aria-pressed={rankingBy === "subscription"}
                        onClick={() => setRankingBy("subscription")}
                      >
                        按订阅
                      </button>
                    </>
                  )}
                </GlidingGroup>
              )}
            </div>

            {connected &&
              viewTab === "active" &&
              (liveExitRegions.length > 0 || liveOutboundInterfaces.length > 0) && (
                <div className="conn-region-ribbon" role="group" aria-label="按出站地区或网卡筛选">
                  {liveExitRegions.length > 0 && (
                    <>
                      <button
                        type="button"
                        className={cx("conn-region-chip", regionFilter === "all" && "active")}
                        aria-pressed={regionFilter === "all"}
                        onMouseEnter={() => onHoverRegion?.(null)}
                        onClick={() => setRegionFilter("all")}
                      >
                        <Globe2 size={12.5} aria-hidden="true" />
                        <span>全部出站</span>
                        <em>{connections.length}</em>
                      </button>
                      {liveExitRegions.map((item) => (
                        <button
                          key={item.code}
                          type="button"
                          className={cx("conn-region-chip", regionFilter === item.code && "active")}
                          aria-pressed={regionFilter === item.code}
                          onMouseEnter={() => onHoverRegion?.(item.code)}
                          onMouseLeave={() => onHoverRegion?.(null)}
                          onClick={() =>
                            setRegionFilter((prev) => (prev === item.code ? "all" : item.code))
                          }
                        >
                          <span className="conn-chip-code">{countryMark(item.code)}</span>
                          <span>{countryName(item.code)}</span>
                          <em>{item.count}</em>
                        </button>
                      ))}
                    </>
                  )}
                  {liveOutboundInterfaces.length > 0 && (
                    <>
                      <button
                        type="button"
                        className={cx("conn-region-chip", interfaceFilter === "all" && "active")}
                        aria-pressed={interfaceFilter === "all"}
                        onClick={() => setInterfaceFilter("all")}
                      >
                        <span>全部网卡</span>
                        <em>{connections.length}</em>
                      </button>
                      {liveOutboundInterfaces.map((item) => (
                        <button
                          key={`nic-${item.name}`}
                          type="button"
                          className={cx("conn-region-chip", interfaceFilter === item.name && "active")}
                          aria-pressed={interfaceFilter === item.name}
                          onClick={() =>
                            setInterfaceFilter((prev) => (prev === item.name ? "all" : item.name))
                          }
                        >
                          <span className="conn-chip-code">NIC</span>
                          <span>{item.name}</span>
                          <em>{item.count}</em>
                        </button>
                      ))}
                    </>
                  )}
                </div>
              )}
          </div>

          <div className="hz0-float-bar connection-float-bar">
            <SearchInput
              value={query}
              onChange={setQuery}
              placeholder={
                viewTab === "ranking"
                  ? "筛选应用、域名、节点或订阅"
                  : "搜索进程、域名、IP、节点或规则"
              }
              ariaLabel="搜索活动连接"
              className="connection-search-pill"
              onKeyDown={(event) => handleSearchArrowDown(event, listScroll.ref.current)}
            />

            {viewTab === "ranking" && (
              <GlidingGroup
                activeKey={`${connected ? "on" : "off"}:${rankingRange}`}
                className="segmented compact-mode conn-range-glide"
                role="group"
                ariaLabel="流量统计范围"
              >
                {connected && (
                  <button
                    type="button"
                    className={cx(rankingRange === "session" && "active")}
                    aria-pressed={rankingRange === "session"}
                    onClick={() => {
                      setRankingRange("session");
                      if (rankingBy === "node" || rankingBy === "subscription") {
                        setRankingBy("process");
                      }
                    }}
                  >
                    本次会话
                  </button>
                )}
                <button
                  type="button"
                  className={cx(rankingRange === "1d" && "active")}
                  aria-pressed={rankingRange === "1d"}
                  onClick={() => setRankingRange("1d")}
                >
                  今日
                </button>
                <button
                  type="button"
                  className={cx(rankingRange === "7d" && "active")}
                  aria-pressed={rankingRange === "7d"}
                  onClick={() => setRankingRange("7d")}
                >
                  近 7 天
                </button>
                <button
                  type="button"
                  className={cx(rankingRange === "30d" && "active")}
                  aria-pressed={rankingRange === "30d"}
                  onClick={() => setRankingRange("30d")}
                >
                  近 30 天
                </button>
              </GlidingGroup>
            )}

            {viewTab !== "ranking" && (
              <GlidingGroup
                activeKey={
                  viewTab === "closed"
                    ? `closed:${filter}:${recentClosed.length}:${closedProxyCount}:${closedDirectCount}:${closedRejectCount}`
                    : `active:${filter}:${connections.length}:${proxyCount}:${directCount}:${rejectCount}`
                }
                className="connection-filters"
                ariaLabel="连接类型"
              >
                <FilterButton
                  active={filter === "all"}
                  label="全部"
                  count={viewTab === "closed" ? recentClosed.length : connections.length}
                  onClick={() => setFilter("all")}
                />
                <FilterButton
                  active={filter === "proxy"}
                  label="代理"
                  count={viewTab === "closed" ? closedProxyCount : proxyCount}
                  onClick={() => setFilter("proxy")}
                />
                <FilterButton
                  active={filter === "direct"}
                  label="直连"
                  count={viewTab === "closed" ? closedDirectCount : directCount}
                  onClick={() => setFilter("direct")}
                />
                {((viewTab === "closed" ? closedRejectCount : rejectCount) > 0 ||
                  filter === "reject") && (
                  <FilterButton
                    active={filter === "reject"}
                    label="拦截"
                    count={viewTab === "closed" ? closedRejectCount : rejectCount}
                    onClick={() => setFilter("reject")}
                  />
                )}
              </GlidingGroup>
            )}

            {viewTab === "active" && (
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
            )}
          </div>

          {error && (
            <div className="conn-alert-bar" role="status">
              内核连接推送暂时不可用，当前显示上次收到的结果：{error}
            </div>
          )}
          {closeError && (
            <div className="conn-alert-bar" role="alert">
              {closeError}
            </div>
          )}

          {viewTab === "active" && rendered.length > 0 && (batchMode || selected.length > 0) && (
            <div className="conn-batch-bar">
              <label>
                <input
                  type="checkbox"
                  aria-label="选中本页连接"
                  checked={
                    rendered.length > 0 &&
                    rendered.every((item) => selected.includes(item.id))
                  }
                  disabled={(!paused && !isFresh) || batchBusy || !rendered.length}
                  onChange={(event) =>
                    setSelected((current) =>
                      event.target.checked
                        ? [...new Set([...current, ...rendered.map((item) => item.id)])].slice(0, 1000)
                        : current.filter((id) => !rendered.some((item) => item.id === id)),
                    )
                  }
                />
                选中本页
              </label>
              <span title="单次最多批量结束 1000 条连接">已选 {selected.length} 条</span>
              {selected.length > 0 && (
                <>
                  <button
                    type="button"
                    className="button subtle tiny"
                    disabled={batchBusy}
                    onClick={() => setSelected([])}
                  >
                    清除选择
                  </button>
                  <button
                    type="button"
                    className="button subtle tiny destructive"
                    disabled={batchBusy || (!paused && !isFresh)}
                    onClick={() => void prepareClose({ kind: "selected", value: selected })}
                  >
                    {batchBusy ? "正在处理…" : "结束选中连接"}
                  </button>
                </>
              )}
              <button
                type="button"
                className="button subtle tiny conn-close-all"
                onClick={() => {
                  setBatchMode(false);
                  setSelected([]);
                }}
              >
                完成
              </button>
            </div>
          )}

          <div className="conn-deck-scroll" {...listScroll}>
            {!data && !(viewTab === "ranking" && rankingRange !== "session") ? (
              <div className="conn-empty-card">
                <RadioTower size={22} />
                <strong>正在等待内核连接推送</strong>
                <span>不会向目标站点发送探测请求</span>
              </div>
            ) : viewTab === "ranking" ? (
              <>
                {rankingRange !== "session" && activeHistoryReport && (
                  <div className="conn-history-summary">
                    <div className="conn-history-head">
                      <div>
                        <strong>
                          {rankingRange === "1d"
                            ? "今日累计流量"
                            : rankingRange === "7d"
                              ? "近 7 天累计流量"
                              : "近 30 天累计流量"}
                        </strong>
                        <small>
                          总计 {formatBytes(activeHistoryReport.totalUpload + activeHistoryReport.totalDownload)} · ↓{" "}
                          {formatBytes(activeHistoryReport.totalDownload)} · ↑{" "}
                          {formatBytes(activeHistoryReport.totalUpload)}
                        </small>
                      </div>
                      {activeHistoryReport.daily.length > 1 && (
                        <span className="conn-history-range-label">
                          {activeHistoryReport.daily[0].day.slice(5)} —{" "}
                          {activeHistoryReport.daily[activeHistoryReport.daily.length - 1].day.slice(5)}
                        </span>
                      )}
                    </div>
                    {activeHistoryReport.daily.length > 1 && (
                      <div className="conn-daily-bars" aria-label="每日流量趋势">
                        {activeHistoryReport.daily.map((point) => {
                          const total = point.uploadBytes + point.downloadBytes;
                          const pct =
                            total > 0
                              ? Math.max(8, Math.min(100, Math.round((total / maxDailyTotal) * 100)))
                              : 5;
                          return (
                            <div
                              key={point.day}
                              className={cx("conn-daily-bar", total === 0 && "is-empty")}
                              title={`${point.day} · 总计 ${formatBytes(total)}（↓ ${formatBytes(point.downloadBytes)} / ↑ ${formatBytes(point.uploadBytes)}）`}
                            >
                              <span style={{ height: `${pct}%` }} />
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>
                )}

                {rankingRange !== "session" && historyLoading && !activeHistoryReport ? (
                  <div className="conn-empty-card">
                    <BarChart3 size={24} />
                    <strong>正在读取本地流量账本…</strong>
                  </div>
                ) : rankingItems.length === 0 ? (
                  <div className="conn-empty-card">
                    <BarChart3 size={24} />
                    <strong>{normalizedQuery ? "没有匹配的流量排行" : "暂无流量统计"}</strong>
                    <p>
                      {rankingRange === "session"
                        ? "本次连接期间的活跃与已结束连接流量会自动累计于此，断开连接后自动清零。"
                        : "该时间范围内暂无持久化流量记录，可在连接后或稍后再查看。"}
                    </p>
                  </div>
                ) : (
                  <div className="conn-ranking-list">
                    {rankingItems.map((item, idx) => {
                      const pct = Math.max(
                        4,
                        Math.min(100, Math.round((item.total / maxRankingTotal) * 100)),
                      );
                      const isDomain =
                        rankingBy === "host" &&
                        !item.label.includes(":") &&
                        !/^\d+\.\d+\.\d+\.\d+$/.test(item.label);
                      return (
                        <article className="conn-ranking-row" key={`${rankingRange}-${rankingBy}-${item.key}`}>
                          <div className="conn-ranking-top">
                            <span className="conn-ranking-rank">#{String(idx + 1).padStart(2, "0")}</span>
                            <div className="conn-ranking-copy">
                              <strong title={item.label}>{item.label}</strong>
                              <small>
                                累计 {item.connectionCount} 条连接
                                {rankingRange === "session" && item.activeCount > 0
                                  ? ` · ${item.activeCount} 活跃`
                                  : ""}
                              </small>
                            </div>
                            <div className="conn-ranking-bytes">
                              <strong>{formatBytes(item.total)}</strong>
                              <small>
                                ↓ {formatBytes(item.download)} · ↑ {formatBytes(item.upload)}
                              </small>
                            </div>
                            <div className="conn-ranking-actions">
                              {rankingBy === "interface" && rankingRange === "session" && (
                                <button
                                  type="button"
                                  className="button subtle tiny"
                                  onClick={() => {
                                    setFilter("all");
                                    setRegionFilter("all");
                                    if (item.activeCount > 0) {
                                      setInterfaceFilter(item.label);
                                      setQuery("");
                                      setViewTab("active");
                                    } else {
                                      setInterfaceFilter("all");
                                      setQuery(item.label);
                                      setViewTab("closed");
                                    }
                                  }}
                                >
                                  <Search size={11.5} aria-hidden="true" />
                                  查看
                                </button>
                              )}
                              {item.label !== "未知进程" &&
                                (rankingBy === "process" || rankingBy === "host") && (
                                  <>
                                    {rankingRange === "session" && (
                                      <button
                                        type="button"
                                        className="button subtle tiny"
                                        onClick={() => {
                                          setFilter("all");
                                          setRegionFilter("all");
                                          setQuery(item.label);
                                          setViewTab(item.activeCount > 0 ? "active" : "closed");
                                        }}
                                      >
                                        <Search size={11.5} aria-hidden="true" />
                                        查看
                                      </button>
                                    )}
                                    <button
                                      type="button"
                                      className="button subtle tiny"
                                      disabled={routingBusy}
                                      onClick={() =>
                                        createRule(
                                          rankingBy === "process"
                                            ? "processName"
                                            : isDomain
                                              ? "domainSuffix"
                                              : item.label.includes(":")
                                                ? "ipCidr6"
                                                : "ipCidr",
                                          rankingBy === "process" || isDomain
                                            ? item.label
                                            : `${item.label}/${item.label.includes(":") ? 128 : 32}`,
                                        )
                                      }
                                    >
                                      <Plus size={11.5} aria-hidden="true" />
                                      建规则
                                    </button>
                                  </>
                                )}
                            </div>
                          </div>
                          <div className="conn-ranking-bar" aria-hidden="true">
                            <i style={{ width: `${pct}%` }} />
                          </div>
                        </article>
                      );
                    })}
                  </div>
                )}
              </>
            ) : viewTab === "closed" ? (
              filteredClosed.length === 0 ? (
                <div className="conn-empty-card">
                  <History size={24} />
                  <strong>
                    {recentClosed.length ? "没有匹配的已结束连接" : "暂无最近已结束连接"}
                  </strong>
                  <p>
                    打开连接页期间短连接结束后会自动留存（最多 300 条），方便回溯排查与快速建规则。
                  </p>
                </div>
              ) : (
                <div
                  className="conn-card-grid"
                  onKeyDown={(event) =>
                    handleListKeyDown(event, {
                      onEnter: (row) => {
                        const rowKey = row.dataset.rowId;
                        if (rowKey) {
                          setExpanded((current) =>
                            current === rowKey ? null : rowKey,
                          );
                        }
                      },
                      onSpace: (row) => {
                        const rowKey = row.dataset.rowId;
                        if (rowKey) {
                          setExpanded((current) =>
                            current === rowKey ? null : rowKey,
                          );
                        }
                      },
                    })
                  }
                >
                  {filteredClosed.map((connection, rowIndex) => {
                    const rowKey = `${connection.id}:${connection.closedAt}`;
                    return (
                      <ConnectionPassCard
                        key={rowKey}
                        rowId={rowKey}
                        rowIndex={rowIndex}
                        connection={connection}
                        closedAt={connection.closedAt}
                        showSelect={false}
                        selected={false}
                        selectDisabled
                        actionsDisabled={routingBusy || batchBusy}
                        onSelect={() => {}}
                        onCreateRule={createRule}
                        onCloseGroup={() => {}}
                        onHoverRegion={onHoverRegion}
                        snapshot={snapshot}
                        expanded={expanded === rowKey}
                        closing={false}
                        onClose={() => {}}
                        onToggle={() =>
                          setExpanded((current) => (current === rowKey ? null : rowKey))
                        }
                        onToast={onToast}
                      />
                    );
                  })}
                </div>
              )
            ) : rendered.length === 0 ? (
              <div className="conn-empty-card">
                <Waypoints size={24} />
                <strong>
                  {connections.length ? "没有匹配的连接" : "当前没有活动连接"}
                </strong>
                <p>
                  {connections.length
                    ? "调整出站筛选、搜索关键词或连接类型试试。"
                    : "打开网页或应用后，连接会自动出现。"}
                </p>
              </div>
            ) : (
              <div
                className="conn-card-grid"
                onKeyDown={(event) =>
                  handleListKeyDown(event, {
                    onEnter: (row) => {
                      const id = row.dataset.rowId;
                      if (id) {
                        setExpanded((current) => (current === id ? null : id));
                      }
                    },
                    onSpace: (row) => {
                      const id = row.dataset.rowId;
                      if (id) {
                        setExpanded((current) => (current === id ? null : id));
                      }
                    },
                    onDelete: (row) => {
                      const id = row.dataset.rowId;
                      const session = snapshot.connection.startedAt;
                      if (!id || !session || closing || routingBusy || batchBusy) return;
                      void (async () => {
                        setClosing(id);
                        setCloseError(null);
                        try {
                          await api.closeConnection(id, session);
                          setExpanded((cur) => (cur === id ? null : cur));
                          setSelected((current) => current.filter((item) => item !== id));
                          if (paused) {
                            setFrozenConnections((prev) =>
                              prev
                                ? {
                                    ...prev,
                                    connections: prev.connections.filter(
                                      (item) => item.id !== id,
                                    ),
                                  }
                                : prev,
                            );
                          }
                        } catch (err) {
                          setCloseError(String(err));
                        } finally {
                          setClosing(null);
                        }
                      })();
                    },
                  })
                }
              >
                {rendered.map((connection, rowIndex) => (
                  <ConnectionPassCard
                    key={connection.id}
                    rowId={connection.id}
                    rowIndex={rowIndex}
                    connection={connection}
                    showSelect={batchMode || selected.length > 0}
                    selected={selected.includes(connection.id)}
                    selectDisabled={batchBusy || (!paused && !isFresh)}
                    actionsDisabled={routingBusy || batchBusy}
                    onSelect={() =>
                      setSelected((current) =>
                        current.includes(connection.id)
                          ? current.filter((id) => id !== connection.id)
                          : [...current, connection.id].slice(0, 1000),
                      )
                    }
                    onCreateRule={createRule}
                    onCloseGroup={(scope) => void prepareClose(scope)}
                    onHoverRegion={onHoverRegion}
                    snapshot={snapshot}
                    expanded={expanded === connection.id}
                    closing={closing === connection.id}
                    onClose={async () => {
                      const session = snapshot.connection.startedAt;
                      if (!session || closing) return;
                      setClosing(connection.id);
                      setCloseError(null);
                      try {
                        await api.closeConnection(connection.id, session);
                        setExpanded(null);
                        setSelected((current) =>
                          current.filter((id) => id !== connection.id),
                        );
                        if (paused) {
                          setFrozenConnections((prev) =>
                            prev
                              ? {
                                  ...prev,
                                  connections: prev.connections.filter(
                                    (item) => item.id !== connection.id,
                                  ),
                                }
                              : prev,
                          );
                        }
                      } catch (err) {
                        setCloseError(String(err));
                      } finally {
                        setClosing(null);
                      }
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
          </div>

          {viewTab === "active" && filtered.length > MAX_RENDERED && (
            <nav className="hz-floating-pager" aria-label="连接分页">
              <div className="hz-floating-pager-stats">
                <span>共 {filtered.length} 条连接</span>
              </div>
              <div className="hz-floating-pager-controls">
                <span className="hz-floating-pager-indicator">
                  {currentPage + 1} / {pageCount}
                </span>
                <button
                  type="button"
                  className="hz-floating-pager-btn"
                  disabled={currentPage === 0}
                  onClick={() => changePage(currentPage - 1)}
                  aria-label="上一页"
                >
                  <ChevronLeft size={13} />
                </button>
                <button
                  type="button"
                  className="hz-floating-pager-btn"
                  disabled={currentPage + 1 === pageCount}
                  onClick={() => changePage(currentPage + 1)}
                  aria-label="下一页"
                >
                  <ChevronRight size={13} />
                </button>
              </div>
            </nav>
          )}
        </>
      )}

      {ruleDraft && (
        <RuleModal
          snapshot={snapshot}
          existing={null}
          initial={ruleDraft}
          busy={busy === "rule"}
          onClose={() => setRuleDraft(null)}
          onSubmit={async (id, input, onError) => {
            const ok = await onSaveRule(id, input, onError);
            if (ok) {
              setRuleDraft(null);
              onToast("规则已保存；新连接按当前分流规则生效");
            }
            return ok;
          }}
        />
      )}
      {preview && (
        <ConfirmDialog
          title={`结束这 ${preview.count} 条连接？`}
          description={`例如：${preview.examples.join("、")}。只结束本次预览中的连接；下载和通话可能中断，应用可能自动重连。预览 60 秒内有效。`}
          confirmLabel="结束连接"
          danger
          busy={batchBusy}
          error={closeError}
          onClose={() => {
            if (!batchBusy) setPreview(null);
          }}
          onConfirm={() => void closeBatch()}
        />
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

function ConnectionPassCard({
  rowId,
  rowIndex,
  connection,
  closedAt,
  snapshot,
  expanded,
  onToggle,
  onHoverRegion,
  closing,
  onClose,
  showSelect,
  selected,
  selectDisabled,
  actionsDisabled,
  onSelect,
  onCreateRule,
  onCloseGroup,
  onToast,
}: {
  rowId: string;
  rowIndex: number;
  connection: LiveConnectionView;
  closedAt?: string;
  showSelect: boolean;
  selected: boolean;
  selectDisabled: boolean;
  actionsDisabled: boolean;
  onSelect: () => void;
  onCreateRule: (type: RuleInput["matchType"], value: string) => void;
  onCloseGroup: (scope: CloseScope) => void;
  onHoverRegion?: (code: string | null) => void;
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
  const copyTarget = async () => {
    const text = connection.host || connection.destinationIp;
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      onToast("目标地址已复制", "success");
    } catch {
      onToast("复制失败", "error");
    }
  };
  const cardRef = useRef<HTMLElement>(null);

  useEffect(() => {
    if (!expanded) return;
    const frame = requestAnimationFrame(() => {
      cardRef.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    });
    return () => cancelAnimationFrame(frame);
  }, [expanded]);

  return (
    <article
      ref={cardRef}
      className={cx(
        "conn-pass",
        `tone-${exit.tone}`,
        closedAt && "is-closed",
        selected && "selected",
        expanded && "expanded",
      )}
      data-list-row=""
      data-row-id={rowId}
      tabIndex={rowIndex === 0 ? 0 : -1}
      onFocus={() => {
        if (connection.exitKind === "proxy" && connection.countryCode) {
          onHoverRegion?.(connection.countryCode.toUpperCase());
        }
      }}
      onMouseEnter={() => {
        if (connection.exitKind === "proxy" && connection.countryCode) {
          onHoverRegion?.(connection.countryCode.toUpperCase());
        }
      }}
      onMouseLeave={() => onHoverRegion?.(null)}
    >
      <div className="conn-pass-head">
        {showSelect && (
          <label className="conn-pass-check">
            <input
              type="checkbox"
              aria-label={`选择连接 ${target}`}
              checked={selected}
              disabled={selectDisabled}
              onChange={onSelect}
            />
          </label>
        )}

        <span className="process-mark conn-process-orb" aria-hidden="true">
          {sourceName === "未知来源" ? "?" : sourceName.slice(0, 1).toUpperCase()}
        </span>

        <button
          type="button"
          className="conn-pass-trigger"
          onClick={onToggle}
          aria-expanded={expanded}
        >
          <span className="conn-pass-title-col">
            <strong title={target}>{target}</strong>
            <small title={connection.processPath || sourceName}>
              {sourceName} · {connection.network.toUpperCase()}
              {connection.destinationIp && connection.destinationIp !== target
                ? ` · ${connection.destinationIp}`
                : ""}
            </small>
          </span>

          <span className="conn-pass-traffic-col">
            <strong>↓ {formatBytes(connection.download)}</strong>
            <small>↑ {formatBytes(connection.upload)}</small>
          </span>

          <ChevronDown
            size={15}
            className={cx("connection-chevron", expanded && "open")}
          />
        </button>

        <button
          type="button"
          className="icon-button small conn-copy-target"
          onClick={() => void copyTarget()}
          aria-label={`复制目标 ${target}`}
          title="复制目标主机"
        >
          <Copy size={12.5} />
        </button>
      </div>

      <div className="conn-pass-route">
        <span className={cx("conn-exit-pill", exit.tone)} title={`${exit.node} · ${exit.detail}`}>
          <span className="conn-exit-code">{exit.mark}</span>
          <strong>{exit.node}</strong>
        </span>

        <ArrowRight size={12} className="conn-route-arrow" aria-hidden="true" />

        <span className="conn-rule-pill" title={connection.rulePayload || rule}>
          {rule}
          {connection.rulePayload ? ` · ${connection.rulePayload}` : ""}
        </span>

        {connection.outboundInterface && (
          <span
            className="conn-rule-pill"
            title={`出站网卡：${connection.outboundInterface}（${outboundInterfaceSourceLabel(connection.outboundInterfaceSource)}）`}
          >
            {connection.outboundInterface}
          </span>
        )}

        {closedAt ? (
          <span className="conn-pass-age conn-pass-closed-tag">
            已结束 · {formatRelative(closedAt)}
          </span>
        ) : connection.startedAt ? (
          <span className="conn-pass-age">
            {formatRelative(connection.startedAt)}
          </span>
        ) : null}
      </div>

      {expanded && (
        <div className="conn-pass-inspector">
          <div className="conn-chain-block">
            <span className="conn-inspector-label">内核代理链</span>
            <div className="conn-chain-strip">
              {connection.chains.length ? (
                connection.chains.map((hop, idx) => (
                  <span className="conn-chain-step" key={`${hop}-${idx}`}>
                    {idx > 0 && <ArrowRight size={11} aria-hidden="true" />}
                    <span className={cx("conn-chain-chip", idx === connection.chains.length - 1 && exit.tone)}>
                      {hop}
                    </span>
                  </span>
                ))
              ) : (
                <span className="conn-chain-chip">未提供</span>
              )}
            </div>
          </div>

          <div className="conn-facts-grid">
            <DetailFact label="来源地址" value={connection.source || "—"} />
            <DetailFact
              label="入站 / 协议"
              value={[
                connection.inboundName
                  ? `${connection.inboundName}${connection.inboundPort ? ` :${connection.inboundPort}` : ""}`
                  : null,
                `${inboundLabel(connection.inbound)} / ${connection.network.toUpperCase()}`,
              ]
                .filter(Boolean)
                .join(" · ")}
            />
            <DetailFact label="目标地址" value={destinationAddress(connection)} />
            <DetailFact
              label="出站网卡"
              value={
                connection.outboundInterface
                  ? `${connection.outboundInterface}（${outboundInterfaceSourceLabel(connection.outboundInterfaceSource)}）`
                  : outboundInterfaceSourceLabel(connection.outboundInterfaceSource)
              }
            />
            <DetailFact
              label="建立时间"
              value={connection.startedAt ? formatRelative(connection.startedAt) : "—"}
            />
            <DetailFact
              label="出口核验"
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

          <div className="conn-inspector-foot">
            <div className="conn-inspector-actions">
              {connection.host &&
                !connection.host.includes(":") &&
                !/^\d+\.\d+\.\d+\.\d+$/.test(connection.host) && (
                  <button
                    type="button"
                    className="button subtle tiny"
                    disabled={actionsDisabled}
                    onClick={() => onCreateRule("domain", connection.host)}
                  >
                    按域名创建规则
                  </button>
                )}
              {connection.destinationIp && (
                <button
                  type="button"
                  className="button subtle tiny"
                  disabled={actionsDisabled}
                  onClick={() =>
                    onCreateRule(
                      connection.destinationIp.includes(":") ? "ipCidr6" : "ipCidr",
                      `${connection.destinationIp}/${connection.destinationIp.includes(":") ? 128 : 32}`,
                    )
                  }
                >
                  按 IP 创建规则
                </button>
              )}
              {connection.sourceIp && !isLoopbackSourceIp(connection.sourceIp) && (
                <button
                  type="button"
                  className="button subtle tiny"
                  disabled={actionsDisabled}
                  onClick={() =>
                    onCreateRule(
                      "srcIpCidr",
                      `${connection.sourceIp}/${connection.sourceIp!.includes(":") ? 128 : 32}`,
                    )
                  }
                >
                  按来源 IP 创建规则
                </button>
              )}
              {connection.inboundName && (
                <button
                  type="button"
                  className="button subtle tiny"
                  disabled={actionsDisabled}
                  onClick={() => onCreateRule("inName", connection.inboundName!)}
                >
                  按入站名称创建规则
                </button>
              )}
              {(connection.processPath || connection.process) && (
                <>
                  <button
                    type="button"
                    className="button subtle tiny"
                    disabled={actionsDisabled}
                    onClick={() =>
                      onCreateRule(
                        connection.processPath ? "processPath" : "processName",
                        connection.processPath || connection.process!,
                      )
                    }
                  >
                    按进程创建规则
                  </button>
                  {!closedAt && (
                    <button
                      type="button"
                      className="button subtle tiny destructive"
                      disabled={actionsDisabled}
                      onClick={() =>
                        onCloseGroup({
                          kind: connection.processPath ? "processPath" : "processName",
                          value: connection.processPath || connection.process!,
                        })
                      }
                    >
                      结束此进程连接
                    </button>
                  )}
                </>
              )}
              {!closedAt &&
                connection.exitNode &&
                (connection.exitKind === "proxy" || connection.exitKind === "direct") && (
                <button
                  type="button"
                  className="button subtle tiny destructive"
                  disabled={actionsDisabled}
                  onClick={() =>
                    onCloseGroup({ kind: "node", value: connection.exitNode! })
                  }
                >
                  结束此节点连接
                </button>
              )}
              {!closedAt && connection.outboundInterface && (
                <button
                  type="button"
                  className="button subtle tiny destructive"
                  disabled={actionsDisabled}
                  onClick={() =>
                    onCloseGroup({
                      kind: "outboundInterface",
                      value: connection.outboundInterface!,
                    })
                  }
                >
                  结束此网卡连接
                </button>
              )}
              {!closedAt &&
                connection.sourceIp &&
                !isLoopbackSourceIp(connection.sourceIp) && (
                  <button
                    type="button"
                    className="button subtle tiny destructive"
                    disabled={actionsDisabled}
                    onClick={() =>
                      onCloseGroup({ kind: "sourceIp", value: connection.sourceIp! })
                    }
                  >
                    结束此来源连接
                  </button>
                )}
            </div>

            {!closedAt && (
              <div className="conn-inspector-close">
                <span>应用可能自动重连</span>
                <button
                  type="button"
                  className="button subtle tiny destructive"
                  disabled={closing}
                  onClick={onClose}
                >
                  {closing ? "正在结束…" : "结束此连接"}
                </button>
              </div>
            )}
          </div>
        </div>
      )}
    </article>
  );
}

function DetailFact({ label, value }: { label: string; value: string }) {
  return (
    <span className="conn-fact-tile">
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
    <div className="conn-path-strip">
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

function isLoopbackSourceIp(raw: string): boolean {
  const cleaned = raw.trim().replace(/^\[|\]$/g, "").toLowerCase();
  return (
    cleaned === "::1" ||
    cleaned === "localhost" ||
    cleaned.startsWith("127.") ||
    cleaned.startsWith("::ffff:127.")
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
    if (connection.exitNode) {
      return {
        mark: "NIC",
        node: connection.exitNode,
        detail: connection.outboundInterface
          ? `指定网卡直连 · ${connection.outboundInterface}`
          : "指定网卡直连",
        tone: "direct" as const,
      };
    }
    const ifaceHint = connection.outboundInterface
      ? `网卡 ${connection.outboundInterface}`
      : null;
    return {
      mark: directExit ? countryMark(directExit.countryCode) : "DIR",
      node: "直连",
      detail: directExit
        ? `${countryName(directExit.countryCode)} · ${directExit.ip}${ifaceHint ? ` · ${ifaceHint}` : ""}`
        : ifaceHint || "不经过代理节点",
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
    connection.inboundName,
    connection.source,
    connection.sourceIp,
    connection.network,
    connection.destinationIp,
    connection.destinationPort,
    connection.process,
    connection.processPath,
    connection.rule,
    connection.rulePayload,
    connection.exitNode,
    connection.outboundInterface,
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
