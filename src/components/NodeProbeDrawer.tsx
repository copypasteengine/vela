import { useEffect, useRef, useState } from "react";
import {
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
  NodeSpeedResult,
  NodeUnlockResult,
  NodeView,
  ServiceUnlockStatus,
} from "../types";
import { countryMark, countryName, cx, formatBytes, protocolLabel } from "../utils";
import { Modal, ModalDismissButton, Spinner } from "./ui";

const UNLOCK_LABELS: Record<ServiceUnlockStatus, string> = {
  unlocked: "完整解锁",
  originalsOnly: "部分 / 自制剧",
  blocked: "受限 / 不可用",
  unknown: "状态未知",
  error: "连接失败",
};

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
  const [speedResult, setSpeedResult] = useState<NodeSpeedResult | null>(null);
  const [unlockResult, setUnlockResult] = useState<NodeUnlockResult | null>(null);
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

  const runSpeed = async () => {
    if (running) return;
    cancelledRef.current = false;
    setCancelling(false);
    setSpeedBusy(true);
    setError(null);
    try {
      const res = await api.testNodeSpeed(node.id);
      if (mountedRef.current) setSpeedResult(res);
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
      if (mountedRef.current) setSpeedResult(speed);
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
              <Gauge size={15} aria-hidden="true" />
              <div>
                <strong>下载带宽测速</strong>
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
                <strong>AI 与流媒体解锁探测</strong>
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
