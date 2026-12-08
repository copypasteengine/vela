import {
  memo,
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import {
  ArrowUpDown,
  RefreshCw,
  Search,
  Star,
  X,
} from "lucide-react";
import { motion } from "motion/react";
import { VELA_SPRING_TACTILE } from "../motion";
import type { ActionErrorHandler, RegionView } from "../types";
import { countryName, cx, latencyLabel, latencyTone } from "../utils";
import { Spinner } from "./ui";

const englishNames = new Intl.DisplayNames(["en"], { type: "region" });

const APAC_CODES = new Set([
  "JP", "HK", "SG", "TW", "KR", "MY", "TH", "VN", "PH", "ID",
  "IN", "AU", "NZ", "MO", "KH", "MM", "LA", "BD", "LK", "NP", "PK", "MN",
]);
const AMERICAS_CODES = new Set([
  "US", "CA", "MX", "BR", "AR", "CL", "CO", "PE", "VE", "EC", "UY", "PY", "BO", "PA", "CR",
]);
const EU_CODES = new Set([
  "GB", "DE", "NL", "FR", "CH", "SE", "NO", "DK", "FI", "IT",
  "ES", "PT", "IE", "BE", "AT", "PL", "CZ", "HU", "RO", "BG",
  "GR", "UA", "RU", "TR", "EE", "LV", "LT", "LU", "IS",
]);

type AtlasGroup = "all" | "pinned" | "apac" | "americas" | "eu" | "other";

function continentOf(code: string): Exclude<AtlasGroup, "all" | "pinned"> {
  const upper = code.toUpperCase();
  if (APAC_CODES.has(upper)) return "apac";
  if (AMERICAS_CODES.has(upper)) return "americas";
  if (EU_CODES.has(upper)) return "eu";
  return "other";
}

function RegionPanel({
  regions,
  selected,
  autoExit,
  autoCount,
  pinnedCodes,
  onTogglePin,
  onTestDelays,
  busyScan,
  onSelectAuto,
  active: panelActive,
  busy,
  directOnly: _directOnly,
  onSelect,
  onHoverRegion,
  onClosed,
}: {
  regions: RegionView[];
  selected?: string | null;
  autoExit: boolean;
  autoCount: number;
  pinnedCodes: string[];
  onTogglePin: (code: string) => void;
  onTestDelays?: () => Promise<boolean>;
  busyScan?: boolean;
  onSelectAuto: (onError?: ActionErrorHandler) => Promise<boolean>;
  active: boolean;
  busy: boolean;
  directOnly: boolean;
  onSelect: (code: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onHoverRegion?: (code: string | null) => void;
  onClosed: () => void;
}) {
  const [query, setQuery] = useState("");
  const [group, setGroup] = useState<AtlasGroup>("all");
  const [sortBy, setSortBy] = useState<"latency" | "name">("latency");
  const [pending, setPending] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const requestInFlight = useRef(false);
  const mounted = useRef(true);
  const searchRef = useRef<HTMLInputElement>(null);
  const listId = useId();

  const pinnedSet = useMemo(
    () => new Set(pinnedCodes.map((c) => c.toUpperCase())),
    [pinnedCodes],
  );

  const fastest = useMemo(() => {
    if (!regions.length) return undefined;
    let best = regions[0];
    for (let i = 1; i < regions.length; i += 1) {
      const candidate = regions[i];
      const bestMs = best.bestLatencyMs ?? Number.MAX_SAFE_INTEGER;
      const candMs = candidate.bestLatencyMs ?? Number.MAX_SAFE_INTEGER;
      if (candMs < bestMs) best = candidate;
    }
    return best;
  }, [regions]);

  const ordered = useMemo(
    () =>
      [...regions].sort((a, b) => {
        if (sortBy === "latency") {
          return (
            (a.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) -
              (b.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) ||
            countryName(a.code).localeCompare(countryName(b.code), "zh-CN")
          );
        }
        return countryName(a.code).localeCompare(countryName(b.code), "zh-CN");
      }),
    [regions, sortBy],
  );

  const groupCounts = useMemo(() => {
    const counts = { all: regions.length, pinned: 0, apac: 0, americas: 0, eu: 0, other: 0 };
    for (const r of regions) {
      if (pinnedSet.has(r.code.toUpperCase())) counts.pinned += 1;
      counts[continentOf(r.code)] += 1;
    }
    return counts;
  }, [pinnedSet, regions]);

  const groupTabs = useMemo(() => {
    const tabs: Array<{ id: AtlasGroup; label: string }> = [
      { id: "all", label: "全部" },
    ];
    if (groupCounts.pinned > 0) tabs.push({ id: "pinned", label: "常用 ★" });
    if (groupCounts.apac > 0) tabs.push({ id: "apac", label: "亚太" });
    if (groupCounts.americas > 0) tabs.push({ id: "americas", label: "美洲" });
    if (groupCounts.eu > 0) tabs.push({ id: "eu", label: "欧洲" });
    if (groupCounts.other > 0) tabs.push({ id: "other", label: "其它" });
    return tabs;
  }, [groupCounts]);

  useEffect(() => {
    if (group === "pinned" && groupCounts.pinned === 0) {
      setGroup("all");
    }
  }, [group, groupCounts.pinned]);

  const filtered = useMemo(() => {
    const needle = query.trim().toLocaleLowerCase();
    return ordered.filter((region) => {
      if (group === "pinned" && !pinnedSet.has(region.code.toUpperCase())) {
        return false;
      }
      if (
        group !== "all" &&
        group !== "pinned" &&
        continentOf(region.code) !== group
      ) {
        return false;
      }
      if (!needle) return true;
      return `${region.code} ${countryName(region.code)} ${englishNames.of(region.code) || ""}`
        .toLocaleLowerCase()
        .includes(needle);
    });
  }, [group, ordered, pinnedSet, query]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    if (!panelActive) {
      const timer = window.setTimeout(() => {
        setQuery("");
        setGroup("all");
        setError(null);
      }, 220);
      return () => window.clearTimeout(timer);
    }
  }, [panelActive]);

  const close = useCallback(() => onClosed(), [onClosed]);

  const select = useCallback(
    async (code: string) => {
      if (requestInFlight.current || busy) return;
      if (code === selected || (code === "auto" && autoExit)) {
        close();
        return;
      }
      requestInFlight.current = true;
      setPending(code);
      setError(null);
      let backendError: string | null = null;
      const onError: ActionErrorHandler = (message) => {
        backendError = message;
      };
      try {
        const applied = await (code === "auto"
          ? onSelectAuto(onError)
          : onSelect(code, onError));
        if (!mounted.current) return;
        if (applied) close();
        else setError(backendError || "出口切换未完成，请重试或在节点页检查线路。");
      } catch (cause) {
        if (mounted.current) {
          setError(
            backendError ||
              (cause instanceof Error ? cause.message : String(cause)) ||
              "出口切换未完成，请重试或在节点页检查线路。",
          );
        }
      } finally {
        requestInFlight.current = false;
        if (mounted.current) setPending(null);
      }
    },
    [busy, onSelect, onSelectAuto, selected, autoExit, close],
  );

  const handleSearchKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Enter" && filtered[0]) {
      event.preventDefault();
      void select(filtered[0].code);
    } else if (event.key === "Escape") {
      if (query) {
        event.preventDefault();
        event.stopPropagation();
        setQuery("");
      }
    }
  };

  const showAuto =
    (group === "all" || group === "pinned") &&
    (!query.trim() || "自动优选 auto 智能 全部节点".includes(query.trim().toLowerCase()));

  return (
    <section
      className="dock-chamber is-region region-panel"
      id="global-region-panel"
      aria-label="选择默认出口"
    >
      <div className="rail-search-wrap">
        <label className="rail-search">
          <Search size={13} aria-hidden="true" />
          <input
            ref={searchRef}
            type="search"
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              setError(null);
            }}
            onKeyDown={handleSearchKey}
            placeholder="筛选地区、国家或代码…"
            aria-label="搜索代理地区"
          />
          {query && (
            <button
              type="button"
              className="search-clear-btn"
              aria-label="清空地区搜索"
              onClick={() => setQuery("")}
            >
              <X size={12} aria-hidden="true" />
            </button>
          )}
        </label>

        <div className="atlas-group-pills" role="tablist" aria-label="大洲分组">
          {groupTabs.map((tab) => {
            const isActive = group === tab.id;
            return (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={isActive}
                className={cx("atlas-grp-btn", isActive && "is-active")}
                onClick={() => setGroup(tab.id)}
              >
                {isActive && (
                  <motion.i
                    layoutId="vela-atlas-group-pill"
                    className="atlas-grp-pill"
                    aria-hidden="true"
                    transition={VELA_SPRING_TACTILE}
                  />
                )}
                <span>{tab.label}</span>
              </button>
            );
          })}
        </div>

        <button
          type="button"
          className="atlas-grp-btn atlas-sort-btn"
          title="切换按延迟或名称排序"
          onClick={() =>
            setSortBy((prev) => (prev === "latency" ? "name" : "latency"))
          }
        >
          <ArrowUpDown size={11.5} aria-hidden="true" />
          <span>{sortBy === "latency" ? "按延迟" : "按名称"}</span>
        </button>

        {onTestDelays && (
          <button
            type="button"
            className="rail-icon-btn"
            disabled={busy || busyScan}
            aria-label="测试地区延迟"
            title="批量测试可用节点延迟"
            onClick={() => void onTestDelays()}
          >
            <RefreshCw
              size={13}
              className={cx(busyScan && "spin")}
              aria-hidden="true"
            />
          </button>
        )}

        <button
          type="button"
          className="rail-icon-btn"
          aria-label="关闭地区选择"
          title="关闭 (Esc)"
          onClick={close}
        >
          <X size={13.5} aria-hidden="true" />
        </button>
      </div>

      <div className="rail-row is-expanded-row">
        <div
          className="rail-track"
          id={listId}
          role="listbox"
          aria-label="可用代理地区"
          aria-busy={pending !== null}
          onPointerLeave={() => onHoverRegion?.(null)}
        >
          {showAuto || filtered.length > 0 ? (
            <div className="rail-items is-expanded">
              {showAuto && (
                <button
                  type="button"
                  className={cx(
                    "rail-item region-auto-option",
                    autoExit && "is-selected active selected",
                  )}
                  aria-pressed={autoExit}
                  disabled={busy || pending !== null || autoCount === 0}
                  onPointerEnter={() => onHoverRegion?.(fastest?.code ?? null)}
                  onClick={() => void select("auto")}
                >
                  <div className="rail-item-head-row">
                    <span className="rail-item-top">
                      <i className="rail-dot is-auto" aria-hidden="true" />
                      <strong>自动</strong>
                    </span>
                  </div>
                  <div className="rail-item-sub">
                    <span>
                      {fastest
                        ? `智能优选 ${countryName(fastest.code)}`
                        : `${autoCount} 节点择优`}
                    </span>
                    <span className="rail-item-ms">
                      {pending === "auto"
                        ? "切换中…"
                        : fastest?.bestLatencyMs != null
                          ? `${fastest.bestLatencyMs} ms`
                          : "智能"}
                    </span>
                  </div>
                </button>
              )}

              {filtered.map((region) => {
                const isSelected = !autoExit && selected === region.code;
                const isPinned = pinnedSet.has(region.code.toUpperCase());
                const tone = latencyTone(region.bestLatencyMs);
                const dotCls =
                  tone === "good"
                    ? ""
                    : tone === "warn"
                      ? "is-mid"
                      : tone === "bad"
                        ? "is-slow"
                        : "is-muted";
                const isPending = pending === region.code;

                return (
                  <div
                    key={region.code}
                    className={cx("rail-item", isSelected && "is-selected")}
                    role="option"
                    tabIndex={0}
                    data-region={region.code}
                    aria-selected={isSelected}
                    aria-disabled={busy || pending !== null}
                    onPointerEnter={() => onHoverRegion?.(region.code)}
                    onClick={() => void select(region.code)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter" || event.key === " ") {
                        event.preventDefault();
                        void select(region.code);
                      }
                    }}
                  >
                    <div className="rail-item-head-row">
                      <span className="rail-item-top">
                        <i className={cx("rail-dot", dotCls)} aria-hidden="true" />
                        <strong>{countryName(region.code)}</strong>
                      </span>
                      <button
                        type="button"
                        className={cx("rail-star-btn", isPinned && "is-pinned")}
                        aria-pressed={isPinned}
                        aria-label={`${isPinned ? "取消固定" : "固定"}${countryName(region.code)}`}
                        onClick={(event) => {
                          event.stopPropagation();
                          onTogglePin(region.code);
                        }}
                      >
                        <Star
                          size={11.5}
                          fill={isPinned ? "currentColor" : "none"}
                          aria-hidden="true"
                        />
                      </button>
                    </div>
                    <div className="rail-item-sub">
                      <span>{region.nodeCount} 节点</span>
                      <span className="rail-item-ms">
                        {isPending ? <Spinner size={11} /> : latencyLabel(region.bestLatencyMs)}
                      </span>
                    </div>
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="rail-empty">无匹配「{query || group}」的可用地区</div>
          )}
        </div>
      </div>

      {(error || pending) && (
        <div
          className={cx("region-dialog-footnote", error && "error")}
          role={error ? "alert" : "status"}
        >
          {error ||
            (pending === "auto"
              ? "正在启用全部节点自动选择…"
              : `正在切换至${countryName(pending!)}…`)}
        </div>
      )}
    </section>
  );
}

export default memo(
  RegionPanel,
  (a, b) =>
    a.autoExit === b.autoExit &&
    a.autoCount === b.autoCount &&
    a.onSelectAuto === b.onSelectAuto &&
    a.active === b.active &&
    a.selected === b.selected &&
    a.busy === b.busy &&
    a.busyScan === b.busyScan &&
    a.directOnly === b.directOnly &&
    a.onSelect === b.onSelect &&
    a.onTogglePin === b.onTogglePin &&
    a.onTestDelays === b.onTestDelays &&
    a.onHoverRegion === b.onHoverRegion &&
    a.onClosed === b.onClosed &&
    a.pinnedCodes === b.pinnedCodes &&
    JSON.stringify(a.regions) === JSON.stringify(b.regions),
);
