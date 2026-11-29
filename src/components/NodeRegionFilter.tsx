import { useEffect, useId, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown, Search } from "lucide-react";
import type { NodeView } from "../types";
import { countryName, cx } from "../utils";
import { SearchClearButton, clearSearchOnEscape } from "./ui";

const englishNames = new Intl.DisplayNames(["en"], { type: "region" });
const labelFor = (code: string) => code === "all" ? "全部地区" : code === "unscanned" ? "未识别" : countryName(code);

export default function NodeRegionFilter({ nodes, value, onChange }: {
  nodes: NodeView[];
  value: string;
  onChange: (code: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const [active, setActive] = useState(0);
  const [rect, setRect] = useState<DOMRect | null>(null);
  const [maxHeight, setMaxHeight] = useState(360);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const id = useId();
  const options = useMemo(() => {
    const counts = new Map<string, number>();
    for (const node of nodes) {
      const code = node.geo?.countryCode || "unscanned";
      counts.set(code, (counts.get(code) || 0) + 1);
    }
    return [ { code: "all", count: nodes.length }, ...[...counts].sort(([a], [b]) =>
      a === "unscanned" ? 1 : b === "unscanned" ? -1 : labelFor(a).localeCompare(labelFor(b), "zh-CN"),
    ).map(([code, count]) => ({ code, count })) ];
  }, [nodes]);
  const visible = useMemo(() => {
    const query = search.trim().toLowerCase();
    return options.filter(({ code }) => code === "all" ||
      [labelFor(code), code, code === "unscanned" ? "unknown" : englishNames.of(code)]
        .some(text => text?.toLowerCase().includes(query)));
  }, [options, search]);
  const show = () => {
    if (!trigger.current) return;
    const bounds = trigger.current.getBoundingClientRect();
    const dockTop = document.querySelector(".command-dock")?.getBoundingClientRect().top ?? window.innerHeight - 94;
    setRect(bounds);
    setMaxHeight(Math.min(360, dockTop - bounds.bottom - 16));
    setSearch("");
    setActive(Math.max(0, options.findIndex(option => option.code === value)));
    setOpen(true);
  };
  const close = (restore = false) => {
    setOpen(false);
    if (restore) trigger.current?.focus();
  };
  const choose = (code: string) => { onChange(code); close(true); };
  const activeIndex = Math.min(active, visible.length - 1);
  useEffect(() => {
    if (!open) return;
    input.current?.focus();
    const outside = (event: Event) => {
      if (!menu.current?.contains(event.target as Node) && !trigger.current?.contains(event.target as Node)) setOpen(false);
    };
    const scroll = (event: Event) => {
      if (!menu.current?.contains(event.target as Node)) setOpen(false);
    };
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape" || event.isComposing || event.keyCode === 229) return;
      if (!menu.current?.contains(event.target as Node)) {
        event.preventDefault();
        close(true);
      }
    };
    const dismiss = () => setOpen(false);
    document.addEventListener("pointerdown", outside);
    document.addEventListener("focusin", outside);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("scroll", scroll, true);
    window.addEventListener("resize", dismiss);
    window.addEventListener("blur", dismiss);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("focusin", outside);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("scroll", scroll, true);
      window.removeEventListener("resize", dismiss);
      window.removeEventListener("blur", dismiss);
    };
  }, [open]);
  useEffect(() => {
    if (open) menu.current?.querySelector(`[data-index="${activeIndex}"]`)?.scrollIntoView({ block: "nearest" });
  }, [activeIndex, open, search]);

  return <>
    <button ref={trigger} type="button" className={cx("node-region-trigger", open && "open")}
      title={labelFor(value)} aria-label={`筛选节点地区：${labelFor(value)}`} aria-haspopup="dialog" aria-expanded={open}
      aria-controls={open ? `${id}-popup` : undefined}
      onClick={() => open ? close() : show()}
      onKeyDown={event => {
        if (event.key === "ArrowDown" || event.key === "ArrowUp") { event.preventDefault(); show(); }
      }}>
      <span>{labelFor(value)}</span><ChevronDown size={14} aria-hidden="true" />
    </button>
    {open && rect && createPortal(<div ref={menu} id={`${id}-popup`} className="node-region-menu" role="dialog" aria-label="选择节点地区"
      style={{ left: Math.max(16, Math.min(rect.left, window.innerWidth - 304)), top: rect.bottom + 8,
        maxHeight }}
      onKeyDown={event => {
        if (event.nativeEvent.isComposing || event.keyCode === 229) return;
        if (event.key === "Escape") {
          if (clearSearchOnEscape(event, search, () => { setSearch(""); setActive(0); })) return;
          event.preventDefault(); event.stopPropagation(); close(true);
        }
        if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
          // Home/End retain normal text editing while a search is being entered.
          if (search && (event.key === "Home" || event.key === "End")) return;
          event.preventDefault();
          setActive(event.key === "Home" ? 0 : event.key === "End" ? visible.length - 1 :
            (activeIndex + (event.key === "ArrowDown" ? 1 : -1) + visible.length) % visible.length);
        }
        if (event.key === "Enter") { event.preventDefault(); if (visible[activeIndex]) choose(visible[activeIndex].code); }
      }}>
      <div className="node-region-search"><Search size={15} aria-hidden="true" /><input ref={input}
        type="search"
        role="combobox" aria-label="搜索地区" aria-autocomplete="list" aria-expanded="true"
        aria-controls={`${id}-list`} aria-activedescendant={`${id}-${activeIndex}`}
        placeholder="搜索地区名称或代码" value={search} onChange={event => { setSearch(event.target.value); setActive(0); }} />
        <SearchClearButton
          value={search}
          label="清空地区搜索"
          onClear={() => {
            setSearch("");
            setActive(0);
            input.current?.focus();
          }}
        />
      </div>
      <div id={`${id}-list`} className="node-region-options" role="listbox" aria-label="节点地区">
        {visible.map(({ code, count }, index) => <button key={code} id={`${id}-${index}`} type="button" role="option"
          title={labelFor(code)} tabIndex={-1} aria-selected={code === value} data-index={index}
          className={cx("node-region-option", code === "all" && "all", index === activeIndex && "active", code === value && "selected")}
          onPointerMove={() => setActive(index)} onClick={() => choose(code)}>
          <span>{labelFor(code)}</span><small>{count}</small><span className="node-region-check">{code === value && <Check size={14} aria-hidden="true" />}</span>
        </button>)}
        {visible.length === 1 && search && <p className="node-region-no-match" role="status">没有匹配的地区</p>}
      </div>
    </div>, document.body)}
  </>;
}
