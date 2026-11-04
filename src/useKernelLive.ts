import { useEffect, useReducer, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { api } from "./api";
import type { ConnectionsSnapshot, KernelStatus, KernelTraffic } from "./types";

type LiveState = KernelStatus & { history: KernelTraffic[] };
type Update =
  | { type: "reset" }
  | { type: "traffic"; value: KernelTraffic }
  | { type: "connections"; value: ConnectionsSnapshot };
// Preserve command ordering across effect cleanup/re-entry during fast navigation.
let demandQueue: Promise<unknown> = Promise.resolve();
const setDemand = (mode: number) => {
  const result = demandQueue.catch(() => undefined).then(() => api.setTelemetryDemand(mode));
  demandQueue = result; return result;
};
const empty: LiveState = { traffic: null, connections: null, history: [] };

function reduce(state: LiveState, update: Update): LiveState {
  if (update.type === "reset") return empty;
  const previous = state[update.type];
  // The initial cache response can arrive after a newer event.
  if (
    previous &&
    Date.parse(previous.updatedAt) >= Date.parse(update.value.updatedAt)
  )
    return state;
  if (update.type === "connections")
    return { ...state, connections: update.value };
  const last = state.history.at(-1);
  const gap =
    last &&
    Date.parse(update.value.updatedAt) - Date.parse(last.updatedAt) > 4000;
  return {
    ...state,
    traffic: update.value,
    history: [...(gap ? [] : state.history), update.value].slice(-60),
  };
}

export function useKernelLive(connected: boolean, sessionId?: string | null, page = "overview") {
  const [visible, setVisible] = useState(() => !document.hidden);
  useEffect(() => {
    const update = () => setVisible(!document.hidden);
    document.addEventListener("visibilitychange", update);
    const stop = listen<boolean>("vela://visibility", event => setVisible(event.payload && !document.hidden));
    return () => { document.removeEventListener("visibilitychange", update); void stop.then(fn => fn()).catch(() => undefined); };
  }, []);
  const demand = visible ? (page === "connections" ? 2 : page === "overview" ? 1 : 0) : 0;
  const [state, dispatch] = useReducer(reduce, empty);
  const [error, setError] = useState<string | null>(null);
  const [now, setNow] = useState(Date.now);

  useEffect(() => {
    dispatch({ type: "reset" });
    setError(null);
    const mode = connected && sessionId ? demand : 0;
    void setDemand(mode).catch(cause => setError(String(cause)));
    if (!mode || !sessionId) return;
    let active = true;
    const stops: UnlistenFn[] = [];
    const matches = (id: string | null) =>
      id != null && Date.parse(id) === Date.parse(sessionId);
    const traffic = (value: KernelTraffic) => {
      if (active && matches(value.sessionId)) {
        dispatch({ type: "traffic", value });
        setError(null);
        setNow(Date.now());
      }
    };
    const connections = (value: ConnectionsSnapshot) => {
      if (active && matches(value.sessionId)) {
        dispatch({ type: "connections", value });
        setError(null);
        setNow(Date.now());
      }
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
        if (initial.traffic) traffic(initial.traffic);
        if (initial.connections) connections(initial.connections);
      } catch (cause) {
        if (active) setError(String(cause));
      }
    };
    void start();
    // Only advances freshness labels; no requests are made on this timer.
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => {
      active = false;
      void setDemand(0).catch(() => undefined);
      window.clearInterval(timer);
      stops.forEach((stop) => stop());
    };
  }, [connected, sessionId, demand]);

  const sameSession = (id?: string | null) =>
    connected &&
    id != null &&
    sessionId != null &&
    Date.parse(id) === Date.parse(sessionId);
  const traffic = sameSession(state.traffic?.sessionId) ? state.traffic : null;
  const connections = sameSession(state.connections?.sessionId)
    ? state.connections
    : null;
  const fresh = (value: { updatedAt: string } | null) =>
    value != null && now - Date.parse(value.updatedAt) < 4500;
  return {
    traffic,
    connections,
    history: traffic ? state.history : [],
    trafficFresh: fresh(traffic),
    connectionsFresh: fresh(connections),
    error,
  };
}

export type KernelLive = ReturnType<typeof useKernelLive>;
