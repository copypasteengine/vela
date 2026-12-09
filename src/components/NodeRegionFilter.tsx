import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "motion/react";
import { Check, ChevronDown, Globe2, X } from "lucide-react";
import { velaPopoverVariants } from "../motion";
import type { RegionView } from "../types";
import { countryMark, countryName, cx, latencyTone } from "../utils";
import { SearchInput } from "./ui";

const englishNames = new Intl.DisplayNames(["en"], { type: "region" });

export default function NodeRegionFilter({
  regions,
  totalNodes,
  unscannedCount,
  selectedRegion,
  defaultExitMode,
  value,
  onChange,
  onHoverRegion,
}: {
  regions: RegionView[];
  totalNodes: number;
  unscannedCount: number;
  selectedRegion?: string | null;
  defaultExitMode?: "region" | "auto";
  value: string;
  onChange: (code: string) => void;
  onHoverRegion?: (code: string | null) => void;
}) {
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const [active, setActive] = useState(0);
  const [rect, setRect] = useState<DOMRect | null>(null);
  const [maxHeight, setMaxHeight] = useState(380);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const id = useId();

  const hasAnyOptions = regions.length > 0 || unscannedCount > 0;
  const activeRegion = useMemo(
    () => regions.find((r) => r.code.toUpperCase() === value.toUpperCase()) ?? null,
    [regions, value],
  );

  const filteredRegions = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return regions;
    return regions.filter((r) => {
      const en = englishNames.of(r.code) ?? "";
      return `${r.code} ${countryName(r.code)} ${en}`.toLowerCase().includes(q);
    });
  }, [regions, search]);

  const navigableCodes = useMemo(() => {
    const codes: string[] = [];
    if (!search.trim()) {
      codes.push("all");
      if (unscannedCount > 0) codes.push("unscanned");
    }
    for (const r of filteredRegions) codes.push(r.code);
    return codes;
  }, [filteredRegions, search, unscannedCount]);

  const close = useCallback(
    (restore = false) => {
      onHoverRegion?.(null);
      setOpen(false);
      if (restore) triggerRef.current?.focus({ preventScroll: true });
    },
    [onHoverRegion],
  );

  const show = () => {
    if (!triggerRef.current) return;
    const bounds = triggerRef.current.getBoundingClientRect();
    const dockTop =
      document.querySelector(".command-dock")?.getBoundingClientRect().top ??
      window.innerHeight - 86;
    setRect(bounds);
    setMaxHeight(Math.max(220, Math.min(390, dockTop - bounds.bottom - 14)));
    setSearch("");
    setActive(Math.max(0, navigableCodes.indexOf(value)));
    setOpen(true);
  };

  const choose = (code: string) => {
    onChange(code);
    close(true);
  };

  useEffect(() => {
    if (!open) return;
    const raf = window.requestAnimationFrame(() => {
      if (regions.length > 6) {
        inputRef.current?.focus({ preventScroll: true });
      } else {
        menuRef.current?.focus({ preventScroll: true });
      }
    });
    return () => window.cancelAnimationFrame(raf);
  }, [open, regions.length]);

  const activeIndex = Math.min(active, Math.max(0, navigableCodes.length - 1));

  useEffect(() => {
    if (!open || !menuRef.current) return;
    const code = navigableCodes[activeIndex];
    if (!code) return;
    menuRef.current
      .querySelector<HTMLElement>(`[data-region-opt="${code}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [open, activeIndex, navigableCodes]);

  useEffect(() => {
    if (!open) return;
    const outside = (event: Event) => {
      const target = event.target as Node;
      if (
        !menuRef.current?.contains(target) &&
        !triggerRef.current?.contains(target)
      ) {
        close(false);
      }
    };
    const onScroll = (event: Event) => {
      if (!menuRef.current?.contains(event.target as Node)) close(false);
    };
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape" || event.isComposing || event.keyCode === 229) return;
      if (event.defaultPrevented) return;
      if (
        search.length > 0 &&
        inputRef.current &&
        document.activeElement === inputRef.current
      ) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      close(true);
    };
    const dismiss = () => close(false);
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", dismiss);
    window.addEventListener("blur", dismiss);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", dismiss);
      window.removeEventListener("blur", dismiss);
    };
  }, [close, open, search]);

  if (!hasAnyOptions) return null;

  const showSearch = regions.length > 6;
  const menuWidth = regions.length <= 4 ? 276 : 418;

  const triggerText =
    value === "all"
      ? "全部地区"
      : value === "unscanned"
        ? "等待识别"
        : countryName(value);

  return (
    <div className="hz-region-filter-wrap">
      <button
        ref={triggerRef}
        type="button"
        className={cx(
          "hz-region-trigger",
          value !== "all" && "filtered",
          open && "open",
        )}
        aria-label={`筛选节点地区：${triggerText}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? `${id}-popup` : undefined}
        onClick={() => (open ? close(false) : show())}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            if (!open) show();
            else menuRef.current?.focus({ preventScroll: true });
          }
        }}
      >
        {value === "all" ? (
          <Globe2 size={13.5} className="hz-region-trigger-icon" aria-hidden="true" />
        ) : value === "unscanned" ? (
          <span className="hz-region-trigger-code">··</span>
        ) : (
          <span className="hz-region-trigger-code">{countryMark(value)}</span>
        )}
        <span className="hz-region-trigger-name">{triggerText}</span>
        {value === "all" ? (
          <em className="hz-region-trigger-meta">
            {regions.length > 0 ? `${regions.length} 地区` : `${totalNodes}`}
          </em>
        ) : activeRegion?.bestLatencyMs != null ? (
          <em
            className={cx(
              "hz-region-trigger-meta",
              latencyTone(activeRegion.bestLatencyMs),
            )}
          >
            {activeRegion.bestLatencyMs}ms
          </em>
        ) : value === "unscanned" ? (
          <em className="hz-region-trigger-meta">{unscannedCount}</em>
        ) : null}
        <ChevronDown
          size={13}
          className={cx("hz-region-trigger-chevron", open && "open")}
          aria-hidden="true"
        />
      </button>

      {value !== "all" && (
        <button
          type="button"
          className="hz-region-clear-btn"
          aria-label="恢复全部地区"
          title="恢复查看全部地区"
          onClick={() => onChange("all")}
        >
          <X size={12} aria-hidden="true" />
        </button>
      )}

      {createPortal(
        <AnimatePresence>
          {open && rect && (
            <motion.div
              key="region-popover"
              ref={menuRef}
              id={`${id}-popup`}
              tabIndex={-1}
              className="hz-region-popover aura-popover"
              role="dialog"
              aria-label="选择节点地区"
              custom={false}
              variants={velaPopoverVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              style={{
                width: Math.min(menuWidth, window.innerWidth - 32),
                left: Math.max(
                  16,
                  Math.min(
                    rect.left,
                    window.innerWidth -
                      Math.min(menuWidth, window.innerWidth - 32) -
                      16,
                  ),
                ),
                top: rect.bottom + 8,
                maxHeight,
                transformOrigin: "top left",
              }}
              onKeyDown={(event) => {
                if (event.nativeEvent.isComposing || event.keyCode === 229) return;
                if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                  if (!navigableCodes.length) return;
                  event.preventDefault();
                  const step = event.key === "ArrowDown" ? 1 : -1;
                  setActive(
                    (curr) =>
                      (curr + step + navigableCodes.length) %
                      navigableCodes.length,
                  );
                } else if (event.key === "Enter" && navigableCodes[activeIndex]) {
                  event.preventDefault();
                  choose(navigableCodes[activeIndex]);
                }
              }}
            >
            {showSearch && (
              <div className="hz-region-popover-search">
                <SearchInput
                  size="sm"
                  inputRef={inputRef}
                  value={search}
                  onChange={(val) => {
                    setSearch(val);
                    setActive(0);
                  }}
                  placeholder="搜索国家、地区或代码…"
                  ariaLabel="搜索地区筛选"
                />
              </div>
            )}

            {!search.trim() && (
              <div className="hz-region-popover-quick">
                <button
                  type="button"
                  data-region-opt="all"
                  className={cx(
                    "hz-region-quick-item",
                    value === "all" && "selected",
                    navigableCodes[activeIndex] === "all" && "focused",
                  )}
                  onMouseEnter={() => onHoverRegion?.(null)}
                  onClick={() => choose("all")}
                >
                  <Globe2 size={13} aria-hidden="true" />
                  <span>全部地区</span>
                  <em>{totalNodes}</em>
                  {value === "all" && <Check size={13} className="hz-region-check" />}
                </button>
                {unscannedCount > 0 && (
                  <button
                    type="button"
                    data-region-opt="unscanned"
                    className={cx(
                      "hz-region-quick-item",
                      value === "unscanned" && "selected",
                      navigableCodes[activeIndex] === "unscanned" && "focused",
                    )}
                    onMouseEnter={() => onHoverRegion?.(null)}
                    onClick={() => choose("unscanned")}
                  >
                    <span className="hz-region-code-tag">··</span>
                    <span>等待识别</span>
                    <em>{unscannedCount}</em>
                    {value === "unscanned" && <Check size={13} className="hz-region-check" />}
                  </button>
                )}
              </div>
            )}

            {filteredRegions.length > 0 ? (
              <div
                className={cx(
                  "hz-region-popover-grid",
                  regions.length <= 4 && "single-col",
                )}
                role="listbox"
                aria-label="地区列表"
              >
                {filteredRegions.map((item) => {
                  const isSelected = value.toUpperCase() === item.code.toUpperCase();
                  const isDefaultExit =
                    defaultExitMode === "region" &&
                    selectedRegion?.toUpperCase() === item.code.toUpperCase();
                  const isFocused = navigableCodes[activeIndex] === item.code;
                  return (
                    <button
                      key={item.code}
                      type="button"
                      role="option"
                      data-region-opt={item.code}
                      aria-selected={isSelected}
                      className={cx(
                        "hz-region-opt",
                        isSelected && "selected",
                        isFocused && "focused",
                      )}
                      onMouseEnter={() => onHoverRegion?.(item.code)}
                      onMouseLeave={() => onHoverRegion?.(null)}
                      onClick={() => choose(item.code)}
                    >
                      <span className="hz-region-code-tag">{countryMark(item.code)}</span>
                      <span className="hz-region-opt-name">
                        {countryName(item.code)}
                        {isDefaultExit && (
                          <i
                            className="hz-region-exit-dot"
                            title="当前默认出口地区"
                            aria-hidden="true"
                          />
                        )}
                      </span>
                      <span className="hz-region-opt-meta">
                        {item.bestLatencyMs != null ? (
                          <em className={cx("hz-region-opt-ms", latencyTone(item.bestLatencyMs))}>
                            {item.bestLatencyMs}ms
                          </em>
                        ) : null}
                        <small>{item.nodeCount}</small>
                      </span>
                    </button>
                  );
                })}
              </div>
            ) : (
              <div className="hz-region-popover-empty">
                未找到匹配「{search.trim()}」的地区
              </div>
            )}
          </motion.div>
          )}
        </AnimatePresence>,
        document.body,
      )}
    </div>
  );
}
