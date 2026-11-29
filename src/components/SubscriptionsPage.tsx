import OperationProgress from "./OperationProgress";
import { api } from "../api";
import type { ConfigurationCapacity, SubscriptionPreview } from "../types";
import { interactionState } from "../experience";
import { lazy, Suspense, useEffect, useId, useMemo, useRef, useState } from "react";
import {
  Check,
  ChevronRight,
  Copy,
  Filter,
  Pencil,
  Link2,
  Plus,
  RefreshCw,
  Rss,
  Search,
  Server,
  Trash2,
  TriangleAlert,
} from "lucide-react";
import type {
  ActionErrorHandler,
  NodeFilter,
  NodeView,
  NodeConfig,
  Snapshot,
  SubscriptionTraffic,
  SubscriptionView,
} from "../types";
import {
  countryName,
  cx,
  dateOnly,
  dateTime,
  formatBytes,
  countryMark,
  formatRelative,
  locationLine,
  protocolLabel,
} from "../utils";
import {
  clearSearchOnEscape,
  ConfirmDialog,
  Modal,
  SearchClearButton,
  Select,
  Spinner,
  Switch,
} from "./ui";

const NodeEditor = lazy(() => import("./NodeEditor"));

type RuleImportNoteParts = {
  summary: string;
  details: string[];
  raw: string;
};

function parseRuleImportNote(note?: string | null): RuleImportNoteParts | null {
  if (!note) return null;
  const lines = note
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  if (lines.length === 0) return null;
  return {
    summary: lines[0],
    details: lines.slice(1),
    raw: note,
  };
}

function formatSubscriptionHost(url?: string | null): string {
  if (!url) return "本地导入内容";
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
}

function formatCompactRuleSummary(summary: string): string {
  const parts = summary
    .split(/[;；]/)
    .map((part) => part.trim())
    .filter(Boolean);
  if (parts.length <= 1) return summary;
  let skipped = 0;
  const kept: string[] = [];
  for (const part of parts) {
    const skipMatch = /^跳过\s*(\d+)\s*条/.exec(part);
    if (skipMatch) {
      skipped += Number(skipMatch[1]);
      continue;
    }
    const mergedMatch = /^合并\s*(\d+)\s*条/.exec(part);
    if (mergedMatch) {
      kept.push(`合并 ${mergedMatch[1]}`);
      continue;
    }
    const waitDbMatch = /^(\d+)\s*条.*等待数据库/.exec(part);
    if (waitDbMatch) {
      kept.push(`${waitDbMatch[1]} 条待补充库`);
      continue;
    }
    kept.push(part);
  }
  if (skipped > 0) {
    const firstImportIdx = kept.findIndex((p) => p.startsWith("导入"));
    kept.splice(firstImportIdx >= 0 ? firstImportIdx + 1 : 0, 0, `跳过 ${skipped}`);
  }
  return kept.join(" · ");
}

function useSubscriptionPreview() {
  const owner = useRef({ active: false, job: null as string | null, token: null as string | null });
  const [operationId, setOperationId] = useState<string | null>(null);
  const [preview, setPreview] = useState<SubscriptionPreview | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const current = owner.current;
    current.active = true;
    return () => {
      current.active = false;
      if (current.job) void api.cancelOperation("subscription", current.job).catch(() => {});
      if (current.token) void api.discardSubscriptionPreview(current.token).catch(() => {});
      current.token = null;
    };
  }, []);
  const clear = () => {
    const token = owner.current.token;
    owner.current.token = null;
    setPreview(null); setError(null);
    if (token) void api.discardSubscriptionPreview(token).catch(cause => {
      if (owner.current.active) setError(String(cause));
    });
  };
  const prepare = async (request: (job: string) => Promise<SubscriptionPreview>) => {
    const current = owner.current;
    if (!current.active || current.job) return;
    const job = crypto.randomUUID();
    current.job = job; setOperationId(job); setError(null);
    try {
      const next = await request(job);
      // Cancellation can race with a completed request. Release its own token
      // even after the page or import dialog has already disappeared.
      if (!current.active) {
        await api.discardSubscriptionPreview(next.token);
        return;
      }
      current.token = next.token; setPreview(next);
    } catch (cause) {
      if (current.active) setError(String(cause));
    } finally {
      current.job = null;
      if (current.active) setOperationId(null);
    }
  };
  return { operationId, preview, error, setError, prepare, clear };
}

export default function SubscriptionsPage({
  snapshot,
  busy,
  onHoverRegions,
  onRefreshSubscription,
  onDeleteSubscription,
  onSetSubscriptionRuleImport,
  onSetSubscriptionEnabled,
  onSetSubscriptionAutoUpdate,
  onSetSubscriptionNodeFilter,
  onSaveNodeConfig,
  onAddManualLinks,
  onDeleteManualNode,
  onToast,
}: {
  snapshot: Snapshot;
  busy: string | null;
  onHoverRegions?: (codes: string[] | null) => void;
  onRefreshSubscription: (token: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onDeleteSubscription: (id: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onSetSubscriptionRuleImport: (
    id: string,
    enabled: boolean,
  ) => Promise<boolean>;
  onSetSubscriptionEnabled: (id: string, enabled: boolean, pauseProxy?: boolean, onError?: ActionErrorHandler) => Promise<boolean>;
  onSetSubscriptionAutoUpdate: (id: string, enabled: boolean) => Promise<boolean>;
  onSetSubscriptionNodeFilter: (
    id: string,
    filter: NodeFilter,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
  onSaveNodeConfig: (id: string | null, value: NodeConfig, onError?: ActionErrorHandler) => Promise<boolean>;
  onAddManualLinks: (
    links: string,
    name?: string,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
  onDeleteManualNode: (id: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onToast?: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const { operationId, preview: refreshPreview, error: refreshError, setError: setRefreshError, prepare, clear: closeRefresh } = useSubscriptionPreview();
  const [refreshing, setRefreshing] = useState<string | null>(null);
  const previewRefresh = async (id: string) => {
    if (refreshing) return;
    setRefreshing(id);
    try { await prepare(job => api.previewSubscription(id, job)); }
    finally { setRefreshing(null); }
  };
  const previewRefreshAll = async () => {
    if (refreshing) return;
    setRefreshing("__all__");
    try { await prepare(job => api.previewAllSubscriptions(job)); }
    finally { setRefreshing(null); }
  };
  const [subscriptionModal, setSubscriptionModal] = useState(false);
  const [manualModal, setManualModal] = useState(false);
  const [editingNode, setEditingNode] = useState<string | null>(null);
  const [filteringSource, setFilteringSource] = useState<SubscriptionView | null>(null);
  const [pausingSource, setPausingSource] = useState<SubscriptionView | null>(null);
  const [pauseError, setPauseError] = useState<string | null>(null);
  const [deletingSource, setDeletingSource] = useState<SubscriptionView | null>(
    null,
  );
  const [deletingNode, setDeletingNode] = useState<NodeView | null>(null);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [ruleDetailSourceId, setRuleDetailSourceId] = useState<string | null>(null);
  const ruleDetailSource = ruleDetailSourceId
    ? snapshot.subscriptions.find((source) => source.id === ruleDetailSourceId) ?? null
    : null;
  const ruleDetailNote = parseRuleImportNote(ruleDetailSource?.ruleImportNote);
  useEffect(() => {
    if (ruleDetailSourceId && !ruleDetailNote) {
      setRuleDetailSourceId(null);
    }
  }, [ruleDetailNote, ruleDetailSourceId]);
  const manualNodes = snapshot.nodes.filter((node) => node.manual);
  const totalRulesCount = snapshot.subscriptions.reduce(
    (sum, s) => sum + (s.importRules ? s.ruleCount : 0),
    0,
  );
  const latestUpdatedAt = useMemo(() => {
    let latest: string | null = null;
    for (const sub of snapshot.subscriptions) {
      if (sub.updatedAt && (!latest || Date.parse(sub.updatedAt) > Date.parse(latest))) {
        latest = sub.updatedAt;
      }
    }
    return latest;
  }, [snapshot.subscriptions]);
  const copySubscriptionUrl = async (url?: string | null) => {
    if (!url) return;
    try {
      await navigator.clipboard.writeText(url);
      onToast?.("订阅链接已复制", "success");
    } catch {
      onToast?.("复制失败", "error");
    }
  };
  const healthyNodesCount = useMemo(
    () => snapshot.nodes.filter((n) => n.available && Boolean(n.geo) && !n.probeError).length,
    [snapshot.nodes],
  );
  const bestLatencyMs = useMemo(() => {
    let best: number | null = null;
    for (const r of snapshot.regions) {
      if (r.bestLatencyMs != null && (best == null || r.bestLatencyMs < best)) {
        best = r.bestLatencyMs;
      }
    }
    return best;
  }, [snapshot.regions]);
  const coverageBySub = useMemo(() => {
    const map = new Map<string, { code: string; count: number; bestMs: number | null }[]>();
    const raw = new Map<string, Map<string, { count: number; bestMs: number | null }>>();
    for (const node of snapshot.nodes) {
      const subKey = node.subscriptionId || node.subscriptionName;
      const code = node.geo?.countryCode?.toUpperCase();
      if (!subKey || !code) continue;
      let regMap = raw.get(subKey);
      if (!regMap) {
        regMap = new Map();
        raw.set(subKey, regMap);
      }
      const prev = regMap.get(code) ?? { count: 0, bestMs: null };
      prev.count += 1;
      if (node.latencyMs != null && !node.probeError && (prev.bestMs == null || node.latencyMs < prev.bestMs)) {
        prev.bestMs = node.latencyMs;
      }
      regMap.set(code, prev);
    }
    for (const [subKey, regMap] of raw.entries()) {
      map.set(
        subKey,
        [...regMap.entries()]
          .sort((a, b) => b[1].count - a[1].count || (a[1].bestMs ?? 99999) - (b[1].bestMs ?? 99999))
          .map(([code, stat]) => ({ code, count: stat.count, bestMs: stat.bestMs })),
      );
    }
    return map;
  }, [snapshot.nodes]);
  const topRegionNames = useMemo(
    () =>
      [...snapshot.regions]
        .sort(
          (a, b) =>
            (a.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) -
              (b.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) ||
            b.nodeCount - a.nodeCount,
        )
        .slice(0, 3)
        .map((r) => countryName(r.code))
        .join(" · "),
    [snapshot.regions],
  );
  const coveredRegionsCount = snapshot.regions.length;
  const refreshableCount = snapshot.subscriptions.filter((s) => s.enabled && Boolean(s.url)).length;
  const { routingBusy, foregroundScan } = interactionState(snapshot, busy);
  const controlsDisabled = routingBusy || refreshing !== null;

  useEffect(() => () => { onHoverRegions?.(null); }, [onHoverRegions]);

  return (
    <div className="page subscriptions-page">
      <div className="hz-panorama-head subs-panorama-head">
        <div className="hz-hero-bar">
          <div className="hz-hero-left">
            <div className="hz-hero-kicker">
              <i className={cx("hz-kicker-dot", snapshot.subscriptions.length > 0 && "live")} aria-hidden="true" />
              <span>
                {snapshot.subscriptions.length > 0
                  ? `${snapshot.subscriptions.length} 个订阅源${latestUpdatedAt ? ` · 最近更新于 ${formatRelative(latestUpdatedAt)}` : ""}`
                  : "导入远程订阅或添加手动节点"}
              </span>
            </div>
            <div className="hz-hero-headline">
              <h1>订阅</h1>
            </div>
          </div>

          <div className="hz-hero-actions">
            {refreshableCount >= 2 && (
              <button
                className="button subtle"
                type="button"
                onClick={() => void previewRefreshAll()}
                disabled={controlsDisabled}
                title="下载并预览全部已启用的远端订阅更新"
              >
                {refreshing === "__all__" ? <Spinner size={15} /> : <RefreshCw size={15} />}
                全部刷新
              </button>
            )}
            <button
              className="button subtle"
              type="button"
              aria-label="手动添加节点"
              onClick={() => setManualModal(true)}
              disabled={controlsDisabled}
              title={foregroundScan ? "节点检测完成后再修改节点" : undefined}
            >
              <Server size={16} />
              手动节点
            </button>
            <button
              className="button primary"
              type="button"
              onClick={() => setSubscriptionModal(true)}
              disabled={controlsDisabled}
              title={foregroundScan ? "节点检测完成后再修改订阅" : undefined}
            >
              <Plus size={16} />
              添加订阅
            </button>
          </div>
        </div>
      </div>

      {operationId && <OperationProgress kind="subscription" id={operationId} />}
      {refreshError && !refreshPreview && <p className="form-error" role="alert">{refreshError}</p>}

      {foregroundScan && (
        <div className="inline-notice">
          <TriangleAlert size={15} />
          节点检测正在进行，完成前暂时不能修改订阅或手动节点。
        </div>
      )}

      {refreshPreview && (
        <Modal
          className="subscription-preview"
          title={refreshPreview.sources?.length ? "全部订阅更新预览" : "订阅更新预览"}
          description={
            refreshPreview.sources?.length
              ? `${refreshPreview.note} · 5 分钟内有效。`
              : `${refreshPreview.sourceName} · 确认后应用本次下载内容，5 分钟内有效。`
          }
          onClose={() => { if (!busy) closeRefresh(); }}
          footer={
            <>
              <button className="button ghost" disabled={Boolean(busy)} onClick={closeRefresh}>取消</button>
              <button
                className="button primary"
                disabled={
                  controlsDisabled ||
                  (Boolean(refreshPreview.sources?.length) &&
                    refreshPreview.sources!.every((s) => s.status === "failed"))
                }
                onClick={async () => {
                  const ok = await onRefreshSubscription(refreshPreview.token, setRefreshError);
                  if (ok) closeRefresh();
                }}
              >
                确认更新
              </button>
            </>
          }
        >
          <SubscriptionRefreshPreview preview={refreshPreview} />
          {refreshError && <p className="form-error" role="alert">{refreshError}</p>}
        </Modal>
      )}
      <div className="sources-stage">
        <div className="subs-kpi-strip">
          <div className="subs-kpi-tile">
            <span>覆盖地区</span>
            <strong>{coveredRegionsCount} 个</strong>
            <small>{topRegionNames || "完成节点核验后绘制全局版图"}</small>
          </div>
          <div className="subs-kpi-tile">
            <span>在线可用线路</span>
            <strong>
              {healthyNodesCount}
              <em>/ {snapshot.nodes.length}</em>
            </strong>
            <small>{bestLatencyMs != null ? `最快响应 ${bestLatencyMs} ms` : "等待测速"}</small>
          </div>
          <div className="subs-kpi-tile">
            <span>订阅导入规则</span>
            <strong>{totalRulesCount} 条</strong>
            <small>{refreshableCount > 0 ? `${refreshableCount} 个活跃自动更新源` : `${snapshot.subscriptions.length} 个订阅源`}</small>
          </div>
          {manualNodes.length === 0 ? (
            <button
              type="button"
              className="subs-kpi-tile interactive"
              disabled={controlsDisabled}
              onClick={() => setManualModal(true)}
            >
              <span>自建手动节点</span>
              <strong>0 个</strong>
              <small>点击快速导入分享链接或配置</small>
            </button>
          ) : (
            <div className="subs-kpi-tile">
              <span>自建手动节点</span>
              <strong>{manualNodes.length} 个</strong>
              <small>独立参数维护</small>
            </div>
          )}
        </div>

        <section className="sources-section">
          <div className="hz0-section-head">
            <h2>
              订阅源 <span className="hz0-section-count">{snapshot.subscriptions.length}</span>
            </h2>
          </div>
          {snapshot.subscriptions.length === 0 ? (
            <button
              className="ledger-empty"
              type="button"
              onClick={() => setSubscriptionModal(true)}
              disabled={controlsDisabled}
            >
              <Rss size={22} />
              <span>
                <strong>还没有订阅源</strong>
                <small>支持 Clash/Mihomo YAML、Base64 与分享链接</small>
              </span>
              <em className="ledger-empty-cta">
                <Plus size={13} aria-hidden="true" />
                添加订阅
              </em>
            </button>
          ) : (
            <div className="source-list">
              {snapshot.subscriptions.map((source) => {
                const ruleNoteParts = parseRuleImportNote(source.ruleImportNote);
                const subRegions =
                  coverageBySub.get(source.id) ??
                  coverageBySub.get(source.name) ??
                  [];
                return (
                <article
                  className={cx("source-pass-card", !source.enabled && "source-paused")}
                  key={source.id}
                  onMouseEnter={() => {
                    if (subRegions.length) {
                      onHoverRegions?.(subRegions.map((r) => r.code));
                    }
                  }}
                  onMouseLeave={() => onHoverRegions?.(null)}
                >
                  <div className="source-pass-head">
                    <div className="source-pass-lead">
                      <div className={cx("source-pass-orb", source.enabled && !source.lastError && "ready", source.lastError && "error")}>
                        <Rss size={18} />
                      </div>
                      <div className="source-pass-title-wrap">
                        <div className="source-title-line">
                          <strong title={source.name}>{source.name}</strong>
                          <span className="source-node-count">
                            {source.nodeCount} 节点
                            {source.importRules ? ` · ${source.ruleCount} 规则` : ""}
                          </span>
                          {(source.nodeFilter?.excludeInfoNodes || source.nodeFilter?.excludePattern) && (
                            <span
                              className="source-filter-tag"
                              title={[
                                source.nodeFilter.excludeInfoNodes ? "已开启信息节点过滤" : null,
                                source.nodeFilter.excludePattern ? `自定义排除：${source.nodeFilter.excludePattern}` : null,
                              ].filter(Boolean).join(" · ")}
                            >
                              <Filter size={11} aria-hidden="true" />
                              已设过滤
                            </span>
                          )}
                          <span className={cx("source-pass-status", !source.enabled ? "paused" : source.lastError ? "error" : "ready")}>
                            {!source.enabled ? "已停用" : source.lastError ? "更新异常" : "运行正常"}
                          </span>
                        </div>
                        <div className="source-meta" title={`创建于 ${dateTime(source.createdAt)}`}>
                          <span>更新于 {formatRelative(source.updatedAt)}</span>
                          {source.checkedAt && formatRelative(source.checkedAt) !== formatRelative(source.updatedAt) && (
                            <span>检查于 {formatRelative(source.checkedAt)}</span>
                          )}
                          <span className="source-url" title={source.url || "本地粘贴的订阅内容"}>
                            {formatSubscriptionHost(source.url)}
                          </span>
                        </div>
                      </div>
                    </div>

                    <div className="source-actions">
                      {source.url && (
                        <button
                          className="icon-button small"
                          type="button"
                          onClick={() => void copySubscriptionUrl(source.url)}
                          title="复制完整订阅链接"
                          aria-label="复制订阅链接"
                        >
                          <Copy size={14} />
                        </button>
                      )}
                      <button
                        className="icon-button small"
                        type="button"
                        disabled={controlsDisabled}
                        onClick={() => setFilteringSource(source)}
                        title="节点过滤规则"
                        aria-label="节点过滤"
                      >
                        <Filter size={15} />
                      </button>
                      <button
                        className="icon-button small"
                        type="button"
                        disabled={controlsDisabled || refreshing !== null}
                        onClick={() => void previewRefresh(source.id)}
                        title="刷新订阅"
                        aria-label="刷新订阅"
                      >
                        {refreshing === source.id ? (
                          <Spinner size={15} />
                        ) : (
                          <RefreshCw size={15} />
                        )}
                      </button>
                      <button
                        className="icon-button small danger-hover"
                        type="button"
                        disabled={controlsDisabled}
                        onClick={() => { setDeleteError(null); setDeletingSource(source); }}
                        title="删除订阅"
                        aria-label="删除订阅"
                      >
                        <Trash2 size={15} />
                      </button>
                    </div>
                  </div>

                  {(subRegions.length > 0 || source.lastError || source.traffic || ruleNoteParts || source.refreshNote) && (
                    <div className="source-pass-body">
                      {subRegions.length > 0 && (
                        <div className="source-coverage-chips" aria-label={`${source.name} 覆盖地区`}>
                          {subRegions.slice(0, 8).map((reg) => (
                            <span className="source-cov-chip" key={reg.code}>
                              <b>{countryMark(reg.code)}</b>
                              <span>{countryName(reg.code)}</span>
                              <em>{reg.count}</em>
                            </span>
                          ))}
                          {subRegions.length > 8 && (
                            <span className="source-cov-more">+{subRegions.length - 8} 地区</span>
                          )}
                        </div>
                      )}
                      {source.lastError && (
                        <div className="source-pass-alert" role="alert">
                          <div className="source-pass-alert-copy">
                            <TriangleAlert size={13} aria-hidden="true" />
                            <span>{source.lastError}</span>
                          </div>
                          <button
                            type="button"
                            className="button subtle tiny source-pass-retry"
                            disabled={controlsDisabled || refreshing !== null}
                            onClick={() => void previewRefresh(source.id)}
                          >
                            {refreshing === source.id ? <Spinner size={12} /> : <RefreshCw size={12} />}
                            重试刷新
                          </button>
                        </div>
                      )}
                      {source.traffic && (
                        <SubscriptionTrafficMeter traffic={source.traffic} />
                      )}
                      {ruleNoteParts && (
                        <div className="source-rule-summary">
                          <span className="source-rule-summary-text" title={ruleNoteParts.summary}>
                            {formatCompactRuleSummary(ruleNoteParts.summary)}
                          </span>
                          {ruleNoteParts.details.length > 0 && (
                            <button
                              className="text-button source-rule-detail-btn"
                              type="button"
                              onClick={() => setRuleDetailSourceId(source.id)}
                            >
                              查看详情 · {ruleNoteParts.details.length} 条
                            </button>
                          )}
                        </div>
                      )}
                      {source.refreshNote && <p className="source-refresh-note">{source.refreshNote}</p>}
                    </div>
                  )}

                  <div className="source-pass-deck">
                    <div className="source-toggles-strip">
                      <label
                        className="source-toggle-item"
                        title={
                          source.enabled
                            ? "节点按地区共同参与自动选择"
                            : "来源已停用，保留节点与规则"
                        }
                      >
                        <span>参与出口</span>
                        <Switch
                          checked={source.enabled}
                          onChange={(enabled) => {
                            if (enabled) void onSetSubscriptionEnabled(source.id, true);
                            else {
                              setPauseError(null);
                              setPausingSource(source);
                            }
                          }}
                          disabled={controlsDisabled}
                          label={`${source.name} 参与出口`}
                        />
                      </label>
                      <label
                        className="source-toggle-item"
                        title={
                          !source.url
                            ? "粘贴内容无更新地址，仅支持手动维护"
                            : !source.autoUpdate
                              ? "仅手动刷新；不支持自动更新的订阅请关闭"
                              : !snapshot.maintenance.subscriptionsEnabled
                                ? "已开启，等待全局订阅自动更新开启"
                                : !source.enabled
                                  ? "已开启，来源停用期间暂停更新"
                                  : `每 ${snapshot.maintenance.subscriptionHours} 小时自动检查更新`
                        }
                      >
                        <span>自动更新</span>
                        <Switch
                          checked={source.autoUpdate}
                          onChange={(enabled) =>
                            void onSetSubscriptionAutoUpdate(source.id, enabled)
                          }
                          disabled={controlsDisabled || !source.url}
                          label={`${source.name} 自动更新`}
                        />
                      </label>
                      <label
                        className="source-toggle-item"
                        title={
                          source.importRules
                            ? "更新订阅时同步导入规则"
                            : "关闭时只更新节点，不导入规则"
                        }
                      >
                        <span>订阅规则</span>
                        <Switch
                          checked={source.importRules}
                          onChange={(enabled) =>
                            onSetSubscriptionRuleImport(source.id, enabled)
                          }
                          disabled={controlsDisabled}
                          label={`${source.name} 订阅规则导入`}
                        />
                      </label>
                    </div>
                  </div>
                </article>
                );
              })}
            </div>
          )}
        </section>

        <section className="manual-section">
          <div className="hz0-section-head">
            <h2>
              手动节点 <span className="hz0-section-count">{manualNodes.length}</span>
            </h2>
          </div>
          <div className={manualNodes.length === 0 ? "manual-empty-wrap" : "manual-list manual-grid"}>
            {manualNodes.length === 0 ? (
              <button
                className="manual-empty-bar"
                type="button"
                onClick={() => setManualModal(true)}
                disabled={controlsDisabled}
              >
                <span className="manual-empty-lead">
                  <span className="manual-empty-icon" aria-hidden="true">
                    <Server size={18} />
                  </span>
                  <span className="manual-empty-copy">
                    <strong>没有手动节点</strong>
                    <small>填写协议参数，或直接粘贴分享链接</small>
                  </span>
                </span>
                <em className="manual-empty-cta">
                  <Plus size={13} aria-hidden="true" />
                  添加节点
                </em>
              </button>
            ) : (
              manualNodes.map((node) => (
                <article className="manual-pass" key={node.id}>
                  <div className="manual-pass-head">
                    <span className="manual-flag">
                      {node.geo ? countryMark(node.geo.countryCode) : <Server size={14} />}
                    </span>
                    <div className="manual-name">
                      <strong title={node.name}>{node.name}</strong>
                      <span>
                        {protocolLabel(node.protocol)} · {node.server}:{node.port}
                      </span>
                    </div>
                    {node.selected && (
                      <span className="selected-label">
                        <Check size={11} />
                        {snapshot.connection.connected ? "当前出口" : "已选出口"}
                      </span>
                    )}
                  </div>
                  <div className="manual-pass-foot">
                    <div className="manual-location">
                      <strong>
                        {node.geo
                          ? `${locationLine(node)}${node.probeError ? " · 历史结果" : ""}`
                          : node.probeError
                            ? "核验失败"
                            : "尚未核验真实归属地"}
                      </strong>
                    </div>
                    <div className="manual-actions">
                      <button
                        className="icon-button small"
                        type="button"
                        disabled={controlsDisabled}
                        onClick={() => { setEditingNode(node.id); setManualModal(true); }}
                        aria-label={`编辑${node.name}`}
                      >
                        <Pencil size={14} />
                      </button>
                      <button
                        className="icon-button small danger-hover"
                        type="button"
                        disabled={controlsDisabled}
                        onClick={() => { setDeleteError(null); setDeletingNode(node); }}
                        aria-label="删除手动节点"
                      >
                        <Trash2 size={14} />
                      </button>
                    </div>
                  </div>
                </article>
              ))
            )}
          </div>
        </section>
      </div>

      {subscriptionModal && (
        <SubscriptionModal
          busy={busy === "apply-subscription"}
          onClose={() => setSubscriptionModal(false)}
          onApply={async (token, onError) => {
            const ok = await onRefreshSubscription(token, onError);
            if (ok) setSubscriptionModal(false);
            return ok;
          }}
        />
      )}

      {manualModal && (
        <Suspense fallback={<span role="status">正在打开节点编辑器…</span>}><NodeEditor nodeId={editingNode} busy={busy === "manual"}
          onClose={() => { setManualModal(false); setEditingNode(null); }}
          onSave={async (value, onError) => {
            const ok = await onSaveNodeConfig(editingNode, value, onError);
            if (ok) { setManualModal(false); setEditingNode(null); } return ok;
          }}
          onLinks={async (links, onError) => { const ok = await onAddManualLinks(links, undefined, onError); if (ok) setManualModal(false); return ok; }} /></Suspense>
      )}

      {pausingSource && <Modal title="停用订阅来源？" description={`「${pausingSource.name}」的 ${pausingSource.nodeCount} 个节点和 ${pausingSource.ruleCount} 条来源规则会暂停，数据继续保留。`} onClose={() => { if (!busy) setPausingSource(null); }} footer={<>
        <button className="button ghost" disabled={Boolean(busy)} onClick={() => setPausingSource(null)}>取消</button>
        <button className="button subtle" disabled={controlsDisabled} onClick={async () => {
          setPauseError(null);
          if (await onSetSubscriptionEnabled(pausingSource.id, false, true, setPauseError)) setPausingSource(null);
        }}>切换直连并停用</button>
        <button className="button primary" disabled={controlsDisabled} onClick={async () => {
          setPauseError(null);
          if (await onSetSubscriptionEnabled(pausingSource.id, false, false, setPauseError)) setPausingSource(null);
        }}>停用来源</button>
      </>}><p className="settings-explanation">其它启用来源会继续提供同地区线路。若当前地区没有剩余线路，当前连接会保留并拒绝此操作；你也可以明确切换直连后停用。</p>{pauseError && <div className="form-error" role="alert">{pauseError}</div>}</Modal>}
      {deletingSource && (
        <ConfirmDialog
          title="删除订阅源？"
          description={`将移除「${deletingSource.name}」及其 ${deletingSource.nodeCount} 个节点${
            deletingSource.importRules
              ? `、${deletingSource.ruleCount} 条订阅规则`
              : ""
          }，相关本地节点规则也会删除。`}
          confirmLabel="删除订阅"
          danger
          busy={busy === "delete"}
          error={deleteError}
          onClose={() => setDeletingSource(null)}
          onConfirm={async () => {
            setDeleteError(null);
            const ok = await onDeleteSubscription(deletingSource.id, setDeleteError);
            if (ok) setDeletingSource(null);
          }}
        />
      )}

      {deletingNode && (
        <ConfirmDialog
          title="删除手动节点？"
          description={`将移除「${deletingNode.name}」，如果它被规则引用，相关规则也会删除。`}
          confirmLabel="删除节点"
          danger
          busy={busy === "delete"}
          error={deleteError}
          onClose={() => setDeletingNode(null)}
          onConfirm={async () => {
            setDeleteError(null);
            const ok = await onDeleteManualNode(deletingNode.id, setDeleteError);
            if (ok) setDeletingNode(null);
          }}
        />
      )}

      {ruleDetailSource && ruleDetailNote && ruleDetailNote.details.length > 0 && (
        <RuleImportDetailModal
          source={ruleDetailSource}
          note={ruleDetailNote}
          onClose={() => setRuleDetailSourceId(null)}
        />
      )}

      {filteringSource && (
        <NodeFilterModal
          source={filteringSource}
          busy={controlsDisabled || busy === `source-filter:${filteringSource.id}`}
          onClose={() => setFilteringSource(null)}
          onSave={async (filter, onError, refreshAfter) => {
            const ok = await onSetSubscriptionNodeFilter(filteringSource.id, filter, onError);
            if (!ok) return;
            const id = filteringSource.id;
            setFilteringSource(null);
            if (refreshAfter) {
              void previewRefresh(id);
            }
          }}
        />
      )}
    </div>
  );
}

function SubscriptionTrafficMeter({
  traffic,
}: {
  traffic: SubscriptionTraffic;
}) {
  const total = traffic.totalBytes ?? null;
  const remaining = traffic.remainingBytes ?? null;
  const percent =
    total && total > 0
      ? Math.min(100, Math.max(0, (traffic.usedBytes / total) * 100))
      : 0;
  const expired = traffic.expiresAt
    ? new Date(traffic.expiresAt).getTime() < Date.now()
    : false;
  const tone = expired
    ? "critical"
    : total == null
      ? "unlimited"
      : percent >= 90
        ? "critical"
        : percent >= 70
          ? "warning"
          : "healthy";
  return (
    <div
      className={cx("source-traffic", tone)}
      title={`上传 ${formatBytes(traffic.uploadBytes)} · 下载 ${formatBytes(traffic.downloadBytes)}`}
    >
      <div className="source-traffic-head">
        <span>
          剩余{" "}
          <strong>{total == null ? "未提供" : formatBytes(remaining)}</strong>
        </span>
        <small>{total == null ? "服务商未提供总额度" : `共 ${formatBytes(total)}`}</small>
      </div>
      {total != null && (
        <div className="source-traffic-track" aria-hidden="true">
          <span style={{ width: `${percent}%` }} />
        </div>
      )}
      <div className="source-traffic-meta">
        <span>已用 {formatBytes(traffic.usedBytes)}</span>
        <span>
          {traffic.expiresAt
            ? `${expired ? "已到期" : "到期"} ${dateOnly(traffic.expiresAt)}`
            : "未提供到期时间"}
        </span>
      </div>
    </div>
  );
}

function SubscriptionModal({
  busy: externalBusy,
  onClose,
  onApply,
}: {
  busy: boolean;
  onClose: () => void;
  onApply: (
    token: string,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
}) {
  const { operationId, preview, error, setError, prepare, clear } = useSubscriptionPreview();
  const busy = externalBusy || operationId !== null;
  const [mode, setMode] = useState<"url" | "content">("url");
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [content, setContent] = useState("");
  const [importRules, setImportRules] = useState(true);
  const [autoUpdate, setAutoUpdate] = useState(true);
  const [excludeInfoNodes, setExcludeInfoNodes] = useState(true);
  const [excludePattern, setExcludePattern] = useState("");
  const errorId = useId();

  const submit = async () => {
    setError(null);
    if (mode === "url" && !url.trim()) {
      setError("请输入订阅链接");
      document.getElementById(`${errorId}-value`)?.focus();
      return;
    }
    if (mode === "content" && !content.trim()) {
      setError("请粘贴订阅内容");
      document.getElementById(`${errorId}-value`)?.focus();
      return;
    }
    if (busy) return;
    await prepare(job => api.previewNewSubscription(
      {
        name: name.trim() || null,
        url: mode === "url" ? url.trim() : null,
        content: mode === "content" ? content : null,
        importRules,
        autoUpdate: mode === "url" && autoUpdate,
        nodeFilter: {
          excludeInfoNodes,
          excludePattern: excludePattern.trim() || null,
        },
      }, job,
    ));
  };

  return (
    <Modal
      title={preview ? "订阅导入预览" : "添加订阅"}
      description={preview ? `${preview.sourceName || "订阅"} · 确认后导入到本机。` : "订阅会保存在本机，节点密码不会发送到任何第三方服务。"}
      className={preview ? "subscription-preview" : undefined}
      onClose={() => { if (busy) return; clear(); onClose(); }}
      footer={
        <>
          <button className="button ghost" type="button" disabled={busy} onClick={() => {
            if (preview) clear();
            else onClose();
          }}>{preview ? "返回修改" : "取消"}</button>
          <button
            className="button primary"
            type="button"
            onClick={() => preview ? void onApply(preview.token, setError) : void submit()}
            disabled={busy}
          >
            {busy ? <Spinner /> : <Plus size={16} />}
            {preview ? "确认导入" : mode === "url" ? "下载并预览" : "解析并预览"}
          </button>
        </>
      }
    >
      {operationId && <OperationProgress kind="subscription" id={operationId} />}
      {preview ? <div className="subscription-import-preview">
        <div className="preview-summary import-summary">
          <div className="preview-stat success">
            <span>新增节点</span>
            <strong>+{preview.added.length}</strong>
          </div>
          {Boolean(preview.filtered?.length) && (
            <div className="preview-stat muted">
              <span>已过滤</span>
              <strong>{preview.filtered!.length}</strong>
            </div>
          )}
          <div className="preview-stat info">
            <span>订阅规则</span>
            <strong>{preview.rulesBefore}<i>→</i>{preview.rulesAfter}</strong>
          </div>
        </div>
        {preview.note && <p className="preview-note">{preview.note}</p>}
        {preview.capacity && <CapacitySummary capacity={preview.capacity} />}
        <div className="preview-changes">
          <details className="preview-change">
            <summary>
              <span>节点列表</span>
              <em>{preview.added.length}</em>
              <ChevronRight size={14} aria-hidden="true" />
            </summary>
            <ul>
              {preview.added.slice(0, 100).map((name, index) => <li key={`${name}-${index}`}>{name}</li>)}
            </ul>
            {preview.added.length > 100 && <p>仅展示前 100 个节点</p>}
          </details>
          {Boolean(preview.filtered?.length) && (
            <details className="preview-change">
              <summary>
                <span>已过滤节点</span>
                <em>{preview.filtered!.length}</em>
                <ChevronRight size={14} aria-hidden="true" />
              </summary>
              <ul>
                {preview.filtered!.slice(0, 100).map((name, index) => <li key={`${name}-${index}`}>{name}</li>)}
              </ul>
              {preview.filtered!.length > 100 && <p>仅展示前 100 个节点</p>}
            </details>
          )}
          {preview.ruleNote && <RuleImportLog note={preview.ruleNote} label="规则与资源导入详情" />}
        </div>
        <p className="preview-note">预览有效期为 5 分钟。配置变化后需返回重新预览。</p>
        {error && <p className="form-error" role="alert">{error}</p>}
      </div> : <fieldset className="form-grid subscription-input" disabled={busy}>
        <div className="field full">
          <span>导入方式</span>
          <div className="target-tabs">
            <button
              type="button"
              className={cx(mode === "url" && "active")}
              aria-pressed={mode === "url"}
              onClick={() => {
                setMode("url");
                setError(null);
              }}
            >
              订阅链接
            </button>
            <button
              type="button"
              className={cx(mode === "content" && "active")}
              aria-pressed={mode === "content"}
              onClick={() => {
                setMode("content");
                setError(null);
              }}
            >
              粘贴内容
            </button>
          </div>
        </div>
        <label className="field full">
          <span>
            名称 <em>可选</em>
          </span>
          <input
            value={name}
            onChange={(event) => setName(event.target.value)}
            placeholder="例如：日常使用"
          />
        </label>
        {mode === "url" ? (
          <label className="field full">
            <span>订阅链接</span>
            <div className="input-with-icon">
              <Link2 size={16} />
              <input
                id={`${errorId}-value`}
                aria-invalid={Boolean(error)}
                aria-describedby={error ? errorId : undefined}
                value={url}
                onChange={(event) => setUrl(event.target.value)}
                placeholder="https://example.com/api/v1/client/subscribe?token=..."
                autoFocus
              />
            </div>
            {error && (
              <small className="field-error" role="alert" id={errorId}>
                {error}
              </small>
            )}
            <small>
              首次导入会直接下载；如果链接失效，可以改用“粘贴内容”。
            </small>
          </label>
        ) : (
          <label className="field full">
            <span>订阅内容</span>
            <textarea
              id={`${errorId}-value`}
              aria-invalid={Boolean(error)}
              aria-describedby={error ? errorId : undefined}
              value={content}
              onChange={(event) => setContent(event.target.value)}
              placeholder="粘贴 Clash/Mihomo YAML，或 Base64/纯文本分享链接..."
              rows={8}
              autoFocus
            />
            {error && (
              <small className="field-error" role="alert" id={errorId}>
                {error}
              </small>
            )}
          </label>
        )}
        {mode === "url" && <div className="field full inline-field">
          <div><span>自动更新</span><small>按全局更新周期自动检查；不支持自动更新的订阅请关闭，之后仍可手动刷新。</small></div>
          <Switch checked={autoUpdate} onChange={setAutoUpdate} label="新订阅自动更新" />
        </div>}
        <div className="field full inline-field">
          <div>
            <span>导入订阅规则</span>
            <small>
              保留域名/IP 条件；兜底 MATCH
              和不支持的规则会跳过，代理组目标使用当前默认代理出口。
            </small>
          </div>
          <Switch
            checked={importRules}
            onChange={setImportRules}
            label="导入订阅规则"
          />
        </div>
        <div className="field full inline-field">
          <div>
            <span>过滤信息提示节点</span>
            <small>自动跳过“剩余流量 / 到期 / 官网 / 群组”等非线路提示条目。</small>
          </div>
          <Switch
            checked={excludeInfoNodes}
            onChange={setExcludeInfoNodes}
            label="过滤信息提示节点"
          />
        </div>
        <label className="field full">
          <span>
            自定义排除规则 <em>可选</em>
          </span>
          <input
            value={excludePattern}
            onChange={(event) => setExcludePattern(event.target.value)}
            placeholder="关键词用 | 或逗号分隔，或使用 /正则/"
            aria-label="自定义排除规则"
          />
        </label>
        <div className="format-note">
          <strong>支持格式</strong>
          <span>Clash/Mihomo YAML · Base64 URI 列表 · 纯文本分享链接</span>
          <span>
            SS / SSR / VMess / VLESS / Trojan / Hysteria / Hysteria2 / TUIC /
            AnyTLS / Snell
          </span>
        </div>
      </fieldset>}
    </Modal>
  );
}

function useCopyFeedback() {
  const [copied, setCopied] = useState(false);
  const copyTimer = useRef<number | null>(null);
  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      if (copyTimer.current) window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopied(false), 1600);
    } catch {
      setCopied(false);
    }
  };
  useEffect(() => () => {
    if (copyTimer.current) window.clearTimeout(copyTimer.current);
  }, []);
  return { copied, copy };
}

function RuleImportDetailModal({
  source,
  note,
  onClose,
}: {
  source: SubscriptionView;
  note: RuleImportNoteParts;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const { copied, copy } = useCopyFeedback();
  const trimmed = query.trim();
  const needle = trimmed.toLowerCase();
  const filtered = useMemo(
    () =>
      needle
        ? note.details.filter((line) => line.toLowerCase().includes(needle))
        : note.details,
    [note.details, needle],
  );

  return (
    <Modal
      className="rule-detail-modal"
      title="规则导入详情"
      description={`${source.name} · ${note.summary}`}
      onClose={onClose}
      footer={
        <button className="button primary" type="button" onClick={onClose}>
          关闭
        </button>
      }
    >
      <div className="rule-detail-toolbar">
        <div className="rule-detail-search">
          <Search size={14} aria-hidden="true" />
          <input
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) =>
              clearSearchOnEscape(event, query, () => setQuery(""))
            }
            placeholder="筛选规则、域名或原因…"
            aria-label="筛选规则导入详情"
          />
          <SearchClearButton
            value={query}
            onClear={() => setQuery("")}
            label="清除筛选"
          />
        </div>
        <div className="rule-detail-actions">
          <span className="rule-detail-count">
            {needle
              ? `${filtered.length} / ${note.details.length} 条`
              : `共 ${note.details.length} 条`}
          </span>
          <button
            className="text-button"
            type="button"
            onClick={() => void copy(note.raw)}
          >
            {copied ? <Check size={13} aria-hidden="true" /> : <Copy size={13} aria-hidden="true" />}
            {copied ? "已复制" : "复制日志"}
          </button>
        </div>
      </div>
      {filtered.length === 0 ? (
        <p className="rule-detail-empty">没有匹配「{trimmed}」的详情记录</p>
      ) : (
        <pre className="log-view rule-detail-log">{filtered.join("\n")}</pre>
      )}
    </Modal>
  );
}

function RuleImportLog({ note, label }: { note: string; label: string }) {
  const { copied, copy } = useCopyFeedback();
  const lines = note.split("\n").length;
  return (
    <details className="preview-change">
      <summary>
        <span>{label}</span>
        <em>{lines} 行</em>
        <ChevronRight size={14} aria-hidden="true" />
      </summary>
      <div className="preview-log-tools">
        <span>导入日志</span>
        <button className="text-button" type="button" onClick={() => void copy(note)}>
          {copied ? <Check size={12} aria-hidden="true" /> : <Copy size={12} aria-hidden="true" />}
          {copied ? "已复制" : "复制日志"}
        </button>
      </div>
      <pre className="log-view">{note}</pre>
    </details>
  );
}

function NodeFilterModal({
  source,
  busy,
  onClose,
  onSave,
}: {
  source: SubscriptionView;
  busy: boolean;
  onClose: () => void;
  onSave: (
    filter: NodeFilter,
    onError: ActionErrorHandler,
    refreshAfter: boolean,
  ) => Promise<void>;
}) {
  const [excludeInfoNodes, setExcludeInfoNodes] = useState(
    source.nodeFilter?.excludeInfoNodes ?? false,
  );
  const [excludePattern, setExcludePattern] = useState(
    source.nodeFilter?.excludePattern ?? "",
  );
  const [error, setError] = useState<string | null>(null);
  const payload = (): NodeFilter => ({
    excludeInfoNodes,
    excludePattern: excludePattern.trim() || null,
  });

  return (
    <Modal
      title="节点过滤规则"
      description={`${source.name} · 保存后可在下次刷新或立即刷新时应用。`}
      onClose={() => { if (!busy) onClose(); }}
      footer={
        <>
          <button className="button ghost" type="button" disabled={busy} onClick={onClose}>
            取消
          </button>
          <button
            className="button subtle"
            type="button"
            disabled={busy}
            onClick={() => {
              setError(null);
              void onSave(payload(), setError, false);
            }}
          >
            仅保存
          </button>
          <button
            className="button primary"
            type="button"
            disabled={busy}
            onClick={() => {
              setError(null);
              void onSave(payload(), setError, true);
            }}
          >
            {busy ? <Spinner size={14} /> : null}
            保存并刷新预览
          </button>
        </>
      }
    >
      <div className="form-grid subscription-input">
        <div className="field full inline-field">
          <div>
            <span>过滤信息提示节点</span>
            <small>自动排除“剩余流量 / 到期 / 官网 / 群组”等提示条目。</small>
          </div>
          <Switch
            checked={excludeInfoNodes}
            onChange={(value) => {
              setExcludeInfoNodes(value);
              setError(null);
            }}
            disabled={busy}
            label="过滤信息提示节点"
          />
        </div>
        <label className="field full">
          <span>自定义排除规则（可选）</span>
          <input
            value={excludePattern}
            disabled={busy}
            onChange={(event) => {
              setExcludePattern(event.target.value);
              setError(null);
            }}
            placeholder="关键词用 | 或逗号分隔（如 倍率|测试），或使用 /正则/"
            aria-label="自定义排除规则"
          />
          <small>支持多关键词分隔或 `/正则/i`；若匹配全部节点会拒绝应用以防误清空。</small>
        </label>
        {error && (
          <p className="form-error field full" role="alert">
            {error}
          </p>
        )}
      </div>
    </Modal>
  );
}

function SubscriptionRefreshPreview({ preview }: { preview: SubscriptionPreview }) {
  const groups = [
    { key: "added", label: "新增节点", names: preview.added, tone: "success", sign: "+" },
    { key: "changed", label: "参数变化", names: preview.changed, tone: "warning", sign: "" },
    { key: "removed", label: "移除节点", names: preview.removed, tone: "danger", sign: "−" },
  ] as const;
  const filteredNames = preview.filtered ?? [];
  const hasChanges =
    groups.some((group) => group.names.length) ||
    filteredNames.length > 0 ||
    Boolean(preview.ruleNote);
  const batchSources = preview.sources ?? [];
  return <>
    <div className="preview-summary">
      {groups.map((group) => (
        <div className={cx("preview-stat", group.names.length > 0 && group.tone)} key={group.key}>
          <span>{group.label}</span>
          <strong>{group.names.length ? `${group.sign}${group.names.length}` : "0"}</strong>
        </div>
      ))}
      {filteredNames.length > 0 && (
        <div className="preview-stat muted">
          <span>已过滤</span>
          <strong>{filteredNames.length}</strong>
        </div>
      )}
      <div className="preview-stat info">
        <span>订阅规则</span>
        <strong>{preview.rulesBefore}<i>→</i>{preview.rulesAfter}</strong>
      </div>
    </div>
    {batchSources.length > 0 && (
      <div className="preview-source-list">
        {batchSources.map((src) => {
          const statusLabel =
            src.status === "updated" ? "已更新" : src.status === "failed" ? "失败" : "无变化";
          return (
            <div className="preview-source-item" key={src.sourceId}>
              <div className="preview-source-head">
                <strong>{src.sourceName}</strong>
                <span className={cx("preview-source-status", src.status)}>{statusLabel}</span>
              </div>
              {src.error ? (
                <p className="form-error" role="alert">{src.error}</p>
              ) : (
                <small className="preview-source-meta">
                  +{src.added.length} / ~{src.changed.length} / −{src.removed.length}
                  {src.filtered.length > 0 ? ` · 过滤 ${src.filtered.length}` : ""}
                  {` · 规则 ${src.rulesBefore}→${src.rulesAfter}`}
                </small>
              )}
            </div>
          );
        })}
      </div>
    )}
    {preview.capacity && <CapacitySummary capacity={preview.capacity} />}
    {hasChanges && <div className="preview-changes">
      {groups.filter((group) => group.names.length).map((group) => (
        <details className="preview-change" key={group.key}>
          <summary>
            <span>{group.label}</span>
            <em>{group.names.length}</em>
            <ChevronRight size={14} aria-hidden="true" />
          </summary>
          <ul>
            {group.names.slice(0, 100).map((name, index) => <li key={`${name}-${index}`}>{name}</li>)}
          </ul>
          {group.names.length > 100 && <p>仅展示前 100 个节点</p>}
        </details>
      ))}
      {filteredNames.length > 0 && (
        <details className="preview-change">
          <summary>
            <span>已过滤节点</span>
            <em>{filteredNames.length}</em>
            <ChevronRight size={14} aria-hidden="true" />
          </summary>
          <ul>
            {filteredNames.slice(0, 100).map((name, index) => <li key={`${name}-${index}`}>{name}</li>)}
          </ul>
          {filteredNames.length > 100 && <p>仅展示前 100 个节点</p>}
        </details>
      )}
      {preview.ruleNote && <RuleImportLog note={preview.ruleNote} label="规则导入详情" />}
    </div>}
    <p className="preview-note">仅开启自动更新的订阅会按计划更新。预览期间若配置发生变化，需重新刷新。</p>
  </>;
}

function CapacitySummary({ capacity }: { capacity: ConfigurationCapacity }) {
  const rows = [
    { label: "完整备份", used: capacity.backupBytes, limit: capacity.backupLimit },
    { label: "TUN 请求", used: capacity.tunBytes, limit: capacity.tunLimit },
  ];
  return (
    <div className="capacity-summary">
      {rows.map((row) => {
        const ratio = row.used == null || !row.limit ? 0 : row.used / row.limit;
        const tone = ratio >= 0.9 ? "critical" : ratio >= 0.7 ? "warning" : "healthy";
        return (
          <div className={cx("capacity-row", row.used == null && "pending")} key={row.label}>
            <div className="capacity-line">
              <span>{row.label}</span>
              <strong>
                {row.used == null ? "连接后校验" : formatBytes(row.used)}
                <small> / {formatBytes(row.limit)}</small>
              </strong>
            </div>
            {row.used != null && (
              <div className="capacity-track" aria-hidden="true">
                <span className={tone} style={{ width: `${Math.min(100, Math.round(ratio * 100))}%` }} />
              </div>
            )}
          </div>
        );
      })}
      {capacity.warnings.map((warning) => (
        <p className="capacity-warning" key={warning}>
          <TriangleAlert size={13} aria-hidden="true" />
          <span>{warning}</span>
        </p>
      ))}
    </div>
  );
}
