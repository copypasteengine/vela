import { memo, useId, useMemo, useState } from "react";
import { X } from "lucide-react";
import { motion } from "motion/react";
import { VELA_SPRING_TACTILE } from "../motion";
import type { KernelTraffic } from "../types";
import { cx, formatBytes, formatRate } from "../utils";

export type TelemetryVizMode = "bars" | "curve";

const VIZ_STORAGE_KEY = "vela.pure.telemetryVizMode";

export function loadTelemetryVizMode(): TelemetryVizMode {
  try {
    return window.localStorage.getItem(VIZ_STORAGE_KEY) === "curve"
      ? "curve"
      : "bars";
  } catch {
    return "bars";
  }
}

export function saveTelemetryVizMode(mode: TelemetryVizMode) {
  try {
    window.localStorage.setItem(VIZ_STORAGE_KEY, mode);
  } catch {
    // Ignore storage failures in restricted webviews.
  }
}

/**
 * Exact gap-preserving SVG path generator (matches backend 60s window & E2E curve checks).
 * Emits 1 M/L command per sample and starts a new M segment after >4s stream interruptions.
 */
export function buildTelemetryCurve(
  history: KernelTraffic[],
  width = 618,
  height = 68,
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
      ((Date.parse(point.updatedAt) - end + 59000) / 59000) * width,
    );
  const yFor = (value: number) =>
    height - 6 - (value / peak) * (height - 14);
  const hasGap = history.some(
    (point, index) =>
      index > 0 &&
      Date.parse(point.updatedAt) - Date.parse(history[index - 1].updatedAt) >
        4000,
  );
  const buildLine = (key: "downloadBps" | "uploadBps") =>
    history
      .map((point, index) => {
        const x = xFor(point);
        const y = yFor(point[key]);
        const gap =
          index > 0 &&
          Date.parse(point.updatedAt) -
            Date.parse(history[index - 1].updatedAt) >
            4000;
        return `${index && !gap ? "L" : "M"}${x.toFixed(1)},${y.toFixed(1)}`;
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

/** Upsample or normalize live history into 64 crisp needles for Studio Spectrum mode */
function buildStudioNeedles(history: KernelTraffic[], count = 64) {
  if (!history.length) {
    return Array.from({ length: count }, () => ({
      downBps: 0,
      upBps: 0,
      downPct: 4,
      upPct: 0,
      ageSec: 0,
      sourceIdx: -1,
    }));
  }
  const peak = Math.max(
    1024,
    ...history.flatMap((p) => [p.downloadBps, p.uploadBps]),
  );
  const endTs = Date.parse(history[history.length - 1].updatedAt) || Date.now();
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
    const downPct = Math.max(6, Math.min(100, Math.round((downBps / peak) * 96)));
    const upPct =
      upBps > 0
        ? Math.max(4, Math.min(downPct, Math.round((upBps / peak) * 96)))
        : 0;
    return {
      downBps,
      upBps,
      downPct,
      upPct,
      ageSec,
      sourceIdx: Math.round(pos),
    };
  });
}

const TelemetryChamber = memo(function TelemetryChamber({
  open,
  renderOverviewCurve,
  vizMode,
  onVizModeChange,
  connected,
  fresh,
  history,
  liveTraffic,
  memoryBytes,
  onClose,
}: {
  open: boolean;
  renderOverviewCurve: boolean;
  vizMode: TelemetryVizMode;
  onVizModeChange: (mode: TelemetryVizMode) => void;
  connected: boolean;
  fresh: boolean;
  history: KernelTraffic[];
  liveTraffic: KernelTraffic | null;
  memoryBytes: number | null;
  onClose: () => void;
}) {
  const gradId = useId().replaceAll(":", "");
  const [scrubIndex, setScrubIndex] = useState<number | null>(null);

  const width = 618;
  const height = 68;
  const curve = useMemo(
    () => buildTelemetryCurve(history, width, height),
    [history],
  );
  const needles = useMemo(() => buildStudioNeedles(history, 64), [history]);

  const hasSamples = connected && history.length > 1;
  const activeNeedle =
    scrubIndex != null && vizMode === "bars" ? needles[scrubIndex] : null;
  const activePoint =
    scrubIndex != null && vizMode === "curve" ? history[scrubIndex] : null;

  const shownDownBps = activeNeedle
    ? activeNeedle.downBps
    : activePoint
      ? activePoint.downloadBps
      : connected
        ? (liveTraffic?.downloadBps ?? 0)
        : 0;
  const shownUpBps = activeNeedle
    ? activeNeedle.upBps
    : activePoint
      ? activePoint.uploadBps
      : connected
        ? (liveTraffic?.uploadBps ?? 0)
        : 0;

  const scrubAgeSec = activeNeedle
    ? activeNeedle.ageSec
    : activePoint
      ? Math.max(
          0,
          Math.round((curve.end - Date.parse(activePoint.updatedAt)) / 1000),
        )
      : null;

  const scrubXRatio =
    activePoint && history.length > 1 ? curve.xFor(activePoint) / width : null;
  const scrubDownYRatio =
    activePoint && history.length > 1
      ? curve.yFor(activePoint.downloadBps) / height
      : null;
  const scrubUpYRatio =
    activePoint && history.length > 1
      ? curve.yFor(activePoint.uploadBps) / height
      : null;

  const maxIndex = vizMode === "bars" ? needles.length - 1 : history.length - 1;

  const handlePointerScrub = (clientX: number, rect: DOMRect) => {
    if (!hasSamples || !rect.width) return;
    const ratio = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
    if (vizMode === "bars") {
      setScrubIndex(Math.min(needles.length - 1, Math.floor(ratio * needles.length)));
    } else {
      const targetX = ratio * width;
      let bestIdx = 0;
      let bestDist = Number.POSITIVE_INFINITY;
      history.forEach((pt, idx) => {
        const d = Math.abs(curve.xFor(pt) - targetX);
        if (d < bestDist) {
          bestDist = d;
          bestIdx = idx;
        }
      });
      setScrubIndex(bestIdx);
    }
  };

  // Even when Chamber B is collapsed, keep the Overview SVG curve mounted while on Overview
  // with active history so live telemetry stays continuously hydrated & verifiable.
  const shouldRenderCurveSvg = renderOverviewCurve && hasSamples;

  return (
    <div
      className="dock-chamber is-telemetry"
      aria-label="实时吞吐遥测"
    >
      <div className="tel-chamber-head">
        <div className="tel-chamber-metrics">
          {scrubAgeSec != null && (
            <span className="tel-scrub-tag">
              {scrubAgeSec === 0 ? "此刻" : `${scrubAgeSec}秒前`}
            </span>
          )}
          <span className="tel-metric is-down">
            <em>↓</em>
            <strong>{connected ? formatRate(shownDownBps) : "0 B/s"}</strong>
          </span>
          <span className="tel-metric is-up">
            <em>↑</em>
            <strong>{connected ? formatRate(shownUpBps) : "0 B/s"}</strong>
          </span>
          {memoryBytes != null && memoryBytes > 0 && (
            <>
              <span className="tel-metric-sep" aria-hidden="true">
                ·
              </span>
              <span className="tel-metric is-meta">
                <em>RAM</em>
                <strong>{formatBytes(memoryBytes)}</strong>
              </span>
            </>
          )}
        </div>

        <div className="tel-chamber-actions">
          <div className="viz-mode-seg" role="group" aria-label="波形样式">
            <button
              type="button"
              className={cx(vizMode === "bars" && "is-active")}
              aria-pressed={vizMode === "bars"}
              onClick={() => {
                setScrubIndex(null);
                onVizModeChange("bars");
              }}
            >
              {vizMode === "bars" && (
                <motion.span
                  layoutId="vela-tel-viz-pill"
                  className="viz-mode-pill"
                  transition={VELA_SPRING_TACTILE}
                  aria-hidden="true"
                />
              )}
              <span>微柱</span>
            </button>
            <button
              type="button"
              className={cx(vizMode === "curve" && "is-active")}
              aria-pressed={vizMode === "curve"}
              onClick={() => {
                setScrubIndex(null);
                onVizModeChange("curve");
              }}
            >
              {vizMode === "curve" && (
                <motion.span
                  layoutId="vela-tel-viz-pill"
                  className="viz-mode-pill"
                  transition={VELA_SPRING_TACTILE}
                  aria-hidden="true"
                />
              )}
              <span>曲线</span>
            </button>
          </div>
          <button
            type="button"
            className="rail-icon-btn"
            aria-label="收起流量波形"
            title="收起 (Esc)"
            onClick={onClose}
          >
            <X size={13.5} aria-hidden="true" />
          </button>
        </div>
      </div>

      <div
        className="viz-stage"
        tabIndex={open && hasSamples ? 0 : -1}
        role="group"
        aria-label="最近 60 秒吞吐波形，悬停或左右方向键查看采样点"
        onPointerMove={(event) => {
          if (!open) return;
          handlePointerScrub(
            event.clientX,
            event.currentTarget.getBoundingClientRect(),
          );
        }}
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
          } else if (event.key === "Escape") {
            if (scrubIndex != null) {
              event.preventDefault();
              event.stopPropagation();
              setScrubIndex(null);
            }
          }
        }}
      >
        {vizMode === "bars" && (
          <div className="bars-wrap" aria-hidden="true">
            {needles.map((needle, idx) => {
              const isHot = scrubIndex === idx;
              const isDim = scrubIndex != null && scrubIndex !== idx;
              return (
                <div
                  key={idx}
                  className={cx(
                    "v-bar",
                    !hasSamples && "is-idle",
                    isHot && "is-hot",
                    isDim && "is-dim",
                  )}
                >
                  <span
                    className="v-bar-fill"
                    style={{ height: `${hasSamples ? needle.downPct : 6}%` }}
                  />
                  {hasSamples && needle.upPct > 0 && (
                    <span
                      className="v-bar-up"
                      style={{ height: `${needle.upPct}%` }}
                    />
                  )}
                </div>
              );
            })}
          </div>
        )}

        <div
          className="curve-wrap"
          style={
            vizMode !== "curve"
              ? {
                  position: "absolute",
                  width: 1,
                  height: 1,
                  overflow: "hidden",
                  opacity: 0,
                  pointerEvents: "none",
                }
              : undefined
          }
        >
          <svg
            viewBox={`0 0 ${width} ${height}`}
            preserveAspectRatio="none"
            role="img"
            aria-label={`最近 60 秒上传与下载速率曲线，${history.length} 个采样点`}
          >
            <defs>
              <linearGradient
                id={`pure-tel-${gradId}`}
                x1="0"
                y1="0"
                x2="0"
                y2="1"
              >
                <stop offset="0%" stopColor="var(--accent)" stopOpacity="0.24" />
                <stop offset="100%" stopColor="var(--accent)" stopOpacity="0" />
              </linearGradient>
            </defs>
            {shouldRenderCurveSvg ? (
              <>
                {curve.areaPath && (
                  <path
                    d={curve.areaPath}
                    fill={`url(#pure-tel-${gradId})`}
                  />
                )}
                <path d={curve.downloadPath} className="chart-download" />
                <path d={curve.uploadPath} className="chart-upload" />
              </>
            ) : (
              vizMode === "curve" && (
                <g aria-hidden="true" opacity="0.55">
                  <line
                    x1="0"
                    y1={height - 6}
                    x2={width}
                    y2={height - 6}
                    stroke="var(--hairline-strong)"
                    strokeWidth="1"
                    strokeDasharray="3 5"
                  />
                </g>
              )
            )}
          </svg>
          {vizMode === "curve" &&
            scrubXRatio != null &&
            scrubDownYRatio != null &&
            scrubUpYRatio != null && (
              <>
                <span
                  className="curve-scrub-line"
                  style={{ left: `${(scrubXRatio * 100).toFixed(2)}%` }}
                />
                <span
                  className="curve-scrub-dot"
                  style={{
                    left: `${(scrubXRatio * 100).toFixed(2)}%`,
                    top: `${(scrubDownYRatio * 100).toFixed(2)}%`,
                  }}
                />
                <span
                  className="curve-scrub-dot is-up"
                  style={{
                    left: `${(scrubXRatio * 100).toFixed(2)}%`,
                    top: `${(scrubUpYRatio * 100).toFixed(2)}%`,
                  }}
                />
              </>
            )}
        </div>

        {!connected && (
          <div className="viz-empty-hint">连接后实时展示最近 60 秒上下行波形</div>
        )}
        {connected && !hasSamples && (
          <div className="viz-empty-hint">
            {fresh ? "正在采集首个流量样本…" : "等待内核推送实时速率…"}
          </div>
        )}
      </div>
    </div>
  );
});

export default TelemetryChamber;
