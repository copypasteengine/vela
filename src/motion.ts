import type { Transition, Variants } from "motion/react";

/**
 * Vela Kinetic — Brand-New Pure-GPU Motion System
 *
 * Designed from scratch for Vela Pure v2 (zero legacy Aura springs or ease-in exits):
 * 1. Strict compositor-only transforms (`x`, `y`, `scale`, `opacity`).
 * 2. Zero `ease-in` curves on any UI entrance or exit (strong ease-out & Apple drawer deceleration only).
 * 3. Critically-damped springs (`bounce: 0`) by default; slight bounce reserved strictly for drag-release momentum.
 * 4. Symmetric spatial paths anchored to triggers, paired with Apple exponential momentum projection.
 */

export const VELA_EASE_OUT = [0.23, 1, 0.32, 1] as const;
export const VELA_EASE_DRAWER = [0.32, 0.72, 0, 1] as const;
export const VELA_EASE_SMOOTH = [0.77, 0, 0.175, 1] as const;

/** Critically-damped zero-overshoot spring for precision indicators, tabs, pills & list FLIP */
export const VELA_SPRING_TACTILE: Transition = {
  type: "spring",
  duration: 0.25,
  bounce: 0,
};

/** Organic cushion rise for unified bottom Dock upward expansion */
export const VELA_SPRING_DECK: Transition = {
  type: "spring",
  duration: 0.38,
  bounce: 0.06,
};

/** Crisp critically-damped tuck when closing bottom Dock upward panel */
export const VELA_SPRING_DECK_CLOSE: Transition = {
  type: "spring",
  duration: 0.26,
  bounce: 0,
};

/** Momentum-driven snapback strictly for physical drag-to-dismiss release */
export const VELA_SPRING_RELEASE: Transition = {
  type: "spring",
  duration: 0.4,
  bounce: 0.16,
};

/** Calm critically-damped depth focus for stage & dock reveal/recede */
export const VELA_SPRING_STAGE: Transition = {
  type: "spring",
  duration: 0.3,
  bounce: 0,
};

export const VELA_TWEEN_FAST: Transition = {
  duration: 0.16,
  ease: VELA_EASE_OUT,
};

export const VELA_TWEEN_DRAWER_IN: Transition = {
  duration: 0.32,
  ease: VELA_EASE_DRAWER,
};

export const VELA_TWEEN_DRAWER_OUT: Transition = {
  duration: 0.22,
  ease: VELA_EASE_DRAWER,
};

/** Gate per-item FLIP layout animation so large 200+ node/rule lists stay locked at 120Hz */
export const FLIP_LAYOUT_LIMIT = 40;

export interface VelaPageTransitionContext {
  toOverview: boolean;
  fromOverview: boolean;
}

/**
 * Depth-Aperture Page Plane Transition:
 * - Overview <-> Workspace: lifts/lowers the translucent drafting sheet calmly over the rock-steady 360° map.
 * - Workspace <-> Workspace: subtle vertical micro-settle (zero sideways carousel sliding).
 */
export const velaPageVariants: Variants = {
  enter: (ctx: VelaPageTransitionContext) =>
    ctx?.toOverview
      ? { opacity: 0, y: 0, scale: 1 }
      : ctx?.fromOverview
        ? { opacity: 0, y: 12, scale: 0.99 }
        : { opacity: 0, y: 6, scale: 1 },
  center: {
    opacity: 1,
    y: 0,
    scale: 1,
    transition: {
      duration: 0.23,
      ease: VELA_EASE_OUT,
    },
  },
  exit: (ctx: VelaPageTransitionContext) =>
    ctx?.toOverview
      ? {
          opacity: 0,
          y: 10,
          scale: 0.992,
          transition: { duration: 0.16, ease: VELA_EASE_OUT },
        }
      : {
          opacity: 0,
          y: -4,
          scale: 1,
          transition: { duration: 0.13, ease: VELA_EASE_OUT },
        },
};

/** True edge-anchored macOS right slide-over sheet (no scale pop, symmetric edge path) */
export const velaDrawerVariants: Variants = {
  initial: {
    x: "100%",
  },
  animate: {
    x: "0%",
    transition: VELA_TWEEN_DRAWER_IN,
  },
  exit: {
    x: "100%",
    transition: VELA_TWEEN_DRAWER_OUT,
  },
};

/** Elevated master-detail inspection sheet rising vertically above workspace */
export const velaDrillDownVariants: Variants = {
  initial: {
    opacity: 0,
    y: 16,
    scale: 0.986,
  },
  animate: {
    opacity: 1,
    y: 0,
    scale: 1,
    transition: {
      duration: 0.25,
      ease: VELA_EASE_OUT,
    },
  },
  exit: {
    opacity: 0,
    y: 12,
    scale: 0.99,
    transition: {
      duration: 0.17,
      ease: VELA_EASE_OUT,
    },
  },
};

/** Trigger-anchored scale-bloom popover (menus, select, region filter, settings search) */
export const velaPopoverVariants: Variants = {
  initial: (above?: boolean) => ({
    opacity: 0,
    y: above ? 6 : -6,
    scale: 0.955,
  }),
  animate: {
    opacity: 1,
    y: 0,
    scale: 1,
    transition: {
      duration: 0.19,
      ease: VELA_EASE_OUT,
    },
  },
  exit: (above?: boolean) => ({
    opacity: 0,
    y: above ? 4 : -4,
    scale: 0.965,
    transition: {
      duration: 0.13,
      ease: VELA_EASE_OUT,
    },
  }),
};

/** High-frequency keyboard command palette (⌘K): near-instant precision aperture */
export const velaPaletteVariants: Variants = {
  initial: {
    opacity: 0,
    scale: 0.982,
  },
  animate: {
    opacity: 1,
    scale: 1,
    transition: {
      duration: 0.11,
      ease: VELA_EASE_OUT,
    },
  },
  exit: {
    opacity: 0,
    scale: 0.986,
    transition: {
      duration: 0.085,
      ease: VELA_EASE_OUT,
    },
  },
};

/** Calm silk-slip toast (zero rubbery overshoot) */
export const velaToastVariants: Variants = {
  initial: {
    opacity: 0,
    y: 10,
    scale: 0.965,
  },
  animate: {
    opacity: 1,
    y: 0,
    scale: 1,
    transition: {
      duration: 0.23,
      ease: VELA_EASE_OUT,
    },
  },
  exit: {
    opacity: 0,
    y: 6,
    scale: 0.975,
    transition: {
      duration: 0.15,
      ease: VELA_EASE_OUT,
    },
  },
};

/** Subtle vertical editorial cross-settle for in-page category changes (Settings rail, etc.) */
export const velaSectionVariants: Variants = {
  initial: {
    opacity: 0,
    y: 6,
  },
  animate: {
    opacity: 1,
    y: 0,
    transition: {
      duration: 0.18,
      ease: VELA_EASE_OUT,
    },
  },
};

/**
 * Apple WWDC 2018 exponential deceleration momentum projection.
 * Projects where a flicked drawer will naturally come to rest so short fast flicks dismiss effortlessly.
 */
export function projectDrawerMomentum(
  offsetPx: number,
  velocityPxPerSec: number,
  decelerationRate = 0.992,
): number {
  const projectedDelta =
    ((velocityPxPerSec / 1000) * decelerationRate) / (1 - decelerationRate);
  return offsetPx + projectedDelta;
}

export const DRAWER_DISMISS_PROJECTED_PX = 160;
export const DRAWER_DISMISS_OFFSET_PX = 120;
