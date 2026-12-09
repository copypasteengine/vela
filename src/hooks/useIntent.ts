import { useCallback, useEffect, useRef, useState } from "react";

const SETTLE_FALLBACK_MS = 2500;

/**
 * Client-grade "instant" control state.
 *
 * A control reflects the user's intent on the very frame they click, instead of
 * waiting for the backend round-trip (or flickering back when an in-flight
 * snapshot still carries the old value). The intent is dropped when:
 *  - the source of truth catches up with it, or
 *  - the commit promise settles (success → the new snapshot is already in;
 *    failure → we fall back to the real value, which is the revert), or
 *  - a fallback timeout elapses for fire-and-forget handlers, or
 *  - the handler returns `false` synchronously (it declined / asked first).
 *
 * Rapid re-clicks always win: only the latest intent can clear itself.
 */
export function useIntent<T>(
  value: T,
  commit: (next: T) => unknown,
): readonly [shown: T, set: (next: T) => void, pending: boolean] {
  const [intent, setIntent] = useState<{ value: T; id: number } | null>(null);
  const seqRef = useRef(0);
  const timerRef = useRef<number | null>(null);
  const commitRef = useRef(commit);
  commitRef.current = commit;

  useEffect(() => {
    if (intent && Object.is(intent.value, value)) setIntent(null);
  }, [intent, value]);

  useEffect(
    () => () => {
      if (timerRef.current != null) window.clearTimeout(timerRef.current);
    },
    [],
  );

  const set = useCallback((next: T) => {
    const id = ++seqRef.current;
    setIntent({ value: next, id });
    const clear = () => {
      if (seqRef.current !== id) return;
      setIntent((cur) => (cur?.id === id ? null : cur));
    };
    if (timerRef.current != null) window.clearTimeout(timerRef.current);
    let result: unknown;
    try {
      result = commitRef.current(next);
    } catch (error) {
      clear();
      throw error;
    }
    // A handler that returns `false` synchronously declined to commit (e.g. it
    // opened a confirmation first): show the confirmed value again right away.
    if (result === false) {
      clear();
    } else if (result && typeof (result as PromiseLike<unknown>).then === "function") {
      (result as PromiseLike<unknown>).then(clear, clear);
    } else {
      timerRef.current = window.setTimeout(clear, SETTLE_FALLBACK_MS);
    }
  }, []);

  return [intent ? intent.value : value, set, intent !== null] as const;
}
