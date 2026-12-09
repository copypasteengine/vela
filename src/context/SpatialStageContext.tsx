import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

export type ChainSlot = "entry" | "exit";

export interface ChainStageMapState {
  active: boolean;
  entryCode?: string | null;
  exitCode?: string | null;
  hoverEntryCode?: string | null;
  hoverExitCode?: string | null;
  upstreamCodes?: string[];
  entryLabel?: string | null;
  exitLabel?: string | null;
  entryLatencyMs?: number | null;
  exitLatencyMs?: number | null;
  activeSlot?: ChainSlot;
  verifying?: boolean;
  verified?: boolean;
  failed?: boolean;
  onSelectMapRegion?: (code: string) => void;
}

export interface IslandPromptAction {
  label: string;
  tone?: "primary" | "danger" | "subtle" | "ghost";
  disabled?: boolean;
  busy?: boolean;
  onClick: () => void | Promise<void>;
}

export interface IslandPrompt {
  id: string;
  tone: "default" | "warning" | "danger" | "info";
  title: string;
  description?: string;
  note?: string;
  error?: string | null;
  canClose?: boolean;
  onClose: () => void;
  actions: IslandPromptAction[];
}

export interface ToastAction {
  label: string;
  onClick: () => void | Promise<void>;
}

export interface IslandToast {
  id: number;
  message: string;
  tone: "success" | "error" | "neutral";
  action?: ToastAction;
  onClose: () => void;
}

interface SpatialStageContextValue {
  recessedDepth: number;
  pushRecessed: () => () => void;
  workbenchDepth: number;
  pushWorkbench: () => () => void;
  chainStage: ChainStageMapState | null;
  setChainStage: (next: ChainStageMapState | null) => void;
  islandPrompt: IslandPrompt | null;
  upsertIslandPrompt: (prompt: IslandPrompt) => void;
  removeIslandPrompt: (id: string) => void;
  islandToast: IslandToast | null;
  setIslandToast: (toast: IslandToast | null) => void;
}

const SpatialStageContext = createContext<SpatialStageContextValue | null>(null);

export function SpatialStageProvider({ children }: { children: ReactNode }) {
  const [recessedDepth, setRecessedDepth] = useState(0);
  const [workbenchDepth, setWorkbenchDepth] = useState(0);
  const [chainStage, setChainStage] = useState<ChainStageMapState | null>(null);
  const [prompts, setPrompts] = useState<IslandPrompt[]>([]);
  const [islandToast, setIslandToast] = useState<IslandToast | null>(null);

  const pushRecessed = useCallback(() => {
    setRecessedDepth((n) => n + 1);
    let released = false;
    return () => {
      if (released) return;
      released = true;
      setRecessedDepth((n) => Math.max(0, n - 1));
    };
  }, []);

  const pushWorkbench = useCallback(() => {
    setWorkbenchDepth((n) => n + 1);
    let released = false;
    return () => {
      if (released) return;
      released = true;
      setWorkbenchDepth((n) => Math.max(0, n - 1));
    };
  }, []);

  const upsertIslandPrompt = useCallback((prompt: IslandPrompt) => {
    setPrompts((current) => {
      const idx = current.findIndex((item) => item.id === prompt.id);
      if (idx >= 0) {
        const copy = current.slice();
        copy[idx] = prompt;
        return copy;
      }
      return [...current, prompt];
    });
  }, []);

  const removeIslandPrompt = useCallback((id: string) => {
    setPrompts((current) => current.filter((item) => item.id !== id));
  }, []);

  const islandPrompt = prompts.length > 0 ? prompts[prompts.length - 1] : null;

  const value = useMemo<SpatialStageContextValue>(
    () => ({
      recessedDepth,
      pushRecessed,
      workbenchDepth,
      pushWorkbench,
      chainStage,
      setChainStage,
      islandPrompt,
      upsertIslandPrompt,
      removeIslandPrompt,
      islandToast,
      setIslandToast,
    }),
    [
      recessedDepth,
      pushRecessed,
      workbenchDepth,
      pushWorkbench,
      chainStage,
      islandPrompt,
      upsertIslandPrompt,
      removeIslandPrompt,
      islandToast,
    ],
  );

  return (
    <SpatialStageContext.Provider value={value}>
      {children}
    </SpatialStageContext.Provider>
  );
}

export function useSpatialStage() {
  const ctx = useContext(SpatialStageContext);
  if (!ctx) {
    throw new Error("useSpatialStage must be used within SpatialStageProvider");
  }
  return ctx;
}

export function useOptionalSpatialStage() {
  return useContext(SpatialStageContext);
}

/**
 * Declaratively registers a Living Dynamic Island prompt while mounted.
 * Keeps callbacks fresh via ref so re-renders never flicker the island morph.
 */
export function useIslandPromptRegistration(
  id: string,
  prompt: Omit<IslandPrompt, "id"> | null,
) {
  const ctx = useOptionalSpatialStage();
  const upsertRef = useRef(ctx?.upsertIslandPrompt);
  const removeRef = useRef(ctx?.removeIslandPrompt);
  upsertRef.current = ctx?.upsertIslandPrompt;
  removeRef.current = ctx?.removeIslandPrompt;

  useEffect(() => {
    if (!prompt) {
      removeRef.current?.(id);
      return;
    }
    upsertRef.current?.({ id, ...prompt });
  }, [id, prompt]);

  useEffect(() => {
    return () => {
      removeRef.current?.(id);
    };
  }, [id]);
}
