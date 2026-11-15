import { useCallback, useLayoutEffect, useRef, useState, type UIEvent, type SetStateAction } from "react";

// View preferences live for this window's session. Credentials and editor drafts
// deliberately use component state instead.
const views = new Map<string, unknown>();
const scrollPositions = new Map<string, number>();

export function usePageScroll(key: string, ready: boolean) {
  const ref = useRef<HTMLDivElement>(null);
  const restored = useRef<string | null>(null);
  useLayoutEffect(() => {
    // Restore once per page entry. A later ready toggle (refresh/query) must
    // not overwrite where the user has scrolled in the meantime.
    if (ready && ref.current && restored.current !== key) {
      restored.current = key;
      ref.current.scrollTop = scrollPositions.get(key) || 0;
    }
  }, [key, ready]);
  return { ref, onScroll: (event: UIEvent<HTMLDivElement>) => {
    scrollPositions.set(key, event.currentTarget.scrollTop);
  } };
}

export function usePageState<T>(key: string, initial: T) {
  const [value, setValue] = useState<T>(() => views.has(key) ? views.get(key) as T : initial);
  const update = useCallback((action: SetStateAction<T>) => {
    setValue((current) => {
      const next = typeof action === "function" ? (action as (value: T) => T)(current) : action;
      views.set(key, next);
      return next;
    });
  }, [key]);
  return [value, update] as const;
}
