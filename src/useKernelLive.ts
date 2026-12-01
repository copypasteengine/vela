import { useEffect, useReducer, useRef, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { api } from "./api";
import type { ConnectionsSnapshot, KernelStatus, KernelTraffic } from "./types";

type LiveState = KernelStatus & { history: KernelTraffic[] };
type Update =
  | { type: "reset" }
  | { type: "clear-live" }
  | { type: "clear-connections" }
  | { type: "traffic"; value: KernelTraffic }
  | { type: "history"; value: KernelTraffic[] }
  | { type: "connections"; value: ConnectionsSnapshot };
// Preserve command ordering across effect cleanup/re-entry during fast navigation.
let demandQueue: Promise<unknown> = Promise.resolve();
const setDemand = (mode: number) => {
  const result = demandQueue.catch(() => undefined).then(() => api.setTelemetryDemand(mode));
  demandQueue = result; return result;
};
const empty: LiveState = { traffic: null, connections: null, history: [] };
const TRAFFIC_FRESH_MS = 4500;
const CONNECTIONS_FRESH_MS = 4500;
const OVERVIEW_CONNECTIONS_FRESH_MS = 6500;
const RESUME_GRACE_MS = 4000;
const TIMER_JUMP_MS = 3500;

function reduce(state: LiveState, update: Update): LiveState {
  if (update.type === "reset") return empty;
  if (update.type === "clear-live") return { ...state, traffic: null, connections: null };
  if (update.type === "clear-connections") return { ...state, connections: null };
  if (update.type === "connections") {
    if (
      state.connections &&
      Date.parse(state.connections.updatedAt) > Date.parse(update.value.updatedAt)
    ) {
      return state;
    }
    return { ...state, connections: update.value };
  }
  const incoming = update.type === "history" ? update.value : [update.value];
  if (!incoming.length) return state;
  const points = new Map(
    [...state.history, ...incoming].map((point) => [point.updatedAt, point]),
  );
  const sorted = [...points.values()].sort(
    (a, b) => (Date.parse(a.updatedAt) || 0) - (Date.parse(b.updatedAt) || 0),
  );
  const latest = sorted[sorted.length - 1];
  const history = sorted
    .filter(
      (point) =>
        (Date.parse(latest.updatedAt) || 0) - (Date.parse(point.updatedAt) || 0) < 60000,
    )
    .slice(-60);
  return { ...state, traffic: latest, history };
}

export function useKernelLive(connected: boolean, sessionId?: string | null, page = "overview") {
  const [visible, setVisible] = useState(() => !document.hidden);
  const [visibilityEpoch, setVisibilityEpoch] = useState(0);
  useEffect(() => {
    const nativeVisible = { current: true };
    let resyncTimer: number | null = null;
    const sync = (bump = false) => {
      const next = nativeVisible.current && !document.hidden;
      setVisible(next);
      if (next && bump) {
        setVisibilityEpoch((epoch) => epoch + 1);
        if (resyncTimer !== null) window.clearTimeout(resyncTimer);
        // Re-sync briefly after native window show completes so macOS visibility animation never downgrades demand.
        resyncTimer = window.setTimeout(() => {
          resyncTimer = null;
          if (nativeVisible.current && !document.hidden) {
            setVisibilityEpoch((epoch) => epoch + 1);
          }
        }, 120);
      }
    };
    const onVisibilityChange = () => sync(!document.hidden);
    document.addEventListener("visibilitychange", onVisibilityChange);
    const stop = listen<boolean>("vela://visibility", (event) => {
      nativeVisible.current = event.payload;
      sync(Boolean(event.payload));
    });
    return () => {
      if (resyncTimer !== null) window.clearTimeout(resyncTimer);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      void stop.then(fn => fn()).catch(() => undefined);
    };
  }, []);
  const demand = visible ? (page === "connections" ? 2 : page === "overview" ? 1 : 0) : 0;
  const [state, dispatch] = useReducer(reduce, empty);
  const [error, setError] = useState<string | null>(null);
  const [now, setNow] = useState(Date.now);
  const [resumeUntil, setResumeUntil] = useState(0);
  const prevDemandRef = useRef(0);
  const activeDemandRef = useRef(0);

  useEffect(() => {
    dispatch({ type: "reset" });
    setError(null);
    setResumeUntil(0);
    if (!connected || !sessionId) return;
    let active = true;
    const stops: UnlistenFn[] = [];
    const matches = (id: string | null) => id != null && id === sessionId;
    const traffic = (value: KernelTraffic) => {
      if (active && matches(value.sessionId)) {
        dispatch({ type: "traffic", value });
        setError(null);
        setNow(Date.now());
      }
    };
    const connections = (value: ConnectionsSnapshot) => {
      if (!active || !matches(value.sessionId)) return;
      // Ignore stale demand=1 summary snapshots (empty rows with activeCount > 0)
      // that arrive in-flight after switching to ConnectionsPage (demand=2).
      if (
        activeDemandRef.current === 2 &&
        value.connections.length === 0 &&
        (value.activeCount ?? 0) > 0
      ) {
        return;
      }
      dispatch({ type: "connections", value });
      setError(null);
      setNow(Date.now());
    };
    const start = async () => {
      try {
        for (const register of [
          () =>
            listen<KernelTraffic>("kernel-traffic", (event) =>
              traffic(event.payload),
            ),
          () =>
            listen<ConnectionsSnapshot>("kernel-connections", (event) =>
              connections(event.payload),
            ),
        ]) {
          const stop = await register();
          if (!active) {
            stop();
            return;
          }
          stops.push(stop);
        }
        const initial = await api.kernelStatus();
        if (active && initial.history) dispatch({ type: "history", value: initial.history.filter(point => matches(point.sessionId)) });
        if (initial.traffic) traffic(initial.traffic);
        if (initial.connections) connections(initial.connections);
      } catch (cause) {
        if (active) setError(String(cause));
      }
    };
    void start();
    return () => {
      active = false;
      stops.forEach((stop) => stop());
    };
  }, [connected, sessionId]);

  const needsFreshnessTicker =
    visible &&
    connected &&
    Boolean(sessionId) &&
    (page === "overview" || page === "connections");

  useEffect(() => {
    if (!needsFreshnessTicker) return;
    const current = Date.now();
    let lastTick = current;
    setResumeUntil((prev) => Math.max(prev, current + RESUME_GRACE_MS));
    setNow(current);
    // Only advances freshness labels on active telemetry pages while visible.
    const timer = window.setInterval(() => {
      const tick = Date.now();
      if (tick - lastTick > TIMER_JUMP_MS) {
        setResumeUntil((prev) => Math.max(prev, tick + RESUME_GRACE_MS));
      }
      lastTick = tick;
      setNow(tick);
    }, 1000);
    return () => window.clearInterval(timer);
  }, [needsFreshnessTicker]);

  useEffect(() => {
    let active = true;
    const mode = connected && sessionId ? demand : 0;
    const prevMode = prevDemandRef.current;
    prevDemandRef.current = mode;
    activeDemandRef.current = mode;
    if (mode === 0) {
      dispatch({ type: "clear-live" });
    } else if (prevMode === 1 && mode === 2) {
      dispatch({ type: "clear-connections" });
    }
    if (mode > 0) {
      setResumeUntil((prev) => Math.max(prev, Date.now() + RESUME_GRACE_MS));
    }
    void setDemand(mode).then(async () => {
      if (!mode || !active) return;
      const initial = await api.kernelStatus();
      if (!active) return;
      const matches = (id: string | null) => id != null && id === sessionId;
      const history = (initial.history || []).filter(point => matches(point.sessionId));
      if (history.length) dispatch({ type: "history", value: history });
      if (initial.traffic && matches(initial.traffic.sessionId)) dispatch({ type: "traffic", value: initial.traffic });
      if (
        initial.connections &&
        matches(initial.connections.sessionId) &&
        !(
          mode === 2 &&
          initial.connections.connections.length === 0 &&
          (initial.connections.activeCount ?? 0) > 0
        )
      ) {
        dispatch({ type: "connections", value: initial.connections });
      }
      setError(null);
      setNow(Date.now());
    }).catch(cause => { if (active) setError(String(cause)); });
    // Navigation between pages only changes the mode; it must not briefly
    // stop (and restart) the backend telemetry stream.
    return () => { active = false; };
  }, [connected, sessionId, demand, visibilityEpoch]);
  useEffect(() => () => { void setDemand(0).catch(() => undefined); }, []);

  const sameSession = (id?: string | null) =>
    connected &&
    id != null &&
    sessionId != null &&
    id === sessionId;
  const traffic = sameSession(state.traffic?.sessionId) ? state.traffic : null;
  const connections = sameSession(state.connections?.sessionId)
    ? state.connections
    : null;
  const resuming = resumeUntil > 0 && now < resumeUntil;
  const fresh = (value: { updatedAt: string } | null, maxAgeMs: number) =>
    value != null &&
    (resuming || now - Date.parse(value.updatedAt) < maxAgeMs);
  return {
    visible,
    traffic,
    connections,
    history: traffic ? state.history : [],
    trafficFresh: fresh(traffic, TRAFFIC_FRESH_MS),
    connectionsFresh: fresh(
      connections,
      demand === 1 ? OVERVIEW_CONNECTIONS_FRESH_MS : CONNECTIONS_FRESH_MS,
    ),
    error,
  };
}

export type KernelLive = ReturnType<typeof useKernelLive>;
