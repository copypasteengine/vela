import { useCallback, useEffect, useRef, useState } from "react";
import { Check, RefreshCw, ShieldCheck, TriangleAlert } from "lucide-react";
import { api } from "../api";
import type { ConnectionMode, NetworkDiagnostics } from "../types";
import { formatRelative } from "../utils";
import { Spinner } from "./ui";

export default function NetworkDiagnosticsCard({
  session,
  defaultOutboundInterface,
  connectionMode,
  canCleanupProxy = false,
  onCleanupProxy,
}: {
  session?: string | null;
  defaultOutboundInterface?: string | null;
  connectionMode?: ConnectionMode;
  canCleanupProxy?: boolean;
  onCleanupProxy?: () => Promise<boolean>;
}) {
  const [report, setReport] = useState<NetworkDiagnostics | null>(null);
  const [loading, setLoading] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const request = useRef(0);
  const check = useCallback(async () => {
    const id = ++request.current;
    setLoading(true);
    setError(null);
    try {
      const next = await api.networkDiagnostics();
      if (request.current === id) setReport(next);
    } catch (cause) {
      if (request.current === id) setError(typeof cause === "string" ? cause : String(cause));
    } finally {
      if (request.current === id) setLoading(false);
    }
  }, []);

  useEffect(() => {
    void check();
    return () => { request.current += 1; };
  }, [check, session]);

  const cleanup = async () => {
    if (!onCleanupProxy || cleaning) return;
    setCleaning(true);
    try {
      const ok = await onCleanupProxy();
      if (ok) await check();
    } finally {
      setCleaning(false);
    }
  };

  return (
    <section className="setting-section logs-card">
      <div className="settings-card-head">
        <span className="settings-card-icon" aria-hidden="true">
          <ShieldCheck size={15} />
        </span>
        <div>
          <h2>代理冲突检查</h2>
          <p>检测活动中的系统代理或 VPN 冲突。</p>
        </div>
        <div className="settings-inline-actions">
          {onCleanupProxy && (
            <button
              className="button subtle tiny"
              type="button"
              onClick={() => void cleanup()}
              disabled={!canCleanupProxy || cleaning || loading}
              title={canCleanupProxy ? "清理 Vela 残留的失效系统代理设置，并刷新 Windows DNS 缓存（不含第三方代理设置）" : "请先断开系统代理连接后再清理"}
            >
              {cleaning ? <Spinner /> : null}
              {cleaning ? "清理中" : "清理残留状态"}
            </button>
          )}
          <button className="button subtle tiny" type="button" onClick={() => void check()} disabled={loading}>
            {loading ? <Spinner /> : <RefreshCw size={14} />}
            {loading ? "检查中" : "重新检查"}
          </button>
        </div>
      </div>
      <div className="network-diagnostics" aria-live="polite" aria-busy={loading}>
        {error ? <p className="network-diagnostic error" role="alert"><TriangleAlert size={16} /><span>{error}</span></p> : report ? (
          <>
            <p className="network-diagnostic">
              <Check size={16} />
              <span>
                检查于{formatRelative(report.checkedAt)}
                {report.outboundInterface ? ` · 系统默认网卡：${report.outboundInterface}` : ""}
                {defaultOutboundInterface ? ` · Vela 锁定出站：${defaultOutboundInterface}` : ""}
              </span>
            </p>
            {report.externalTun && connectionMode === "systemProxy" && defaultOutboundInterface && (
              <p className="network-diagnostic info">
                <ShieldCheck size={16} />
                <span>
                  系统代理模式下若「{defaultOutboundInterface}」为在线物理网卡，代理流量将直接从该网卡出站（TUN 模式仍阻止与其他 VPN 并存）。
                </span>
              </p>
            )}
            {!report.issues.length && <p className="network-diagnostic"><Check size={16} /><span>未发现活动代理冲突。</span></p>}
            {report.issues.map((issue, index) => (
              <p className={`network-diagnostic ${issue.level}`} key={`${index}:${issue.message}`}>
                {issue.level === "info" ? <ShieldCheck size={16} /> : <TriangleAlert size={16} />}
                <span>{issue.message}</span>
              </p>
            ))}
          </>
        ) : <p className="network-diagnostic"><span>正在读取网络状态…</span></p>}
      </div>
    </section>
  );
}
