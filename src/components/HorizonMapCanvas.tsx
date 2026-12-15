import { useEffect, useRef, useState } from "react";
import type { ChainStageMapState } from "../context/SpatialStageContext";
import { REGION_COORDINATES } from "../data/regionCoordinates";
import { REGION_LAND_PATHS } from "../data/regionShapes";
import { WORLD_LAND_PATH } from "../data/worldLand";
import type { RegionView } from "../types";
import { countryName, cx } from "../utils";

export interface HorizonMapCanvasProps {
  mode?: "overview" | "panorama" | "nodes" | "standby" | "ambient" | "chain";
  regions: RegionView[];
  activeCode?: string | null;
  originCode?: string | null;
  activeLatencyMs?: number | null;
  highlightCodes?: string[];
  extraArcCodes?: string[];
  showActiveCallout?: boolean;
  connected: boolean;
  directOnly: boolean;
  hoveredCode?: string | null;
  atlasOpen: boolean;
  hasNotice?: boolean;
  chainStage?: ChainStageMapState | null;
  onHoverRegion?: (code: string | null) => void;
  onSelectRegion?: (code: string) => void;
}

interface HubHit {
  code: string;
  label: string;
  ms: number | null;
  x: number;
  y: number;
  r: number;
}

const DEFAULT_ORIGIN: readonly [number, number] = [31.23, 121.47];
const DEFAULT_FALLBACK_HUBS = ["JP", "HK", "SG", "TW", "US", "DE"];
// Full 360° Eura-Pacific world bounds (Iceland x=415 through Brazil x=1347 & Greenland x=1407; Arctic y=4 through Cape Horn y=375)
const PANORAMA = { cx: 904, cy: 194, spanW: 1020, spanH: 372 };

const HUB_LAYOUT: Record<
  string,
  {
    dx: number;
    dy: number;
    align: CanvasTextAlign;
    badgeLeft: boolean;
    badgeAbove: boolean;
  }
> = {
  DE: { dx: 11, dy: -6, align: "left", badgeLeft: false, badgeAbove: true },
  GB: { dx: -11, dy: -6, align: "right", badgeLeft: true, badgeAbove: true },
  NL: { dx: 11, dy: -10, align: "left", badgeLeft: false, badgeAbove: true },
  SG: { dx: 11, dy: 5, align: "left", badgeLeft: false, badgeAbove: false },
  HK: { dx: -11, dy: 5, align: "right", badgeLeft: true, badgeAbove: false },
  TW: { dx: 11, dy: 8, align: "left", badgeLeft: false, badgeAbove: false },
  KR: { dx: 10, dy: -10, align: "left", badgeLeft: false, badgeAbove: true },
  JP: { dx: 11, dy: -8, align: "left", badgeLeft: false, badgeAbove: true },
  AU: { dx: 11, dy: 6, align: "left", badgeLeft: false, badgeAbove: false },
  US: { dx: -11, dy: -7, align: "right", badgeLeft: true, badgeAbove: true },
  CA: { dx: -11, dy: -9, align: "right", badgeLeft: true, badgeAbove: true },
};

let worldPath2D: Path2D | null = null;
const regionPathCache: Record<string, Path2D | null> = {};

function getWorldPath(): Path2D | null {
  if (!worldPath2D && typeof Path2D !== "undefined" && WORLD_LAND_PATH) {
    worldPath2D = new Path2D(WORLD_LAND_PATH);
  }
  return worldPath2D;
}

function getRegionPath(code: string): Path2D | null {
  const upper = code.toUpperCase();
  if (!(upper in regionPathCache)) {
    const d = REGION_LAND_PATHS[upper];
    regionPathCache[upper] =
      d && typeof Path2D !== "undefined" ? new Path2D(d) : null;
  }
  return regionPathCache[upper];
}

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

/** Eura-Pacific projection: shifts Americas (lon < -30) onto right copy (+960) so trans-Pacific routes fly cleanly across the Pacific! */
function projectEuraPacific(lat: number, lon: number): [number, number] {
  let x = ((lon + 180) / 360) * 960;
  if (lon < -30) x += 960;
  const y = ((85 - lat) / 360) * 960;
  return [x, y];
}

function quadPoint(
  x0: number,
  y0: number,
  cx: number,
  cy: number,
  x1: number,
  y1: number,
  t: number,
): [number, number] {
  const mt = 1 - t;
  return [
    mt * mt * x0 + 2 * mt * t * cx + t * t * x1,
    mt * mt * y0 + 2 * mt * t * cy + t * t * y1,
  ];
}

function quadTangent(
  x0: number,
  y0: number,
  cx: number,
  cy: number,
  x1: number,
  y1: number,
  t: number,
): number {
  return Math.atan2(
    2 * (1 - t) * (cy - y0) + 2 * t * (y1 - cy),
    2 * (1 - t) * (cx - x0) + 2 * t * (x1 - cx),
  );
}

/** De Casteljau split for smooth cubic-out partial Bezier draw-in */
function drawPartialQuad(
  ctx: CanvasRenderingContext2D,
  x0: number,
  y0: number,
  cx: number,
  cy: number,
  x1: number,
  y1: number,
  u: number,
): [number, number] {
  const t = clamp(u, 0.001, 1);
  const q0x = x0 + (cx - x0) * t;
  const q0y = y0 + (cy - y0) * t;
  const q1x = cx + (x1 - cx) * t;
  const q1y = cy + (y1 - cy) * t;
  const ex = q0x + (q1x - q0x) * t;
  const ey = q0y + (q1y - q0y) * t;
  ctx.beginPath();
  ctx.moveTo(x0, y0);
  ctx.quadraticCurveTo(q0x, q0y, ex, ey);
  ctx.stroke();
  return [ex, ey];
}

function computeArcControl(
  x0: number,
  y0: number,
  x1: number,
  y1: number,
  code?: string | null,
): [number, number] {
  const mx = (x0 + x1) / 2;
  const my = (y0 + y1) / 2;
  const dist = Math.hypot(x1 - x0, y1 - y0);
  if (code === "SG" || code === "HK") {
    return [mx + clamp(dist * 0.24, 16, 42), my - clamp(dist * 0.05, 4, 16)];
  }
  return [mx, my - clamp(dist * 0.26, 22, 92)];
}

function drawRoundedRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const rr = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + rr, y);
  ctx.arcTo(x + w, y, x + w, y + h, rr);
  ctx.arcTo(x + w, y + h, x, y + h, rr);
  ctx.arcTo(x, y + h, x, y, rr);
  ctx.arcTo(x, y, x + w, y, rr);
  ctx.closePath();
}

function drawMapCallout(
  ctx: CanvasRenderingContext2D,
  text: string,
  anchorX: number,
  anchorY: number,
  W: number,
  H: number,
  opts: {
    isDark: boolean;
    accent?: boolean;
    origin?: boolean;
    preview?: boolean;
    dim?: boolean;
    preferLeft?: boolean;
    preferAbove?: boolean;
    offsetX?: number;
    offsetY?: number;
    alpha?: number;
  },
) {
  const {
    isDark,
    accent = false,
    origin = false,
    preview = false,
    dim = false,
    preferLeft = false,
    preferAbove = false,
    offsetX = 12,
    offsetY = 10,
    alpha = 1,
  } = opts;

  ctx.save();
  ctx.globalAlpha = clamp(alpha, 0, 1);
  ctx.font =
    accent || preview
      ? '600 11.5px "SF Pro Text", -apple-system, "PingFang SC", sans-serif'
      : '500 11.5px "SF Pro Text", -apple-system, "PingFang SC", sans-serif';
  const textW = ctx.measureText(text).width;
  const padX = 9;
  const bw = Math.ceil(textW + padX * 2);
  const bh = accent || preview ? 23 : 21;

  let bx = preferLeft ? anchorX - bw - offsetX : anchorX + offsetX;
  let by = preferAbove ? anchorY - bh - offsetY : anchorY - bh / 2;
  bx = clamp(bx, 18, Math.max(18, W - bw - 18));
  by = clamp(by, 56, Math.max(56, H - 88 - bh));

  ctx.shadowColor = isDark
    ? "rgba(0, 0, 0, 0.52)"
    : "rgba(62, 48, 30, 0.14)";
  ctx.shadowBlur = 14;
  ctx.shadowOffsetY = 3;
  drawRoundedRect(ctx, bx, by, bw, bh, 999);
  if (isDark) {
    ctx.fillStyle = preview
      ? "rgba(16, 25, 36, 0.94)"
      : accent
        ? dim
          ? "rgba(18, 22, 30, 0.88)"
          : "rgba(15, 20, 29, 0.92)"
        : "rgba(13, 18, 26, 0.88)";
    ctx.fill();
    ctx.shadowColor = "transparent";
    ctx.strokeStyle = preview
      ? "rgba(92, 217, 166, 0.65)"
      : accent
        ? dim
          ? "rgba(139, 149, 168, 0.34)"
          : "rgba(229, 200, 155, 0.56)"
        : origin
          ? "rgba(92, 217, 166, 0.44)"
          : "rgba(214, 228, 248, 0.22)";
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.fillStyle = preview
      ? "#d9faec"
      : accent
        ? dim
          ? "#b4bccb"
          : "#f6e8ce"
        : origin
          ? "#c6f5e3"
          : "#d8e2f0";
  } else {
    ctx.fillStyle = "rgba(255, 253, 247, 0.96)";
    ctx.fill();
    ctx.shadowColor = "transparent";
    ctx.strokeStyle = preview
      ? "rgba(15, 109, 79, 0.52)"
      : accent
        ? dim
          ? "rgba(102, 88, 70, 0.34)"
          : "rgba(122, 82, 20, 0.46)"
        : origin
          ? "rgba(15, 109, 79, 0.40)"
          : "rgba(96, 78, 58, 0.22)";
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.fillStyle = preview
      ? "#0b543c"
      : accent
        ? dim
          ? "#665a4c"
          : "#613f0d"
        : origin
          ? "#0e5c42"
          : "#2f2922";
  }

  ctx.textBaseline = "middle";
  ctx.textAlign = "left";
  ctx.fillText(text, bx + padX, by + bh / 2 + 0.5);
  ctx.restore();
}

function drawRouteLeg(
  ctx: CanvasRenderingContext2D,
  x0: number,
  y0: number,
  cx: number,
  cy: number,
  x1: number,
  y1: number,
  opts: {
    isDark: boolean;
    active: boolean;
    reduced: boolean;
    phase: number;
    isRelay?: boolean;
    isPreview?: boolean;
    progress?: number;
    alpha?: number;
  },
) {
  const {
    isDark,
    active,
    reduced,
    phase,
    isRelay = false,
    isPreview = false,
    progress = 1,
    alpha = 1,
  } = opts;

  ctx.save();
  ctx.globalAlpha = clamp(alpha, 0, 1);

  if (isPreview) {
    ctx.setLineDash([5, 5]);
    ctx.lineDashOffset = reduced ? 0 : -(phase * 46);
    ctx.strokeStyle = isDark
      ? "rgba(92, 217, 166, 0.80)"
      : "rgba(15, 109, 79, 0.72)";
    ctx.lineWidth = 1.9;
    ctx.lineCap = "round";
    drawPartialQuad(ctx, x0, y0, cx, cy, x1, y1, progress);

    if (progress > 0.56) {
      const [mx, my] = quadPoint(x0, y0, cx, cy, x1, y1, 0.54);
      const ang = quadTangent(x0, y0, cx, cy, x1, y1, 0.54);
      ctx.setLineDash([]);
      ctx.translate(mx, my);
      ctx.rotate(ang);
      ctx.fillStyle = isDark ? "#5cd9a6" : "#0f6d4f";
      ctx.beginPath();
      ctx.moveTo(4.5, 0);
      ctx.lineTo(-3.4, -3);
      ctx.lineTo(-1.7, 0);
      ctx.lineTo(-3.4, 3);
      ctx.closePath();
      ctx.fill();
    }
    ctx.restore();
    return;
  }

  if (!active) {
    ctx.setLineDash([4, 5]);
    ctx.strokeStyle = isDark
      ? "rgba(139, 149, 168, 0.42)"
      : "rgba(112, 96, 76, 0.40)";
    ctx.lineWidth = 1.4;
    drawPartialQuad(ctx, x0, y0, cx, cy, x1, y1, progress);
    ctx.restore();
    return;
  }

  const grad = ctx.createLinearGradient(x0, y0, x1, y1);
  if (isDark) {
    grad.addColorStop(0, isRelay ? "#e5c89b" : "#5cd9a6");
    grad.addColorStop(0.55, "#b3dcc2");
    grad.addColorStop(1, isRelay ? "#5cd9a6" : "#e5c89b");
  } else {
    grad.addColorStop(0, isRelay ? "#8c5c16" : "#0f6d4f");
    grad.addColorStop(0.55, "#3a7250");
    grad.addColorStop(1, isRelay ? "#0f6d4f" : "#7a5214");
  }

  // Soft luminance corridor ribbon
  ctx.strokeStyle = grad;
  ctx.lineWidth = 7.5;
  ctx.globalAlpha = (isDark ? 0.18 : 0.12) * alpha;
  ctx.lineCap = "round";
  drawPartialQuad(ctx, x0, y0, cx, cy, x1, y1, progress);

  // Core beam
  ctx.globalAlpha = 0.96 * alpha;
  ctx.lineWidth = 2.05;
  const [tipX, tipY] = drawPartialQuad(ctx, x0, y0, cx, cy, x1, y1, progress);

  // Bright launch comet during draw-in
  if (progress < 0.995 && !reduced) {
    const tipGlow = ctx.createRadialGradient(tipX, tipY, 0, tipX, tipY, 13);
    tipGlow.addColorStop(
      0,
      isDark ? "rgba(255, 250, 236, 0.95)" : "rgba(122, 82, 20, 0.78)",
    );
    tipGlow.addColorStop(1, "rgba(255, 250, 236, 0)");
    ctx.fillStyle = tipGlow;
    ctx.beginPath();
    ctx.arc(tipX, tipY, 13, 0, Math.PI * 2);
    ctx.fill();
  }

  // Subtle traveling photonic bead on settled live arcs
  if (progress >= 0.995 && !reduced) {
    const [px, py] = quadPoint(x0, y0, cx, cy, x1, y1, phase);
    const beadAlpha = Math.sin(phase * Math.PI) * 0.85 * alpha;
    if (beadAlpha > 0.04) {
      ctx.save();
      ctx.globalAlpha = beadAlpha;
      const beadHalo = ctx.createRadialGradient(px, py, 0, px, py, 8);
      beadHalo.addColorStop(
        0,
        isDark ? "rgba(255, 248, 232, 0.92)" : "rgba(15, 109, 79, 0.72)",
      );
      beadHalo.addColorStop(
        0.45,
        isDark ? "rgba(92, 217, 166, 0.36)" : "rgba(122, 82, 20, 0.24)",
      );
      beadHalo.addColorStop(1, "rgba(0, 0, 0, 0)");
      ctx.fillStyle = beadHalo;
      ctx.beginPath();
      ctx.arc(px, py, 8, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = isDark ? "#fff8eb" : "#0f6d4f";
      ctx.beginPath();
      ctx.arc(px, py, 2.0, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
    }
  }

  // Midpoint flight arrowhead
  if (progress >= 0.54) {
    const [midX, midY] = quadPoint(x0, y0, cx, cy, x1, y1, 0.52);
    const midAng = quadTangent(x0, y0, cx, cy, x1, y1, 0.52);
    ctx.save();
    ctx.translate(midX, midY);
    ctx.rotate(midAng);
    ctx.fillStyle = isDark ? "#f7e8cc" : "#6a4510";
    ctx.beginPath();
    ctx.moveTo(5, 0);
    ctx.lineTo(-3.8, -3.4);
    ctx.lineTo(-1.9, 0);
    ctx.lineTo(-3.8, 3.4);
    ctx.closePath();
    ctx.fill();
    ctx.restore();
  }

  // Flowing telemetry comet bead
  if (!reduced && progress >= 0.98) {
    const t = phase % 1;
    const tailT = Math.max(0, t - 0.11);
    const [px, py] = quadPoint(x0, y0, cx, cy, x1, y1, t);
    const [tx, ty] = quadPoint(x0, y0, cx, cy, x1, y1, tailT);

    const tailGrad = ctx.createLinearGradient(tx, ty, px, py);
    tailGrad.addColorStop(0, "rgba(255, 248, 232, 0)");
    tailGrad.addColorStop(
      1,
      isDark ? "rgba(255, 248, 232, 0.92)" : "rgba(122, 82, 20, 0.82)",
    );
    ctx.strokeStyle = tailGrad;
    ctx.lineWidth = 2.4;
    ctx.beginPath();
    ctx.moveTo(tx, ty);
    ctx.lineTo(px, py);
    ctx.stroke();

    const glow = ctx.createRadialGradient(px, py, 0, px, py, 9.5);
    glow.addColorStop(
      0,
      isDark ? "rgba(255, 248, 232, 0.9)" : "rgba(122, 82, 20, 0.6)",
    );
    glow.addColorStop(1, "rgba(255, 248, 232, 0)");
    ctx.fillStyle = glow;
    ctx.beginPath();
    ctx.arc(px, py, 9.5, 0, Math.PI * 2);
    ctx.fill();

    ctx.fillStyle = isDark ? "#fffaf0" : "#6a4510";
    ctx.beginPath();
    ctx.arc(px, py, 2.3, 0, Math.PI * 2);
    ctx.fill();
  }

  ctx.restore();
}

export default function HorizonMapCanvas({
  mode = "overview",
  regions,
  activeCode,
  originCode,
  activeLatencyMs,
  highlightCodes,
  extraArcCodes,
  showActiveCallout = true,
  connected,
  directOnly,
  hoveredCode,
  atlasOpen,
  hasNotice = false,
  chainStage,
  onHoverRegion,
  onSelectRegion,
}: HorizonMapCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const hubsRef = useRef<HubHit[]>([]);
  const [pointerHover, setPointerHover] = useState<string | null>(null);

  const propsRef = useRef({
    mode,
    regions,
    activeCode,
    originCode,
    activeLatencyMs,
    highlightCodes,
    extraArcCodes,
    showActiveCallout,
    connected,
    directOnly,
    hoveredCode,
    atlasOpen,
    hasNotice,
    chainStage,
    pointerHover,
  });
  propsRef.current = {
    mode,
    regions,
    activeCode,
    originCode,
    activeLatencyMs,
    highlightCodes,
    extraArcCodes,
    showActiveCallout,
    connected,
    directOnly,
    hoveredCode,
    atlasOpen,
    hasNotice,
    chainStage,
    pointerHover,
  };

  // Kinetic flight launch & arrival shockwave ripple state
  const arcLaunchStartRef = useRef<number>(0);
  const arcProgressRef = useRef<number>(1);
  const arrivalRippleStartRef = useRef<number>(0);
  const arrivalRippleDoneRef = useRef<boolean>(true);
  const hoverAlphaRef = useRef<number>(0);
  const lastPreviewCodeRef = useRef<string | null>(null);
  const prevFlightKeyRef = useRef<string>("");

  const activeKey = [
    activeCode?.toUpperCase() || "",
    connected ? "1" : "0",
    directOnly ? "d" : "p",
    chainStage?.active ? `c:${chainStage.entryCode || ""}:${chainStage.exitCode || ""}` : "",
  ].join("|");

  useEffect(() => {
    if (!prevFlightKeyRef.current) {
      prevFlightKeyRef.current = activeKey;
      return;
    }
    if (prevFlightKeyRef.current === activeKey) return;
    prevFlightKeyRef.current = activeKey;
    const reduced =
      typeof window !== "undefined" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (reduced) {
      arcProgressRef.current = 1;
      arrivalRippleDoneRef.current = true;
      return;
    }
    arcLaunchStartRef.current = performance.now();
    arcProgressRef.current = 0.04;
    arrivalRippleStartRef.current = 0;
    arrivalRippleDoneRef.current = false;
  }, [activeKey]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    let rafId = 0;
    let mapT = 0;
    let lastTs = performance.now();

    const drawFrame = (now: number) => {
      const dt = Math.min(0.06, Math.max(0.004, (now - lastTs) / 1000));
      lastTs = now;

      const {
        mode: curMode,
        regions: curRegions,
        activeCode: curActive,
        originCode: curOrigin,
        activeLatencyMs: curLatency,
        highlightCodes: curHighlights,
        extraArcCodes: curExtraArcs,
        showActiveCallout: curShowCallout,
        connected: curConnected,
        directOnly: curDirectOnly,
        hoveredCode: curHovered,
        chainStage: curChain,
        pointerHover: curPointerHover,
      } = propsRef.current;

      const W = canvas.clientWidth || window.innerWidth || 1280;
      const H = canvas.clientHeight || window.innerHeight || 800;
      if (!W || !H) return;

      const dpr = Math.min(2, window.devicePixelRatio || 1);
      if (
        canvas.width !== Math.round(W * dpr) ||
        canvas.height !== Math.round(H * dpr)
      ) {
        canvas.width = Math.round(W * dpr);
        canvas.height = Math.round(H * dpr);
      }

      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, W, H);

      const reduced =
        typeof window !== "undefined" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      const isDark = document.documentElement.dataset.theme !== "light";
      const isChain = curMode === "chain" && Boolean(curChain?.active);
      const isAmbient =
        !isChain &&
        (curMode === "ambient" || curMode === "nodes" || curMode === "standby");
      const isProxyLive = curConnected && !curDirectOnly;

      // Advance kinetic flight draw-in (520ms cubic-out)
      if (!reduced && arcLaunchStartRef.current > 0 && arcProgressRef.current < 1) {
        const p = clamp((now - arcLaunchStartRef.current) / 520, 0, 1);
        arcProgressRef.current = 1 - Math.pow(1 - p, 3);
        if (
          arcProgressRef.current >= 0.94 &&
          !arrivalRippleStartRef.current &&
          !arrivalRippleDoneRef.current
        ) {
          arrivalRippleStartRef.current = now;
        }
        if (p >= 1) arcProgressRef.current = 1;
      }

      // Advance arrival ripple (680ms)
      let rippleP = -1;
      if (
        !reduced &&
        arrivalRippleStartRef.current > 0 &&
        !arrivalRippleDoneRef.current
      ) {
        rippleP = (now - arrivalRippleStartRef.current) / 680;
        if (rippleP >= 1) {
          arrivalRippleDoneRef.current = true;
          arrivalRippleStartRef.current = 0;
          rippleP = -1;
        }
      }

      const regionByCode = new Map<string, RegionView>();
      for (const r of curRegions) {
        regionByCode.set(r.code.toUpperCase(), r);
      }

      const activeUpper = curActive?.toUpperCase() || null;
      const effectiveActive =
        activeUpper && REGION_COORDINATES[activeUpper]
          ? activeUpper
          : curRegions[0]?.code.toUpperCase() &&
              REGION_COORDINATES[curRegions[0].code.toUpperCase()]
            ? curRegions[0].code.toUpperCase()
            : "JP";

      // Smooth hoverAlpha lerp for ghost preview arc
      const rawPreview = (curHovered || curPointerHover)?.toUpperCase() || null;
      const hasPreviewTarget = Boolean(
        !isChain &&
          !isAmbient &&
          rawPreview &&
          rawPreview !== effectiveActive &&
          REGION_COORDINATES[rawPreview],
      );
      if (hasPreviewTarget && rawPreview) {
        lastPreviewCodeRef.current = rawPreview;
        hoverAlphaRef.current = reduced
          ? 1
          : hoverAlphaRef.current + (1 - hoverAlphaRef.current) * 0.24;
        if (hoverAlphaRef.current > 0.99) hoverAlphaRef.current = 1;
      } else {
        hoverAlphaRef.current = reduced ? 0 : hoverAlphaRef.current * 0.78;
        if (hoverAlphaRef.current < 0.02) {
          hoverAlphaRef.current = 0;
          lastPreviewCodeRef.current = null;
        }
      }
      const previewCode = lastPreviewCodeRef.current;

      // Static rock-steady Full 360° Eura-Pacific Panorama projection.
      // Reserve clean lower horizon on Overview so the bare editorial hero and
      // live telemetry sit below the continents without touching South America.
      const focalX = W * 0.5;
      const topSafe = isAmbient ? 24 : 52;
      const bottomSafe = isChain
        ? Math.min(352, H * 0.46)
        : isAmbient
          ? 24
          : Math.min(208, Math.max(170, H * 0.27));
      const availW = Math.max(320, W - 24);
      const availH = Math.max(180, H - topSafe - bottomSafe);
      const focalY = topSafe + availH * (isChain ? 0.5 : 0.48);
      const scale = Math.min(availW / PANORAMA.spanW, availH / PANORAMA.spanH);
      const toScreen = (wx: number, wy: number): [number, number] => [
        focalX + (wx - PANORAMA.cx) * scale,
        focalY + (wy - PANORAMA.cy) * scale,
      ];
      const codeToScreen = (code: string): [number, number] | null => {
        const coords = REGION_COORDINATES[code.toUpperCase()];
        if (!coords) return null;
        const [wx, wy] = projectEuraPacific(coords[0], coords[1]);
        return toScreen(wx, wy);
      };

      // 1. Atmospheric Basin Wash
      ctx.save();
      const oceanGrad = ctx.createRadialGradient(
        W * 0.5,
        H * 0.44,
        40,
        W * 0.5,
        H * 0.46,
        Math.max(W, H) * 0.68,
      );
      if (isDark) {
        oceanGrad.addColorStop(
          0,
          isProxyLive || isChain
            ? "rgba(26, 40, 64, 0.54)"
            : "rgba(20, 27, 40, 0.34)",
        );
        oceanGrad.addColorStop(0.62, "rgba(13, 18, 28, 0.18)");
        oceanGrad.addColorStop(1, "rgba(10, 12, 16, 0)");
      } else {
        oceanGrad.addColorStop(
          0,
          isProxyLive || isChain
            ? "rgba(208, 192, 168, 0.38)"
            : "rgba(218, 208, 190, 0.26)",
        );
        oceanGrad.addColorStop(0.62, "rgba(234, 225, 208, 0.16)");
        oceanGrad.addColorStop(1, "rgba(246, 245, 241, 0)");
      }
      ctx.fillStyle = oceanGrad;
      ctx.fillRect(0, 0, W, H);
      ctx.restore();

      // 2. Quiet 30° Graticule
      ctx.save();
      ctx.strokeStyle = isDark
        ? "rgba(188, 210, 242, 0.068)"
        : "rgba(104, 84, 58, 0.085)";
      ctx.lineWidth = 0.8;
      // Graticule coordinates are purely decorative; keep them quieter than UI meta copy.
      ctx.font = '500 10.5px "SF Mono", Menlo, monospace';
      ctx.fillStyle = isDark
        ? "rgba(162, 180, 208, 0.34)"
        : "rgba(104, 86, 64, 0.46)";

      for (let lon = -30; lon <= 330; lon += 30) {
        const wx = ((lon + 180) / 360) * 960;
        const [sx] = toScreen(wx, PANORAMA.cy);
        if (sx < 26 || sx > W - 26) continue;
        ctx.beginPath();
        ctx.moveTo(sx, 50);
        ctx.lineTo(sx, H - 72);
        ctx.stroke();
        if (!isAmbient && !(isChain && (sx < 520 || sx > W - 280))) {
          const normLon = (((lon + 180) % 360) + 360) % 360 - 180;
          const label =
            normLon === 0
              ? "0°"
              : normLon === 180 || normLon === -180
                ? "180°"
                : normLon > 0
                  ? `${normLon}°E`
                  : `${Math.abs(normLon)}°W`;
          ctx.textAlign = "center";
          ctx.textBaseline = "top";
          ctx.fillText(label, sx, 54);
        }
      }

      for (let lat = -60; lat <= 60; lat += 30) {
        const wy = ((85 - lat) / 360) * 960;
        const [, sy] = toScreen(PANORAMA.cx, wy);
        if (sy < 68 || sy > H - 86) continue;
        ctx.beginPath();
        ctx.moveTo(0, sy);
        ctx.lineTo(W, sy);
        ctx.stroke();
        if (!isAmbient) {
          const label =
            lat === 0 ? "EQ" : lat > 0 ? `${lat}°N` : `${Math.abs(lat)}°S`;
          ctx.textAlign = "right";
          ctx.textBaseline = "bottom";
          ctx.fillText(label, W - 14, sy - 4);
        }
      }
      ctx.restore();

      // 3. Vector Landmasses + Crisp Coastlines (single exact 360° period, zero duplicate Greenland)
      const landPath = getWorldPath();
      const highlightSet = new Set<string>(
        (curHighlights || []).map((c) => c.toUpperCase()),
      );
      if (landPath) {
        ctx.save();
        ctx.translate(focalX - PANORAMA.cx * scale, focalY - PANORAMA.cy * scale);
        ctx.scale(scale, scale);

        // Clip cleanly to one unsplit 360° globe: jog around Greenland's northeast tip (y<47, x=450..1410)
        // while keeping Iceland/Europe/Africa whole on left (x>=400) and Brazil/South America whole on right (x<=1360)
        ctx.beginPath();
        ctx.moveTo(450, -10);
        ctx.lineTo(1412, -10);
        ctx.lineTo(1412, 47);
        ctx.lineTo(1360, 47);
        ctx.lineTo(1360, 420);
        ctx.lineTo(400, 420);
        ctx.lineTo(400, 47);
        ctx.lineTo(450, 47);
        ctx.closePath();
        ctx.clip();

        // Sculpted zenithal landmass gradient for dimensional relief
        const landGrad = ctx.createLinearGradient(0, 40, 0, 320);
        if (isDark) {
          if (isProxyLive || isChain) {
            landGrad.addColorStop(0, "#212b3d");
            landGrad.addColorStop(0.55, "#192130");
            landGrad.addColorStop(1, "#131924");
          } else {
            landGrad.addColorStop(0, "#1a2130");
            landGrad.addColorStop(1, "#121721");
          }
        } else if (isProxyLive || isChain) {
          landGrad.addColorStop(0, "#ebe6dc");
          landGrad.addColorStop(0.55, "#e2dcd0");
          landGrad.addColorStop(1, "#d8d1c3");
        } else {
          landGrad.addColorStop(0, "#eeeae1");
          landGrad.addColorStop(1, "#e4dfd4");
        }
        const coastStroke = isDark
          ? isProxyLive || isChain
            ? "rgba(218, 232, 255, 0.38)"
            : "rgba(182, 198, 224, 0.24)"
          : isProxyLive || isChain
            ? "rgba(92, 74, 52, 0.32)"
            : "rgba(106, 90, 70, 0.24)";

        // Pass 1: Stroke outer coastline across both copies FIRST (width 1.9/scale)
        // so Pass 2's opaque fill completely erases the internal 180° antimeridian seam!
        const strokeCopy = (offsetX: number) => {
          ctx.save();
          if (offsetX) ctx.translate(offsetX, 0);
          ctx.strokeStyle = coastStroke;
          ctx.lineWidth = 1.9 / scale;
          ctx.lineJoin = "round";
          ctx.stroke(landPath);
          ctx.restore();
        };
        strokeCopy(0);
        strokeCopy(960);

        // Pass 2: Opaque landmass fill + luminous active/preview country territory highlights
        const tintCodes = new Set<string>();
        if (!isChain && !curDirectOnly && effectiveActive) {
          tintCodes.add(effectiveActive);
        }
        if (previewCode && hoverAlphaRef.current > 0.1) {
          tintCodes.add(previewCode);
        }
        highlightSet.forEach((c) => tintCodes.add(c));
        if (isChain && curChain?.entryCode) tintCodes.add(curChain.entryCode.toUpperCase());
        if (isChain && curChain?.exitCode) tintCodes.add(curChain.exitCode.toUpperCase());

        const fillCopy = (offsetX: number) => {
          ctx.save();
          if (offsetX) ctx.translate(offsetX, 0);
          ctx.fillStyle = landGrad;
          ctx.fill(landPath);

          tintCodes.forEach((c) => {
            const rp = getRegionPath(c);
            if (!rp) return;
            const isEmerald = isChain
              ? c === curChain?.exitCode?.toUpperCase()
              : c === previewCode && c !== effectiveActive;
            ctx.fillStyle = isEmerald
              ? isDark
                ? "rgba(92, 217, 166, 0.24)"
                : "rgba(15, 109, 79, 0.18)"
              : isDark
                ? "rgba(229, 200, 155, 0.24)"
                : "rgba(154, 108, 30, 0.16)";
            ctx.fill(rp);
            ctx.strokeStyle = isEmerald
              ? isDark
                ? "rgba(92, 217, 166, 0.52)"
                : "rgba(15, 109, 79, 0.44)"
              : isDark
                ? "rgba(229, 200, 155, 0.50)"
                : "rgba(122, 82, 20, 0.38)";
            ctx.lineWidth = 1.15 / scale;
            ctx.lineJoin = "round";
            ctx.stroke(rp);
          });
          ctx.restore();
        };
        fillCopy(0);
        fillCopy(960);
        ctx.restore();
      }

      // 4. Origin Coordinates (Shanghai default or directExit origin)
      const originCoords =
        curOrigin && REGION_COORDINATES[curOrigin.toUpperCase()]
          ? REGION_COORDINATES[curOrigin.toUpperCase()]
          : DEFAULT_ORIGIN;
      const [owx, owy] = projectEuraPacific(originCoords[0], originCoords[1]);
      const [ox, oy] = toScreen(owx, owy);
      const pulsePhase = (mapT * 0.28) % 1;

      // Determine visible hub codes
      const hubCodes =
        curRegions.length > 0
          ? curRegions
              .map((r) => r.code.toUpperCase())
              .filter((c) => Boolean(REGION_COORDINATES[c]))
              .slice(0, 18)
          : DEFAULT_FALLBACK_HUBS;

      // 5A. Ambient Highlight Arcs (from Connections / Subscriptions / Nodes!)
      if (isAmbient && (curExtraArcs?.length || curHighlights?.length)) {
        const arcCodes = Array.from(
          new Set([
            ...(curExtraArcs || []).map((c) => c.toUpperCase()),
            ...(curHighlights || []).map((c) => c.toUpperCase()),
          ]),
        );
        arcCodes.forEach((c) => {
          const pt = codeToScreen(c);
          if (!pt) return;
          const [hx, hy] = pt;
          const [hcx, hcy] = computeArcControl(ox, oy, hx, hy, c);
          drawRouteLeg(ctx, ox, oy, hcx, hcy, hx, hy, {
            isDark,
            active: true,
            reduced,
            phase: pulsePhase,
            isPreview: true,
            alpha: 0.9,
          });
          ctx.save();
          const hg = ctx.createRadialGradient(hx, hy, 1, hx, hy, 28);
          hg.addColorStop(
            0,
            isDark ? "rgba(92, 217, 166, 0.50)" : "rgba(15, 109, 79, 0.30)",
          );
          hg.addColorStop(1, "rgba(0,0,0,0)");
          ctx.fillStyle = hg;
          ctx.beginPath();
          ctx.arc(hx, hy, 28, 0, Math.PI * 2);
          ctx.fill();
          ctx.restore();
        });
      }

      // 5B. Chain Flight Studio Mode (Interactive 2-Hop Choreography)
      if (isChain && curChain) {
        const entryCode = curChain.entryCode?.toUpperCase() || null;
        const exitCode = curChain.exitCode?.toUpperCase() || null;
        const hoverEntry = curChain.hoverEntryCode?.toUpperCase() || null;
        const hoverExit = curChain.hoverExitCode?.toUpperCase() || null;
        const entryPt = entryCode ? codeToScreen(entryCode) : null;
        const exitPt = exitCode ? codeToScreen(exitCode) : null;

        // Dashed preview legs when hovering entry/exit candidates
        if (hoverEntry && hoverEntry !== entryCode) {
          const hp = codeToScreen(hoverEntry);
          if (hp) {
            const [c1x, c1y] = computeArcControl(ox, oy, hp[0], hp[1], hoverEntry);
            drawRouteLeg(ctx, ox, oy, c1x, c1y, hp[0], hp[1], {
              isDark,
              active: true,
              reduced,
              phase: pulsePhase,
              isPreview: true,
              alpha: 0.78,
            });
          }
        }
        if (hoverExit && hoverExit !== exitCode) {
          const hp = codeToScreen(hoverExit);
          const from = entryPt ?? [ox, oy];
          if (hp) {
            const [c2x, c2y] = computeArcControl(from[0], from[1], hp[0], hp[1], hoverExit);
            drawRouteLeg(ctx, from[0], from[1], c2x, c2y, hp[0], hp[1], {
              isDark,
              active: true,
              reduced,
              phase: pulsePhase,
              isPreview: true,
              alpha: 0.78,
            });
          }
        }

        // Committed Hop 1 & Hop 2
        const p1 = clamp(arcProgressRef.current * 1.6, 0.01, 1);
        const p2 = clamp((arcProgressRef.current - 0.35) * 1.55, 0.01, 1);
        if (entryPt) {
          const [c1x, c1y] = computeArcControl(ox, oy, entryPt[0], entryPt[1], entryCode);
          drawRouteLeg(ctx, ox, oy, c1x, c1y, entryPt[0], entryPt[1], {
            isDark,
            active: true,
            reduced,
            phase: pulsePhase,
            progress: p1,
          });
        }
        if (exitPt) {
          const from = entryPt ?? [ox, oy];
          const [c2x, c2y] = computeArcControl(from[0], from[1], exitPt[0], exitPt[1], exitCode);
          if (!entryPt || arcProgressRef.current > 0.35) {
            drawRouteLeg(ctx, from[0], from[1], c2x, c2y, exitPt[0], exitPt[1], {
              isDark,
              active: Boolean(entryPt),
              reduced,
              phase: (pulsePhase + 0.5) % 1,
              isRelay: Boolean(entryPt),
              progress: entryPt ? p2 : p1,
            });
          }
        }

        // Interactive clickable studio beacons + collision-free country labels
        const nextHubs: HubHit[] = [];
        type ChainLabelBox = { x1: number; y1: number; x2: number; y2: number };
        const chainOccupied: ChainLabelBox[] = [
          { x1: ox - 58, y1: oy - 38, x2: ox + 58, y2: oy + 16 },
        ];
        if (entryPt) {
          chainOccupied.push({
            x1: entryPt[0] - 92,
            y1: entryPt[1] - 18,
            x2: entryPt[0] + 92,
            y2: entryPt[1] + 46,
          });
        }
        if (exitPt) {
          chainOccupied.push({
            x1: exitPt[0] - 92,
            y1: exitPt[1] - 46,
            x2: exitPt[0] + 92,
            y2: exitPt[1] + 24,
          });
        }
        const chainCandidates: Array<{
          code: string;
          sx: number;
          sy: number;
          ms: number;
          nodeCount: number;
        }> = [];

        hubCodes.forEach((c) => {
          const pt = codeToScreen(c);
          if (!pt) return;
          const [sx, sy] = pt;
          const reg = regionByCode.get(c);
          nextHubs.push({
            code: c,
            label: countryName(c),
            ms: reg?.bestLatencyMs ?? null,
            x: sx,
            y: sy,
            r: 24,
          });
          chainOccupied.push({ x1: sx - 6, y1: sy - 6, x2: sx + 6, y2: sy + 6 });
          const isEntry = c === entryCode;
          const isExit = c === exitCode;

          ctx.save();
          if (isEntry || isExit) {
            // Semantic alignment with Chain Studio console:
            // 01 入口 = Champagne Gold, 02 落地 = Emerald
            const col = isExit
              ? isDark
                ? "#5cd9a6"
                : "#0f6d4f"
              : isDark
                ? "#e5c89b"
                : "#7a5214";
            const halo = ctx.createRadialGradient(sx, sy, 1, sx, sy, 28);
            halo.addColorStop(
              0,
              isExit
                ? "rgba(92, 217, 166, 0.42)"
                : "rgba(229, 200, 155, 0.45)",
            );
            halo.addColorStop(1, "rgba(0,0,0,0)");
            ctx.fillStyle = halo;
            ctx.beginPath();
            ctx.arc(sx, sy, 28, 0, Math.PI * 2);
            ctx.fill();

            ctx.strokeStyle = col;
            ctx.lineWidth = 1.6;
            ctx.beginPath();
            ctx.arc(sx, sy, 9 + (reduced ? 0 : Math.sin(mapT * 2.4) * 2), 0, Math.PI * 2);
            ctx.stroke();

            ctx.fillStyle = col;
            ctx.beginPath();
            ctx.arc(sx, sy, 4, 0, Math.PI * 2);
            ctx.fill();
          } else {
            ctx.strokeStyle = isDark
              ? "rgba(212, 226, 248, 0.44)"
              : "rgba(104, 86, 66, 0.36)";
            ctx.lineWidth = 1.1;
            ctx.beginPath();
            ctx.arc(sx, sy, 5.4, 0, Math.PI * 2);
            ctx.stroke();
            ctx.fillStyle = isDark ? "#dfe7f6" : "#3a3128";
            ctx.beginPath();
            ctx.arc(sx, sy, 2.5, 0, Math.PI * 2);
            ctx.fill();

            chainCandidates.push({
              code: c,
              sx,
              sy,
              ms: reg?.bestLatencyMs ?? 99999,
              nodeCount: reg?.nodeCount ?? 0,
            });
          }
          ctx.restore();
        });

        if (chainCandidates.length > 0) {
          chainCandidates.sort(
            (a, b) => a.ms - b.ms || b.nodeCount - a.nodeCount,
          );
          ctx.save();
          ctx.font =
            '500 11.5px "SF Pro Text", -apple-system, "PingFang SC", sans-serif';
          ctx.textBaseline = "middle";
          const labelFill = isDark
            ? "rgba(214, 224, 240, 0.80)"
            : "rgba(60, 48, 34, 0.82)";
          const labelHalo = isDark
            ? "rgba(10, 12, 16, 0.78)"
            : "rgba(246, 245, 241, 0.88)";

          for (const item of chainCandidates) {
            const text = countryName(item.code);
            const tw = ctx.measureText(text).width;
            const th = 13;
            const pref = HUB_LAYOUT[item.code];
            const slots: Array<{ dx: number; dy: number; align: CanvasTextAlign }> = [];
            if (pref) slots.push(pref);
            slots.push(
              { dx: 11, dy: 0, align: "left" },
              { dx: -11, dy: 0, align: "right" },
              { dx: 0, dy: -16, align: "center" },
              { dx: 0, dy: 16, align: "center" },
            );

            for (const slot of slots) {
              const tx = item.sx + slot.dx;
              const ty = item.sy + slot.dy;
              const x1 =
                slot.align === "left"
                  ? tx
                  : slot.align === "right"
                    ? tx - tw
                    : tx - tw / 2;
              const box: ChainLabelBox = {
                x1: x1 - 2,
                y1: ty - th / 2 - 2,
                x2: x1 + tw + 2,
                y2: ty + th / 2 + 2,
              };
              if (
                box.x1 < 16 ||
                box.x2 > W - 16 ||
                box.y1 < 58 ||
                box.y2 > H - 200
              ) {
                continue;
              }
              const hit = chainOccupied.some(
                (r) =>
                  box.x1 < r.x2 &&
                  box.x2 > r.x1 &&
                  box.y1 < r.y2 &&
                  box.y2 > r.y1,
              );
              if (hit) continue;
              ctx.textAlign = slot.align;
              ctx.lineWidth = 2.6;
              ctx.lineJoin = "round";
              ctx.strokeStyle = labelHalo;
              ctx.strokeText(text, tx, ty);
              ctx.fillStyle = labelFill;
              ctx.fillText(text, tx, ty);
              chainOccupied.push(box);
              break;
            }
          }
          ctx.restore();
        }
        hubsRef.current = nextHubs;

        // Origin & Hop Callouts
        ctx.save();
        ctx.fillStyle = isDark ? "#5cd9a6" : "#0f6d4f";
        ctx.beginPath();
        ctx.arc(ox, oy, 3.8, 0, Math.PI * 2);
        ctx.fill();
        ctx.restore();

        drawMapCallout(ctx, "00 本机", ox, oy, W, H, {
          isDark,
          origin: true,
          preferLeft: true,
          preferAbove: true,
        });
        if (entryPt && entryCode) {
          drawMapCallout(
            ctx,
            `01 入口 · ${countryName(entryCode)}${curChain.entryLatencyMs != null ? ` · ${curChain.entryLatencyMs} ms` : ""}`,
            entryPt[0],
            entryPt[1],
            W,
            H,
            {
              isDark,
              accent: true,
              preferLeft: entryPt[0] > W * 0.5,
              preferAbove: false,
              offsetY: 14,
            },
          );
        }
        if (exitPt && exitCode) {
          drawMapCallout(
            ctx,
            `02 落地 · ${countryName(exitCode)}${curChain.exitLatencyMs != null ? ` · ${curChain.exitLatencyMs} ms` : ""}`,
            exitPt[0],
            exitPt[1],
            W,
            H,
            {
              isDark,
              preview: true,
              preferLeft: exitPt[0] > W * 0.55,
              preferAbove: true,
              offsetY: 14,
            },
          );
        }

        if (!reduced) mapT += dt * 1.4;
        return;
      }

      // 5C. Standard Overview / Ambient Route Arc
      const destPt = codeToScreen(effectiveActive);
      if (destPt && !curDirectOnly) {
        const [dx, dy] = destPt;
        const [cx, cy] = computeArcControl(ox, oy, dx, dy, effectiveActive);
        drawRouteLeg(ctx, ox, oy, cx, cy, dx, dy, {
          isDark,
          active: isProxyLive,
          reduced,
          phase: pulsePhase,
          progress: arcProgressRef.current,
        });
      }

      // 6. Smoothly Faded Hover Ghost Preview Arc
      let previewPos: [number, number] | null = null;
      if (!isAmbient && hoverAlphaRef.current > 0.02 && previewCode) {
        const pt = codeToScreen(previewCode);
        if (pt) {
          previewPos = pt;
          const [px, py] = pt;
          const [pcx, pcy] = computeArcControl(ox, oy, px, py, previewCode);
          drawRouteLeg(ctx, ox, oy, pcx, pcy, px, py, {
            isDark,
            active: true,
            reduced,
            phase: pulsePhase,
            isPreview: true,
            alpha: hoverAlphaRef.current,
          });
        }
      }

      // 7. Interactive Global City Beacons + Collision-Free Multi-Region Labels
      const nextHubs: HubHit[] = [];
      type LabelBox = { x1: number; y1: number; x2: number; y2: number };
      const occupiedRects: LabelBox[] = [];
      const padBox = (b: LabelBox, m = 4): LabelBox => ({
        x1: b.x1 - m,
        y1: b.y1 - m,
        x2: b.x2 + m,
        y2: b.y2 + m,
      });
      const overlapsAny = (candidate: LabelBox): boolean =>
        occupiedRects.some(
          (r) =>
            candidate.x1 < r.x2 &&
            candidate.x2 > r.x1 &&
            candidate.y1 < r.y2 &&
            candidate.y2 > r.y1,
        );

      // Reserve origin, active destination, and hovered callout zones first
      occupiedRects.push({ x1: ox - 56, y1: oy - 38, x2: ox + 56, y2: oy + 16 });
      if (destPt && !curDirectOnly) {
        occupiedRects.push({
          x1: destPt[0] - 84,
          y1: destPt[1] - 40,
          x2: destPt[0] + 84,
          y2: destPt[1] + 20,
        });
      }
      if (previewPos) {
        occupiedRects.push({
          x1: previewPos[0] - 80,
          y1: previewPos[1] - 38,
          x2: previewPos[0] + 80,
          y2: previewPos[1] + 20,
        });
      }

      const labelCandidates: Array<{
        code: string;
        sx: number;
        sy: number;
        ms: number;
        nodeCount: number;
      }> = [];

      hubCodes.forEach((c) => {
        const pt = codeToScreen(c);
        if (!pt) return;
        const [sx, sy] = pt;
        const reg = regionByCode.get(c);
        const isActive = !curDirectOnly && c === effectiveActive;
        const isHovered = Boolean(
          !isAmbient &&
            hoverAlphaRef.current > 0.1 &&
            previewCode &&
            c === previewCode,
        );
        if (!isAmbient) {
          nextHubs.push({
            code: c,
            label: countryName(c),
            ms: reg?.bestLatencyMs ?? null,
            x: sx,
            y: sy,
            r: 22,
          });
        }
        // Keep hub dots protected from text overlap
        occupiedRects.push({ x1: sx - 6, y1: sy - 6, x2: sx + 6, y2: sy + 6 });
        if (isActive) return;

        ctx.save();
        if (isHovered) {
          const ha = hoverAlphaRef.current;
          const halo = ctx.createRadialGradient(sx, sy, 1, sx, sy, 22);
          halo.addColorStop(
            0,
            isDark
              ? `rgba(92, 217, 166, ${0.42 * ha})`
              : `rgba(15, 109, 79, ${0.24 * ha})`,
          );
          halo.addColorStop(1, "rgba(0,0,0,0)");
          ctx.fillStyle = halo;
          ctx.beginPath();
          ctx.arc(sx, sy, 22, 0, Math.PI * 2);
          ctx.fill();

          ctx.strokeStyle = isDark
            ? `rgba(92, 217, 166, ${0.88 * ha})`
            : `rgba(15, 109, 79, ${0.80 * ha})`;
          ctx.lineWidth = 1.5;
          ctx.beginPath();
          ctx.arc(sx, sy, 9.5, 0, Math.PI * 2);
          ctx.stroke();
        } else {
          ctx.strokeStyle = isDark
            ? "rgba(212, 226, 248, 0.36)"
            : "rgba(104, 86, 66, 0.32)";
          ctx.lineWidth = 1.1;
          ctx.beginPath();
          ctx.arc(sx, sy, 5.2, 0, Math.PI * 2);
          ctx.stroke();
        }

        ctx.fillStyle = isHovered
          ? isDark
            ? "#5cd9a6"
            : "#0f6d4f"
          : isDark
            ? "#dfe7f6"
            : "#3a3128";
        ctx.beginPath();
        ctx.arc(sx, sy, isHovered ? 3.5 : 2.6, 0, Math.PI * 2);
        ctx.fill();
        ctx.restore();

        if (!isAmbient && !isHovered) {
          labelCandidates.push({
            code: c,
            sx,
            sy,
            ms: reg?.bestLatencyMs ?? 99999,
            nodeCount: reg?.nodeCount ?? 0,
          });
        }
      });

      // Place non-overlapping country labels by priority (fastest / richest hubs first)
      if (!isAmbient && labelCandidates.length > 0) {
        labelCandidates.sort(
          (a, b) => a.ms - b.ms || b.nodeCount - a.nodeCount,
        );
        ctx.save();
        ctx.font =
          '500 11.5px "SF Pro Text", -apple-system, "PingFang SC", sans-serif';
        ctx.textBaseline = "middle";
        const labelFill = isDark
          ? "rgba(214, 224, 240, 0.78)"
          : "rgba(60, 48, 34, 0.82)";
        const labelHalo = isDark
          ? "rgba(10, 12, 16, 0.76)"
          : "rgba(246, 245, 241, 0.86)";

        for (const item of labelCandidates) {
          const text = countryName(item.code);
          const tw = ctx.measureText(text).width;
          const th = 13;
          const pref = HUB_LAYOUT[item.code];
          const slots: Array<{ dx: number; dy: number; align: CanvasTextAlign }> = [];
          if (pref) slots.push(pref);
          slots.push(
            { dx: 11, dy: 0, align: "left" },
            { dx: -11, dy: 0, align: "right" },
            { dx: 0, dy: -16, align: "center" },
            { dx: 0, dy: 16, align: "center" },
          );

          for (const slot of slots) {
            const tx = item.sx + slot.dx;
            const ty = item.sy + slot.dy;
            const x1 =
              slot.align === "left"
                ? tx
                : slot.align === "right"
                  ? tx - tw
                  : tx - tw / 2;
            const box: LabelBox = {
              x1,
              y1: ty - th / 2,
              x2: x1 + tw,
              y2: ty + th / 2,
            };
            if (
              box.x1 < 14 ||
              box.x2 > W - 14 ||
              box.y1 < 56 ||
              box.y2 > H - 84
            ) {
              continue;
            }
            if (overlapsAny(padBox(box, 2))) continue;
            ctx.textAlign = slot.align;
            ctx.lineWidth = 2.6;
            ctx.lineJoin = "round";
            ctx.strokeStyle = labelHalo;
            ctx.strokeText(text, tx, ty);
            ctx.fillStyle = labelFill;
            ctx.fillText(text, tx, ty);
            occupiedRects.push(padBox(box, 2));
            break;
          }
        }
        ctx.restore();
      }
      hubsRef.current = nextHubs;

      // 8. Origin Beacon
      ctx.save();
      const origHalo = ctx.createRadialGradient(ox, oy, 1, ox, oy, 18);
      origHalo.addColorStop(
        0,
        isDark ? "rgba(92, 217, 166, 0.38)" : "rgba(15, 109, 79, 0.24)",
      );
      origHalo.addColorStop(1, "rgba(0,0,0,0)");
      ctx.fillStyle = origHalo;
      ctx.beginPath();
      ctx.arc(ox, oy, 18, 0, Math.PI * 2);
      ctx.fill();

      ctx.strokeStyle = isDark
        ? "rgba(92, 217, 166, 0.72)"
        : "rgba(15, 109, 79, 0.68)";
      ctx.lineWidth = 1.3;
      ctx.beginPath();
      ctx.arc(ox, oy, 7.2, 0, Math.PI * 2);
      ctx.stroke();

      ctx.fillStyle = isDark ? "#5cd9a6" : "#0f6d4f";
      ctx.beginPath();
      ctx.arc(ox, oy, 3.2, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();

      // 9. Active Destination Beacon + Kinetic Arrival Shockwave Ripple
      if (destPt && !curDirectOnly) {
        const [dx, dy] = destPt;
        ctx.save();
        if (isProxyLive) {
          const halo = ctx.createRadialGradient(dx, dy, 1, dx, dy, 30);
          halo.addColorStop(
            0,
            isDark
              ? "rgba(229, 200, 155, 0.48)"
              : "rgba(122, 82, 20, 0.28)",
          );
          halo.addColorStop(1, "rgba(0,0,0,0)");
          ctx.fillStyle = halo;
          ctx.beginPath();
          ctx.arc(dx, dy, 30, 0, Math.PI * 2);
          ctx.fill();

          // Arrival shockwave ring
          if (rippleP >= 0 && rippleP <= 1) {
            const easeR = 1 - Math.pow(1 - rippleP, 2.4);
            ctx.strokeStyle = isDark
              ? `rgba(229, 200, 155, ${(1 - rippleP) * 0.85})`
              : `rgba(122, 82, 20, ${(1 - rippleP) * 0.75})`;
            ctx.lineWidth = 1.8;
            ctx.beginPath();
            ctx.arc(dx, dy, 8 + easeR * 28, 0, Math.PI * 2);
            ctx.stroke();
          }

          const ringR = 8.5 + (reduced ? 0 : Math.sin(mapT * 2.2) * 1.8);
          ctx.strokeStyle = isDark
            ? "rgba(229, 200, 155, 0.82)"
            : "rgba(122, 82, 20, 0.72)";
          ctx.lineWidth = 1.5;
          ctx.beginPath();
          ctx.arc(dx, dy, ringR, 0, Math.PI * 2);
          ctx.stroke();

          ctx.fillStyle = isDark ? "#f7e8cc" : "#7a5214";
          ctx.beginPath();
          ctx.arc(dx, dy, 4.0, 0, Math.PI * 2);
          ctx.fill();
        } else {
          ctx.strokeStyle = isDark
            ? "rgba(162, 174, 194, 0.55)"
            : "rgba(112, 96, 76, 0.52)";
          ctx.lineWidth = 1.3;
          ctx.beginPath();
          ctx.arc(dx, dy, 8, 0, Math.PI * 2);
          ctx.stroke();
          ctx.fillStyle = isDark ? "#b4bccb" : "#6a5846";
          ctx.beginPath();
          ctx.arc(dx, dy, 3.4, 0, Math.PI * 2);
          ctx.fill();
        }
        ctx.restore();

        // 10. Crisp Callout Pills (Overview vivid mode only)
        if (!isAmbient && curShowCallout) {
          drawMapCallout(ctx, "本机", ox, oy, W, H, {
            isDark,
            origin: true,
            preferLeft: true,
            preferAbove: true,
          });
          const activeReg = regionByCode.get(effectiveActive);
          const ms = curLatency ?? activeReg?.bestLatencyMs ?? null;
          const lay = HUB_LAYOUT[effectiveActive] || {
            badgeLeft: dx > W * 0.58,
            badgeAbove: true,
          };
          const destLabel = `${countryName(effectiveActive)}${ms != null ? ` · ${ms} ms` : ""}`;
          drawMapCallout(ctx, destLabel, dx, dy, W, H, {
            isDark,
            accent: true,
            dim: !isProxyLive,
            preferLeft: lay.badgeLeft,
            preferAbove: lay.badgeAbove,
          });
        }
      } else if (!isAmbient && curShowCallout && curDirectOnly) {
        drawMapCallout(ctx, "本机 · 直连", ox, oy, W, H, {
          isDark,
          origin: true,
          preferLeft: true,
          preferAbove: true,
        });
      }

      // Hover Preview Callout Pill
      if (!isAmbient && previewPos && previewCode && hoverAlphaRef.current > 0.12) {
        const pReg = regionByCode.get(previewCode);
        const pMs = pReg?.bestLatencyMs ?? null;
        const pLay = HUB_LAYOUT[previewCode] || {
          badgeLeft: previewPos[0] > W * 0.58,
          badgeAbove: true,
        };
        drawMapCallout(
          ctx,
          `${countryName(previewCode)}${pMs != null ? ` · ${pMs} ms` : ""}`,
          previewPos[0],
          previewPos[1],
          W,
          H,
          {
            isDark,
            preview: true,
            preferLeft: pLay.badgeLeft,
            preferAbove: pLay.badgeAbove,
            offsetY: 15,
            alpha: hoverAlphaRef.current,
          },
        );
      }

      if (!reduced) mapT += dt * 1.4;
    };

    const tick = (now: number) => {
      if (!document.hidden) {
        drawFrame(now);
      }
      rafId = window.requestAnimationFrame(tick);
    };

    const onVisibility = () => {
      if (!document.hidden) {
        lastTs = performance.now();
        drawFrame(lastTs);
      }
    };

    document.addEventListener("visibilitychange", onVisibility);
    rafId = window.requestAnimationFrame(tick);

    return () => {
      window.cancelAnimationFrame(rafId);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  const hitTest = (clientX: number, clientY: number): HubHit | null => {
    const canvas = canvasRef.current;
    if (!canvas) return null;
    const rect = canvas.getBoundingClientRect();
    const x = clientX - rect.left;
    const y = clientY - rect.top;
    let best: HubHit | null = null;
    let bestDist = Infinity;
    for (const hub of hubsRef.current) {
      const d = Math.hypot(x - hub.x, y - hub.y);
      if (d <= hub.r && d < bestDist) {
        best = hub;
        bestDist = d;
      }
    }
    return best;
  };

  const interactive =
    mode === "overview" ||
    mode === "panorama" ||
    (mode === "chain" && Boolean(chainStage?.active));

  return (
    <canvas
      ref={canvasRef}
      className={cx("hz0-canvas")}
      style={{
        cursor: interactive && pointerHover ? "pointer" : "default",
        pointerEvents: interactive ? "auto" : "none",
      }}
      aria-label="全球代理航线地图"
      onPointerMove={(event) => {
        if (!interactive) return;
        const hit = hitTest(event.clientX, event.clientY);
        const nextCode = hit?.code ?? null;
        if (nextCode !== pointerHover) {
          setPointerHover(nextCode);
          onHoverRegion?.(nextCode);
        }
      }}
      onPointerLeave={() => {
        if (pointerHover !== null) {
          setPointerHover(null);
          onHoverRegion?.(null);
        }
      }}
      onClick={(event) => {
        if (!interactive) return;
        const hit = hitTest(event.clientX, event.clientY);
        if (!hit) return;
        if (mode === "chain" && chainStage?.active) {
          chainStage.onSelectMapRegion?.(hit.code);
        } else {
          onSelectRegion?.(hit.code);
        }
      }}
    />
  );
}
