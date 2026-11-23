import { createContext, useContext, type ReactNode } from "react";
import { useKernelLive, type KernelLive } from "../useKernelLive";

const KernelLiveContext = createContext<KernelLive | null>(null);

export function KernelLiveProvider({
  connected,
  sessionId,
  page,
  children,
}: {
  connected: boolean;
  sessionId?: string | null;
  page: string;
  children: ReactNode;
}) {
  const live = useKernelLive(connected, sessionId, page);
  return (
    <KernelLiveContext.Provider value={live}>
      {children}
    </KernelLiveContext.Provider>
  );
}

export function useKernelLiveContext(): KernelLive {
  const value = useContext(KernelLiveContext);
  if (!value) {
    throw new Error("useKernelLiveContext must be used inside KernelLiveProvider");
  }
  return value;
}
