import { useEffect, useRef, useState } from "react";
import { REGION_COORDINATES } from "../data/regionCoordinates";
import { REGION_LAND_PATHS } from "../data/regionShapes";
import { WORLD_LAND_PATH } from "../data/worldLand";
import type { RegionView } from "../types";
import { countryName } from "../utils";

export interface HorizonMapCanvasProps {
  mode?: "overview" | "panorama" | "nodes" | "standby" | "ambient";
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

const DEFAULT_ORIGIN: readonly [number, number] = [31.23, 121.47];
const DEFAULT_FALLBACK_HUBS = ["JP", "HK", "SG", "US", "DE", "GB", "AU"];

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
) {
  ctx.save();
  ctx.font = sub
    ? '560 10px "PingFang SC", "SF Mono", sans-serif'
    : '600 10.5px "SF Mono", Menlo, monospace';
  const padX = 9;
  const w = ctx.measureText(text).width + padX * 2;
  const h = 22;
  const rx = Math.round(x - w / 2);
  const ry = Math.round(y - h / 2);
  ctx.shadowColor = isLight ? "rgba(18, 32, 62, 0.13)" : "rgba(0, 0, 0, 0.45)";
  ctx.shadowBlur = 12;
  ctx.shadowOffsetY = 3;
  roundedPillPath(ctx, rx, ry, w, h, 999);
  ctx.fillStyle = isLight ? "rgba(255, 255, 255, 0.96)" : "rgba(14, 21, 36, 0.92)";
  ctx.fill();
  ctx.shadowColor = "transparent";
  ctx.strokeStyle = isLight ? "rgba(22, 42, 80, 0.13)" : "rgba(218, 234, 255, 0.22)";
  ctx.lineWidth = 1;
  ctx.stroke();
  ctx.fillStyle = isLight ? "#141d2e" : "#eef4ff";
  ctx.textBaseline = "middle";
  ctx.textAlign = "center";
  ctx.fillText(text, x, y + 0.5);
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
  onHoverRegion,
  onSelectRegion,
}: HorizonMapCanvasProps) {
  const isPanorama = mode === "panorama" || mode === "nodes" || mode === "standby";
  const interactiveMap = mode === "overview" || isPanorama;
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const hubsRef = useRef<HubHit[]>([]);
  const pulseRef = useRef(0.62);
  const arcProgressRef = useRef(1);
  const prevTargetRef = useRef<string | null | undefined>(activeCode);

  const [theme, setTheme] = useState<"light" | "dark">(() =>
    typeof document !== "undefined" && document.documentElement.dataset.theme === "light"
      ? "light"
      : "dark",
  );
  const [sizeTick, setSizeTick] = useState(0);

  useEffect(() => {
    const syncTheme = () => {
      const next = document.documentElement.dataset.theme === "light" ? "light" : "dark";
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
      arcProgressRef.current = reduced ? 1 : 0.08;
    }
  }, [activeCode]);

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
      hoveredCode &&
      hoveredCode.toUpperCase() !== targetCode &&
      REGION_COORDINATES[hoveredCode.toUpperCase()]
        ? hoveredCode.toUpperCase()
        : null;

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
    const canDrawHoverArc =
      Boolean(hovCode) &&
      (connected
        ? normalizedOrigin !== hovCode
        : Boolean(resolvedOriginCoord && normalizedOrigin !== hovCode));

    const highlightSet = new Set<string>(
      (highlightCodes ?? [])
        .map((c) => c.toUpperCase())
        .filter((c) => REGION_COORDINATES[c]),
    );
    const extraArcList = Array.from(
      new Set(
        (extraArcCodes ?? [])
          .map((c) => c.toUpperCase())
          .filter((c) => c !== targetCode && c !== normalizedOrigin && REGION_COORDINATES[c]),
      ),
    ).slice(0, 6);

    const drawFrame = () => {
      const dpr = Math.min(2, window.devicePixelRatio || 2);
      const w = canvas.clientWidth || 1200;
      const h = canvas.clientHeight || 720;
      if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
        canvas.width = Math.round(w * dpr);
        canvas.height = Math.round(h * dpr);
      }
      const ctx = canvas.getContext("2d");
      if (!ctx) return;

      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);

      const isLight = theme === "light";
      const vx = 18;
      const vy = 0;
      const vw = 924;
      const vh = 376;
      const scale = isPanorama
        ? Math.min(w / vw, (h * 0.44) / vh)
        : Math.min(w / vw, (h * 0.74) / vh);
      const offX = (w - vw * scale) / 2;
      const offY = isPanorama
        ? Math.max(12, (h * 0.25 - vh * scale) * 0.35 + 6)
        : Math.max(46, (h * 0.68 - vh * scale) * 0.44 + 26);
      const toScreen = (gx: number, gy: number): [number, number] => [
        offX + (gx - vx) * scale,
        offY + (gy - vy) * scale,
      ];

      // Sea ceramic wash
      const sea = ctx.createRadialGradient(
        w * 0.62,
        h * 0.30,
        40,
        w * 0.5,
        h * 0.42,
        Math.max(w, h) * 0.85,
      );
      if (isLight) {
        sea.addColorStop(0, "#f2f6fc");
        sea.addColorStop(1, "#dce5f2");
      } else {
        sea.addColorStop(0, "#142036");
        sea.addColorStop(1, "#070b14");
      }
      ctx.fillStyle = sea;
      ctx.fillRect(0, 0, w, h);

      // Subtle cartographic graticule
      ctx.save();
      ctx.strokeStyle = isLight ? "rgba(32, 62, 114, 0.045)" : "rgba(165, 200, 250, 0.045)";
      ctx.lineWidth = 0.75;
      for (let lon = -150; lon <= 180; lon += 30) {
        const gx = ((lon + 180) / 360) * 960;
        const [sx] = toScreen(gx, vy);
        if (sx > 2 && sx < w - 2) {
          ctx.beginPath();
          ctx.moveTo(sx, 0);
          ctx.lineTo(sx, h);
          ctx.stroke();
        }
      }
      for (let lat = -30; lat <= 60; lat += 30) {
        const gy = ((85 - lat) / 360) * 960;
        const [, sy] = toScreen(vx, gy);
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
        ctx.translate(offX - vx * scale, offY - vy * scale);
        ctx.scale(scale, scale);

        ctx.save();
        ctx.shadowColor = isLight ? "rgba(28, 52, 98, 0.15)" : "rgba(0, 0, 0, 0.52)";
        ctx.shadowBlur = 10 / scale;
        ctx.shadowOffsetY = 2.6 / scale;
        ctx.fillStyle = isLight ? "#ffffff" : "#1b2840";
        ctx.fill(worldP);
        ctx.restore();

        ctx.strokeStyle = isLight ? "rgba(42, 74, 128, 0.13)" : "rgba(165, 206, 255, 0.22)";
        ctx.lineWidth = 0.85 / scale;
        ctx.stroke(worldP);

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
            ctx.fillStyle = isLight ? "rgba(37, 99, 235, 0.18)" : "rgba(110, 168, 255, 0.22)";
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
        if (reg) {
          renderedHubs.push({ code: cCode, label: countryName(cCode), ms, x: sx, y: sy });
        }
        if (cCode === targetCode && mode !== "standby") continue;
        const isHov = hovCode === cCode && mode !== "standby";
        const isHighlighted = highlightSet.has(cCode);
        if (isHov) {
          ctx.beginPath();
          ctx.arc(sx, sy, 9.5, 0, Math.PI * 2);
          ctx.fillStyle = isLight ? "rgba(37, 99, 235, 0.16)" : "rgba(110, 168, 255, 0.20)";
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
          ctx.fillStyle = isLight ? "rgba(37, 99, 235, 0.34)" : "rgba(140, 185, 255, 0.40)";
          ctx.fill();
        }
      }
      hubsRef.current = renderedHubs;

      if (extraArcList.length > 0 && connected && !directOnly && isPanorama) {
        for (const eCode of extraArcList) {
          const eCoord = REGION_COORDINATES[eCode];
          if (!eCoord) continue;
          const eG = projectGeo(eCoord[0], eCoord[1]);
          const ePos = toScreen(eG[0], eG[1]);
          const eDist = Math.hypot(ePos[0] - shaS[0], ePos[1] - shaS[1]);
          const eCtrl: [number, number] = [
            (shaS[0] + ePos[0]) / 2,
            (shaS[1] + ePos[1]) / 2 - Math.min(72, Math.max(18, eDist * 0.22)),
          ];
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

      const minPillY = isPanorama ? 44 : hasNotice ? 122 : 74;
      const maxPillY = isPanorama
        ? Math.min(104, h * 0.14)
        : atlasOpen
          ? Math.min(310, h * 0.42)
          : h - 196;

      if (hovCode && mode !== "ambient" && mode !== "standby") {
        const hCoord = REGION_COORDINATES[hovCode];
        const hG = projectGeo(hCoord[0], hCoord[1]);
        const hPos = toScreen(hG[0], hG[1]);
        if (canDrawHoverArc) {
          const hDist = Math.hypot(hPos[0] - shaS[0], hPos[1] - shaS[1]);
          const hCtrl: [number, number] = [
            (shaS[0] + hPos[0]) / 2,
            (shaS[1] + hPos[1]) / 2 - Math.min(82, Math.max(20, hDist * 0.24)),
          ];
          ctx.save();
          drawPartialQuadBezier(ctx, shaS, hCtrl, hPos, 1);
          ctx.strokeStyle = acc;
          ctx.lineWidth = 1.4;
          ctx.setLineDash([4, 4]);
          ctx.globalAlpha = 0.72;
          ctx.stroke();
          ctx.restore();
        }

        const hMs = regionByCode.get(hovCode)?.bestLatencyMs;
        const hLabel = hMs != null
          ? `${countryName(hovCode)} ${hovCode} · ${hMs}ms`
          : `${countryName(hovCode)} ${hovCode}`;
        const hx = Math.max(82, Math.min(w - 82, hPos[0]));
        const hy = hPos[1] - 24 < minPillY
          ? Math.min(maxPillY, hPos[1] + 22)
          : Math.min(maxPillY, hPos[1] - 24);
        drawCalloutPill(ctx, hLabel, hx, hy, isLight, true);
      }

      if (targetCode && mode !== "standby" && (mode !== "ambient" || connected)) {
        const destCoord = REGION_COORDINATES[targetCode];
        const destG = projectGeo(destCoord[0], destCoord[1]);
        const destS = toScreen(destG[0], destG[1]);

        if (canDrawTargetArc) {
          const dist = Math.hypot(destS[0] - shaS[0], destS[1] - shaS[1]);
          const ctrl: [number, number] = [
            (shaS[0] + destS[0]) / 2,
            (shaS[1] + destS[1]) / 2 - Math.min(88, Math.max(24, dist * 0.24)),
          ];

          ctx.save();
          drawPartialQuadBezier(ctx, shaS, ctrl, destS, arcProgressRef.current);
          const arcGrad = ctx.createLinearGradient(shaS[0], shaS[1], destS[0], destS[1]);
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
            ctx.lineWidth = 1.4;
            ctx.globalAlpha = 0.56;
          }
          ctx.stroke();
          ctx.restore();

          if (mode !== "ambient" && connected && arcProgressRef.current >= 0.99) {
            const bead = evalQuadBezier(shaS, ctrl, destS, pulseRef.current);
            ctx.save();
            ctx.beginPath();
            ctx.arc(bead[0], bead[1], 5.5, 0, Math.PI * 2);
            ctx.fillStyle = isLight ? "rgba(15, 140, 118, 0.22)" : "rgba(94, 224, 196, 0.26)";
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

        if (connected && mode !== "ambient") {
          const pulseScale = 1 + Math.sin(pulseRef.current * Math.PI * 2) * 0.12;
          ctx.beginPath();
          ctx.arc(destS[0], destS[1], 19 * pulseScale, 0, Math.PI * 2);
          ctx.fillStyle =
            directOnly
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
              activeLatencyMs ?? regionByCode.get(targetCode)?.bestLatencyMs ?? null;
            const activeLabel = directOnly
              ? `${targetCode} · 直连`
              : connected
                ? effectiveMs != null
                  ? `${targetCode} · ${effectiveMs}ms`
                  : `${targetCode} · LIVE`
                : effectiveMs != null
                  ? `${targetCode} · ${effectiveMs}ms`
                  : `${targetCode} · READY`;
            const bx = Math.max(
              66,
              Math.min(w - 66, destS[0] + (destS[0] > w * 0.84 ? -48 : 0)),
            );
            const by = destS[1] - 26 < minPillY
              ? Math.min(maxPillY, destS[1] + 22)
              : Math.min(maxPillY, destS[1] - 26);
            drawCalloutPill(ctx, activeLabel, bx, by, isLight);
          }
        }
      }
    };

    drawFrame();

    const shouldAnimate =
      !reduced &&
      !document.hidden &&
      mode !== "standby" &&
      (connected || arcProgressRef.current < 1);
    if (!shouldAnimate) return;

    let rafId = 0;
    let lastTs = performance.now();
    const step = (now: number) => {
      const dt = Math.min(0.05, (now - lastTs) / 1000);
      lastTs = now;
      let dirty = false;
      if (arcProgressRef.current < 1) {
        arcProgressRef.current = Math.min(1, arcProgressRef.current + dt * 2.6);
        dirty = true;
      }
      if (connected && !directOnly) {
        pulseRef.current = (pulseRef.current + dt * 0.28) % 1;
        dirty = true;
      }
      if (dirty) drawFrame();
      if (!document.hidden && (connected || arcProgressRef.current < 1)) {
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
    connected,
    directOnly,
    extraArcCodes,
    hasNotice,
    highlightCodes,
    hoveredCode,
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
    let bestDist = 14;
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
      className="hz0-canvas"
      aria-hidden="true"
      onPointerMove={(event) => {
        if (!onHoverRegion || atlasOpen || !interactiveMap) {
          event.currentTarget.style.cursor = "";
          return;
        }
        const hit = hitTest(event.clientX, event.clientY);
        event.currentTarget.style.cursor = hit ? "pointer" : "";
        onHoverRegion(hit?.code ?? null);
      }}
      onPointerLeave={(event) => {
        event.currentTarget.style.cursor = "";
        if (interactiveMap) onHoverRegion?.(null);
      }}
      onClick={(event) => {
        if (!onSelectRegion || atlasOpen || !interactiveMap) return;
        const hit = hitTest(event.clientX, event.clientY);
        if (hit) onSelectRegion(hit.code);
      }}
    />
  );
}
