import { useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { ArrowUpDown, Download, Pause, Play, RefreshCw, ScrollText, Search, Trash2 } from "lucide-react";
import { api } from "../api";
import type { KernelLogEntry } from "../types";
import { cx } from "../utils";
import { GlidingGroup, SearchClearButton, Select, Spinner, clearSearchOnEscape } from "./ui";

type DiagnosticsTab = "file" | "kernel";

let logDemandQueue: Promise<unknown> = Promise.resolve();
const setLogDemand = (enabled: boolean) => {
  const result = logDemandQueue
    .catch(() => undefined)
    .then(() => api.setLogDemand(enabled));
  logDemandQueue = result;
  return result;
};

export default function DiagnosticsLogs({
  connected = false,
  onLoadLogs,
  onToast,
}: {
  connected?: boolean;
  onLoadLogs: () => Promise<string[] | null>;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [tab, setTab] = useState<DiagnosticsTab>("file");
  const [logs, setLogs] = useState<string[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [source, setSource] = useState("all");
  const [severity, setSeverity] = useState("all");
  const [chronological, setChronological] = useState(true);

  const [kernelLogs, setKernelLogs] = useState<KernelLogEntry[]>([]);
  const [kernelLevel, setKernelLevel] = useState("all");
  const [kernelQuery, setKernelQuery] = useState("");
  const [kernelPaused, setKernelPaused] = useState(false);
  const kernelPausedRef = useRef(kernelPaused);
  const queryInputRef = useRef<HTMLInputElement>(null);
  const kernelQueryInputRef = useRef<HTMLInputElement>(null);
  kernelPausedRef.current = kernelPaused;

  useEffect(() => {
    if (tab !== "kernel") return;
    let active = true;
    let windowVisible = !document.hidden;
    const syncDemand = (visible: boolean) => {
      windowVisible = visible;
      if (!active) return;
      void setLogDemand(visible).catch(() => undefined);
    };
    syncDemand(!document.hidden);
    void api
      .kernelLogs()
      .then((initial) => {
        if (active) setKernelLogs(initial);
      })
      .catch((cause) => {
        if (active) setError(String(cause));
      });
    const stop = listen<KernelLogEntry>("kernel-log", (event) => {
      if (!active || !windowVisible || kernelPausedRef.current) return;
      setKernelLogs((current) => [...current.slice(-499), event.payload]);
    });
    const stopVisibility = listen<boolean>("vela://visibility", (event) => {
      syncDemand(Boolean(event.payload));
    });
    const onVisibilityChange = () => {
      syncDemand(!document.hidden);
    };
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      active = false;
      document.removeEventListener("visibilitychange", onVisibilityChange);
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
      void stopVisibility.then((unlisten) => unlisten()).catch(() => undefined);
      void setLogDemand(false).catch(() => undefined);
    };
  }, [tab]);

  const events = useMemo(() => {
    let group = "运行日志";
    return (logs || []).flatMap((line, index) => {
      if (/^— .* —$/.test(line)) {
        group = line.slice(2, -2);
        return [];
      }
      const timestamp = line.match(/(?:^\[|^time=")([^\]" ]+)/)?.[1];
      const time = timestamp ? Date.parse(timestamp) : NaN;
      const level = /error|失败/i.test(line)
        ? "error"
        : /warn|暂缓/i.test(line)
          ? "warning"
          : "info";
      return [{ line, source: group, time, level, index }];
    });
  }, [logs]);

  const visible = useMemo(
    () =>
      events
        .filter(
          (event) =>
            (source === "all" || event.source === source) &&
            (severity === "all" || event.level === severity) &&
            event.line.toLowerCase().includes(query.toLowerCase()),
        )
        .sort((a, b) =>
          chronological
            ? (Number.isFinite(a.time) ? a.time : Infinity) -
                (Number.isFinite(b.time) ? b.time : Infinity) || a.index - b.index
            : a.index - b.index,
        ),
    [events, source, severity, query, chronological],
  );

  const visibleKernelLogs = useMemo(() => {
    const needle = kernelQuery.trim().toLowerCase();
    return kernelLogs.filter((entry) => {
      const normalizedLevel = entry.level.toLowerCase();
      if (kernelLevel !== "all" && normalizedLevel !== kernelLevel) return false;
      if (!needle) return true;
      return (
        entry.payload.toLowerCase().includes(needle) ||
        normalizedLevel.includes(needle)
      );
    });
  }, [kernelLogs, kernelLevel, kernelQuery]);

  const run = async (name: string, action: () => Promise<void>) => {
    if (busy) return;
    setBusy(name);
    setError(null);
    try {
      await action();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(null);
    }
  };

  return (
    <section className="setting-section logs-card">
      <div className="settings-card-head">
        <span className="settings-card-icon" aria-hidden="true">
          <ScrollText size={15} />
        </span>
        <div>
          <h2>诊断日志</h2>
          <p>查看运行日志与实时内核日志（仅保存在本机）。</p>
        </div>
      </div>

      <GlidingGroup activeKey={tab} className="segmented diagnostics-tabs" ariaLabel="诊断日志视图">
        <button
          type="button"
          className={cx(tab === "file" && "active")}
          aria-pressed={tab === "file"}
          onClick={() => setTab("file")}
        >
          助手与运行日志
        </button>
        <button
          type="button"
          className={cx(tab === "kernel" && "active")}
          aria-pressed={tab === "kernel"}
          onClick={() => setTab("kernel")}
        >
          实时内核日志
        </button>
      </GlidingGroup>

      {tab === "file" ? (
        <>
          <div className="settings-actions">
            <button
              className="button subtle"
              disabled={Boolean(busy)}
              onClick={() =>
                void run("read", async () => {
                  const next = await onLoadLogs();
                  if (next) setLogs(next);
                })
              }
            >
              {busy === "read" ? <Spinner /> : <RefreshCw size={14} />}
              读取日志
            </button>
            <button
              className="button subtle"
              disabled={Boolean(busy)}
              onClick={() =>
                void run("export", async () => {
                  if (await api.exportDiagnostics()) {
                    onToast("脱敏诊断报告已导出", "success");
                  }
                })
              }
            >
              {busy === "export" ? <Spinner /> : <Download size={14} />}
              导出脱敏报告
            </button>
          </div>
          <p className="settings-explanation">
            脱敏报告仅含版本、状态与计数，不含节点、订阅或密码；日志单文件上限 2 MiB（保留 7 天）。
          </p>
          {logs && (
            <>
              <div className="diagnostic-filters">
                <label className="field">
                  <span>搜索日志</span>
                  <div className="log-search-box">
                    <Search size={13.5} aria-hidden="true" />
                    <input
                      ref={queryInputRef}
                      type="search"
                      value={query}
                      onChange={(e) => setQuery(e.target.value)}
                      onKeyDown={(e) =>
                        clearSearchOnEscape(e, query, () => {
                          setQuery("");
                          queryInputRef.current?.focus({ preventScroll: true });
                        })
                      }
                      placeholder="输入关键词"
                    />
                    <SearchClearButton
                      value={query}
                      onClear={() => {
                        setQuery("");
                        queryInputRef.current?.focus({ preventScroll: true });
                      }}
                    />
                  </div>
                </label>
                <div className="diagnostic-select">
                  <Select
                    ariaLabel="日志来源"
                    value={source}
                    onChange={setSource}
                    options={[
                      { value: "all", label: "全部来源" },
                      ...[...new Set(events.map((e) => e.source))].map((value) => ({
                        value,
                        label: value,
                      })),
                    ]}
                  />
                </div>
                <div className="diagnostic-select">
                  <Select
                    ariaLabel="日志级别"
                    value={severity}
                    onChange={setSeverity}
                    options={[
                      { value: "all", label: "全部级别" },
                      { value: "error", label: "错误" },
                      { value: "warning", label: "警告" },
                      { value: "info", label: "信息" },
                    ]}
                  />
                </div>
                <button
                  type="button"
                  className={cx("log-sort-toggle", chronological && "active")}
                  aria-pressed={chronological}
                  onClick={() => setChronological((value) => !value)}
                >
                  <ArrowUpDown size={13} aria-hidden="true" />
                  按时间排序
                </button>
              </div>
              <p className="settings-explanation">
                显示 {visible.length} / {events.length} 条；级别根据日志标记推断，无时间记录排在末尾。
              </p>
              <pre className="log-view" aria-label="筛选后的诊断日志">
                {visible.length
                  ? visible.map((e) => `[${e.source}] ${e.line}`).join("\n")
                  : "没有匹配的运行日志。"}
              </pre>
            </>
          )}
        </>
      ) : (
        <>
          <div className="kernel-log-toolbar">
            <label className="field">
              <span>过滤日志</span>
              <div className="log-search-box">
                <Search size={13.5} aria-hidden="true" />
                <input
                  ref={kernelQueryInputRef}
                  type="search"
                  value={kernelQuery}
                  onChange={(e) => setKernelQuery(e.target.value)}
                  onKeyDown={(e) =>
                    clearSearchOnEscape(e, kernelQuery, () => {
                      setKernelQuery("");
                      kernelQueryInputRef.current?.focus({ preventScroll: true });
                    })
                  }
                  placeholder="输入域名、规则或关键字"
                />
                <SearchClearButton
                  value={kernelQuery}
                  onClear={() => {
                    setKernelQuery("");
                    kernelQueryInputRef.current?.focus({ preventScroll: true });
                  }}
                />
              </div>
            </label>
            <div className="kernel-log-select">
              <Select
                ariaLabel="内核日志级别"
                value={kernelLevel}
                onChange={setKernelLevel}
                options={[
                  { value: "all", label: "全部级别" },
                  { value: "info", label: "info" },
                  { value: "warning", label: "warning" },
                  { value: "error", label: "error" },
                ]}
              />
            </div>
            <button
              type="button"
              className="button subtle small"
              onClick={() => setKernelPaused((value) => !value)}
            >
              {kernelPaused ? <Play size={13} /> : <Pause size={13} />}
              {kernelPaused ? "继续接收" : "暂停"}
            </button>
            <button
              type="button"
              className="button subtle small"
              onClick={() => setKernelLogs([])}
              disabled={kernelLogs.length === 0}
            >
              <Trash2 size={13} />
              清空
            </button>
          </div>
          {!connected ? (
            <p className="settings-empty-hint">
              内核未连接。连接代理后，将在此实时推送最近 500 条内核日志。
            </p>
          ) : (
            <div className="log-view kernel-log-list" aria-label="实时内核日志输出">
              {visibleKernelLogs.length ? (
                visibleKernelLogs.map((entry, idx) => (
                  <div className="kernel-log-row" key={`${entry.timestamp}-${idx}`}>
                    <span className={cx("kernel-log-level", entry.level.toLowerCase())}>
                      {entry.level.toUpperCase()}
                    </span>
                    <span className="kernel-log-time">
                      {new Date(entry.timestamp).toLocaleTimeString()}
                    </span>
                    <span className="kernel-log-payload">{entry.payload}</span>
                  </div>
                ))
              ) : (
                <p className="settings-empty-hint">
                  {kernelPaused ? "已暂停接收实时内核日志。" : "等待内核推送新日志…"}
                </p>
              )}
            </div>
          )}
        </>
      )}

      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
