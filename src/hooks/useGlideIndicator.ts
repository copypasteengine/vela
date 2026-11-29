import { useCallback, useLayoutEffect, useState, type RefObject } from "react";

export interface GlideRect {
  left: number;
  width: number;
  visible: boolean;
}

/**
 * Measure active child bounds inside a container using offsetLeft/offsetWidth
 * so transformed containers stay aligned without viewport scaling drift.
 */
export function useGlideIndicator(
  containerRef: RefObject<HTMLElement | null>,
  activeSelector = ".active",
  deps: readonly unknown[] = [],
): GlideRect {
  const [rect, setRect] = useState<GlideRect>({ left: 0, width: 0, visible: false });

  const measure = useCallback(() => {
    const container = containerRef.current;
    if (!container) {
      setRect((prev) => (prev.visible ? { left: 0, width: 0, visible: false } : prev));
      return;
    }
    const active = container.querySelector<HTMLElement>(activeSelector);
    if (!active || active.offsetWidth <= 0) {
      setRect((prev) => (prev.visible ? { ...prev, visible: false } : prev));
      return;
    }
    const nextLeft = active.offsetLeft;
    const nextWidth = active.offsetWidth;
    setRect((prev) =>
      prev.visible && prev.left === nextLeft && prev.width === nextWidth
        ? prev
        : { left: nextLeft, width: nextWidth, visible: true },
    );
  }, [activeSelector, containerRef]);

  useLayoutEffect(() => {
    measure();
    const container = containerRef.current;
    if (!container || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(container);
    const active = container.querySelector<HTMLElement>(activeSelector);
    if (active) observer.observe(active);
    return () => observer.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [measure, ...deps]);

  return rect;
}
