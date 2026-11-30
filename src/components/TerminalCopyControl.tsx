import { useEffect, useRef, useState, type MouseEvent as ReactMouseEvent } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "motion/react";
import { Check, ChevronDown, Eraser, SlidersHorizontal, Terminal } from "lucide-react";
import { popoverSurfaceVariants } from "../motion";
import {
  buildClearTerminalCommand,
  buildQuickTerminalCommand,
  findTerminalShellOption,
  loadPreferredTerminalShell,
  savePreferredTerminalShell,
  terminalShellOptions,
  type TerminalShellId,
  type TerminalShellOption,
} from "../terminalProxy";
import { cx } from "../utils";

export default function TerminalCopyControl({
  platform,
  endpoint,
  port,
  allowLan,
  disabled,
  onOpenSettings,
  onToast,
}: {
  platform: string;
  endpoint: string;
  port: number;
  allowLan: boolean;
  disabled: boolean;
  onOpenSettings: () => void;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [shell, setShell] = useState<TerminalShellId>(() =>
    loadPreferredTerminalShell(platform),
  );
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  const [rect, setRect] = useState<DOMRect | null>(null);
  const groupRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const caretRef = useRef<HTMLButtonElement>(null);

  const dismissMenu = () => {
    setOpen(false);
  };

  const options = terminalShellOptions(platform);
  const primaryOptions = options.filter((item) => item.group === "primary");
  const otherOptions = options.filter((item) => item.group === "other");
  const activeOption = findTerminalShellOption(platform, shell);
  const endpointStatus =
    allowLan && !endpoint.startsWith("127.") ? `${endpoint} · 局域网` : `${endpoint} · 仅本机`;

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1400);
    return () => window.clearTimeout(timer);
  }, [copied]);

  useEffect(() => {
    if (!open) return;
    const close = () => dismissMenu();
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (groupRef.current?.contains(target) || menuRef.current?.contains(target)) {
        return;
      }
      close();
    };
    const onFocusIn = (event: FocusEvent) => {
      const target = event.target as Node;
      if (groupRef.current?.contains(target) || menuRef.current?.contains(target)) {
        return;
      }
      close();
    };
    const onScroll = (event: Event) => {
      if (menuRef.current?.contains(event.target as Node)) return;
      close();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      close();
      caretRef.current?.focus();
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("focusin", onFocusIn);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("resize", close);
    window.addEventListener("blur", close);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("focusin", onFocusIn);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("blur", close);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [open]);

  const copyCommand = async (text: string, toastMessage: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      onToast(toastMessage);
    } catch {
      onToast("复制失败", "error");
    }
  };

  const handlePrimaryCopy = () => {
    if (disabled) return;
    const command = buildQuickTerminalCommand(activeOption.id, { endpoint, port });
    const message =
      activeOption.id === "wsl" && !allowLan
        ? "已复制 WSL2 (NAT) 命令；请先在设置开启「局域网共享」并允许防火墙放行"
        : `已复制 ${activeOption.label} 终端代理命令（${activeOption.id === "wsl" ? `宿主机:${port}` : endpoint}）`;
    void copyCommand(command, message);
  };

  const toggleMenu = () => {
    if (disabled || !groupRef.current) return;
    if (open) {
      dismissMenu();
      return;
    }
    setRect(groupRef.current.getBoundingClientRect());
    setOpen(true);
  };

  const handleContextMenu = (event: ReactMouseEvent<HTMLButtonElement>) => {
    event.preventDefault();
    toggleMenu();
  };

  const chooseOption = (option: TerminalShellOption) => {
    setShell(option.id);
    savePreferredTerminalShell(option.id);
    dismissMenu();
    const command = buildQuickTerminalCommand(option.id, { endpoint, port });
    const message =
      option.id === "wsl" && !allowLan
        ? "已切换并复制 WSL2 (NAT) 命令；需在设置开启「局域网共享」并允许防火墙放行"
        : `已切换为 ${option.label} 并复制代理命令`;
    void copyCommand(command, message);
  };

  const handleCopyClear = () => {
    dismissMenu();
    void copyCommand(
      buildClearTerminalCommand(activeOption.id),
      `已复制 ${activeOption.label} 清除代理命令`,
    );
  };

  const menuWidth =
    typeof window !== "undefined"
      ? Math.min(296, Math.max(240, window.innerWidth - 32))
      : 292;
  const placeAbove =
    rect && typeof window !== "undefined"
      ? rect.bottom + 360 > window.innerHeight && rect.top > 360
      : false;

  const renderOption = (option: TerminalShellOption) => {
    const selected = option.id === activeOption.id;
    return (
      <button
        key={option.id}
        type="button"
        role="menuitemradio"
        aria-checked={selected}
        aria-label={option.label}
        className={cx("overview-terminal-menu-item", selected && "active")}
        onClick={() => chooseOption(option)}
      >
        <span className="overview-terminal-menu-copy">
          <span className="overview-terminal-menu-title">
            <span>{option.label}</span>
            {option.requiresAllowLan && !allowLan && (
              <span className="overview-terminal-warn">需开局域网共享</span>
            )}
          </span>
          <small>{option.hint}</small>
        </span>
        {selected && <Check size={14} aria-hidden="true" />}
      </button>
    );
  };

  return (
    <div ref={groupRef} className={cx("hz0-terminal-split", open && "open")} data-no-drag>
      <button
        type="button"
        className={cx("hz0-terminal-main", copied && "copied")}
        disabled={disabled}
        onClick={handlePrimaryCopy}
        onContextMenu={handleContextMenu}
        title={`点击复制 ${activeOption.label} 代理命令（${endpointStatus}），右键或点箭头切换格式`}
        aria-label="复制终端代理命令"
      >
        {copied ? <Check size={12.5} aria-hidden="true" /> : <Terminal size={12.5} aria-hidden="true" />}
        <span className="hz0-terminal-shell-tag">{activeOption.shortLabel}</span>
      </button>
      <button
        ref={caretRef}
        type="button"
        className="hz0-terminal-caret"
        disabled={disabled}
        onClick={toggleMenu}
        aria-label="切换终端代理格式"
        aria-haspopup="menu"
        aria-expanded={open}
        title="切换终端格式或复制清除命令"
      >
        <ChevronDown size={11.5} aria-hidden="true" />
      </button>
      {createPortal(
        <AnimatePresence>
          {open && rect && (
            <motion.div
              key="terminal-menu"
              ref={menuRef}
              className="overview-terminal-menu aura-popover"
              role="menu"
              aria-label="终端代理命令格式"
              custom={placeAbove}
              variants={popoverSurfaceVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              style={{
                width: menuWidth,
                left: Math.max(
                  16,
                  Math.min(
                    rect.right - menuWidth,
                    window.innerWidth - menuWidth - 16,
                  ),
                ),
                top: placeAbove ? undefined : rect.bottom + 8,
                bottom: placeAbove
                  ? window.innerHeight - rect.top + 8
                  : undefined,
                maxHeight: placeAbove
                  ? Math.max(200, rect.top - 24)
                  : Math.max(220, window.innerHeight - rect.bottom - 24),
                transformOrigin: placeAbove ? "bottom right" : "top right",
              }}
            >
            <div className="overview-terminal-menu-head">
              <span>终端代理格式</span>
              <span className="overview-terminal-menu-endpoint">{endpointStatus}</span>
            </div>
            {primaryOptions.map(renderOption)}
            {otherOptions.length > 0 && (
              <>
                <div className="overview-terminal-menu-divider">其他平台</div>
                {otherOptions.map(renderOption)}
              </>
            )}
            <div className="overview-terminal-menu-foot">
              <button
                type="button"
                role="menuitem"
                aria-label="复制清除代理命令"
                className="overview-terminal-menu-action"
                onClick={handleCopyClear}
              >
                <Eraser size={13} aria-hidden="true" />
                <span>复制清除代理命令（{activeOption.shortLabel}）</span>
              </button>
              <button
                type="button"
                role="menuitem"
                aria-label="终端设置与局域网共享"
                className="overview-terminal-menu-action"
                onClick={() => {
                  setOpen(false);
                  onOpenSettings();
                }}
              >
                <SlidersHorizontal size={13} aria-hidden="true" />
                <span>终端设置与局域网共享</span>
              </button>
            </div>
          </motion.div>
          )}
        </AnimatePresence>,
        document.body,
      )}
    </div>
  );
}
