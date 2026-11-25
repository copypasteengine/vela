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
import { Check, ChevronRight, Globe2, Pin, Search, X } from "lucide-react";
import type { ActionErrorHandler, RegionView } from "../types";
import { countryMark, countryName, cx, latencyLabel, latencyTone } from "../utils";
import { REGION_COORDINATES } from "../data/regionCoordinates";
import { WORLD_LAND_PATH } from "../data/worldLand";
import { REGION_LAND_PATHS } from "../data/regionShapes";
import { SearchClearButton, Spinner, clearSearchOnEscape } from "./ui";

const englishNames = new Intl.DisplayNames(["en"], { type: "region" });
const ROW_HEIGHT = 52;

function RegionPanel({
  regions,
  selected,
  autoExit,
  autoCount,
  onSelectAuto,
  active: panelActive,
  busy,
  directOnly,
  onSelect,
  onClosed,
}: {
  regions: RegionView[];
  selected?: string | null;
  autoExit: boolean;
  autoCount: number;
  onSelectAuto: (onError?: ActionErrorHandler) => Promise<boolean>;
  active: boolean;
  busy: boolean;
  directOnly: boolean;
  onSelect: (code: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onClosed: () => void;
}) {
  const [query, setQuery] = useState("");
  const [sortBy, setSortBy] = useState<"latency" | "name">("latency");
  const [activeCode, setActiveCode] = useState(selected || regions[0]?.code);
  const [pending, setPending] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [listHeight, setListHeight] = useState(220);
  const requestInFlight = useRef(false);
  const mounted = useRef(true);
  const listRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const pendingFocus = useRef<string | null>(null);
  const listId = useId();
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
  const filtered = useMemo(() => {
    const needle = query.trim().toLocaleLowerCase();
    return ordered.filter((region) =>
      `${region.code} ${countryName(region.code)} ${englishNames.of(region.code) || ""}`
        .toLocaleLowerCase()
        .includes(needle),
    );
  }, [ordered, query]);
  const activeIndex = Math.max(
    0,
    filtered.findIndex((region) => region.code === activeCode),
  );
  const active = filtered[activeIndex];
  const chosen = regions.find((region) => region.code === selected);
  const preview = active ?? chosen;
  const virtual = filtered.length > 80;
  const first = virtual ? Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) * 2 - 8) : 0;
  const last = virtual
    ? Math.min(filtered.length, Math.ceil((scrollTop + listHeight) / ROW_HEIGHT) * 2 + 8)
    : filtered.length;
  const visibleIndexes = Array.from(
    { length: Math.max(0, last - first) },
    (_, index) => first + index,
  );
  // Keep the active descendant mounted for assistive technology during manual scrolling.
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
    // A rapid reopen can reuse the panel while its closing animation finishes.
    // Focus every open, and never let retained/hidden content steal focus.
    if (panelActive) searchRef.current?.focus({ preventScroll: true });
  }, [panelActive]);
  useLayoutEffect(() => {
    const list = listRef.current;
    if (!list || !panelActive) return;
    list.scrollTop = 0;
    setScrollTop(0);
  }, [panelActive, query, sortBy]);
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
    if (!list) return;
    const observer = new ResizeObserver(([entry]) =>
      setListHeight(entry.contentRect.height),
    );
    observer.observe(list);
    return () => observer.disconnect();
  }, []);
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
    if (["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight"].includes(event.key) && (event.target !== searchRef.current || event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      move(
        activeIndex + ({ ArrowDown: 2, ArrowUp: -2, ArrowLeft: -1, ArrowRight: 1 }[event.key] ?? 0),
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
  const headingNote =
    selected && !chosen
      ? `${countryName(selected)} 暂无可用线路，所选地区已保留`
      : selected && chosen?.pinnedNodeUnavailable
        ? `${countryName(selected)} 固定线路不可用，可改为其他地区或自动选择`
        : directOnly
          ? "直连模式下仅预设代理地区"
          : null;

  return (
    <section className="region-panel" id="global-region-panel" aria-label="选择默认出口">
      <header className="region-panel-heading"><div><h2>默认出口</h2>{headingNote && <span>{headingNote}</span>}</div>
        <div className="region-panel-controls">
          <div className="region-sort-toggle" role="group" aria-label="地区排序">
            <button type="button" className={cx(sortBy === "latency" && "active")} aria-pressed={sortBy === "latency"} onClick={() => setSortBy("latency")}>延迟</button>
            <button type="button" className={cx(sortBy === "name" && "active")} aria-pressed={sortBy === "name"} onClick={() => setSortBy("name")}>名称</button>
          </div>
          <button className="icon-button" type="button" aria-label="收起地区选择" onClick={close}><X size={17} /></button>
        </div>
      </header>
      <div className="region-panel-content">
      <MapPreview
        regions={ordered}
        preview={preview}
        selected={chosen}
        disabled={busy || pending !== null}
        onPreview={setActiveCode}
        onSelect={select}
      />
      <div className="region-panel-choices">
      <button type="button" className={cx("region-auto-option", autoExit && "selected")}
        aria-pressed={autoExit} disabled={busy || pending !== null || autoCount === 0}
        onClick={() => void select("auto")}>
        <Globe2 size={19} aria-hidden="true" />
        <span><strong>自动选择全部节点</strong><small>{autoCount} 个启用节点 · 按可用性与延迟自动选择，出口地区可变</small></span>
        {pending === "auto" ? <Spinner size={16} /> : autoExit ? <Check size={16} /> : <ChevronRight size={16} />}
      </button>
      <div className="region-search">
        <Search size={16} aria-hidden="true" />
        <input
          ref={searchRef}
          type="search"
          placeholder="搜索地区名称或代码"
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
        <span>{filtered.length} 个地区</span>
      </div>
      <div
        className="region-chooser-list"
        id={listId}
        ref={listRef}
        role="listbox"
        aria-label="可用代理地区"
        aria-busy={pending !== null}
        onKeyDown={handleKeys}
        onScroll={(event) => {
          if (virtual) setScrollTop(event.currentTarget.scrollTop);
        }}
      >
        {filtered.length ? (
          <div
            className={virtual ? "region-virtual-options" : "region-options-grid"}
            style={virtual ? { height: Math.ceil(filtered.length / 2) * ROW_HEIGHT - 2 } : undefined}
            role="presentation"
          >
            {visibleIndexes.map((index) => {
              const region = filtered[index];
              return (
                <RegionOption
                  key={region.code}
                  region={region}
                  id={`${listId}-${region.code}`}
                  active={active?.code === region.code}
                  selected={selected === region.code}
                  pending={pending === region.code}
                  disabled={busy || pending !== null}
                  onPreview={setActiveCode}
                  onSelect={select}
                  top={virtual ? Math.floor(index / 2) * ROW_HEIGHT : undefined}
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
      </div>
      </div>
    </section>
  );
}

const RegionOption = memo(function RegionOption({
  region,
  id,
  active,
  selected,
  pending,
  disabled,
  onPreview,
  onSelect,
  top,
  position,
  total,
}: {
  region: RegionView;
  id: string;
  active: boolean;
  selected: boolean;
  pending: boolean;
  disabled: boolean;
  onPreview: (code: string) => void;
  onSelect: (code: string) => Promise<void>;
  top?: number;
  position: number;
  total: number;
}) {
  return (
    <button
      type="button"
      role="option"
      style={top === undefined ? undefined : { top, left: position % 2 ? 0 : "calc(50% + 4px)" }}
      aria-posinset={position}
      aria-setsize={total}
      id={`${id}`}
      data-region={region.code}
      tabIndex={active ? 0 : -1}
      aria-selected={selected}
      aria-disabled={disabled}
      className={cx(
        "region-list-option",
        top !== undefined && "region-virtual-option",
        active && "preview",
        selected && "selected",
      )}
      aria-label={`选择${countryName(region.code)}作为代理地区，${region.nodeCount} 个节点${selected ? "，当前已选" : ""}`}
      onPointerEnter={() => onPreview(region.code)}
      onFocus={() => onPreview(region.code)}
      onClick={() => void onSelect(region.code)}
    >
      <span className="region-list-code">{countryMark(region.code)}</span>
      <span className="region-list-name">
        <strong title={countryName(region.code)}>
          {countryName(region.code)}
        </strong>
        <small
          className={cx(region.pinnedNodeUnavailable && "region-pin-unavailable")}
          title={region.pinnedNodeName || undefined}
        >
          {region.nodeCount} 个节点 ·{" "}
          {region.pinnedNodeUnavailable ? (
            <>
              <Pin size={10} aria-hidden="true" />
              固定不可用
            </>
          ) : region.pinnedNodeName ? (
            <>
              <Pin size={10} aria-hidden="true" />
              固定线路
            </>
          ) : (
            "自动选择"
          )}
        </small>
      </span>
      <span
        className={cx("region-list-latency", latencyTone(region.bestLatencyMs))}
        title="最近检测的延迟，不代表当前连接时延"
      >
        {latencyLabel(region.bestLatencyMs)}
      </span>
      <span className="region-list-indicator">
        {pending ? (
          <Spinner size={16} />
        ) : selected ? (
          <Check size={16} />
        ) : (
          <ChevronRight size={16} />
        )}
      </span>
    </button>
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
  // Scroll only this list. scrollIntoView also scrolls overflow:hidden ancestors,
  // which displaces the map and header while the toolbar is still unfolding.
  const top = virtual
    ? Math.floor(index / 2) * ROW_HEIGHT
    : option!.getBoundingClientRect().top - list.getBoundingClientRect().top + list.scrollTop;
  const height = virtual ? ROW_HEIGHT : option!.getBoundingClientRect().height;
  if (top < list.scrollTop) list.scrollTop = top;
  else if (top + height > list.scrollTop + list.clientHeight)
    list.scrollTop = top + height - list.clientHeight;
}

function pointFor(code?: string) {
  const coordinates = code ? REGION_COORDINATES[code.toUpperCase()] : undefined;
  if (!coordinates || coordinates[0] < -60 || coordinates[0] > 85) return null;
  return {
    x: ((coordinates[1] + 180) / 360) * 960,
    y: ((85 - coordinates[0]) / 360) * 960,
  };
}

const MapPreview = memo(function MapPreview({
  regions,
  preview,
  selected,
  disabled,
  onPreview,
  onSelect,
}: {
  regions: RegionView[];
  preview?: RegionView;
  selected?: RegionView;
  disabled: boolean;
  onPreview: (code: string) => void;
  onSelect: (code: string) => Promise<void>;
}) {
  const point = pointFor(preview?.code);
  const current = pointFor(selected?.code);
  return (
    <div className="region-map-preview">
      <div className="region-preview-copy">
        <span>
          {preview?.code === selected?.code ? "当前所选地区" : "预览地区"}
        </span>
        <strong title={preview ? countryName(preview.code) : undefined}>
          {preview ? countryName(preview.code) : "选择地区"}
        </strong>
        <small>
          {preview
            ? `${preview.nodeCount} 个可用节点${preview.pinnedNodeUnavailable ? " · 固定不可用" : ""}`
            : "暂无可用地区"}
        </small>
      </div>
      <div
        className="region-map"
        role="img"
        aria-label={
          point && preview
            ? `${countryName(preview.code)}的地理参考位置`
            : "世界地图，暂无地区参考坐标"
        }
        title="定位点表示地区参考位置，点击节点可切换出口"
      >
        <svg viewBox="0 0 960 400" aria-hidden="true">
          <path className="region-map-land" d={WORLD_LAND_PATH} />
          {preview && REGION_LAND_PATHS[preview.code] && (
            <path
              className="region-map-selected-land"
              d={REGION_LAND_PATHS[preview.code]}
            />
          )}
          {regions.map((region) => {
            const coords = pointFor(region.code);
            if (!coords) return null;
            return (
              <circle
                key={region.code}
                cx={coords.x}
                cy={coords.y}
                r={region.code === preview?.code ? 5.5 : 4.2}
                className={cx(
                  "region-map-node",
                  latencyTone(region.bestLatencyMs),
                  region.code === preview?.code && "active",
                  region.code === selected?.code && "selected",
                )}
                onPointerEnter={() => onPreview(region.code)}
                onClick={() => {
                  if (!disabled) void onSelect(region.code);
                }}
              >
                <title>{`${countryName(region.code)} · ${latencyLabel(region.bestLatencyMs)}`}</title>
              </circle>
            );
          })}
          {current && preview?.code !== selected?.code && (
            <circle
              className="region-map-current"
              cx={current.x}
              cy={current.y}
              r="7"
            />
          )}
          {point && (
            <g
              className="region-map-marker"
              style={{ transform: `translate(${point.x}px, ${point.y}px)` }}
            >
              <circle className="region-map-halo" r="28" />
              <circle className="region-map-ring" r="16" />
              <circle className="region-map-dot" r="6" />
            </g>
          )}
        </svg>
      </div>
    </div>
  );
});

export default memo(RegionPanel, (a, b) => a.autoExit === b.autoExit && a.autoCount === b.autoCount && a.onSelectAuto === b.onSelectAuto && a.active === b.active && a.selected === b.selected && a.busy === b.busy && a.directOnly === b.directOnly && a.onSelect === b.onSelect && a.onClosed === b.onClosed && JSON.stringify(a.regions) === JSON.stringify(b.regions));
