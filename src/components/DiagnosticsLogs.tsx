import { useMemo, useState } from "react";
import { Clipboard, Download, RefreshCw } from "lucide-react";
import { api } from "../api";
import { Select, Spinner } from "./ui";

export default function DiagnosticsLogs({ onLoadLogs, onToast }: {
  onLoadLogs: () => Promise<string[] | null>;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [logs, setLogs] = useState<string[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [source, setSource] = useState("all");
  const [severity, setSeverity] = useState("all");
  const [chronological, setChronological] = useState(true);
  const events = useMemo(() => {
    let group = "运行日志";
    return (logs || []).flatMap((line, index) => {
      if (/^— .* —$/.test(line)) { group = line.slice(2, -2); return []; }
      const timestamp = line.match(/(?:^\[|^time=")([^\]" ]+)/)?.[1];
      const time = timestamp ? Date.parse(timestamp) : NaN;
      const level = /error|失败/i.test(line) ? "error" : /warn|暂缓/i.test(line) ? "warning" : "info";
      return [{ line, source: group, time, level, index }];
    });
  }, [logs]);
  const visible = useMemo(() => events.filter(event => (source === "all" || event.source === source)
    && (severity === "all" || event.level === severity) && event.line.toLowerCase().includes(query.toLowerCase()))
    .sort((a, b) => chronological ? (Number.isFinite(a.time) ? a.time : Infinity) - (Number.isFinite(b.time) ? b.time : Infinity) || a.index - b.index : a.index - b.index), [events, source, severity, query, chronological]);
  const run = async (name: string, action: () => Promise<void>) => {
    if (busy) return; setBusy(name); setError(null);
    try { await action(); } catch (cause) { setError(String(cause)); } finally { setBusy(null); }
  };
  return <section className="setting-section logs-card">
    <div className="settings-card-head"><span className="settings-icon"><Clipboard size={19} /></span><div><h2>诊断日志</h2><p>按时间、来源与级别查看最近事件；日志保留在本机。</p></div></div>
    <div className="settings-actions">
      <button className="button subtle" disabled={Boolean(busy)} onClick={() => void run("read", async () => { const next = await onLoadLogs(); if (next) setLogs(next); })}>{busy === "read" ? <Spinner /> : <RefreshCw size={14} />}读取日志</button>
      <button className="button subtle" disabled={Boolean(busy)} onClick={() => void run("export", async () => { if (await api.exportDiagnostics()) onToast("脱敏诊断报告已导出", "success"); })}>{busy === "export" ? <Spinner /> : <Download size={14} />}导出脱敏报告</button>
    </div>
    <p className="settings-explanation">导出包含版本、平台、功能状态、数量统计和事件时间分类。原始日志、节点名称、地址、订阅链接及密码不进入报告。内核与助手日志单文件最多 2 MiB，保留 3 份归档，7 天后清理。</p>
    {logs && <><div className="diagnostic-filters">
      <label className="field"><span>搜索日志</span><input type="search" value={query} onChange={e => setQuery(e.target.value)} placeholder="输入关键词" /></label>
      <Select ariaLabel="日志来源" value={source} onChange={setSource} options={[{ value: "all", label: "全部来源" }, ...[...new Set(events.map(e => e.source))].map(value => ({ value, label: value }))]} />
      <Select ariaLabel="日志级别" value={severity} onChange={setSeverity} options={[{ value: "all", label: "全部级别" }, { value: "error", label: "错误" }, { value: "warning", label: "警告" }, { value: "info", label: "信息" }]} />
      <label><input type="checkbox" checked={chronological} onChange={e => setChronological(e.target.checked)} />按时间排序</label>
    </div><p className="settings-explanation">显示 {visible.length} / {events.length} 条；级别根据日志标记推断，无时间记录排在末尾。</p><pre className="log-view" aria-label="筛选后的诊断日志">{visible.length ? visible.map(e => `[${e.source}] ${e.line}`).join("\n") : "没有匹配的运行日志。"}</pre></>}
    {error && <p className="form-error" role="alert">{error}</p>}
  </section>;
}
