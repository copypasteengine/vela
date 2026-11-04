import { useEffect, useState } from "react";
import { api } from "../api";
import type { OperationStatus } from "../types";
import { formatBytes } from "../utils";

export default function OperationProgress({ kind, id }: { kind: "subscription" | "download"; id: string }) {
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
    <p role="status">{cancelling ? "正在取消…" : status?.phase ?? "准备中…"}{status?.total ? ` · ${formatBytes(status.received)} / ${formatBytes(status.total)}` : ""}</p>
    <progress aria-label={status?.phase ?? "操作进度"} max={status?.total ?? 1} value={status?.total ? status.received : undefined} />
    <button type="button" className="button ghost small" disabled={cancelling} onClick={() => setCancelling(true)}>取消{kind === "download" ? "下载" : "处理"}</button>
    {error && <p role="alert" className="form-error">{error}</p>}
  </div>;
}
