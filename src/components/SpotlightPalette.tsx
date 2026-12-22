import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "motion/react";
import { VELA_EASE_OUT, velaPaletteVariants } from "../motion";
import {
  Activity,
  Compass,
  Gauge,
  GitBranch,
  Globe2,
  Layers,
  Power,
  Search,
  SlidersHorizontal,
  SunMoon,
  Terminal,
  Zap,
} from "lucide-react";
import { api } from "../api";
import type {
  NetworkInterfaceView,
  RuleTestResult,
  Snapshot,
  ThemePreference,
} from "../types";
import { countryName, cx, isDirectNode, matchTypeLabels, targetLabel } from "../utils";
import type { Page } from "./CommandBar";
import { SearchClearButton } from "./ui";

interface PaletteItem {
  id: string;
  group: string;
  label: string;
  hint?: string;
  shortcut?: string;
  icon: "page" | "region" | "action";
  run: () => void;
}

const DOMAIN_OR_IP_RE =
  /^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,}$|^(\d{1,3}\.){3}\d{1,3}$/i;

export default function SpotlightPalette({
  open,
  onClose,
  snapshot,
  onNavigate,
  onSelectRegion,
  onSelectAuto,
  onConnect,
  onDisconnect,
  onTestDelays,
  onCopyTerminal,
  onCycleTheme,
  onSetDefaultOutboundInterface,
}: {
  open: boolean;
  onClose: () => void;
  snapshot: Snapshot;
  onNavigate: (page: Page) => void;
  onSelectRegion: (code: string) => void;
  onSelectAuto: () => void;
  onConnect: () => void;
  onDisconnect: () => void;
  onTestDelays: () => void;
  onCopyTerminal: () => void;
  onCycleTheme: (next: ThemePreference) => void;
  onSetDefaultOutboundInterface?: (interfaceName: string | null) => void;
}) {
  const [query, setQuery] = useState("");
  const [focusIdx, setFocusIdx] = useState(0);
  const [traceResult, setTraceResult] = useState<RuleTestResult | null>(null);
  const [interfaces, setInterfaces] = useState<NetworkInterfaceView[]>([]);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const skipFocusRestoreRef = useRef(false);
  const wasOpenRef = useRef(false);
  const mod = snapshot.platform.startsWith("macos") ? "⌘" : "Ctrl+";

  useEffect(() => {
    if (!open) {
      if (wasOpenRef.current) {
        wasOpenRef.current = false;
        if (!skipFocusRestoreRef.current && previousFocusRef.current?.isConnected) {
          previousFocusRef.current.focus({ preventScroll: true });
        }
        skipFocusRestoreRef.current = false;
        previousFocusRef.current = null;
      }
      setQuery("");
      setFocusIdx(0);
      setTraceResult(null);
      return;
    }
    wasOpenRef.current = true;
    skipFocusRestoreRef.current = false;
    previousFocusRef.current =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    const raf = window.requestAnimationFrame(() => {
      inputRef.current?.focus({ preventScroll: true });
    });
    let active = true;
    void api
      .listNetworkInterfaces(false)
      .then((list) => {
        if (active) setInterfaces(list);
      })
      .catch(() => {});
    return () => {
      active = false;
      window.cancelAnimationFrame(raf);
    };
  }, [open]);

  // Live domain / IP rule match diagnosis directly inside Spotlight ⌘K!
  useEffect(() => {
    const trimmed = query.trim();
    if (!open || !DOMAIN_OR_IP_RE.test(trimmed)) {
      setTraceResult(null);
      return;
    }
    let active = true;
    const timer = window.setTimeout(() => {
      void api
        .testRuleMatch({ query: trimmed })
        .then((res) => {
          if (active) setTraceResult(res);
        })
        .catch(() => {
          if (active) setTraceResult(null);
        });
    }, 180);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [open, query]);

  const allItems = useMemo<PaletteItem[]>(() => {
    const connected = snapshot.connection.connected;
    const themeOrder: ThemePreference[] = ["system", "light", "dark"];
    const curTheme: ThemePreference = snapshot.theme ?? "system";
    const nextTheme =
      themeOrder[(themeOrder.indexOf(curTheme) + 1) % themeOrder.length];
    const themeNames: Record<ThemePreference, string> = {
      system: "跟随系统",
      light: "浅色",
      dark: "深色",
    };

    const navItems: PaletteItem[] = [
      { id: "nav-overview", group: "页面导航", label: "概览 · 全球航线地图", shortcut: `${mod}1`, icon: "page", run: () => onNavigate("overview") },
      { id: "nav-connections", group: "页面导航", label: "连接 · 实时连接监控", shortcut: `${mod}2`, icon: "page", run: () => onNavigate("connections") },
      { id: "nav-nodes", group: "页面导航", label: "节点 · 测速、固定与链式代理", shortcut: `${mod}3`, icon: "page", run: () => onNavigate("nodes") },
      { id: "nav-rules", group: "页面导航", label: "规则 · 智能分流与测试", shortcut: `${mod}4`, icon: "page", run: () => onNavigate("rules") },
      { id: "nav-subscriptions", group: "页面导航", label: "订阅 · 节点源与手动配置", shortcut: `${mod}5`, icon: "page", run: () => onNavigate("subscriptions") },
      { id: "nav-settings", group: "页面导航", label: "设置 · 系统与内核维护", shortcut: `${mod}6`, icon: "page", run: () => onNavigate("settings") },
    ];

    const regionItems: PaletteItem[] = [
      {
        id: "reg-auto",
        group: "切换出口地区",
        label: "自动择优（全部可用节点）",
        hint: `${snapshot.nodes.filter((n) => n.available && !isDirectNode(n)).length} 节点`,
        icon: "region",
        run: onSelectAuto,
      },
      ...snapshot.regions
        .slice()
        .sort(
          (a, b) =>
            (a.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) -
            (b.bestLatencyMs ?? Number.MAX_SAFE_INTEGER),
        )
        .slice(0, 12)
        .map((r) => ({
          id: `reg-${r.code}`,
          group: "切换出口地区",
          label: `${countryName(r.code)} (${r.code})`,
          hint: r.fastestNodeName || `${r.nodeCount} 节点`,
          shortcut: r.bestLatencyMs != null ? `${r.bestLatencyMs} ms` : undefined,
          icon: "region" as const,
          run: () => onSelectRegion(r.code),
        })),
    ];

    const actionItems: PaletteItem[] = [
      {
        id: "act-power",
        group: "快捷操作",
        label: connected ? "断开代理连接" : "一键连接代理",
        hint: connected ? "恢复系统网络设置" : "按当前策略接管流量",
        icon: "action",
        run: connected ? onDisconnect : onConnect,
      },
      {
        id: "act-probe",
        group: "快捷操作",
        label: "快速测试全部可用节点延迟",
        hint: "并发刷新各地区最佳时延",
        icon: "action",
        run: onTestDelays,
      },
      {
        id: "act-terminal",
        group: "快捷操作",
        label: "复制终端代理命令",
        hint: "HTTP/HTTPS/ALL_PROXY 环境变量",
        icon: "action",
        run: onCopyTerminal,
      },
      {
        id: "act-theme",
        group: "快捷操作",
        label: `切换主题外观 → ${themeNames[nextTheme]}`,
        hint: `当前：${themeNames[curTheme]}`,
        icon: "action",
        run: () => onCycleTheme(nextTheme),
      },
    ];

    const tunActive = connected && snapshot.connectionMode === "tun";
    const physicalNics = interfaces.filter(
      (nic) => nic.usable && nic.isPhysical && !nic.isVirtual,
    );
    const nicItems: PaletteItem[] = onSetDefaultOutboundInterface
      ? [
          {
            id: "nic-auto",
            group: "出站网卡",
            label: "跟随系统默认路由",
            hint: tunActive
              ? "请先断开 TUN"
              : !snapshot.defaultOutboundInterface
                ? "当前"
                : snapshot.osOutboundInterface
                  ? `系统：${snapshot.osOutboundInterface}`
                  : "自动选择",
            icon: "action",
            run: () => {
              if (!tunActive) onSetDefaultOutboundInterface(null);
            },
          },
          ...physicalNics.map((nic) => {
            const isCurrent = snapshot.defaultOutboundInterface === nic.name;
            const detail = [nic.displayName, nic.ipv4[0]].filter(Boolean).join(" · ");
            return {
              id: `nic-${nic.name}`,
              group: "出站网卡",
              label: `出站网卡 · ${nic.name}`,
              hint: tunActive
                ? "请先断开 TUN"
                : isCurrent
                  ? `当前${detail ? ` · ${detail}` : ""}`
                  : detail || undefined,
              icon: "action" as const,
              run: () => {
                if (!tunActive) onSetDefaultOutboundInterface(nic.name);
              },
            };
          }),
        ]
      : [];

    return [...actionItems, ...nicItems, ...regionItems, ...navItems];
  }, [
    interfaces,
    mod,
    onConnect,
    onCopyTerminal,
    onCycleTheme,
    onDisconnect,
    onNavigate,
    onSelectAuto,
    onSelectRegion,
    onSetDefaultOutboundInterface,
    onTestDelays,
    snapshot,
  ]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return allItems;
    return allItems.filter((item) =>
      `${item.label} ${item.hint || ""} ${item.group}`.toLowerCase().includes(q),
    );
  }, [allItems, query]);

  useEffect(() => {
    setFocusIdx(0);
  }, [query]);

  useEffect(() => {
    if (!open || !listRef.current) return;
    const el = listRef.current.querySelector<HTMLElement>(
      `[data-palette-idx="${focusIdx}"]`,
    );
    el?.scrollIntoView({ block: "nearest" });
  }, [open, focusIdx]);

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        onClose();
      } else if (event.key === "ArrowDown") {
        event.preventDefault();
        setFocusIdx((i) => (filtered.length ? (i + 1) % filtered.length : 0));
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        setFocusIdx((i) =>
          filtered.length ? (i - 1 + filtered.length) % filtered.length : 0,
        );
      } else if (event.key === "Enter" && filtered[focusIdx]) {
        event.preventDefault();
        if (filtered[focusIdx].icon === "page") {
          skipFocusRestoreRef.current = true;
        }
        filtered[focusIdx].run();
        onClose();
      } else if (event.key === "Enter" && !filtered.length && traceResult) {
        event.preventDefault();
        skipFocusRestoreRef.current = true;
        onNavigate("rules");
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [filtered, focusIdx, onClose, onNavigate, open, traceResult]);

  const renderIcon = (item: PaletteItem) => {
    if (item.id === "nav-overview") return <Compass size={14} />;
    if (item.id === "nav-connections") return <Activity size={14} />;
    if (item.id === "nav-nodes") return <Globe2 size={14} />;
    if (item.id === "nav-rules") return <GitBranch size={14} />;
    if (item.id === "nav-subscriptions") return <Layers size={14} />;
    if (item.id === "nav-settings") return <SlidersHorizontal size={14} />;
    if (item.id === "act-power") return <Power size={14} />;
    if (item.id === "act-probe") return <Gauge size={14} />;
    if (item.id === "act-terminal") return <Terminal size={14} />;
    if (item.id === "act-theme") return <SunMoon size={14} />;
    if (item.icon === "region") return <Zap size={13.5} />;
    return <Search size={14} />;
  };

  const groups = useMemo(() => {
    const map = new Map<string, Array<{ item: PaletteItem; flatIdx: number }>>();
    filtered.forEach((item, flatIdx) => {
      const arr = map.get(item.group) || [];
      arr.push({ item, flatIdx });
      map.set(item.group, arr);
    });
    return [...map.entries()];
  }, [filtered]);

  return createPortal(
    <AnimatePresence>
      {open && (
        <motion.div
          key="spotlight-backdrop"
          className="cmd-backdrop"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.11, ease: VELA_EASE_OUT }}
          onPointerDown={(event) => {
            if (event.target === event.currentTarget) onClose();
          }}
        >
          <motion.div
            role="dialog"
            aria-modal="true"
            aria-label="全局命令面板"
            className="cmd-dialog"
            variants={velaPaletteVariants}
            initial="initial"
            animate="animate"
            exit="exit"
          >
            <div className="cmd-input-row">
              <Search size={15} aria-hidden="true" />
              <input
                ref={inputRef}
                type="search"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder="输入命令、国家地区，或直接输入域名 / IP 诊断规则命中…"
                aria-label="命令面板搜索"
              />
              <SearchClearButton
                value={query}
                label="清空命令搜索"
                onClear={() => {
                  setQuery("");
                  inputRef.current?.focus({ preventScroll: true });
                }}
              />
              <kbd>ESC</kbd>
            </div>

            <div ref={listRef} className="cmd-list" role="listbox" aria-label="快捷命令">
              {traceResult && (
                <button
                  type="button"
                  className="cmd-trace-banner"
                  role="status"
                  onClick={() => {
                    skipFocusRestoreRef.current = true;
                    onNavigate("rules");
                    onClose();
                  }}
                >
                  <div className="cmd-trace-main">
                    <strong>
                      规则诊断：{traceResult.normalizedDomain || traceResult.normalizedIp || query.trim()}
                    </strong>
                    <div className="cmd-trace-sub">
                      {traceResult.effectiveReason}
                      {traceResult.outboundInterface
                        ? ` · 网卡 ${traceResult.outboundInterface}`
                        : ""}
                      {traceResult.matchedRule && (
                        <>
                          {" · "}
                          {matchTypeLabels[traceResult.matchedRule.matchType]}{" "}
                          <code>{traceResult.matchedRule.value}</code>
                          {traceResult.matchedRule.sourceName
                            ? ` · ${traceResult.matchedRule.sourceName}`
                            : ""}
                        </>
                      )}
                    </div>
                  </div>
                  <div className="cmd-trace-tail">
                    <span>{targetLabel(traceResult.effectiveTarget, snapshot)}</span>
                    <kbd>↵ 规则</kbd>
                  </div>
                </button>
              )}

              {groups.length > 0 ? (
                groups.map(([groupName, entries]) => (
                  <div key={groupName}>
                    <div className="cmd-group-label">{groupName}</div>
                    {entries.map(({ item, flatIdx }) => (
                      <button
                        key={item.id}
                        type="button"
                        role="option"
                        data-palette-idx={flatIdx}
                        aria-selected={flatIdx === focusIdx}
                        className={cx(
                          "cmd-item",
                          flatIdx === focusIdx && "is-focused",
                        )}
                        onMouseEnter={() => setFocusIdx(flatIdx)}
                        onClick={() => {
                          if (item.icon === "page") {
                            skipFocusRestoreRef.current = true;
                          }
                          item.run();
                          onClose();
                        }}
                      >
                        <span className="cmd-item-l">
                          {renderIcon(item)}
                          <strong>{item.label}</strong>
                          {item.hint && <small>{item.hint}</small>}
                        </span>
                        {item.shortcut && (
                          <span className="cmd-item-r">{item.shortcut}</span>
                        )}
                      </button>
                    ))}
                  </div>
                ))
              ) : !traceResult ? (
                <div className="rail-empty">
                  未找到匹配命令，可输入域名（如 openai.com）实时诊断分流规则
                </div>
              ) : null}
            </div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}
