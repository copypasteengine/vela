import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { RefreshCw } from "lucide-react";
import { api } from "../api";
import type { NetworkInterfaceView } from "../types";
import { Select, Spinner } from "./ui";

const MANUAL_OPTION = "__manual__";

function formatInterfaceLabel(iface: NetworkInterfaceView): string {
  const nick =
    iface.displayName && iface.displayName !== iface.name
      ? ` · ${iface.displayName}`
      : "";
  const primaryIp = iface.ipv4[0] || iface.ipv6[0] || "";
  const ipPart = primaryIp ? ` (${primaryIp})` : "";
  const tags = [
    iface.isDefault ? "系统默认" : "",
    !iface.usable ? "当前不可用" : "",
  ]
    .filter(Boolean)
    .join(" · ");
  const tagPart = tags ? ` · ${tags}` : "";
  return `${iface.name}${nick}${ipPart}${tagPart}`;
}

export default function InterfacePicker({
  value,
  onChange,
  disabled = false,
  allowAuto = false,
  autoLabel,
  osDefaultInterface,
  ariaLabel = "选择网卡",
  placeholder = "请选择网卡",
  interfaces: externalInterfaces,
  deferManualCommit = false,
}: {
  value: string;
  onChange: (value: string) => void;
  disabled?: boolean;
  allowAuto?: boolean;
  autoLabel?: string;
  osDefaultInterface?: string | null;
  ariaLabel?: string;
  placeholder?: string;
  interfaces?: NetworkInterfaceView[];
  deferManualCommit?: boolean;
}) {
  const [loaded, setLoaded] = useState<NetworkInterfaceView[]>([]);
  const [refreshing, setRefreshing] = useState(false);
  const [manualMode, setManualMode] = useState(false);
  const [manualInput, setManualInput] = useState(value);
  const [loadError, setLoadError] = useState<string | null>(null);
  const manualInputRef = useRef<HTMLInputElement>(null);
  const loadSeqRef = useRef(0);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    setManualInput((current) => {
      if (manualMode && !deferManualCommit && current.trim() === value.trim()) {
        return current;
      }
      return value;
    });
  }, [value, manualMode, deferManualCommit]);

  useEffect(() => {
    if (disabled && manualMode && (deferManualCommit || !value.trim())) {
      setManualMode(false);
      setManualInput(value);
    }
  }, [disabled, manualMode, deferManualCommit, value]);

  useEffect(() => {
    if (!manualMode) return;
    const raf = window.requestAnimationFrame(() => {
      manualInputRef.current?.focus({ preventScroll: true });
    });
    return () => window.cancelAnimationFrame(raf);
  }, [manualMode]);

  const load = useCallback(
    async (forceRefresh: boolean) => {
      if (externalInterfaces) return;
      const seq = ++loadSeqRef.current;
      setRefreshing(true);
      setLoadError(null);
      try {
        const list = await api.listNetworkInterfaces(forceRefresh);
        if (mountedRef.current && seq === loadSeqRef.current) {
          setLoaded(list);
        }
      } catch (cause) {
        if (mountedRef.current && seq === loadSeqRef.current) {
          setLoadError(String(cause));
        }
      } finally {
        if (mountedRef.current && seq === loadSeqRef.current) {
          setRefreshing(false);
        }
      }
    },
    [externalInterfaces],
  );

  useEffect(() => {
    if (externalInterfaces) return;
    void load(false);
  }, [externalInterfaces, load]);

  useEffect(() => {
    if (
      externalInterfaces ||
      typeof window === "undefined" ||
      !("__TAURI_INTERNALS__" in window)
    ) {
      return;
    }
    let active = true;
    const stop = listen("vela://network-changed", () => {
      if (active) void load(true);
    });
    return () => {
      active = false;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, [externalInterfaces, load]);

  const items = externalInterfaces ?? loaded;
  const trimmedValue = value.trim();

  const options = useMemo(() => {
    const result: { value: string; label: string }[] = [];
    if (allowAuto) {
      result.push({
        value: "",
        label:
          autoLabel ||
          (osDefaultInterface
            ? `自动跟随系统（当前：${osDefaultInterface}）`
            : "自动跟随系统"),
      });
    }
    const visible = items.filter(
      (iface) => iface.usable || iface.name === trimmedValue,
    );
    for (const iface of visible) {
      result.push({
        value: iface.name,
        label: formatInterfaceLabel(iface),
      });
    }
    if (
      trimmedValue &&
      !visible.some((iface) => iface.name === trimmedValue)
    ) {
      result.push({
        value: trimmedValue,
        label: `${trimmedValue}（当前未在线）`,
      });
    }
    result.push({ value: MANUAL_OPTION, label: "手动输入网卡名称…" });
    return result;
  }, [allowAuto, autoLabel, items, osDefaultInterface, trimmedValue]);

  const commitManual = () => {
    const cleaned = manualInput.trim();
    if (!cleaned) {
      if (allowAuto) {
        setManualMode(false);
        onChange("");
      }
      return;
    }
    setManualMode(false);
    onChange(cleaned);
  };

  return (
    <div className="interface-picker">
      <div className="interface-picker-row">
        <div className="interface-picker-select">
          <Select
            ariaLabel={ariaLabel}
            value={manualMode ? MANUAL_OPTION : trimmedValue}
            disabled={disabled}
            placeholder={placeholder}
            options={options}
            onChange={(next) => {
              if (next === MANUAL_OPTION) {
                setManualInput(trimmedValue);
                setManualMode(true);
                return;
              }
              setManualMode(false);
              onChange(next);
            }}
          />
        </div>
        {!externalInterfaces && (
          <button
            type="button"
            className="button subtle tiny interface-refresh-btn"
            disabled={disabled || refreshing}
            aria-label="刷新网卡列表"
            title="刷新网卡列表"
            onClick={() => void load(true)}
          >
            {refreshing ? <Spinner size={13} /> : <RefreshCw size={13} />}
          </button>
        )}
      </div>
      {manualMode && (
        <div className="interface-manual-row">
          <input
            ref={manualInputRef}
            type="text"
            aria-label={`${ariaLabel}手动输入`}
            disabled={disabled}
            value={manualInput}
            placeholder="例如 en0、eth0 或 以太网"
            autoComplete="off"
            spellCheck={false}
            onChange={(e) => {
              const next = e.target.value;
              setManualInput(next);
              if (!deferManualCommit) {
                onChange(next.trim());
              }
            }}
            onKeyDown={(e) => {
              if (
                e.key === "Enter" &&
                deferManualCommit &&
                !e.nativeEvent.isComposing &&
                e.keyCode !== 229
              ) {
                e.preventDefault();
                commitManual();
              } else if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                setManualInput(value);
                setManualMode(false);
              }
            }}
          />
          {deferManualCommit && (
            <button
              type="button"
              className="button subtle tiny"
              disabled={disabled || (!allowAuto && !manualInput.trim())}
              onClick={commitManual}
            >
              应用
            </button>
          )}
          <button
            type="button"
            className="button ghost tiny"
            disabled={disabled}
            onClick={() => {
              setManualInput(value);
              setManualMode(false);
            }}
          >
            返回列表
          </button>
        </div>
      )}
      {loadError && <small className="field-error">{loadError}</small>}
    </div>
  );
}
