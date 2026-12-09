import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
} from "react";

type Axis = "x" | "y";

/**
 * Measured sliding indicator for segmented controls, nav rails and tab bars.
 *
 * Why not motion `layoutId`: shared-layout pills re-measure through ancestor
 * transforms (`:active` press scale, page transitions) and restart whenever the
 * parent re-renders mid-flight — which reads as the pill "moving a bit,
 * bouncing back, then landing". Here the thumb is one persistent element whose
 * position comes from `offsetLeft/offsetTop` (immune to CSS transforms) and is
 * animated by a plain CSS transition, so every retarget continues from where it
 * currently is and the motion runs on the compositor.
 *
 * Mark the active item with `data-thumb-active="true"`.
 */
export function useSlidingThumb<T extends HTMLElement = HTMLDivElement>(
  activeKey: unknown,
  axis: Axis = "x",
) {
  const ref = useRef<T>(null);
  const [rect, setRect] = useState<{ pos: number; size: number; cross: number; crossSize: number } | null>(null);
  const [animated, setAnimated] = useState(false);

  const measure = useCallback(() => {
    const root = ref.current;
    const el = root?.querySelector<HTMLElement>('[data-thumb-active="true"]');
    if (!root || !el || el.offsetWidth === 0) {
      setRect((prev) => (prev === null ? prev : null));
      return;
    }
    const next =
      axis === "x"
        ? { pos: el.offsetLeft, size: el.offsetWidth, cross: el.offsetTop, crossSize: el.offsetHeight }
        : { pos: el.offsetTop, size: el.offsetHeight, cross: el.offsetLeft, crossSize: el.offsetWidth };
    setRect((prev) =>
      prev &&
      prev.pos === next.pos &&
      prev.size === next.size &&
      prev.cross === next.cross &&
      prev.crossSize === next.crossSize
        ? prev
        : next,
    );
  }, [axis]);

  useLayoutEffect(() => {
    measure();
  }, [activeKey, measure]);

  useEffect(() => {
    const root = ref.current;
    if (!root || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => measure());
    ro.observe(root);
    for (const child of Array.from(root.children)) ro.observe(child);
    return () => ro.disconnect();
  }, [measure]);

  // First placement is instant; only subsequent moves animate.
  useEffect(() => {
    if (!rect || animated) return;
    const raf = window.requestAnimationFrame(() => setAnimated(true));
    return () => window.cancelAnimationFrame(raf);
  }, [rect, animated]);

  const thumbStyle: CSSProperties = rect
    ? axis === "x"
      ? {
          transform: `translate3d(${rect.pos}px, ${rect.cross}px, 0)`,
          width: rect.size,
          height: rect.crossSize,
        }
      : {
          transform: `translate3d(${rect.cross}px, ${rect.pos}px, 0)`,
          height: rect.size,
          width: rect.crossSize,
        }
    : { opacity: 0 };

  return {
    ref,
    thumbStyle,
    thumbProps: {
      "aria-hidden": true as const,
      "data-animated": animated ? "true" : "false",
      style: thumbStyle,
    },
  };
}
