import { memo, useEffect, useId, useMemo, useState } from "react";
import { ArrowDownLeft, ArrowUpRight } from "lucide-react";
import { useSlidingThumb } from "../hooks/useSlidingThumb";
import type { KernelTraffic } from "../types";
import { cx, formatBytes, formatRate, formatTrafficBytes } from "../utils";

export type TelemetryChartMode = "curve" | "spectrum";

const CHART_MODE_KEY = "vela.telemetryChartMode";
const CHART_W = 420;
const CHART_H = 54;
const WINDOW_MS = 59000;
const GAP_MS = 4000;
const SPECTRUM_BARS = 40;

function loadChartMode(): TelemetryChartMode {
  try {
    return window.localStorage.getItem(CHART_MODE_KEY) === "spectrum"
      ? "spectrum"
      : "curve";
  } catch {
    return "curve";
  }
}

function saveChartMode(mode: TelemetryChartMode) {
  try {
    window.localStorage.setItem(CHART_MODE_KEY, mode);
  } catch {
    // Ignore storage failures in restricted webviews.
  }
}

/**
 * Gap-preserving SVG path generator over the backend's 60 s window.
 * Emits exactly one M/L command per sample and starts a new M segment after
 * stream interruptions longer than 4 s (E2E checks rely on this contract).
 */
function buildTelemetryCurve(
  history: KernelTraffic[],
  width = CHART_W,
  height = CHART_H,
) {
  const peak = Math.max(
    1024,
    ...history.flatMap((point) => [point.downloadBps, point.uploadBps]),
  );
  const end = history.length
    ? Date.parse(history[history.length - 1].updatedAt)
    : 0;
  const xFor = (point: KernelTraffic) =>
    Math.max(
      0,
      ((Date.parse(point.updatedAt) - end + WINDOW_MS) / WINDOW_MS) * width,
    );
  const yFor = (value: number) =>
    height - 3 - (value / peak) * (height * 0.84 - 3);
  const gapBefore = (index: number) =>
    index > 0 &&
    Date.parse(history[index].updatedAt) -
      Date.parse(history[index - 1].updatedAt) >
      GAP_MS;
  const hasGap = history.some((_, index) => gapBefore(index));
  const buildLine = (key: "downloadBps" | "uploadBps") =>
    history
      .map((point, index) => {
        const cmd = index && !gapBefore(index) ? "L" : "M";
        return `${cmd}${xFor(point).toFixed(1)},${yFor(point[key]).toFixed(1)}`;
      })
      .join(" ");

  const downloadPath = history.length > 1 ? buildLine("downloadBps") : "";
  const uploadPath = history.length > 1 ? buildLine("uploadBps") : "";
  const firstX = history.length > 1 ? xFor(history[0]) : 0;
  const areaPath =
    history.length > 1 && !hasGap
      ? `${downloadPath} L${width},${height} L${firstX.toFixed(1)},${height} Z`
      : "";

  return { peak, end, xFor, yFor, downloadPath, uploadPath, areaPath };
}

function buildSpectrumBars(history: KernelTraffic[], count = SPECTRUM_BARS) {
  if (!history.length) {
    return Array.from({ length: count }, () => ({
      downBps: 0,
      upBps: 0,
      downPct: 7,
      upPct: 0,
      ageSec: 0,
    }));
  }
  const peak = Math.max(
    1024,
    ...history.flatMap((point) => [point.downloadBps, point.uploadBps]),
  );
  const endTs =
    Date.parse(history[history.length - 1].updatedAt) || Date.now();
  const n = history.length;

  return Array.from({ length: count }, (_, i) => {
    const pos = n === 1 ? 0 : (i / (count - 1)) * (n - 1);
    const lo = Math.floor(pos);
    const hi = Math.min(n - 1, lo + 1);
    const frac = pos - lo;
    const pLo = history[lo];
    const pHi = history[hi];
    const downBps = pLo.downloadBps * (1 - frac) + pHi.downloadBps * frac;
    const upBps = pLo.uploadBps * (1 - frac) + pHi.uploadBps * frac;
    const ts =
      (Date.parse(pLo.updatedAt) || endTs) * (1 - frac) +
      (Date.parse(pHi.updatedAt) || endTs) * frac;
    const ageSec = Math.max(0, Math.round((endTs - ts) / 1000));
    const downPct =
      downBps > 0
        ? Math.max(8, Math.min(96, Math.round((downBps / peak) * 94)))
        : 7;
    const upPct =
      upBps > 0
        ? Math.max(6, Math.min(96, Math.round((upBps / peak) * 94)))
        : 0;
    return { downBps, upBps, downPct, upPct, ageSec };
  });
}

/**
 * Frameless right-horizon telemetry column sitting directly on the world map.
 * No popup card, no box borders: live rates + route whisper + curve/spectrum
 * switch on top, bare 60 s chart in the middle, four inline totals below.
 */
const OverviewTelemetry = memo(function OverviewTelemetry({
  connected,
  fresh,
  stale,
  history,
  liveTraffic,
  downloadTotal,
  uploadTotal,
  activeConnCount,
  memoryBytes,
  liveWhisper,
  onOpenConnections,
}: {
  connected: boolean;
  fresh: boolean;
  stale: boolean;
  history: KernelTraffic[];
  liveTraffic: KernelTraffic | null;
  downloadTotal: number | null;
  uploadTotal: number | null;
  activeConnCount: number | null;
  memoryBytes: number | null;
  liveWhisper: string | null;
  onOpenConnections: () => void;
}) {
  const gradId = useId().replaceAll(":", "");
  const [chartMode, setChartMode] = useState<TelemetryChartMode>(loadChartMode);
  const [scrubIndex, setScrubIndex] = useState<number | null>(null);
  const switchThumb = useSlidingThumb<HTMLDivElement>(chartMode);

  const curve = useMemo(() => buildTelemetryCurve(history), [history]);
  const bars = useMemo(() => buildSpectrumBars(history), [history]);
  const hasSamples = connected && history.length > 1;

  useEffect(() => {
    if (!hasSamples) setScrubIndex(null);
  }, [hasSamples]);

  const chooseMode = (next: TelemetryChartMode) => {
    setScrubIndex(null);
    setChartMode(next);
    saveChartMode(next);
  };

  const scrubBar =
    hasSamples && chartMode === "spectrum" && scrubIndex != null
      ? (bars[scrubIndex] ?? null)
      : null;
  const scrubPoint =
    hasSamples && chartMode === "curve" && scrubIndex != null
      ? (history[scrubIndex] ?? null)
      : null;

  const shownDownBps = scrubBar
    ? scrubBar.downBps
    : scrubPoint
      ? scrubPoint.downloadBps
      : connected && fresh
        ? (liveTraffic?.downloadBps ?? 0)
        : 0;
  const shownUpBps = scrubBar
    ? scrubBar.upBps
    : scrubPoint
      ? scrubPoint.uploadBps
      : connected && fresh
        ? (liveTraffic?.uploadBps ?? 0)
        : 0;
  const scrubAgeSec = scrubBar
    ? scrubBar.ageSec
    : scrubPoint
      ? Math.max(
          0,
          Math.round((curve.end - Date.parse(scrubPoint.updatedAt)) / 1000),
        )
      : null;

  const scrubX = scrubPoint ? curve.xFor(scrubPoint) : null;
  const lastPoint = hasSamples ? history[history.length - 1] : null;
  const maxIndex = chartMode === "spectrum" ? bars.length - 1 : history.length - 1;
  // Live attribution reads "process · host → exit". Render host and exit as
  // separate flex children on their own ticker line so the exit route is
  // never sacrificed to ellipsis at 1000px windows.
  const whisperRouteAt = liveWhisper?.lastIndexOf(" → ") ?? -1;
  const whisperContext =
    whisperRouteAt > 0 ? liveWhisper!.slice(0, whisperRouteAt) : liveWhisper;
  const whisperRoute =
    whisperRouteAt > 0 ? liveWhisper!.slice(whisperRouteAt + 3) : null;

  const handleScrub = (clientX: number, rect: DOMRect) => {
    if (!hasSamples || !rect.width) return;
    const ratio = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
    if (chartMode === "spectrum") {
      setScrubIndex(Math.min(bars.length - 1, Math.floor(ratio * bars.length)));
      return;
    }
    const targetX = ratio * CHART_W;
    let best = 0;
    let bestDist = Number.POSITIVE_INFINITY;
    history.forEach((pt, idx) => {
      const d = Math.abs(curve.xFor(pt) - targetX);
      if (d < bestDist) {
        bestDist = d;
        best = idx;
      }
    });
    setScrubIndex(best);
  };

  return (
    <section
      className={cx(
        "hz0-tel-col",
        !connected && "idle",
        scrubAgeSec != null && "is-scrubbing",
      )}
      aria-label="实时网络反馈"
    >
      <div className="hz0-tel-head">
        <div className="hz0-rates">
          <span className="hz0-rate dl">
            <ArrowDownLeft size={13} aria-hidden="true" />
            <strong>{connected ? formatRate(shownDownBps) : "0 B/s"}</strong>
          </span>
          <span className="hz0-rate ul">
            <ArrowUpRight size={13} aria-hidden="true" />
            <span>{connected ? formatRate(shownUpBps) : "0 B/s"}</span>
          </span>
          {scrubAgeSec != null && (
            <span className="hz0-scrub-badge">
              {scrubAgeSec === 0 ? "此刻" : `${scrubAgeSec} 秒前`}
            </span>
          )}
        </div>

        <div className="hz0-tel-right">
          <div
            ref={switchThumb.ref}
            className="hz0-chart-switch"
            role="tablist"
            aria-label="流量视图模式"
          >
            <i
              className="slide-thumb hz0-chart-glide"
              {...switchThumb.thumbProps}
            />
            <button
              type="button"
              role="tab"
              aria-selected={chartMode === "curve"}
              data-thumb-active={chartMode === "curve" ? "true" : undefined}
              className={cx(chartMode === "curve" && "active")}
              onClick={() => chooseMode("curve")}
            >
              曲线
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={chartMode === "spectrum"}
              data-thumb-active={chartMode === "spectrum" ? "true" : undefined}
              className={cx(chartMode === "spectrum" && "active")}
              onClick={() => chooseMode("spectrum")}
            >
              频谱
            </button>
          </div>
        </div>
      </div>

      {liveWhisper && (
        <button
          type="button"
          className="hz0-live-whisper"
          title={liveWhisper}
          aria-label={liveWhisper}
          onClick={onOpenConnections}
        >
          {whisperRoute ? (
            <>
              <span className="hz0-live-context">{whisperContext}</span>
              <span className="hz0-live-route">
                <span className="hz0-live-arrow" aria-hidden="true">→</span>
                {whisperRoute}
              </span>
            </>
          ) : (
            <span className="hz0-live-context">{liveWhisper}</span>
          )}
        </button>
      )}

      <div
        className={cx("hz0-chart-box", !hasSamples && "is-idle")}
        tabIndex={hasSamples ? 0 : -1}
        role="group"
        aria-label="最近 60 秒实时吞吐，悬停或左右方向键查看采样点"
        onPointerMove={(event) =>
          handleScrub(
            event.clientX,
            event.currentTarget.getBoundingClientRect(),
          )
        }
        onPointerLeave={() => setScrubIndex(null)}
        onBlur={() => setScrubIndex(null)}
        onKeyDown={(event) => {
          if (!hasSamples || maxIndex <= 0) return;
          if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
            event.preventDefault();
            setScrubIndex((cur) => {
              const base = cur ?? maxIndex;
              return Math.max(
                0,
                Math.min(maxIndex, base + (event.key === "ArrowLeft" ? -1 : 1)),
              );
            });
          } else if (event.key === "Home" || event.key === "End") {
            event.preventDefault();
            setScrubIndex(event.key === "Home" ? 0 : maxIndex);
          } else if (event.key === "Escape" && scrubIndex != null) {
            event.preventDefault();
            event.stopPropagation();
            setScrubIndex(null);
          }
        }}
      >
        {/* Keep the gap-preserving curve SVG hydrated in DOM even in spectrum mode */}
        <div
          className={cx(
            "overview-chart",
            chartMode === "spectrum" && "is-sr-kept",
          )}
        >
          <svg
            viewBox={`0 0 ${CHART_W} ${CHART_H}`}
            preserveAspectRatio="none"
            role="img"
            aria-label={`最近 60 秒上传与下载速率，${history.length} 个采样点`}
          >
            <defs>
              <linearGradient
                id={`hz0-down-${gradId}`}
                x1="0"
                y1="0"
                x2="0"
                y2="1"
              >
                <stop
                  offset="0%"
                  stopColor="var(--ok)"
                  stopOpacity="0.22"
                />
                <stop
                  offset="100%"
                  stopColor="var(--ok)"
                  stopOpacity="0"
                />
              </linearGradient>
            </defs>
            {hasSamples ? (
              <>
                <line
                  className="chart-grid"
                  x1="0"
                  x2={CHART_W}
                  y1={CHART_H * 0.28}
                  y2={CHART_H * 0.28}
                />
                <line
                  className="chart-baseline"
                  x1="0"
                  x2={CHART_W}
                  y1={CHART_H - 0.5}
                  y2={CHART_H - 0.5}
                />
                {curve.areaPath && (
                  <path
                    d={curve.areaPath}
                    fill={`url(#hz0-down-${gradId})`}
                  />
                )}
                <path d={curve.uploadPath} className="chart-upload" />
                <path d={curve.downloadPath} className="chart-download" />
              </>
            ) : (
              <line
                className="chart-idle-baseline"
                x1="0"
                x2={CHART_W}
                y1={CHART_H - 2}
                y2={CHART_H - 2}
              />
            )}
          </svg>

          {chartMode === "curve" && lastPoint && scrubX == null && (
            <span
              className="hz0-live-dot"
              aria-hidden="true"
              style={{
                left: `${(curve.xFor(lastPoint) / CHART_W) * 100}%`,
                top: `${(curve.yFor(lastPoint.downloadBps) / CHART_H) * 100}%`,
              }}
            />
          )}

          {chartMode === "curve" && scrubPoint && scrubX != null && (
            <>
              <span
                className="hz0-scrub-line"
                aria-hidden="true"
                style={{ left: `${(scrubX / CHART_W) * 100}%` }}
              />
              <span
                className="hz0-scrub-dot"
                aria-hidden="true"
                style={{
                  left: `${(scrubX / CHART_W) * 100}%`,
                  top: `${(curve.yFor(scrubPoint.downloadBps) / CHART_H) * 100}%`,
                }}
              />
              <span
                className="hz0-scrub-dot is-up"
                aria-hidden="true"
                style={{
                  left: `${(scrubX / CHART_W) * 100}%`,
                  top: `${(curve.yFor(scrubPoint.uploadBps) / CHART_H) * 100}%`,
                }}
              />
            </>
          )}
        </div>

        {chartMode === "spectrum" && (
          <div className="hz0-spectrum" aria-hidden="true">
            {bars.map((bar, idx) => {
              const isHot = scrubIndex === idx;
              const isDim = scrubIndex != null && scrubIndex !== idx;
              return (
                <div
                  key={idx}
                  className={cx(
                    "hz0-sp-bar",
                    !hasSamples && "is-idle",
                    isHot && "is-hot",
                    isDim && "is-dim",
                  )}
                >
                  <span
                    className={cx(
                      "hz0-sp-fill",
                      hasSamples && bar.upPct > bar.downPct && "is-front",
                    )}
                    style={{ height: `${hasSamples ? bar.downPct : 8}%` }}
                  />
                  {hasSamples && bar.upPct > 0 && (
                    <span
                      className={cx(
                        "hz0-sp-up",
                        bar.upPct > bar.downPct && "is-tall",
                      )}
                      style={{ height: `${bar.upPct}%` }}
                    />
                  )}
                </div>
              );
            })}
          </div>
        )}

        {!hasSamples && (
          <span className="hz0-chart-hint">
            {!connected
              ? "连接后实时展示最近 60 秒吞吐"
              : fresh
                ? "正在采集流量样本…"
                : "等待内核推送速率…"}
          </span>
        )}
      </div>

      <div
        className={cx("hz0-stats-inline", stale && "stale")}
        aria-label="网络统计"
      >
        <div className="hz0-stat">
          <span>下载</span>
          <strong>
            {connected && downloadTotal != null
              ? formatTrafficBytes(downloadTotal)
              : "—"}
          </strong>
        </div>
        <div className="hz0-stat">
          <span>上传</span>
          <strong>
            {connected && uploadTotal != null
              ? formatTrafficBytes(uploadTotal)
              : "—"}
          </strong>
        </div>
        <button
          type="button"
          className="hz0-stat is-link"
          onClick={onOpenConnections}
          title="查看实时连接"
        >
          <span>连接</span>
          <strong>{activeConnCount != null ? activeConnCount : "—"}</strong>
        </button>
        <div className="hz0-stat">
          <span>内存</span>
          <strong>{memoryBytes ? formatBytes(memoryBytes) : "—"}</strong>
        </div>
      </div>
    </section>
  );
});

export default OverviewTelemetry;
