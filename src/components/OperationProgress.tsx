import { useEffect, useState } from "react";
import { LoaderCircle } from "lucide-react";
import { api } from "../api";
import type { OperationStatus } from "../types";
import { formatBytes } from "../utils";

export default function OperationProgress({ kind, id }: { kind: "subscription"; id: string }) {
  const [status, setStatus] = useState<OperationStatus | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let active = true; let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const next = await api.operation(kind);
        if (!active) return;
        if (next?.id === id) {
          setStatus(next);
          if (cancelling && next.running) await api.cancelOperation(kind, id);
        }
      } catch (cause) { if (active) setError(String(cause)); }
      finally { if (active) timer = setTimeout(() => void poll(), 400); }
    };
    void poll();
    return () => { active = false; clearTimeout(timer); };
  }, [kind, id, cancelling]);
  return <div className="operation-progress">
    <p className="operation-status" role="status">
      <LoaderCircle size={14} className="spin" aria-hidden="true" />
      <span>{cancelling ? "正在取消…" : status?.phase ?? "准备中…"}{status?.total ? ` · ${formatBytes(status.received)} / ${formatBytes(status.total)}` : ""}{status?.total ? ` · ${Math.min(100, Math.round((status.received / status.total) * 100))}%` : ""}</span>
    </p>
    <progress aria-label={status?.phase ?? "操作进度"} max={status?.total ?? 1} value={status?.total ? status.received : undefined} />
    <button type="button" className="button subtle tiny" disabled={cancelling} onClick={() => setCancelling(true)}>取消处理</button>
    {error && <p role="alert" className="form-error">{error}</p>}
  </div>;
}
