import type { Transition, Variants } from "motion/react";
import type { Page } from "./components/CommandBar";

/**
 * Vela Aura 2.0 — 120Hz Pure-GPU Physics Motion System
 *
 * Performance iron rules:
 * 1. Zero animated `filter: blur()` on large containers (prevents Retina WKWebView software rasterization).
 * 2. All spatial transitions animate strictly compositor-only properties (`transform`, `opacity`).
 * 3. List FLIP (`layout="position"`) is gated by `FLIP_LAYOUT_LIMIT` so 200+ item lists stay locked at 120Hz.
 */

export const SPRING_STAGE: Transition = {
  type: "spring",
  stiffness: 340,
  damping: 34,
  mass: 0.9,
};

export const SPRING_ISLAND: Transition = {
  type: "spring",
  stiffness: 430,
  damping: 33,
  mass: 0.78,
};

export const SPRING_SNAPPY: Transition = {
  type: "spring",
  stiffness: 520,
  damping: 36,
  mass: 0.65,
};

export const SPRING_GENTLE: Transition = {
  type: "spring",
  stiffness: 260,
  damping: 30,
  mass: 1.0,
};

export const TWEEN_CRISP: Transition = {
  duration: 0.16,
  ease: [0.22, 1, 0.36, 1],
};

export const FLIP_LAYOUT_LIMIT = 40;

export const PAGE_ORDER: readonly Page[] = [
  "overview",
  "nodes",
  "rules",
  "connections",
  "subscriptions",
  "settings",
] as const;

export function pageDirection(from: Page, to: Page): number {
  const fromIdx = PAGE_ORDER.indexOf(from);
  const toIdx = PAGE_ORDER.indexOf(to);
  if (fromIdx < 0 || toIdx < 0 || fromIdx === toIdx) return 0;
  return toIdx > fromIdx ? 1 : -1;
}

export const pageStageVariants: Variants = {
  enter: (dir: number) => ({
    x: dir === 0 ? 0 : dir * 26,
    opacity: 0,
    scale: 0.992,
  }),
  center: {
    x: 0,
    opacity: 1,
    scale: 1,
    transition: {
      x: SPRING_STAGE,
      scale: SPRING_STAGE,
      opacity: { duration: 0.2, ease: [0.22, 1, 0.36, 1] },
    },
  },
  exit: (dir: number) => ({
    x: dir === 0 ? 0 : dir * -20,
    opacity: 0,
    scale: 0.994,
    transition: {
      x: { duration: 0.18, ease: [0.4, 0, 1, 1] },
      scale: { duration: 0.18, ease: [0.4, 0, 1, 1] },
      opacity: { duration: 0.15, ease: "easeOut" },
    },
  }),
};

export const drillDownStageVariants: Variants = {
  initial: {
    x: 34,
    opacity: 0,
  },
  animate: {
    x: 0,
    opacity: 1,
    transition: {
      x: SPRING_STAGE,
      opacity: { duration: 0.18, ease: [0.22, 1, 0.36, 1] },
    },
  },
  exit: {
    x: 24,
    opacity: 0,
    transition: {
      duration: 0.16,
      ease: [0.4, 0, 1, 1],
    },
  },
};

export const workbenchSheetVariants: Variants = {
  initial: {
    x: 42,
    opacity: 0,
    scale: 0.985,
  },
  animate: {
    x: 0,
    opacity: 1,
    scale: 1,
    transition: {
      x: SPRING_ISLAND,
      scale: SPRING_ISLAND,
      opacity: { duration: 0.18, ease: [0.22, 1, 0.36, 1] },
    },
  },
  exit: {
    x: 44,
    opacity: 0,
    scale: 0.985,
    transition: {
      duration: 0.16,
      ease: [0.4, 0, 1, 1],
    },
  },
};

export const popoverSurfaceVariants: Variants = {
  initial: (above?: boolean) => ({
    opacity: 0,
    y: above ? 7 : -7,
    scale: 0.96,
  }),
  animate: {
    opacity: 1,
    y: 0,
    scale: 1,
    transition: {
      y: SPRING_SNAPPY,
      scale: SPRING_SNAPPY,
      opacity: { duration: 0.14, ease: [0.22, 1, 0.36, 1] },
    },
  },
  exit: (above?: boolean) => ({
    opacity: 0,
    y: above ? 5 : -5,
    scale: 0.97,
    transition: {
      duration: 0.12,
      ease: [0.4, 0, 1, 1],
    },
  }),
};

export const WORKBENCH_DISMISS_OFFSET = 110;
export const WORKBENCH_DISMISS_VELOCITY = 420;
