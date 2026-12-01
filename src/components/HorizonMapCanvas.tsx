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
}

interface PillBox {
  text: string;
  x: number;
  y: number;
  w: number;
  sub?: boolean;
  accent?: "entry" | "exit" | "default";
}

const DEFAULT_ORIGIN: readonly [number, number] = [31.23, 121.47];
const DEFAULT_FALLBACK_HUBS = ["JP", "HK", "SG", "US", "DE", "GB", "AU"];
const WORLD_VX = 18;
const WORLD_VY = 0;
const WORLD_VW = 924;
const WORLD_VH = 376;

let worldPath2D: Path2D | null = null;
const regionPathCache: Record<string, Path2D | null> = {};

function getWorldPath(): Path2D | null {
  if (!worldPath2D && WORLD_LAND_PATH) {
    worldPath2D = new Path2D(WORLD_LAND_PATH);
  }
  return worldPath2D;
}

function getRegionPath(code: string): Path2D | null {
  const upper = code.toUpperCase();
  if (!(upper in regionPathCache)) {
    const d = REGION_LAND_PATHS[upper];
    regionPathCache[upper] = d ? new Path2D(d) : null;
  }
  return regionPathCache[upper];
}

function projectGeo(lat: number, lon: number): [number, number] {
  return [((lon + 180) / 360) * 960, ((85 - lat) / 360) * 960];
}

function evalQuadBezier(
  p0: readonly [number, number],
  p1: readonly [number, number],
  p2: readonly [number, number],
  t: number,
): [number, number] {
  const u = 1 - t;
  return [
    u * u * p0[0] + 2 * u * t * p1[0] + t * t * p2[0],
    u * u * p0[1] + 2 * u * t * p1[1] + t * t * p2[1],
  ];
}

function arcControlPoint(
  p0: readonly [number, number],
  p2: readonly [number, number],
  liftRatio = 0.24,
  minLift = 22,
  maxLift = 92,
): [number, number] {
  const dist = Math.hypot(p2[0] - p0[0], p2[1] - p0[1]);
  const lift = Math.min(maxLift, Math.max(minLift, dist * liftRatio));
  return [(p0[0] + p2[0]) / 2, (p0[1] + p2[1]) / 2 - lift];
}

function drawPartialQuadBezier(
  ctx: CanvasRenderingContext2D,
  p0: readonly [number, number],
  p1: readonly [number, number],
  p2: readonly [number, number],
  progress: number,
) {
  const steps = 36;
  const clamped = Math.min(1, Math.max(0.02, progress));
  const maxI = Math.max(1, Math.round(steps * clamped));
  ctx.beginPath();
  ctx.moveTo(p0[0], p0[1]);
  for (let i = 1; i <= maxI; i++) {
    const pt = evalQuadBezier(p0, p1, p2, (i / steps) * clamped);
    ctx.lineTo(pt[0], pt[1]);
  }
}

function roundedPillPath(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const radius = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.lineTo(x + w - radius, y);
  ctx.arcTo(x + w, y, x + w, y + radius, radius);
  ctx.lineTo(x + w, y + h - radius);
  ctx.arcTo(x + w, y + h, x + w - radius, y + h, radius);
  ctx.lineTo(x + radius, y + h);
  ctx.arcTo(x, y + h, x, y + h - radius, radius);
  ctx.lineTo(x, y + radius);
  ctx.arcTo(x, y, x + radius, y, radius);
  ctx.closePath();
}

function drawCalloutPill(
  ctx: CanvasRenderingContext2D,
  text: string,
  x: number,
  y: number,
  isLight: boolean,
  sub = false,
  accent: "entry" | "exit" | "default" = "default",
) {
  ctx.save();
  ctx.font = sub
    ? '560 10px "PingFang SC", "SF Mono", sans-serif'
    : '600 10.5px "SF Mono", Menlo, monospace';
  const padX = 10;
  const w = ctx.measureText(text).width + padX * 2;
  const h = 23;
  const rx = Math.round(x - w / 2);
  const ry = Math.round(y - h / 2);
  ctx.shadowColor = isLight ? "rgba(18, 32, 62, 0.14)" : "rgba(0, 0, 0, 0.5)";
  ctx.shadowBlur = 14;
  ctx.shadowOffsetY = 3;
  roundedPillPath(ctx, rx, ry, w, h, 999);
  ctx.fillStyle = isLight ? "rgba(255, 255, 255, 0.97)" : "rgba(13, 21, 37, 0.94)";
  ctx.fill();
  ctx.shadowColor = "transparent";
  ctx.strokeStyle =
    accent === "entry"
      ? isLight
        ? "rgba(37, 99, 235, 0.42)"
        : "rgba(110, 168, 255, 0.52)"
      : accent === "exit"
        ? isLight
          ? "rgba(15, 140, 118, 0.46)"
          : "rgba(94, 224, 196, 0.56)"
        : isLight
          ? "rgba(22, 42, 80, 0.14)"
          : "rgba(218, 234, 255, 0.22)";
  ctx.lineWidth = accent === "default" ? 1 : 1.25;
  ctx.stroke();
  ctx.fillStyle =
    accent === "entry"
      ? isLight
        ? "#1d4ed8"
        : "#93c5fd"
      : accent === "exit"
        ? isLight
          ? "#0b7a66"
          : "#6ee7cf"
        : isLight
          ? "#141d2e"
          : "#eef4ff";
  ctx.textBaseline = "middle";
  ctx.textAlign = "center";
  ctx.fillText(text, x, y + 0.5);
  ctx.restore();
}

/**
 * Separates nearby callout pills (e.g. CN / HK / TW / SG) so labels never collide.
 */
function resolvePillCollisions(
  pills: PillBox[],
  minX: number,
  maxX: number,
  minY: number,
  maxY: number,
) {
  for (let pass = 0; pass < 4; pass++) {
    for (let i = 0; i < pills.length; i++) {
      for (let j = i + 1; j < pills.length; j++) {
        const a = pills[i];
        const b = pills[j];
        const minDx = (a.w + b.w) / 2 + 10;
        const minDy = 27;
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        if (Math.abs(dx) < minDx && Math.abs(dy) < minDy) {
          const pushY = (minDy - Math.abs(dy)) / 2 + 2;
          if (dy >= 0) {
            a.y -= pushY;
            b.y += pushY;
          } else {
            a.y += pushY;
            b.y -= pushY;
          }
          if (Math.abs(dx) < 28) {
            const pushX = 16;
            if (dx >= 0) {
              a.x -= pushX;
              b.x += pushX;
            } else {
              a.x += pushX;
              b.x -= pushX;
            }
          }
        }
      }
    }
    for (const p of pills) {
      const half = p.w / 2 + 8;
      p.x = Math.max(minX + half, Math.min(maxX - half, p.x));
      p.y = Math.max(minY, Math.min(maxY, p.y));
    }
  }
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
  const isChain = mode === "chain" && Boolean(chainStage?.active);
  const isPanorama =
    !isChain && (mode === "panorama" || mode === "nodes" || mode === "standby");
  const interactiveMap = isChain || mode === "overview" || isPanorama;

  const canvasRef = useRef<HTMLCanvasElement>(null);
  const hubsRef = useRef<HubHit[]>([]);
  const pulseRef = useRef(0.62);
  const arcProgressRef = useRef(1);
  const arrivalRippleRef = useRef(0);
  const hoverAlphaRef = useRef(0);
  const lastHoverCodeRef = useRef<string | null>(null);
  const prevTargetRef = useRef<string | null | undefined>(activeCode);
  const prevChainSigRef = useRef<string>("");

  // Continuous 2D damped camera rig across all pages + Chain Flight Studio
  const camZoomRef = useRef(1);
  const camFocusXRef = useRef(WORLD_VX + WORLD_VW / 2);
  const camFocusYRef = useRef(WORLD_VY + WORLD_VH / 2);
  const camViewYRef = useRef(0.43);
  const [chainMapHover, setChainMapHover] = useState<string | null>(null);

  const [theme, setTheme] = useState<"light" | "dark">(() =>
    typeof document !== "undefined" &&
    document.documentElement.dataset.theme === "light"
      ? "light"
      : "dark",
  );
  const [sizeTick, setSizeTick] = useState(0);

  useEffect(() => {
    if (!isChain) setChainMapHover(null);
  }, [isChain]);

  useEffect(() => {
    const syncTheme = () => {
      const next =
        document.documentElement.dataset.theme === "light" ? "light" : "dark";
      setTheme((prev) => (prev === next ? prev : next));
    };
    syncTheme();
    const observer = new MutationObserver(syncTheme);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => setSizeTick((t) => t + 1));
    observer.observe(canvas);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (prevTargetRef.current !== activeCode) {
      prevTargetRef.current = activeCode;
      const reduced =
        typeof window !== "undefined" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      arcProgressRef.current = reduced ? 1 : 0.04;
      arrivalRippleRef.current = reduced ? 0 : 1;
    }
  }, [activeCode]);

  const chainSig = isChain
    ? `${chainStage?.entryCode ?? ""}>${chainStage?.exitCode ?? ""}:${chainStage?.verified ? "v" : ""}`
    : "";

  useEffect(() => {
    if (isChain && chainSig !== prevChainSigRef.current) {
      prevChainSigRef.current = chainSig;
      const reduced =
        typeof window !== "undefined" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      if (!reduced) {
        arcProgressRef.current = 0.06;
        arrivalRippleRef.current = 1;
      }
    }
  }, [isChain, chainSig]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const reduced =
      typeof window !== "undefined" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;

    const regionByCode = new Map<string, RegionView>();
    regions.forEach((r) => regionByCode.set(r.code.toUpperCase(), r));

    const targetCode =
      activeCode && REGION_COORDINATES[activeCode.toUpperCase()]
        ? activeCode.toUpperCase()
        : null;
    const hovCode =
      !isChain &&
      hoveredCode &&
      hoveredCode.toUpperCase() !== targetCode &&
      REGION_COORDINATES[hoveredCode.toUpperCase()]
        ? hoveredCode.toUpperCase()
        : null;
    if (hovCode) {
      lastHoverCodeRef.current = hovCode;
      if (reduced) hoverAlphaRef.current = 1;
    } else if (reduced) {
      hoverAlphaRef.current = 0;
      lastHoverCodeRef.current = null;
    }

    const normalizedOrigin = originCode?.toUpperCase() || null;
    const resolvedOriginCoord =
      normalizedOrigin && REGION_COORDINATES[normalizedOrigin]
        ? REGION_COORDINATES[normalizedOrigin]
        : null;
    const originCoord = resolvedOriginCoord ?? DEFAULT_ORIGIN;
    const canDrawTargetArc =
      !directOnly &&
      Boolean(targetCode) &&
      (connected
        ? normalizedOrigin !== targetCode
        : Boolean(resolvedOriginCoord && normalizedOrigin !== targetCode));

    const highlightSet = new Set<string>(
      (highlightCodes ?? [])
        .map((c) => c.toUpperCase())
        .filter((c) => REGION_COORDINATES[c]),
    );
    const extraArcList = Array.from(
      new Set(
        (extraArcCodes ?? [])
          .map((c) => c.toUpperCase())
          .filter(
            (c) =>
              c !== targetCode &&
              c !== normalizedOrigin &&
              REGION_COORDINATES[c],
          ),
      ),
    ).slice(0, 6);

    const chainEntry =
      chainStage?.entryCode && REGION_COORDINATES[chainStage.entryCode.toUpperCase()]
        ? chainStage.entryCode.toUpperCase()
        : null;
    const chainExit =
      chainStage?.exitCode && REGION_COORDINATES[chainStage.exitCode.toUpperCase()]
        ? chainStage.exitCode.toUpperCase()
        : null;
    const chainHoverEntry =
      chainStage?.hoverEntryCode &&
      REGION_COORDINATES[chainStage.hoverEntryCode.toUpperCase()]
        ? chainStage.hoverEntryCode.toUpperCase()
        : isChain && chainStage?.activeSlot !== "exit" && chainMapHover
          ? chainMapHover
          : null;
    const chainHoverExit =
      chainStage?.hoverExitCode &&
      REGION_COORDINATES[chainStage.hoverExitCode.toUpperCase()]
        ? chainStage.hoverExitCode.toUpperCase()
        : isChain && chainStage?.activeSlot === "exit" && chainMapHover
          ? chainMapHover
          : null;
    const chainUpstreams = (chainStage?.upstreamCodes ?? [])
      .map((c) => c.toUpperCase())
      .filter((c) => Boolean(REGION_COORDINATES[c]));

    const computeCameraTarget = (w: number, h: number) => {
      const worldCenterX = WORLD_VX + WORLD_VW / 2;
      const worldCenterY = WORLD_VY + WORLD_VH / 2;
      if (isChain) {
        const isResultView = Boolean(
          chainStage?.verifying || chainStage?.verified || chainStage?.failed,
        );
        const mapZoneBottom = isResultView
          ? Math.min(h * 0.64, h - 220)
          : Math.max(220, Math.min(360, h * 0.38));
        const mapZoneTop = 48;
        const zoneHeight = Math.max(150, mapZoneBottom - mapZoneTop);
        const viewY = (mapZoneTop + zoneHeight * 0.54) / h;

        const pts: Array<[number, number]> = [
          projectGeo(originCoord[0], originCoord[1]),
        ];
        for (const c of chainUpstreams) {
          const coord = REGION_COORDINATES[c];
          if (coord) pts.push(projectGeo(coord[0], coord[1]));
        }
        if (chainEntry) {
          const c = REGION_COORDINATES[chainEntry];
          if (c) pts.push(projectGeo(c[0], c[1]));
        }
        if (chainExit) {
          const c = REGION_COORDINATES[chainExit];
          if (c) pts.push(projectGeo(c[0], c[1]));
        }
        if (pts.length <= 1) {
          // Wide inviting Asia-Pacific / Global corridor while choosing first hop
          return {
            zoom: 1.08,
            focusX: worldCenterX + 42,
            focusY: worldCenterY - 8,
            viewY,
          };
        }
        let minX = Infinity;
        let maxX = -Infinity;
        let minY = Infinity;
        let maxY = -Infinity;
        for (const [gx, gy] of pts) {
          if (gx < minX) minX = gx;
          if (gx > maxX) maxX = gx;
          if (gy < minY) minY = gy;
          if (gy > maxY) maxY = gy;
        }
        const spanX = Math.max(190, maxX - minX + 140);
        const spanY = Math.max(105, maxY - minY + 90);
        const baseScale = Math.min(w / WORLD_VW, (h * 0.72) / WORLD_VH);
        const fitScale = Math.min(
          (w * 0.82) / spanX,
          (zoneHeight * 0.82) / spanY,
        );
        const zoom = Math.max(1.04, Math.min(1.88, fitScale / Math.max(0.01, baseScale)));
        return {
          zoom,
          focusX: (minX + maxX) / 2,
          focusY: (minY + maxY) / 2 - 6,
          viewY,
        };
      }

      if (mode === "overview") {
        return {
          zoom: atlasOpen ? 0.96 : 1.0,
          focusX: worldCenterX,
          focusY: worldCenterY,
          viewY: atlasOpen ? 0.28 : 0.45,
        };
      }

      if (mode === "nodes" && targetCode && REGION_COORDINATES[targetCode]) {
        const g = projectGeo(
          REGION_COORDINATES[targetCode][0],
          REGION_COORDINATES[targetCode][1],
        );
        return {
          zoom: 0.66,
          focusX: worldCenterX + (g[0] - worldCenterX) * 0.24,
          focusY: worldCenterY + (g[1] - worldCenterY) * 0.14,
          viewY: 0.135,
        };
      }

      return {
        zoom: 0.66,
        focusX: worldCenterX,
        focusY: worldCenterY,
        viewY: 0.20,
      };
    };

    const drawFrame = () => {
      const dpr = Math.min(2, window.devicePixelRatio || 2);
      const w = canvas.clientWidth || 1200;
      const h = canvas.clientHeight || 720;
      if (
        canvas.width !== Math.round(w * dpr) ||
        canvas.height !== Math.round(h * dpr)
      ) {
        canvas.width = Math.round(w * dpr);
        canvas.height = Math.round(h * dpr);
      }
      const ctx = canvas.getContext("2d");
      if (!ctx) return;

      const camTarget = computeCameraTarget(w, h);
      if (reduced) {
        camZoomRef.current = camTarget.zoom;
        camFocusXRef.current = camTarget.focusX;
        camFocusYRef.current = camTarget.focusY;
        camViewYRef.current = camTarget.viewY;
      }

      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);

      const isLight = theme === "light";
      const baseScale = Math.min(w / WORLD_VW, (h * 0.74) / WORLD_VH);
      const scale = baseScale * camZoomRef.current;
      const centerScreenX = w * 0.5;
      const centerScreenY = h * camViewYRef.current;
      const toScreen = (gx: number, gy: number): [number, number] => [
        centerScreenX + (gx - camFocusXRef.current) * scale,
        centerScreenY + (gy - camFocusYRef.current) * scale,
      ];

      // Sea ceramic wash
      const sea = ctx.createRadialGradient(
        w * 0.58,
        h * (isChain ? 0.24 : 0.30),
        40,
        w * 0.5,
        h * 0.42,
        Math.max(w, h) * 0.85,
      );
      if (isLight) {
        sea.addColorStop(0, isChain ? "#edf4fe" : "#f2f6fc");
        sea.addColorStop(1, isChain ? "#d6e2f3" : "#dce5f2");
      } else {
        sea.addColorStop(0, isChain ? "#172744" : "#142036");
        sea.addColorStop(1, "#070b14");
      }
      ctx.fillStyle = sea;
      ctx.fillRect(0, 0, w, h);

      // Subtle cartographic graticule
      ctx.save();
      ctx.strokeStyle = isLight
        ? isChain
          ? "rgba(32, 62, 114, 0.065)"
          : "rgba(32, 62, 114, 0.045)"
        : isChain
          ? "rgba(165, 200, 250, 0.065)"
          : "rgba(165, 200, 250, 0.045)";
      ctx.lineWidth = 0.75;
      for (let lon = -150; lon <= 180; lon += 30) {
        const gx = ((lon + 180) / 360) * 960;
        const [sx] = toScreen(gx, WORLD_VY);
        if (sx > 2 && sx < w - 2) {
          ctx.beginPath();
          ctx.moveTo(sx, 0);
          ctx.lineTo(sx, h);
          ctx.stroke();
        }
      }
      for (let lat = -30; lat <= 60; lat += 30) {
        const gy = ((85 - lat) / 360) * 960;
        const [, sy] = toScreen(WORLD_VX, gy);
        if (sy > 2 && sy < h - 2) {
          ctx.beginPath();
          ctx.moveTo(0, sy);
          ctx.lineTo(w, sy);
          ctx.stroke();
        }
      }
      ctx.restore();

      const acc = isLight ? "#2563eb" : "#6ea8ff";
      const liv = isLight ? "#0f8c76" : "#5ee0c4";
      const tint = connected && !directOnly ? liv : acc;

      const worldP = getWorldPath();
      if (worldP) {
        ctx.save();
        ctx.translate(
          centerScreenX - camFocusXRef.current * scale,
          centerScreenY - camFocusYRef.current * scale,
        );
        ctx.scale(scale, scale);

        ctx.save();
        ctx.shadowColor = isLight
          ? "rgba(28, 52, 98, 0.15)"
          : "rgba(0, 0, 0, 0.55)";
        ctx.shadowBlur = 10 / scale;
        ctx.shadowOffsetY = 2.6 / scale;
        ctx.fillStyle = isLight ? "#ffffff" : "#1b2840";
        ctx.fill(worldP);
        ctx.restore();

        ctx.strokeStyle = isLight
          ? "rgba(42, 74, 128, 0.14)"
          : "rgba(165, 206, 255, 0.22)";
        ctx.lineWidth = 0.85 / scale;
        ctx.stroke(worldP);

        if (isChain) {
          // Highlight entry & exit country polygons on the interactive map
          const drawCountryFill = (
            code: string | null,
            fill: string,
            stroke: string,
            lw = 1.3,
          ) => {
            if (!code) return;
            const p = getRegionPath(code);
            if (!p) return;
            ctx.fillStyle = fill;
            ctx.fill(p);
            ctx.strokeStyle = stroke;
            ctx.lineWidth = lw / scale;
            ctx.stroke(p);
          };

          if (chainMapHover && chainMapHover !== chainEntry && chainMapHover !== chainExit) {
            drawCountryFill(
              chainMapHover,
              isLight ? "rgba(37, 99, 235, 0.14)" : "rgba(110, 168, 255, 0.18)",
              acc,
              1.1,
            );
          }
          if (chainHoverEntry && chainHoverEntry !== chainEntry) {
            drawCountryFill(
              chainHoverEntry,
              isLight ? "rgba(37, 99, 235, 0.14)" : "rgba(110, 168, 255, 0.18)",
              acc,
              1.1,
            );
          }
          if (chainHoverExit && chainHoverExit !== chainExit) {
            drawCountryFill(
              chainHoverExit,
              isLight ? "rgba(15, 140, 118, 0.15)" : "rgba(94, 224, 196, 0.18)",
              liv,
              1.1,
            );
          }
          drawCountryFill(
            chainEntry,
            isLight ? "rgba(37, 99, 235, 0.22)" : "rgba(110, 168, 255, 0.28)",
            acc,
            1.45,
          );
          drawCountryFill(
            chainExit,
            isLight ? "rgba(15, 140, 118, 0.24)" : "rgba(94, 224, 196, 0.30)",
            liv,
            1.45,
          );
        } else {
          for (const hCode of highlightSet) {
            if (hCode === targetCode || hCode === hovCode) continue;
            const hlP = getRegionPath(hCode);
            if (hlP) {
              ctx.fillStyle =
                connected && !directOnly
                  ? isLight
                    ? "rgba(15, 140, 118, 0.13)"
                    : "rgba(94, 224, 196, 0.14)"
                  : isLight
                    ? "rgba(37, 99, 235, 0.09)"
                    : "rgba(110, 168, 255, 0.12)";
              ctx.fill(hlP);
              ctx.strokeStyle =
                connected && !directOnly
                  ? isLight
                    ? "rgba(15, 140, 118, 0.42)"
                    : "rgba(94, 224, 196, 0.45)"
                  : isLight
                    ? "rgba(37, 99, 235, 0.36)"
                    : "rgba(110, 168, 255, 0.40)";
              ctx.lineWidth = 0.85 / scale;
              ctx.stroke(hlP);
            }
          }

          if (hovCode && mode !== "standby") {
            const hP = getRegionPath(hovCode);
            if (hP) {
              ctx.fillStyle = isLight
                ? "rgba(37, 99, 235, 0.18)"
                : "rgba(110, 168, 255, 0.22)";
              ctx.fill(hP);
              ctx.strokeStyle = acc;
              ctx.lineWidth = 1.15 / scale;
              ctx.stroke(hP);
            }
          }

          if (targetCode) {
            const regP = getRegionPath(targetCode);
            if (regP) {
              ctx.fillStyle =
                connected && !directOnly
                  ? isLight
                    ? "rgba(15, 140, 118, 0.22)"
                    : "rgba(94, 224, 196, 0.24)"
                  : mode === "standby"
                    ? isLight
                      ? "rgba(37, 99, 235, 0.10)"
                      : "rgba(110, 168, 255, 0.12)"
                    : isLight
                      ? "rgba(37, 99, 235, 0.18)"
                      : "rgba(110, 168, 255, 0.20)";
              ctx.fill(regP);
              ctx.strokeStyle = mode === "standby" ? acc : tint;
              ctx.lineWidth = (mode === "standby" ? 0.95 : 1.35) / scale;
              ctx.stroke(regP);
            }
          }
        }
        ctx.restore();
      }

      const shaG = projectGeo(originCoord[0], originCoord[1]);
      const shaS = toScreen(shaG[0], shaG[1]);

      const hubKeys = Array.from(
        new Set([
          ...(regions.length
            ? regions.map((r) => r.code.toUpperCase())
            : DEFAULT_FALLBACK_HUBS),
          ...highlightSet,
          ...(targetCode ? [targetCode] : []),
          ...(hovCode ? [hovCode] : []),
          ...(chainEntry ? [chainEntry] : []),
          ...(chainExit ? [chainExit] : []),
          ...(chainHoverEntry ? [chainHoverEntry] : []),
          ...(chainHoverExit ? [chainHoverExit] : []),
        ]),
      ).filter((c) => REGION_COORDINATES[c]);

      const renderedHubs: HubHit[] = [];
      for (const cCode of hubKeys) {
        const coord = REGION_COORDINATES[cCode];
        if (!coord || coord[0] < -60 || coord[0] > 85) continue;
        const g = projectGeo(coord[0], coord[1]);
        const [sx, sy] = toScreen(g[0], g[1]);
        const reg = regionByCode.get(cCode);
        const ms = reg?.bestLatencyMs ?? null;
        if (reg || isChain) {
          renderedHubs.push({
            code: cCode,
            label: countryName(cCode),
            ms,
            x: sx,
            y: sy,
          });
        }

        if (isChain) {
          if (cCode === chainEntry || cCode === chainExit) continue;
          const isChainHov =
            cCode === chainMapHover ||
            cCode === chainHoverEntry ||
            cCode === chainHoverExit;
          if (isChainHov) {
            const hovTone =
              cCode === chainHoverExit ||
              (cCode === chainMapHover && chainStage?.activeSlot === "exit")
                ? liv
                : acc;
            ctx.beginPath();
            ctx.arc(sx, sy, 11.5, 0, Math.PI * 2);
            ctx.fillStyle =
              hovTone === liv
                ? isLight
                  ? "rgba(15, 140, 118, 0.18)"
                  : "rgba(94, 224, 196, 0.22)"
                : isLight
                  ? "rgba(37, 99, 235, 0.18)"
                  : "rgba(110, 168, 255, 0.22)";
            ctx.fill();
            ctx.beginPath();
            ctx.arc(sx, sy, 5, 0, Math.PI * 2);
            ctx.fillStyle = hovTone;
            ctx.fill();
            ctx.strokeStyle = "#ffffff";
            ctx.lineWidth = 1.5;
            ctx.stroke();
          } else if (reg) {
            // Inviting clickable region node on the chain map
            ctx.beginPath();
            ctx.arc(sx, sy, 6.2, 0, Math.PI * 2);
            ctx.fillStyle = isLight
              ? "rgba(37, 99, 235, 0.10)"
              : "rgba(140, 185, 255, 0.14)";
            ctx.fill();
            ctx.beginPath();
            ctx.arc(sx, sy, 3.1, 0, Math.PI * 2);
            ctx.fillStyle = isLight
              ? "rgba(37, 99, 235, 0.62)"
              : "rgba(148, 194, 255, 0.72)";
            ctx.fill();
          }
          continue;
        }

        if (cCode === targetCode && mode !== "standby") continue;
        const isHov = hovCode === cCode && mode !== "standby";
        const isHighlighted = highlightSet.has(cCode);
        if (isHov) {
          ctx.beginPath();
          ctx.arc(sx, sy, 9.5, 0, Math.PI * 2);
          ctx.fillStyle = isLight
            ? "rgba(37, 99, 235, 0.16)"
            : "rgba(110, 168, 255, 0.20)";
          ctx.fill();
          ctx.beginPath();
          ctx.arc(sx, sy, 4.5, 0, Math.PI * 2);
          ctx.fillStyle = acc;
          ctx.fill();
          ctx.strokeStyle = "#ffffff";
          ctx.lineWidth = 1.4;
          ctx.stroke();
        } else if (isHighlighted) {
          ctx.beginPath();
          ctx.arc(sx, sy, 7, 0, Math.PI * 2);
          ctx.fillStyle =
            connected && !directOnly
              ? isLight
                ? "rgba(15, 140, 118, 0.16)"
                : "rgba(94, 224, 196, 0.18)"
              : isLight
                ? "rgba(37, 99, 235, 0.13)"
                : "rgba(110, 168, 255, 0.16)";
          ctx.fill();
          ctx.beginPath();
          ctx.arc(sx, sy, 3.4, 0, Math.PI * 2);
          ctx.fillStyle = connected && !directOnly ? liv : acc;
          ctx.fill();
        } else {
          ctx.beginPath();
          ctx.arc(sx, sy, 2.5, 0, Math.PI * 2);
          ctx.fillStyle = isLight
            ? "rgba(37, 99, 235, 0.34)"
            : "rgba(140, 185, 255, 0.40)";
          ctx.fill();
        }
      }
      hubsRef.current = renderedHubs;

      // ─── CHAIN FLIGHT STUDIO RENDERING ───
      if (isChain) {
        const isResultView = Boolean(
          chainStage?.verifying || chainStage?.verified || chainStage?.failed,
        );
        const safeBottom = isResultView
          ? Math.min(h * 0.64, h - 220)
          : Math.max(220, Math.min(360, h * 0.38));
        const easedArc = 1 - Math.pow(1 - arcProgressRef.current, 3);
        const pointOf = (code: string): [number, number] | null => {
          const c = REGION_COORDINATES[code];
          if (!c) return null;
          const g = projectGeo(c[0], c[1]);
          return toScreen(g[0], g[1]);
        };

        const entryPt = chainEntry ? pointOf(chainEntry) : null;
        const exitPt = chainExit ? pointOf(chainExit) : null;

        // Draw preview dashed arcs when hovering a candidate entry or exit
        if (chainHoverEntry && chainHoverEntry !== chainEntry) {
          const hp = pointOf(chainHoverEntry);
          if (hp) {
            const ctrl = arcControlPoint(shaS, hp, 0.25, 22, 84);
            ctx.save();
            drawPartialQuadBezier(ctx, shaS, ctrl, hp, 1);
            ctx.strokeStyle = acc;
            ctx.lineWidth = 1.65;
            ctx.setLineDash([5, 5]);
            ctx.globalAlpha = 0.72;
            ctx.stroke();
            if (exitPt) {
              const ctrl2 = arcControlPoint(hp, exitPt, 0.25, 22, 84);
              drawPartialQuadBezier(ctx, hp, ctrl2, exitPt, 1);
              ctx.strokeStyle = liv;
              ctx.globalAlpha = 0.56;
              ctx.stroke();
            }
            ctx.restore();
          }
        }
        if (chainHoverExit && chainHoverExit !== chainExit) {
          const hp = pointOf(chainHoverExit);
          if (hp) {
            const from = entryPt ?? shaS;
            const ctrl = arcControlPoint(from, hp, 0.25, 22, 84);
            ctx.save();
            drawPartialQuadBezier(ctx, from, ctrl, hp, 1);
            ctx.strokeStyle = liv;
            ctx.lineWidth = 1.65;
            ctx.setLineDash([5, 5]);
            ctx.globalAlpha = 0.72;
            ctx.stroke();
            ctx.restore();
          }
        }

        // Draw committed upstream + Leg 1 (Origin -> Entry)
        const leg1Points: Array<[number, number]> = [shaS];
        for (const u of chainUpstreams) {
          const up = pointOf(u);
          if (up) leg1Points.push(up);
        }
        if (entryPt) leg1Points.push(entryPt);

        if (leg1Points.length >= 2) {
          for (let i = 0; i < leg1Points.length - 1; i++) {
            const a = leg1Points[i];
            const b = leg1Points[i + 1];
            const ctrl = arcControlPoint(a, b, 0.26, 24, 90);
            ctx.save();
            drawPartialQuadBezier(ctx, a, ctrl, b, easedArc);
            ctx.strokeStyle = acc;
            ctx.lineWidth = 2.4;
            ctx.shadowColor = acc;
            ctx.shadowBlur = 11;
            ctx.stroke();
            ctx.restore();

            if (arcProgressRef.current >= 0.96) {
              const speed = chainStage?.verifying ? 2.4 : 1.0;
              const phase = (pulseRef.current * speed) % 1;
              const bead = evalQuadBezier(a, ctrl, b, phase);
              ctx.save();
              ctx.beginPath();
              ctx.arc(bead[0], bead[1], 6.5, 0, Math.PI * 2);
              ctx.fillStyle = isLight
                ? "rgba(37, 99, 235, 0.24)"
                : "rgba(110, 168, 255, 0.30)";
              ctx.fill();
              ctx.beginPath();
              ctx.arc(bead[0], bead[1], 2.7, 0, Math.PI * 2);
              ctx.fillStyle = "#ffffff";
              ctx.fill();
              ctx.restore();
            }
          }
        }

        // Draw committed Leg 2 (Entry -> Exit) or dashed direct hint (Origin -> Exit) if Entry not yet picked
        if (exitPt) {
          const from = entryPt ?? shaS;
          const ctrl = arcControlPoint(from, exitPt, 0.26, 26, 94);
          ctx.save();
          drawPartialQuadBezier(ctx, from, ctrl, exitPt, easedArc);
          if (entryPt) {
            const g = ctx.createLinearGradient(from[0], from[1], exitPt[0], exitPt[1]);
            g.addColorStop(0, acc);
            g.addColorStop(1, liv);
            ctx.strokeStyle = g;
            ctx.lineWidth = 2.6;
            ctx.shadowColor = liv;
            ctx.shadowBlur = 12;
          } else {
            ctx.strokeStyle = liv;
            ctx.lineWidth = 1.6;
            ctx.setLineDash([5, 5]);
            ctx.globalAlpha = 0.65;
          }
          ctx.stroke();
          ctx.restore();

          if (entryPt && arcProgressRef.current >= 0.96) {
            const speed = chainStage?.verifying ? 2.4 : 1.0;
            const phase = (pulseRef.current * speed + 0.5) % 1;
            const bead = evalQuadBezier(from, ctrl, exitPt, phase);
            ctx.save();
            ctx.beginPath();
            ctx.arc(bead[0], bead[1], 6.8, 0, Math.PI * 2);
            ctx.fillStyle = isLight
              ? "rgba(15, 140, 118, 0.24)"
              : "rgba(94, 224, 196, 0.30)";
            ctx.fill();
            ctx.beginPath();
            ctx.arc(bead[0], bead[1], 2.8, 0, Math.PI * 2);
            ctx.fillStyle = "#ffffff";
            ctx.fill();
            ctx.restore();
          }
        }

        // Origin marker
        ctx.beginPath();
        ctx.arc(shaS[0], shaS[1], 4.5, 0, Math.PI * 2);
        ctx.fillStyle = isLight ? "#1e293b" : "#e2e8f0";
        ctx.fill();
        ctx.strokeStyle = "#ffffff";
        ctx.lineWidth = 1.6;
        ctx.stroke();

        // Entry hub beacon
        if (entryPt) {
          const ringPulse = 1 + Math.sin(pulseRef.current * Math.PI * 2) * 0.14;
          ctx.beginPath();
          ctx.arc(entryPt[0], entryPt[1], 14 * ringPulse, 0, Math.PI * 2);
          ctx.fillStyle = isLight
            ? "rgba(37, 99, 235, 0.15)"
            : "rgba(110, 168, 255, 0.20)";
          ctx.fill();
          ctx.beginPath();
          ctx.arc(entryPt[0], entryPt[1], 5.4, 0, Math.PI * 2);
          ctx.fillStyle = acc;
          ctx.fill();
          ctx.strokeStyle = "#ffffff";
          ctx.lineWidth = 1.8;
          ctx.stroke();
        }

        // Exit hub beacon + verification ripple
        if (exitPt) {
          const ringPulse = 1 + Math.sin(pulseRef.current * Math.PI * 2 + 1.1) * 0.15;
          ctx.beginPath();
          ctx.arc(exitPt[0], exitPt[1], 17 * ringPulse, 0, Math.PI * 2);
          ctx.fillStyle = isLight
            ? "rgba(15, 140, 118, 0.16)"
            : "rgba(94, 224, 196, 0.22)";
          ctx.fill();
          if (arrivalRippleRef.current > 0.01 || chainStage?.verifying) {
            const rp = chainStage?.verifying
              ? pulseRef.current
              : 1 - arrivalRippleRef.current;
            ctx.save();
            ctx.beginPath();
            ctx.arc(exitPt[0], exitPt[1], 8 + rp * 26, 0, Math.PI * 2);
            ctx.strokeStyle = liv;
            ctx.lineWidth = 1.6;
            ctx.globalAlpha = (1 - rp) * 0.55;
            ctx.stroke();
            ctx.restore();
          }
          ctx.beginPath();
          ctx.arc(exitPt[0], exitPt[1], 5.8, 0, Math.PI * 2);
          ctx.fillStyle = liv;
          ctx.fill();
          ctx.strokeStyle = "#ffffff";
          ctx.lineWidth = 1.8;
          ctx.stroke();
        }

        // Anti-overlap callout pills
        ctx.font = '600 10.5px "SF Mono", Menlo, monospace';
        const pills: PillBox[] = [];
        if (entryPt && chainEntry) {
          const ms = chainStage?.entryLatencyMs;
          const label = `HOP 1 · ${chainEntry}${ms != null ? ` ${ms}ms` : ""}`;
          pills.push({
            text: label,
            x: entryPt[0],
            y: entryPt[1] - 25,
            w: ctx.measureText(label).width + 20,
            accent: "entry",
          });
        }
        if (exitPt && chainExit) {
          const ms = chainStage?.exitLatencyMs;
          const label = `HOP 2 · ${chainExit}${ms != null ? ` ${ms}ms` : ""}`;
          pills.push({
            text: label,
            x: exitPt[0],
            y: exitPt[1] - 26,
            w: ctx.measureText(label).width + 20,
            accent: "exit",
          });
        }
        if (
          chainMapHover &&
          chainMapHover !== chainEntry &&
          chainMapHover !== chainExit
        ) {
          const hp = pointOf(chainMapHover);
          if (hp) {
            const slotLabel =
              chainStage?.activeSlot === "exit" ? "选为落地" : "选为入口";
            const label = `${countryName(chainMapHover)} ${chainMapHover} · ${slotLabel}`;
            pills.push({
              text: label,
              x: hp[0],
              y: hp[1] - 24,
              w: ctx.measureText(label).width + 22,
              sub: true,
              accent: chainStage?.activeSlot === "exit" ? "exit" : "entry",
            });
          }
        }
        if (pills.length > 0) {
          resolvePillCollisions(pills, 16, w - 16, 102, safeBottom - 16);
          for (const p of pills) {
            drawCalloutPill(ctx, p.text, p.x, p.y, isLight, p.sub, p.accent);
          }
        }
        return;
      }

      // ─── STANDARD PAGES RENDERING ───
      if (extraArcList.length > 0 && connected && !directOnly && isPanorama) {
        for (const eCode of extraArcList) {
          const eCoord = REGION_COORDINATES[eCode];
          if (!eCoord) continue;
          const eG = projectGeo(eCoord[0], eCoord[1]);
          const ePos = toScreen(eG[0], eG[1]);
          const eCtrl = arcControlPoint(shaS, ePos, 0.22, 18, 72);
          ctx.save();
          drawPartialQuadBezier(ctx, shaS, eCtrl, ePos, 1);
          ctx.strokeStyle = liv;
          ctx.lineWidth = 1.25;
          ctx.globalAlpha = 0.38;
          ctx.stroke();
          ctx.beginPath();
          ctx.arc(ePos[0], ePos[1], 9, 0, Math.PI * 2);
          ctx.strokeStyle = liv;
          ctx.lineWidth = 1.1;
          ctx.globalAlpha = 0.42;
          ctx.stroke();
          ctx.restore();
        }
      }

      const minPillY = isPanorama
        ? 58
        : atlasOpen
          ? 108
          : hasNotice
            ? 122
            : 64;
      const maxPillY = isPanorama
        ? Math.max(minPillY + 12, Math.min(104, h * 0.14))
        : atlasOpen
          ? Math.max(minPillY + 16, Math.min(310, h * 0.42))
          : Math.max(minPillY + 16, h - 196);
      const pillMinX = isPanorama ? Math.min(w * 0.26, 220) : 16;
      const pillMaxX = isPanorama ? Math.max(pillMinX + 120, w - Math.min(w * 0.34, 340)) : w - 16;
      const clampPillY = (rawY: number) => Math.max(minPillY, Math.min(maxPillY, rawY));
      const stdPills: Array<PillBox & { alpha: number }> = [];

      const activeHoverCode =
        hovCode ||
        (hoverAlphaRef.current > 0.02 ? lastHoverCodeRef.current : null);
      if (
        activeHoverCode &&
        REGION_COORDINATES[activeHoverCode] &&
        mode !== "ambient" &&
        mode !== "standby"
      ) {
        const hAlpha = hovCode
          ? Math.max(0.08, hoverAlphaRef.current)
          : hoverAlphaRef.current;
        const hCoord = REGION_COORDINATES[activeHoverCode];
        const hG = projectGeo(hCoord[0], hCoord[1]);
        const hPos = toScreen(hG[0], hG[1]);
        const canDrawThisHoverArc = connected
          ? normalizedOrigin !== activeHoverCode
          : Boolean(resolvedOriginCoord && normalizedOrigin !== activeHoverCode);
        if (canDrawThisHoverArc && hAlpha > 0.01) {
          const hCtrl = arcControlPoint(shaS, hPos, 0.24, 20, 82);
          ctx.save();
          drawPartialQuadBezier(ctx, shaS, hCtrl, hPos, 1);
          ctx.strokeStyle = acc;
          ctx.lineWidth = 1.4;
          ctx.setLineDash([4, 4]);
          ctx.globalAlpha = 0.72 * hAlpha;
          ctx.stroke();
          ctx.restore();
        }

        if (hAlpha > 0.04) {
          const hMs = regionByCode.get(activeHoverCode)?.bestLatencyMs;
          const hLabel =
            hMs != null
              ? `${countryName(activeHoverCode)} ${activeHoverCode} · ${hMs}ms`
              : `${countryName(activeHoverCode)} ${activeHoverCode}`;
          ctx.font = '560 10px "PingFang SC", "SF Mono", sans-serif';
          const hw = ctx.measureText(hLabel).width + 20;
          const hy = clampPillY(
            hPos[1] - 24 < minPillY ? hPos[1] + 22 : hPos[1] - 24,
          );
          stdPills.push({
            text: hLabel,
            x: hPos[0],
            y: hy,
            w: hw,
            sub: true,
            accent: "default",
            alpha: hAlpha,
          });
        }
      }

      if (
        targetCode &&
        mode !== "standby" &&
        (mode !== "ambient" || connected)
      ) {
        const destCoord = REGION_COORDINATES[targetCode];
        const destG = projectGeo(destCoord[0], destCoord[1]);
        const destS = toScreen(destG[0], destG[1]);
        const easedArc = 1 - Math.pow(1 - arcProgressRef.current, 3);

        if (canDrawTargetArc) {
          const ctrl = arcControlPoint(shaS, destS, 0.24, 24, 88);

          ctx.save();
          drawPartialQuadBezier(ctx, shaS, ctrl, destS, easedArc);
          const arcGrad = ctx.createLinearGradient(
            shaS[0],
            shaS[1],
            destS[0],
            destS[1],
          );
          arcGrad.addColorStop(0, acc);
          arcGrad.addColorStop(1, tint);
          ctx.strokeStyle = arcGrad;
          if (mode === "ambient") {
            ctx.lineWidth = 1.4;
            ctx.globalAlpha = 0.34;
          } else if (connected) {
            ctx.lineWidth = 2.3;
            ctx.shadowColor = tint;
            ctx.shadowBlur = 10;
          } else {
            ctx.setLineDash([4, 5]);
            ctx.lineWidth = 1.45;
            ctx.globalAlpha = 0.58;
          }
          ctx.stroke();
          ctx.restore();

          if (
            mode !== "ambient" &&
            connected &&
            arcProgressRef.current >= 0.99
          ) {
            const bead = evalQuadBezier(shaS, ctrl, destS, pulseRef.current);
            ctx.save();
            ctx.beginPath();
            ctx.arc(bead[0], bead[1], 5.5, 0, Math.PI * 2);
            ctx.fillStyle = isLight
              ? "rgba(15, 140, 118, 0.22)"
              : "rgba(94, 224, 196, 0.26)";
            ctx.fill();
            ctx.beginPath();
            ctx.arc(bead[0], bead[1], 2.5, 0, Math.PI * 2);
            ctx.fillStyle = "#ffffff";
            ctx.fill();
            ctx.restore();
          }

          if (mode !== "ambient") {
            ctx.beginPath();
            ctx.arc(shaS[0], shaS[1], 3.8, 0, Math.PI * 2);
            ctx.fillStyle = acc;
            ctx.fill();
            ctx.strokeStyle = "#ffffff";
            ctx.lineWidth = 1.4;
            ctx.stroke();
          }
        }

        if (
          mode !== "ambient" &&
          arrivalRippleRef.current > 0.01 &&
          easedArc > 0.72
        ) {
          const p = 1 - arrivalRippleRef.current;
          const easedRipple = 1 - Math.pow(1 - p, 2);
          ctx.save();
          ctx.beginPath();
          ctx.arc(destS[0], destS[1], 7 + easedRipple * 24, 0, Math.PI * 2);
          ctx.strokeStyle = tint;
          ctx.lineWidth = 1.5 * (1 - easedRipple * 0.55);
          ctx.globalAlpha = (1 - easedRipple) * 0.42;
          ctx.stroke();
          ctx.restore();
        }

        if (connected && mode !== "ambient") {
          const pulseScale = 1 + Math.sin(pulseRef.current * Math.PI * 2) * 0.12;
          ctx.beginPath();
          ctx.arc(destS[0], destS[1], 19 * pulseScale, 0, Math.PI * 2);
          ctx.fillStyle = directOnly
            ? isLight
              ? "rgba(37, 99, 235, 0.13)"
              : "rgba(110, 168, 255, 0.16)"
            : isLight
              ? "rgba(15, 140, 118, 0.13)"
              : "rgba(94, 224, 196, 0.16)";
          ctx.fill();
          ctx.beginPath();
          ctx.arc(destS[0], destS[1], 10.5, 0, Math.PI * 2);
          ctx.strokeStyle = tint;
          ctx.lineWidth = 1.25;
          ctx.stroke();
        }

        if (mode !== "ambient") {
          ctx.beginPath();
          ctx.arc(destS[0], destS[1], 5, 0, Math.PI * 2);
          ctx.fillStyle = tint;
          ctx.fill();
          ctx.strokeStyle = "#ffffff";
          ctx.lineWidth = 1.6;
          ctx.stroke();

          if (showActiveCallout) {
            const effectiveMs =
              activeLatencyMs ??
              regionByCode.get(targetCode)?.bestLatencyMs ??
              null;
            const activeLabel = directOnly
              ? `${targetCode} · 直连`
              : connected
                ? effectiveMs != null
                  ? `${targetCode} · ${effectiveMs}ms`
                  : `${targetCode} · LIVE`
                : effectiveMs != null
                  ? `${targetCode} · ${effectiveMs}ms`
                  : `${targetCode} · READY`;
            ctx.font = '600 10.5px "SF Mono", Menlo, monospace';
            const bw = ctx.measureText(activeLabel).width + 20;
            const bx = destS[0] + (destS[0] > w * 0.84 ? -48 : 0);
            const by = clampPillY(
              destS[1] - 26 < minPillY ? destS[1] + 22 : destS[1] - 26,
            );
            stdPills.push({
              text: activeLabel,
              x: bx,
              y: by,
              w: bw,
              sub: false,
              accent: "default",
              alpha: 1,
            });
          }
        }
      }

      if (stdPills.length > 0) {
        resolvePillCollisions(stdPills, pillMinX, pillMaxX, minPillY, maxPillY);
        for (const p of stdPills) {
          ctx.save();
          ctx.globalAlpha = p.alpha;
          drawCalloutPill(ctx, p.text, p.x, p.y, isLight, p.sub, p.accent);
          ctx.restore();
        }
      }
    };

    drawFrame();

    const hoverTarget = hovCode ? 1 : 0;
    const isCameraSettled = () => {
      const w = canvas.clientWidth || 1200;
      const h = canvas.clientHeight || 720;
      const t = computeCameraTarget(w, h);
      return (
        Math.abs(camZoomRef.current - t.zoom) < 0.002 &&
        Math.abs(camFocusXRef.current - t.focusX) < 0.35 &&
        Math.abs(camFocusYRef.current - t.focusY) < 0.35 &&
        Math.abs(camViewYRef.current - t.viewY) < 0.0015
      );
    };
    const hoverNeedsStep = Math.abs(hoverAlphaRef.current - hoverTarget) > 0.01;
    const shouldAnimate =
      !reduced &&
      !document.hidden &&
      (isChain ||
        !isCameraSettled() ||
        (mode !== "standby" &&
          (connected ||
            arcProgressRef.current < 1 ||
            arrivalRippleRef.current > 0.01 ||
            hoverNeedsStep)));
    if (!shouldAnimate) return;

    let rafId = 0;
    let lastTs = performance.now();
    const step = (now: number) => {
      const dt = Math.min(0.05, (now - lastTs) / 1000);
      lastTs = now;
      let dirty = false;

      // Exponential physics damping for 2D camera rig
      const w = canvas.clientWidth || 1200;
      const h = canvas.clientHeight || 720;
      const target = computeCameraTarget(w, h);
      const damp = 1 - Math.exp(-dt * 8.2);
      if (!isCameraSettled()) {
        camZoomRef.current += (target.zoom - camZoomRef.current) * damp;
        camFocusXRef.current += (target.focusX - camFocusXRef.current) * damp;
        camFocusYRef.current += (target.focusY - camFocusYRef.current) * damp;
        camViewYRef.current += (target.viewY - camViewYRef.current) * damp;
        if (isCameraSettled()) {
          camZoomRef.current = target.zoom;
          camFocusXRef.current = target.focusX;
          camFocusYRef.current = target.focusY;
          camViewYRef.current = target.viewY;
        }
        dirty = true;
      }

      if (arcProgressRef.current < 1) {
        arcProgressRef.current = Math.min(1, arcProgressRef.current + dt * 2.4);
        dirty = true;
      }
      if (arrivalRippleRef.current > 0 && arcProgressRef.current >= 0.45) {
        arrivalRippleRef.current = Math.max(
          0,
          arrivalRippleRef.current - dt * 1.8,
        );
        dirty = true;
      }
      if (Math.abs(hoverAlphaRef.current - hoverTarget) > 0.01) {
        const rate = hoverTarget > hoverAlphaRef.current ? 7.5 : 8.5;
        hoverAlphaRef.current +=
          (hoverTarget - hoverAlphaRef.current) * Math.min(1, dt * rate);
        if (Math.abs(hoverAlphaRef.current - hoverTarget) <= 0.01) {
          hoverAlphaRef.current = hoverTarget;
          if (hoverTarget === 0) lastHoverCodeRef.current = null;
        }
        dirty = true;
      }
      if ((connected && !directOnly) || (isChain && (chainEntry || chainExit))) {
        pulseRef.current = (pulseRef.current + dt * 0.30) % 1;
        dirty = true;
      }
      if (dirty) drawFrame();

      const stillActive =
        !isCameraSettled() ||
        (connected && !directOnly) ||
        (isChain && Boolean(chainEntry || chainExit || chainStage?.verifying)) ||
        arcProgressRef.current < 1 ||
        arrivalRippleRef.current > 0.01 ||
        Math.abs(hoverAlphaRef.current - hoverTarget) > 0.01;
      if (!document.hidden && stillActive) {
        rafId = window.requestAnimationFrame(step);
      }
    };
    rafId = window.requestAnimationFrame(step);
    return () => {
      if (rafId) window.cancelAnimationFrame(rafId);
    };
  }, [
    activeCode,
    activeLatencyMs,
    atlasOpen,
    chainMapHover,
    chainStage,
    connected,
    directOnly,
    extraArcCodes,
    hasNotice,
    highlightCodes,
    hoveredCode,
    isChain,
    isPanorama,
    mode,
    originCode,
    regions,
    showActiveCallout,
    sizeTick,
    theme,
  ]);

  const hitTest = (clientX: number, clientY: number): HubHit | null => {
    const canvas = canvasRef.current;
    if (!canvas) return null;
    const rect = canvas.getBoundingClientRect();
    const px = clientX - rect.left;
    const py = clientY - rect.top;
    let best: HubHit | null = null;
    let bestDist = isChain ? 18 : 14;
    for (const hub of hubsRef.current) {
      const d = Math.hypot(hub.x - px, hub.y - py);
      if (d < bestDist) {
        bestDist = d;
        best = hub;
      }
    }
    return best;
  };

  return (
    <canvas
      ref={canvasRef}
      className={cx("hz0-canvas", isChain && "chain-interactive")}
      aria-hidden="true"
      onPointerMove={(event) => {
        if (atlasOpen || !interactiveMap) {
          event.currentTarget.style.cursor = "";
          return;
        }
        const hit = hitTest(event.clientX, event.clientY);
        if (isChain) {
          event.currentTarget.style.cursor = hit ? "pointer" : "";
          setChainMapHover(hit?.code ?? null);
          return;
        }
        if (!onHoverRegion) {
          event.currentTarget.style.cursor = "";
          return;
        }
        event.currentTarget.style.cursor = hit ? "pointer" : "";
        onHoverRegion(hit?.code ?? null);
      }}
      onPointerLeave={(event) => {
        event.currentTarget.style.cursor = "";
        if (isChain) setChainMapHover(null);
        else if (interactiveMap) onHoverRegion?.(null);
      }}
      onClick={(event) => {
        if (atlasOpen || !interactiveMap) return;
        const hit = hitTest(event.clientX, event.clientY);
        if (!hit) return;
        if (isChain) {
          chainStage?.onSelectMapRegion?.(hit.code);
          return;
        }
        onSelectRegion?.(hit.code);
      }}
    />
  );
}
