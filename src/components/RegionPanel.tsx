import {
  memo,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { ArrowUpDown, Globe2, RefreshCw, Search, Star, X } from "lucide-react";
import { useGlideIndicator } from "../hooks/useGlideIndicator";
import type { ActionErrorHandler, RegionView } from "../types";
import { countryMark, countryName, cx, latencyLabel, latencyTone } from "../utils";
import { SearchClearButton, Spinner, clearSearchOnEscape } from "./ui";

const englishNames = new Intl.DisplayNames(["en"], { type: "region" });
const VIRTUAL_ROW_HEIGHT = 66;
const VIRTUAL_COLS = 6;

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
  directOnly,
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
  const [activeCode, setActiveCode] = useState(selected || regions[0]?.code);
  const [pending, setPending] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [listHeight, setListHeight] = useState(260);
  const requestInFlight = useRef(false);
  const mounted = useRef(true);
  const listRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const tabsRef = useRef<HTMLDivElement>(null);
  const pendingFocus = useRef<string | null>(null);
  const listId = useId();

  const pinnedSet = useMemo(
    () => new Set(pinnedCodes.map((c) => c.toUpperCase())),
    [pinnedCodes],
  );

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
      { id: "all", label: `全部 ${groupCounts.all}` },
    ];
    if (groupCounts.pinned > 0) tabs.push({ id: "pinned", label: "常用 ★" });
    if (groupCounts.apac > 0) tabs.push({ id: "apac", label: `亚太 ${groupCounts.apac}` });
    if (groupCounts.americas > 0) tabs.push({ id: "americas", label: `北美 ${groupCounts.americas}` });
    if (groupCounts.eu > 0) tabs.push({ id: "eu", label: `欧洲 ${groupCounts.eu}` });
    if (groupCounts.other > 0) tabs.push({ id: "other", label: `其它 ${groupCounts.other}` });
    return tabs;
  }, [groupCounts]);

  const tabGlide = useGlideIndicator(tabsRef, ".r9-atlas-tab.active", [group, groupTabs.length, panelActive]);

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

  const activeIndex = Math.max(
    0,
    filtered.findIndex((region) => region.code === activeCode),
  );
  const active = filtered[activeIndex];
  const virtual = filtered.length > 96;
  const first = virtual
    ? Math.max(0, Math.floor(scrollTop / VIRTUAL_ROW_HEIGHT) * VIRTUAL_COLS - VIRTUAL_COLS)
    : 0;
  const last = virtual
    ? Math.min(
        filtered.length,
        Math.ceil((scrollTop + listHeight) / VIRTUAL_ROW_HEIGHT) * VIRTUAL_COLS + VIRTUAL_COLS,
      )
    : filtered.length;
  const visibleIndexes = Array.from(
    { length: Math.max(0, last - first) },
    (_, index) => first + index,
  );
  if (active && (activeIndex < first || activeIndex >= last)) {
    visibleIndexes.push(activeIndex);
    visibleIndexes.sort((a, b) => a - b);
  }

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
        setError(null);
      }, 200);
      return () => window.clearTimeout(timer);
    }
    const rafId = requestAnimationFrame(() => {
      searchRef.current?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(rafId);
  }, [panelActive]);

  useLayoutEffect(() => {
    const list = listRef.current;
    if (!list || !panelActive) return;
    list.scrollTop = 0;
    setScrollTop(0);
  }, [panelActive, query, group, sortBy]);

  useLayoutEffect(() => {
    if (!pendingFocus.current) return;
    const option = listRef.current?.querySelector<HTMLElement>(
      `[data-region="${pendingFocus.current}"]`,
    );
    if (option) {
      option.focus({ preventScroll: true });
      pendingFocus.current = null;
    }
  });

  useEffect(() => {
    const list = listRef.current;
    if (!list || !virtual) return;
    const observer = new ResizeObserver(([entry]) =>
      setListHeight(entry.contentRect.height),
    );
    observer.observe(list);
    return () => observer.disconnect();
  }, [virtual]);

  const close = useCallback(() => onClosed(), [onClosed]);

  const select = useCallback(
    async (code: string) => {
      if (requestInFlight.current || busy) return;
      if (code === selected || (code === "auto" && autoExit)) {
        close();
        return;
      }
      requestInFlight.current = true;
      if (code !== "auto") setActiveCode(code);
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

  const move = (index: number, focus: boolean) => {
    const next = filtered[Math.max(0, Math.min(filtered.length - 1, index))];
    if (!next) return;
    setActiveCode(next.code);
    onHoverRegion?.(next.code);
    if (listRef.current) {
      revealOption(listRef.current, next.code, filtered.indexOf(next), virtual);
      setScrollTop(listRef.current.scrollTop);
    }
    const option = listRef.current?.querySelector<HTMLElement>(
      `[data-region="${next.code}"]`,
    );
    if (focus) {
      if (option) option.focus({ preventScroll: true });
      else pendingFocus.current = next.code;
    }
  };

  const handleKeys = (event: KeyboardEvent<HTMLElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (
      event.target === searchRef.current &&
      clearSearchOnEscape(event, query, () => setQuery(""))
    ) {
      return;
    }
    if (
      ["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight"].includes(event.key) &&
      (event.target !== searchRef.current ||
        event.key === "ArrowDown" ||
        event.key === "ArrowUp")
    ) {
      event.preventDefault();
      move(
        activeIndex +
          ({ ArrowDown: VIRTUAL_COLS, ArrowUp: -VIRTUAL_COLS, ArrowLeft: -1, ArrowRight: 1 }[
            event.key
          ] ?? 0),
        event.target !== searchRef.current,
      );
    } else if (
      event.key === "Enter" &&
      event.target === searchRef.current &&
      active
    ) {
      event.preventDefault();
      void select(active.code);
    } else if (
      event.target !== searchRef.current &&
      (event.key === "Home" || event.key === "End")
    ) {
      event.preventDefault();
      move(event.key === "Home" ? 0 : filtered.length - 1, true);
    }
  };

  const chosen = regions.find((region) => region.code === selected);
  const headingNote =
    selected && !chosen
      ? `${countryName(selected)} 暂无可用线路`
      : selected && chosen?.pinnedNodeUnavailable
        ? `${countryName(selected)} 固定线路不可用`
        : directOnly
          ? "直连预设"
          : null;

  return (
    <section
      className="region-panel r9-atlas-panel"
      id="global-region-panel"
      aria-label="选择默认出口"
    >
      <header className="r9-atlas-head">
        <div className="r9-atlas-title-group">
          <h2>全部出口地区</h2>
          <button
            type="button"
            className={cx(
              "r9-atlas-auto-btn region-auto-option",
              autoExit && "active selected",
            )}
            aria-pressed={autoExit}
            disabled={busy || pending !== null || autoCount === 0}
            onClick={() => void select("auto")}
          >
            <Globe2 size={12.5} aria-hidden="true" />
            <span>
              {pending === "auto"
                ? "正在切换…"
                : `自动择优 · ${autoCount} 节点`}
            </span>
          </button>
          {headingNote && <span className="r9-atlas-note">{headingNote}</span>}
        </div>

        <div className="r9-atlas-tabs" ref={tabsRef} role="tablist" aria-label="大洲分组">
          <i
            className="r9-tab-glide"
            aria-hidden="true"
            style={{
              width: `${tabGlide.width}px`,
              transform: `translate3d(${tabGlide.left}px, 0, 0)`,
              opacity: tabGlide.visible ? 1 : 0,
            }}
          />
          {groupTabs.map((tab) => (
            <button
              key={tab.id}
              type="button"
              role="tab"
              aria-selected={group === tab.id}
              className={cx("r9-atlas-tab", group === tab.id && "active")}
              onClick={() => setGroup(tab.id)}
            >
              {tab.label}
            </button>
          ))}
        </div>

        <div className="r9-atlas-tools">
          <div className="r9-atlas-search">
            <Search size={12.5} aria-hidden="true" />
            <input
              ref={searchRef}
              type="search"
              placeholder="检索国家 / 代码…"
              aria-label="搜索代理地区"
              role="combobox"
              aria-autocomplete="list"
              aria-expanded={panelActive}
              aria-controls={listId}
              aria-activedescendant={
                active ? `${listId}-${active.code}` : undefined
              }
              value={query}
              onChange={(event) => {
                setQuery(event.target.value);
                setError(null);
              }}
              onKeyDown={handleKeys}
            />
            <SearchClearButton
              value={query}
              className="region-clear-search"
              label="清空地区搜索"
              onClear={() => {
                setQuery("");
                searchRef.current?.focus({ preventScroll: true });
              }}
            />
          </div>

          <button
            type="button"
            className={cx("r9-atlas-tool", sortBy === "latency" && "active")}
            title="切换按延迟或名称排序"
            onClick={() =>
              setSortBy((prev) => (prev === "latency" ? "name" : "latency"))
            }
          >
            <ArrowUpDown size={12} aria-hidden="true" />
            <span>{sortBy === "latency" ? "延迟排序" : "名称排序"}</span>
          </button>

          {onTestDelays && (
            <button
              type="button"
              className="r9-atlas-tool"
              disabled={busy || busyScan}
              title="批量测试可用节点延迟"
              onClick={() => void onTestDelays()}
            >
              <RefreshCw
                size={12}
                className={cx(busyScan && "spin")}
                aria-hidden="true"
              />
              <span>测速</span>
            </button>
          )}

          <button
            type="button"
            className="r9-atlas-back"
            aria-label="收起地区选择"
            onClick={close}
          >
            <span>返回</span>
            <X size={12} aria-hidden="true" />
          </button>
        </div>
      </header>

      <div
        className="region-chooser-list r9-atlas-scroller"
        id={listId}
        ref={listRef}
        role="listbox"
        aria-label="可用代理地区"
        aria-busy={pending !== null}
        onPointerLeave={() => onHoverRegion?.(null)}
        onKeyDown={handleKeys}
        onScroll={(event) => {
          if (virtual) setScrollTop(event.currentTarget.scrollTop);
        }}
      >
        {filtered.length ? (
          <div
            className={virtual ? "region-virtual-options" : "r9-atlas-grid"}
            style={
              virtual
                ? {
                    height:
                      Math.ceil(filtered.length / VIRTUAL_COLS) * VIRTUAL_ROW_HEIGHT,
                  }
                : undefined
            }
            role="presentation"
          >
            {visibleIndexes.map((index) => {
              const region = filtered[index];
              const isPinned = pinnedSet.has(region.code.toUpperCase());
              return (
                <RegionOption
                  key={region.code}
                  region={region}
                  id={`${listId}-${region.code}`}
                  active={active?.code === region.code}
                  selected={selected === region.code}
                  pinned={isPinned}
                  pending={pending === region.code}
                  disabled={busy || pending !== null}
                  onPreview={(c) => {
                    setActiveCode(c);
                    onHoverRegion?.(c);
                  }}
                  onSelect={select}
                  onTogglePin={onTogglePin}
                  top={
                    virtual
                      ? Math.floor(index / VIRTUAL_COLS) * VIRTUAL_ROW_HEIGHT
                      : undefined
                  }
                  col={virtual ? index % VIRTUAL_COLS : undefined}
                  position={index + 1}
                  total={filtered.length}
                />
              );
            })}
          </div>
        ) : (
          <div className="region-search-empty">
            <Search size={22} />
            <strong>没有匹配的地区</strong>
            <span>试试中文、英文名称或 US、JP 等地区代码</span>
          </div>
        )}
      </div>

      {(error || pending) && (
        <div
          className={cx("region-dialog-footnote", error && "error")}
          title={error || undefined}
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

const RegionOption = memo(function RegionOption({
  region,
  id,
  active,
  selected,
  pinned,
  pending,
  disabled,
  onPreview,
  onSelect,
  onTogglePin,
  top,
  col,
  position,
  total,
}: {
  region: RegionView;
  id: string;
  active: boolean;
  selected: boolean;
  pinned: boolean;
  pending: boolean;
  disabled: boolean;
  onPreview: (code: string) => void;
  onSelect: (code: string) => Promise<void>;
  onTogglePin: (code: string) => void;
  top?: number;
  col?: number;
  position: number;
  total: number;
}) {
  const tone = latencyTone(region.bestLatencyMs);
  const dotClass =
    tone === "good" ? "fast" : tone === "warn" ? "mid" : tone === "bad" ? "slow" : "muted";
  const statusHint = region.pinnedNodeUnavailable
    ? `${region.nodeCount} 节点 · 固定失效`
    : region.pinnedNodeName
      ? `${region.nodeCount} 节点 · 固定`
      : `${region.nodeCount} 节点`;

  return (
    <div
      className={cx(
        "r9-tile",
        selected && "active",
        top !== undefined && "r9-tile-virtual",
      )}
      style={
        top !== undefined && col !== undefined
          ? {
              top,
              left: `calc(${(col * 100) / VIRTUAL_COLS}% + 5px)`,
              width: `calc(${100 / VIRTUAL_COLS}% - 10px)`,
            }
          : undefined
      }
    >
      <button
        type="button"
        role="option"
        aria-posinset={position}
        aria-setsize={total}
        id={id}
        data-region={region.code}
        tabIndex={active ? 0 : -1}
        aria-selected={selected}
        aria-disabled={disabled}
        className={cx(
          "r9-tile-main region-list-option",
          active && "preview",
          selected && "selected",
        )}
        aria-label={`选择${countryName(region.code)}作为代理地区，${region.nodeCount} 个节点${selected ? "，当前已选" : ""}`}
        onPointerEnter={() => onPreview(region.code)}
        onFocus={() => onPreview(region.code)}
        onClick={() => void onSelect(region.code)}
      >
        <div className="r9-tile-top">
          <span className="r9-tile-code">{countryMark(region.code)}</span>
          <span
            className="r9-tile-ms"
            title="最近检测的延迟，不代表当前连接时延"
          >
            {pending ? (
              <Spinner size={11} />
            ) : (
              <>
                <i className={cx("lat-dot", dotClass)} aria-hidden="true" />
                <span>{latencyLabel(region.bestLatencyMs)}</span>
              </>
            )}
          </span>
        </div>
        <div className="r9-tile-bottom">
          <span className="r9-tile-name" title={countryName(region.code)}>
            {countryName(region.code)}
          </span>
          <span
            className={cx("r9-tile-city", region.pinnedNodeUnavailable && "warn")}
            title={region.pinnedNodeName || statusHint}
          >
            {statusHint}
          </span>
        </div>
      </button>

      <button
        type="button"
        className={cx("r9-tile-pin", pinned && "active")}
        aria-pressed={pinned}
        title={pinned ? "移出常用地区" : "加入常用地区"}
        aria-label={`${pinned ? "取消固定" : "固定"}${countryName(region.code)}`}
        onClick={(event) => {
          event.stopPropagation();
          onTogglePin(region.code);
        }}
      >
        <Star
          size={11}
          fill={pinned ? "currentColor" : "none"}
          aria-hidden="true"
        />
      </button>
    </div>
  );
});

function revealOption(
  list: HTMLElement,
  code: string,
  index: number,
  virtual: boolean,
) {
  const option = list.querySelector<HTMLElement>(`[data-region="${code}"]`);
  if (!virtual && !option) return;
  const top = virtual
    ? Math.floor(index / VIRTUAL_COLS) * VIRTUAL_ROW_HEIGHT
    : option!.getBoundingClientRect().top -
      list.getBoundingClientRect().top +
      list.scrollTop;
  const height = virtual
    ? VIRTUAL_ROW_HEIGHT
    : option!.getBoundingClientRect().height;
  if (top < list.scrollTop) list.scrollTop = top;
  else if (top + height > list.scrollTop + list.clientHeight) {
    list.scrollTop = top + height - list.clientHeight;
  }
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
