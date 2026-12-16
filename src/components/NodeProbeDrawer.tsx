import { useEffect, useRef, useState } from "react";
import {
  Activity,
  CheckCircle2,
  Gauge,
  Globe2,
  ShieldAlert,
  Sparkles,
  Square,
  TriangleAlert,
  XCircle,
} from "lucide-react";
import { api } from "../api";
import type {
  NodeHealthBucket,
  NodeSpeedResult,
  NodeUnlockResult,
  NodeView,
  ServiceUnlockStatus,
  StabilityGrade,
} from "../types";
import {
  countryMark,
  countryName,
  cx,
  formatBytes,
  formatRelative,
  protocolLabel,
} from "../utils";
import { Modal, ModalDismissButton, Spinner } from "./ui";

const UNLOCK_LABELS: Record<ServiceUnlockStatus, string> = {
  unlocked: "完整解锁",
  originalsOnly: "部分 / 自制剧",
  blocked: "受限 / 不可用",
  unknown: "状态未知",
  error: "连接失败",
};

const GRADE_LABELS: Record<StabilityGrade, string> = {
  steady: "稳健",
  fluctuating: "波动",
  unstable: "不稳定",
};

function cachedSpeedToResult(node: NodeView): NodeSpeedResult | null {
  const s = node.probeCache?.speed;
  if (!s) return null;
  return {
    nodeId: node.id,
    nodeName: node.name,
    downloadMbps: s.downloadMbps,
    bytesRead: s.bytesRead,
    elapsedMs: s.elapsedMs,
    testedAt: s.testedAt,
    source: s.source,
    cancelled: false,
    error: null,
  };
}

function cachedUnlockToResult(node: NodeView): NodeUnlockResult | null {
  const u = node.probeCache?.unlock;
  if (!u) return null;
  return {
    nodeId: node.id,
    nodeName: node.name,
    checkedAt: u.checkedAt,
    services: u.services,
  };
}

export default function NodeProbeDrawer({
  node,
  onClose,
}: {
  node: NodeView;
  onClose: () => void;
}) {
  const [speedBusy, setSpeedBusy] = useState(false);
  const [unlockBusy, setUnlockBusy] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [speedResult, setSpeedResult] = useState<NodeSpeedResult | null>(() =>
    cachedSpeedToResult(node),
  );
  const [unlockResult, setUnlockResult] = useState<NodeUnlockResult | null>(() =>
    cachedUnlockToResult(node),
  );
  const [timeline, setTimeline] = useState<NodeHealthBucket[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const mountedRef = useRef(true);
  const cancelledRef = useRef(false);

  const running = speedBusy || unlockBusy;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      cancelledRef.current = true;
      void api.cancelNodeProbe().catch(() => {});
    };
  }, []);

  useEffect(() => {
    setSpeedResult(cachedSpeedToResult(node));
    setUnlockResult(cachedUnlockToResult(node));
    setTimeline(null);
    let active = true;
    void api
      .getNodeHealthTimeline(node.id, 24)
      .then((buckets) => {
        if (active && mountedRef.current) setTimeline(buckets);
      })
      .catch(() => {
        if (active && mountedRef.current) setTimeline([]);
      });
    return () => {
      active = false;
    };
  }, [node.id]);

  useEffect(() => {
    const cachedSpeed = cachedSpeedToResult(node);
    if (cachedSpeed) {
      setSpeedResult((prev) =>
        !prev || Date.parse(cachedSpeed.testedAt) > Date.parse(prev.testedAt)
          ? cachedSpeed
          : prev,
      );
    }
    const cachedUnlock = cachedUnlockToResult(node);
    if (cachedUnlock) {
      setUnlockResult((prev) =>
        !prev || Date.parse(cachedUnlock.checkedAt) > Date.parse(prev.checkedAt)
          ? cachedUnlock
          : prev,
      );
    }
  }, [node]);

  const refreshTimeline = () => {
    void api
      .getNodeHealthTimeline(node.id, 24)
      .then((buckets) => {
        if (mountedRef.current) setTimeline(buckets);
      })
      .catch(() => {});
  };

  const runSpeed = async () => {
    if (running) return;
    cancelledRef.current = false;
    setCancelling(false);
    setSpeedBusy(true);
    setError(null);
    try {
      const res = await api.testNodeSpeed(node.id);
      if (mountedRef.current) {
        setSpeedResult(res);
        refreshTimeline();
      }
    } catch (cause) {
      if (mountedRef.current && !cancelledRef.current) {
        setError(cause instanceof Error ? cause.message : String(cause));
      }
    } finally {
      if (mountedRef.current) {
        setSpeedBusy(false);
        setCancelling(false);
      }
    }
  };

  const runUnlock = async () => {
    if (running) return;
    cancelledRef.current = false;
    setCancelling(false);
    setUnlockBusy(true);
    setError(null);
    try {
      const res = await api.testNodeUnlock(node.id);
      if (mountedRef.current) setUnlockResult(res);
    } catch (cause) {
      if (mountedRef.current && !cancelledRef.current) {
        setError(cause instanceof Error ? cause.message : String(cause));
      }
    } finally {
      if (mountedRef.current) {
        setUnlockBusy(false);
        setCancelling(false);
      }
    }
  };

  const runBoth = async () => {
    if (running) return;
    cancelledRef.current = false;
    setCancelling(false);
    setError(null);
    setUnlockBusy(true);
    try {
      const unlock = await api.testNodeUnlock(node.id);
      if (!mountedRef.current) return;
      setUnlockResult(unlock);
    } catch (cause) {
      if (mountedRef.current && !cancelledRef.current) {
        setError(cause instanceof Error ? cause.message : String(cause));
      }
      if (mountedRef.current) {
        setUnlockBusy(false);
        setCancelling(false);
      }
      return;
    }
    if (!mountedRef.current || cancelledRef.current) {
      if (mountedRef.current) {
        setUnlockBusy(false);
        setCancelling(false);
      }
      return;
    }
    setUnlockBusy(false);
    setSpeedBusy(true);
    try {
      const speed = await api.testNodeSpeed(node.id);
      if (mountedRef.current) {
        setSpeedResult(speed);
        refreshTimeline();
      }
    } catch (cause) {
      if (mountedRef.current && !cancelledRef.current) {
        setError(cause instanceof Error ? cause.message : String(cause));
      }
    } finally {
      if (mountedRef.current) {
        setSpeedBusy(false);
        setCancelling(false);
      }
    }
  };

  const cancel = () => {
    cancelledRef.current = true;
    setCancelling(true);
    void api.cancelNodeProbe().catch(() => {});
  };

  return (
    <Modal
      title="节点带宽测速与解锁检测"
      description={`${node.name} · ${protocolLabel(node.protocol)} · ${
        node.geo
          ? `${countryMark(node.geo.countryCode)} ${countryName(node.geo.countryCode)}`
          : "未核验地区"
      }`}
      wide
      onClose={() => {
        if (running) cancel();
        onClose();
      }}
      footer={
        <>
          <ModalDismissButton onFallback={onClose}>关闭</ModalDismissButton>
          {running ? (
            <button
              type="button"
              className="button ghost"
              disabled={cancelling}
              onClick={cancel}
            >
              {cancelling ? <Spinner size={12.5} /> : <Square size={12.5} aria-hidden="true" />}
              {cancelling ? "正在停止…" : "停止检测"}
            </button>
          ) : (
            <button
              type="button"
              className="button primary"
              disabled={!node.available}
              onClick={() => void runBoth()}
            >
              <Sparkles size={14} aria-hidden="true" />
              一键全部检测
            </button>
          )}
        </>
      }
    >
      <div className="node-probe-stack">
        <p className="node-probe-caption">
          仅在您手动点击时通过隔离探测通道执行，绝不在后台偷跑流量；不修改当前系统代理或路由选择。
        </p>

        {error && (
          <p className="form-error" role="alert">
            <TriangleAlert size={14} aria-hidden="true" /> {error}
          </p>
        )}

        <section className="node-probe-card">
          <div className="node-probe-card-head">
            <div className="node-probe-card-title">
              <Activity size={15} aria-hidden="true" />
              <div>
                <strong>近 24 小时稳定性</strong>
                <small>
                  {node.stability && node.stability.sampleCount24h > 0
                    ? `可用率 ${(node.stability.uptimePct24h ?? 0).toFixed(0)}%（${node.stability.successCount24h}/${node.stability.sampleCount24h}）${
                        node.stability.p50LatencyMs != null
                          ? ` · P50 ${node.stability.p50LatencyMs} ms`
                          : ""
                      }${
                        node.stability.jitterMs != null
                          ? ` · 抖动 ±${node.stability.jitterMs} ms`
                          : ""
                      }`
                    : "自动记录核验、测速与出口保活结果，累计 3 次样本后生成评分。"}
                </small>
              </div>
            </div>
            {node.stability?.score != null && node.stability.grade ? (
              <span className={cx("node-stability-pill", node.stability.grade)}>
                {GRADE_LABELS[node.stability.grade]} {node.stability.score}
              </span>
            ) : (
              <span className="node-stability-pill pending">样本不足</span>
            )}
          </div>

          {timeline && timeline.length > 0 && (
            <div className="node-health-bars" aria-label="近 24 小时每小时健康状况">
              {timeline.map((bucket) => {
                const statusCls =
                  bucket.total === 0
                    ? "is-empty"
                    : bucket.ok === bucket.total
                      ? "is-ok"
                      : bucket.ok > 0
                        ? "is-warn"
                        : "is-bad";
                const hourLabel = new Date(bucket.hourStart).toLocaleTimeString("zh-CN", {
                  hour: "2-digit",
                  minute: "2-digit",
                  hour12: false,
                });
                const tip =
                  bucket.total === 0
                    ? `${hourLabel} · 无探测记录`
                    : `${hourLabel} · 成功 ${bucket.ok}/${bucket.total}${
                        bucket.avgLatencyMs != null ? ` · 均延迟 ${bucket.avgLatencyMs} ms` : ""
                      }`;
                return <span key={bucket.hourStart} className={cx("node-health-bar", statusCls)} title={tip} />;
              })}
            </div>
          )}
        </section>

        <section className="node-probe-card">
          <div className="node-probe-card-head">
            <div className="node-probe-card-title">
              <Gauge size={15} aria-hidden="true" />
              <div>
                <strong>
                  下载带宽测速
                  {speedResult && (
                    <span className="node-probe-age"> · 测于 {formatRelative(speedResult.testedAt)}</span>
                  )}
                </strong>
                <small>单次上限 10 MB / 最长 8 秒（Cloudflare 测试源），支持随时取消。</small>
              </div>
            </div>
            <button
              type="button"
              className="button subtle small"
              disabled={running || !node.available}
              onClick={() => void runSpeed()}
            >
              {speedBusy ? <Spinner size={13} /> : <Gauge size={13} aria-hidden="true" />}
              {speedBusy ? "测速中…" : speedResult ? "重新测速" : "开始测速"}
            </button>
          </div>

          {speedResult ? (
            <div className="node-speed-metrics">
              <div className="node-speed-hero">
                <strong>
                  {speedResult.downloadMbps != null
                    ? `${speedResult.downloadMbps.toFixed(1)}`
                    : "—"}
                </strong>
                <span>Mbps</span>
              </div>
              <div className="node-speed-meta">
                <span>已下载 {formatBytes(speedResult.bytesRead)}</span>
                <span>耗时 {(speedResult.elapsedMs / 1000).toFixed(2)}s</span>
                <span>测试源 {speedResult.source}</span>
                {speedResult.error && (
                  <em className="node-speed-error">{speedResult.error}</em>
                )}
              </div>
            </div>
          ) : (
            <p className="node-probe-empty">
              {speedBusy ? "正在建立隔离探测通道并测量下行吞吐…" : "尚未测速，点击右侧按钮开始按需测速。"}
            </p>
          )}
        </section>

        <section className="node-probe-card">
          <div className="node-probe-card-head">
            <div className="node-probe-card-title">
              <Globe2 size={15} aria-hidden="true" />
              <div>
                <strong>
                  AI 与流媒体解锁探测
                  {unlockResult && (
                    <span className="node-probe-age"> · 测于 {formatRelative(unlockResult.checkedAt)}</span>
                  )}
                </strong>
                <small>并发探测 ChatGPT、Claude、Gemini、Netflix 与 YouTube（单项 6 秒超时）。</small>
              </div>
            </div>
            <button
              type="button"
              className="button subtle small"
              disabled={running || !node.available}
              onClick={() => void runUnlock()}
            >
              {unlockBusy ? <Spinner size={13} /> : <Globe2 size={13} aria-hidden="true" />}
              {unlockBusy ? "探测中…" : unlockResult ? "重新检测" : "检测解锁"}
            </button>
          </div>

          {unlockResult ? (
            <div className="unlock-service-grid">
              {unlockResult.services.map((item) => (
                <div
                  key={item.service}
                  className={cx("unlock-service-row", item.status)}
                >
                  <div className="unlock-service-main">
                    <span className="unlock-service-icon" aria-hidden="true">
                      {item.status === "unlocked" ? (
                        <CheckCircle2 size={14} />
                      ) : item.status === "originalsOnly" ? (
                        <ShieldAlert size={14} />
                      ) : (
                        <XCircle size={14} />
                      )}
                    </span>
                    <div>
                      <strong>{item.label}</strong>
                      <small>{item.detail}</small>
                    </div>
                  </div>
                  <div className="unlock-service-badges">
                    {item.region && (
                      <span className="unlock-region-pill">{item.region}</span>
                    )}
                    {item.latencyMs != null && (
                      <span className="unlock-latency">{item.latencyMs} ms</span>
                    )}
                    <span className={cx("unlock-status-pill", item.status)}>
                      {UNLOCK_LABELS[item.status]}
                    </span>
                  </div>
                </div>
              ))}
            </div>
          ) : (
            <p className="node-probe-empty">
              {unlockBusy ? "正在并发探测 5 项主流服务可用性…" : "点击右侧按钮立即检测此节点的 AI 与流媒体解锁状态。"}
            </p>
          )}
        </section>
      </div>
    </Modal>
  );
}
