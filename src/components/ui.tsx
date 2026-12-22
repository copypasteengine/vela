import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type InputHTMLAttributes,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import {
  AnimatePresence,
  motion,
  useDragControls,
  useMotionValue,
  type PanInfo,
} from "motion/react";
import {
  AlertCircle,
  ArrowLeft,
  Check,
  ChevronDown,
  LoaderCircle,
  Search,
  X,
} from "lucide-react";
import {
  useIslandPromptRegistration,
  useOptionalSpatialStage,
  type ToastAction,
} from "../context/SpatialStageContext";
import {
  DRAWER_DISMISS_OFFSET_PX,
  DRAWER_DISMISS_PROJECTED_PX,
  projectDrawerMomentum,
  VELA_EASE_DRAWER,
  VELA_EASE_OUT,
  VELA_SPRING_TACTILE,
  velaDrawerVariants,
  velaDrillDownVariants,
  velaPopoverVariants,
  velaToastVariants,
} from "../motion";
import { useIntent } from "../hooks/useIntent";
import { cx, latencyTone } from "../utils";

function prefersReducedMotion(): boolean {
  return (
    typeof window !== "undefined" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

const ModalCloseContext = createContext<(() => void) | null>(null);
const ModalPortalContext = createContext<HTMLElement | null>(null);

export function useModalClose(fallback: () => void): () => void {
  const ctx = useContext(ModalCloseContext);
  return ctx ?? fallback;
}

export function SearchInput({
  value,
  onChange,
  onClear,
  placeholder,
  ariaLabel,
  size = "md",
  className,
  disabled,
  inputRef,
  onFocus,
  onKeyDown,
  clearLabel = "清空搜索",
  inputProps,
}: {
  value: string;
  onChange: (value: string) => void;
  onClear?: () => void;
  placeholder?: string;
  ariaLabel: string;
  size?: "md" | "sm";
  className?: string;
  disabled?: boolean;
  inputRef?: RefObject<HTMLInputElement | null>;
  onFocus?: () => void;
  onKeyDown?: (event: ReactKeyboardEvent<HTMLInputElement>) => void;
  clearLabel?: string;
  inputProps?: Omit<
    InputHTMLAttributes<HTMLInputElement>,
    | "type"
    | "value"
    | "onChange"
    | "placeholder"
    | "aria-label"
    | "disabled"
    | "onFocus"
    | "onKeyDown"
  >;
}) {
  const internalRef = useRef<HTMLInputElement>(null);
  const resolvedRef = inputRef ?? internalRef;

  const handleClear = () => {
    if (onClear) onClear();
    else onChange("");
    resolvedRef.current?.focus({ preventScroll: true });
  };

  return (
    <label className={cx("hz-search-field", size === "sm" && "sm", className)}>
      <Search size={size === "sm" ? 13 : 14} aria-hidden="true" />
      <input
        ref={resolvedRef}
        type="search"
        value={value}
        disabled={disabled}
        onFocus={onFocus}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (onKeyDown) {
            onKeyDown(event);
            if (event.defaultPrevented) return;
          }
          clearSearchOnEscape(event, value, handleClear);
        }}
        placeholder={placeholder}
        aria-label={ariaLabel}
        {...inputProps}
      />
      <SearchClearButton
        value={value}
        label={clearLabel}
        disabled={disabled}
        onClear={handleClear}
      />
    </label>
  );
}

/**
 * RK4 physics spring sliding pill group.
 * Interruptible mid-flight with velocity inheritance and zero first-frame fly-in.
 */
export function GlidingGroup({
  activeKey,
  className,
  role = "group",
  ariaLabel,
  children,
}: {
  activeKey: unknown;
  className?: string;
  role?: "group" | "tablist";
  ariaLabel?: string;
  children: ReactNode;
}) {
  const groupRef = useRef<HTMLDivElement>(null);
  const [rect, setRect] = useState<{ x: number; width: number; ready: boolean }>({
    x: 0,
    width: 0,
    ready: false,
  });
  const hadMeasurement = useRef(false);

  const measure = useCallback(() => {
    const group = groupRef.current;
    if (!group) return;
    const active = group.querySelector<HTMLElement>("button.active");
    if (!active || active.offsetWidth <= 0) {
      setRect((prev) => (prev.ready ? { ...prev, ready: false } : prev));
      return;
    }
    const nextX = active.offsetLeft;
    const nextW = active.offsetWidth;
    setRect((prev) => {
      if (prev.ready && prev.x === nextX && prev.width === nextW) return prev;
      return { x: nextX, width: nextW, ready: true };
    });
  }, []);

  useLayoutEffect(() => {
    measure();
    const raf = window.requestAnimationFrame(measure);
    return () => window.cancelAnimationFrame(raf);
  }, [activeKey, measure]);

  useEffect(() => {
    const group = groupRef.current;
    if (!group || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(group);
    return () => ro.disconnect();
  }, [measure]);

  const animatePill = hadMeasurement.current && rect.ready;
  useEffect(() => {
    if (rect.ready) hadMeasurement.current = true;
  }, [rect.ready]);

  return (
    <div
      ref={groupRef}
      className={cx("hz0-glide-group", className)}
      role={role}
      aria-label={ariaLabel}
    >
      <motion.i
        className="hz0-glide-pill"
        aria-hidden="true"
        initial={false}
        animate={{
          x: rect.x,
          width: rect.width,
          opacity: rect.ready ? 1 : 0,
        }}
        transition={animatePill ? VELA_SPRING_TACTILE : { duration: 0 }}
      />
      {children}
    </div>
  );
}

export function Spinner({ size = 16 }: { size?: number }) {
  return <LoaderCircle size={size} className="spin" aria-hidden="true" />;
}

export function LatencyPill({ value }: { value?: number | null }) {
  return (
    <span className={cx("latency-pill", latencyTone(value))}>
      {value == null ? "—" : `${value} ms`}
    </span>
  );
}

export function Switch({
  checked,
  onChange,
  disabled,
  label,
  title,
}: {
  checked: boolean;
  onChange: (value: boolean) => unknown;
  disabled?: boolean;
  label: string;
  title?: string;
}) {
  // Flip on the click frame; the confirmed value takes over once the commit
  // settles (and quietly reverts it if the commit failed).
  const [shown, setShown, pending] = useIntent(checked, onChange);
  return (
    <button
      type="button"
      role="switch"
      aria-checked={shown}
      aria-busy={pending || undefined}
      aria-label={label}
      title={title}
      disabled={disabled}
      className={cx("switch", shown && "on", pending && "is-pending")}
      onClick={() => setShown(!shown)}
    >
      <span />
    </button>
  );
}

export type SelectOption<T extends string> = {
  value: T;
  label: string;
  disabled?: boolean;
};

export function Select<T extends string>({
  value,
  options,
  onChange,
  disabled = false,
  ariaLabel,
  placeholder = "请选择",
}: {
  value: T;
  options: SelectOption<T>[];
  onChange: (value: T) => void;
  disabled?: boolean;
  ariaLabel?: string;
  placeholder?: string;
}) {
  const [open, setOpen] = useState(false);
  const [rect, setRect] = useState<DOMRect | null>(null);
  const [activeIndex, setActiveIndex] = useState(0);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const portalHost = useContext(ModalPortalContext);
  const suppressScrollUntilRef = useRef(0);
  const listId = useId();
  const selectedIndex = options.findIndex((option) => option.value === value);
  const selected = selectedIndex >= 0 ? options[selectedIndex] : null;

  const show = () => {
    if (disabled || !triggerRef.current) return;
    suppressScrollUntilRef.current = performance.now() + 240;
    let nextRect = triggerRef.current.getBoundingClientRect();
    const hostRect = portalHost?.getBoundingClientRect();
    const minTop = hostRect ? hostRect.top + 12 : 12;
    const maxBottom = hostRect ? hostRect.bottom - 12 : window.innerHeight - 12;
    if (nextRect.top < minTop || nextRect.bottom > maxBottom) {
      triggerRef.current.scrollIntoView({ block: "center" });
      nextRect = triggerRef.current.getBoundingClientRect();
    }
    setRect(nextRect);
    setActiveIndex(selectedIndex >= 0 ? selectedIndex : 0);
    setOpen(true);
  };

  const close = useCallback(() => {
    setOpen(false);
  }, []);

  const choose = (index: number) => {
    const option = options[index];
    if (!option || option.disabled) return;
    onChange(option.value);
    close();
    triggerRef.current?.focus({ preventScroll: true });
  };

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (
        triggerRef.current?.contains(target) ||
        menuRef.current?.contains(target)
      )
        return;
      close();
    };
    const onScroll = (event: Event) => {
      if (menuRef.current?.contains(event.target as Node)) return;
      if (performance.now() < suppressScrollUntilRef.current) {
        if (triggerRef.current) {
          setRect(triggerRef.current.getBoundingClientRect());
        }
        return;
      }
      close();
    };
    const onResize = () => close();
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.key !== "Escape" ||
        event.isComposing ||
        event.keyCode === 229
      ) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      close();
    };
    const onFocusIn = (event: FocusEvent) => {
      const target = event.target as Node;
      if (
        triggerRef.current?.contains(target) ||
        menuRef.current?.contains(target)
      )
        return;
      close();
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("focusin", onFocusIn);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("resize", onResize);
    window.addEventListener("blur", close);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("focusin", onFocusIn);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("resize", onResize);
      window.removeEventListener("blur", close);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [open, close]);

  useEffect(() => {
    if (!open || !menuRef.current) return;
    const active = menuRef.current.querySelector<HTMLElement>(
      `[data-index="${activeIndex}"]`,
    );
    active?.scrollIntoView({ block: "nearest" });
  }, [activeIndex, open]);

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (event.key === "Escape") {
      if (open) {
        event.preventDefault();
        event.stopPropagation();
      }
      close();
      return;
    }
    if (event.key === "Tab") {
      close();
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!open) {
        show();
        return;
      }
      const direction = event.key === "ArrowDown" ? 1 : -1;
      setActiveIndex((current) => {
        let next = current;
        for (let step = 0; step < options.length; step += 1) {
          next = (next + direction + options.length) % options.length;
          if (!options[next].disabled) break;
        }
        return next;
      });
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      if (open) choose(activeIndex);
      else show();
    }
  };

  const hostRect = portalHost ? portalHost.getBoundingClientRect() : null;
  const viewW = hostRect ? hostRect.width : window.innerWidth;
  const viewH = hostRect ? hostRect.height : window.innerHeight;
  const relTop = rect ? rect.top - (hostRect?.top ?? 0) : 0;
  const relBottom = rect ? rect.bottom - (hostRect?.top ?? 0) : 0;
  const relLeft = rect ? rect.left - (hostRect?.left ?? 0) : 0;
  const placeAbove = rect
    ? relBottom + 280 > viewH && relTop > 300
    : false;
  const edgePad = hostRect ? 12 : 16;
  const menuWidth = Math.min(
    Math.max(rect?.width ?? 0, 180),
    viewW - edgePad * 2,
  );

  return (
    <div className="ui-select">
      <button
        ref={triggerRef}
        type="button"
        className={cx("ui-select-trigger", open && "open")}
        role="combobox"
        aria-label={ariaLabel}
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-activedescendant={open ? `${listId}-${activeIndex}` : undefined}
        aria-haspopup="listbox"
        disabled={disabled}
        onClick={() => (open ? close() : show())}
        onKeyDown={handleKeyDown}
      >
        <span className={cx(!selected && "placeholder")}>
          {selected?.label || placeholder}
        </span>
        <ChevronDown size={15} aria-hidden="true" />
      </button>
      {createPortal(
        <AnimatePresence>
          {open && rect && (
            <motion.div
              key="select-menu"
              ref={menuRef}
              id={listId}
              className="ui-select-menu aura-popover"
              role="listbox"
              aria-label={ariaLabel}
              custom={placeAbove}
              variants={velaPopoverVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              style={{
                left: Math.max(
                  edgePad,
                  Math.min(relLeft, viewW - menuWidth - edgePad),
                ),
                width: menuWidth,
                top: placeAbove ? undefined : relBottom + 6,
                bottom: placeAbove ? viewH - relTop + 6 : undefined,
                transformOrigin: placeAbove ? "bottom left" : "top left",
              }}
            >
              {options.map((option, index) => (
                <button
                  key={option.value}
                  id={`${listId}-${index}`}
                  type="button"
                  role="option"
                  data-index={index}
                  className={cx(
                    "ui-select-option",
                    index === activeIndex && "active",
                    option.value === value && "selected",
                  )}
                  aria-selected={option.value === value}
                  title={option.label}
                  disabled={option.disabled}
                  onPointerEnter={() => setActiveIndex(index)}
                  onClick={() => choose(index)}
                >
                  <span>{option.label}</span>
                  {option.value === value && (
                    <Check size={15} aria-hidden="true" />
                  )}
                </button>
              ))}
            </motion.div>
          )}
        </AnimatePresence>,
        portalHost ?? document.body,
      )}
    </div>
  );
}

/**
 * Tier 3: Origin-Anchored Fluid Popover (for lightweight info & inspectors).
 */
export function AnchoredPopover({
  open,
  anchorRef,
  title,
  onClose,
  align = "left",
  width = 360,
  className,
  children,
}: {
  open: boolean;
  anchorRef: RefObject<HTMLElement | null>;
  title: string;
  onClose: () => void;
  align?: "left" | "right";
  width?: number;
  className?: string;
  children: ReactNode;
}) {
  const [rect, setRect] = useState<DOMRect | null>(null);
  const popRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    if (!open || !anchorRef.current) return;
    setRect(anchorRef.current.getBoundingClientRect());
  }, [open, anchorRef]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (
        popRef.current?.contains(target) ||
        anchorRef.current?.contains(target)
      ) {
        return;
      }
      onClose();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.key !== "Escape" ||
        event.defaultPrevented ||
        event.isComposing ||
        event.keyCode === 229
      ) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    const onResize = () => {
      if (anchorRef.current) setRect(anchorRef.current.getBoundingClientRect());
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("resize", onResize);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("resize", onResize);
    };
  }, [open, onClose, anchorRef]);

  const effectiveWidth =
    typeof window !== "undefined"
      ? Math.min(width, window.innerWidth - 32)
      : width;
  const placeAbove =
    rect && typeof window !== "undefined"
      ? rect.bottom + 220 > window.innerHeight && rect.top > 200
      : false;
  const left = rect
    ? Math.max(
        16,
        Math.min(
          align === "right" ? rect.right - effectiveWidth : rect.left,
          window.innerWidth - effectiveWidth - 16,
        ),
      )
    : 16;

  return createPortal(
    <AnimatePresence>
      {open && rect && (
        <motion.div
          key="anchored-popover"
          ref={popRef}
          className={cx("aura-anchored-popover", className)}
          role="dialog"
          aria-label={title}
          custom={placeAbove}
          variants={velaPopoverVariants}
          initial="initial"
          animate="animate"
          exit="exit"
          style={{
            left,
            width: effectiveWidth,
            top: placeAbove ? undefined : rect.bottom + 8,
            bottom: placeAbove ? window.innerHeight - rect.top + 8 : undefined,
            transformOrigin: `${align === "right" ? "right" : "left"} ${placeAbove ? "bottom" : "top"}`,
          }}
        >
          {children}
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  );
}

/**
 * Tier 5: Gesture Spatial Workbench (replaces legacy centered dark-backdrop Modal).
 *
 * - Zero dark blackout backdrop; main stage smoothly recedes with pure GPU scale + x.
 * - Right-docked rounded satin glass workbench with left-edge drag rail for velocity-aware flick-to-dismiss.
 * - Keeps `Modal` export name for clean integration across the 5 heavy authoring/sync flows.
 */
export function Modal({
  title,
  eyebrow,
  description,
  children,
  footer,
  onClose,
  canClose = true,
  wide = false,
  className,
  style,
}: {
  title: string;
  eyebrow?: string;
  description?: string;
  children: ReactNode;
  footer?: ReactNode;
  onClose: () => void;
  canClose?: boolean;
  wide?: boolean;
  className?: string;
  style?: CSSProperties;
}) {
  const stage = useOptionalSpatialStage();
  const pushRecessed = stage?.pushRecessed;
  const pushWorkbench = stage?.pushWorkbench;
  const dialogRef = useRef<HTMLElement>(null);
  const closeRef = useRef(onClose);
  const canCloseRef = useRef(canClose);
  const closingRef = useRef(false);
  const mountedRef = useRef(true);
  const closeTimerRef = useRef<number | null>(null);
  const recoverTimerRef = useRef<number | null>(null);
  const [exiting, setExiting] = useState(false);
  const [portalHost, setPortalHost] = useState<HTMLElement | null>(null);
  const dragControls = useDragControls();
  const dragX = useMotionValue(0);

  // Capture before children auto-focus during commit phase.
  const [previousFocus] = useState(() =>
    document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null,
  );
  closeRef.current = onClose;
  canCloseRef.current = canClose;

  useEffect(() => {
    const releaseRecessed = pushRecessed?.();
    const releaseWorkbench = pushWorkbench?.();
    return () => {
      releaseRecessed?.();
      releaseWorkbench?.();
    };
  }, [pushRecessed, pushWorkbench]);

  const requestClose = useCallback(() => {
    if (!canCloseRef.current || closingRef.current) return;
    if (prefersReducedMotion()) {
      closeRef.current();
      return;
    }
    closingRef.current = true;
    setExiting(true);
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = null;
      if (!canCloseRef.current) {
        if (mountedRef.current) {
          closingRef.current = false;
          setExiting(false);
        }
        return;
      }
      closeRef.current();
      recoverTimerRef.current = window.setTimeout(() => {
        recoverTimerRef.current = null;
        if (mountedRef.current) {
          closingRef.current = false;
          setExiting(false);
        }
      }, 0);
    }, 225);
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (closeTimerRef.current) window.clearTimeout(closeTimerRef.current);
      if (recoverTimerRef.current) window.clearTimeout(recoverTimerRef.current);
    };
  }, []);

  useEffect(() => {
    const focusable = () =>
      [
        ...(dialogRef.current?.querySelectorAll<HTMLElement>(
          'button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), summary, a[href], [tabindex]:not([tabindex="-1"])',
        ) ?? []),
      ].filter(
        (element) =>
          element.tabIndex >= 0 && element.getClientRects().length > 0,
      );
    const field = [
      ...(dialogRef.current?.querySelectorAll<HTMLElement>(
        'input:not(:disabled):not([type="hidden"]), textarea:not(:disabled)',
      ) ?? []),
    ].find((element) => element.getClientRects().length > 0);
    if (!dialogRef.current?.contains(document.activeElement)) {
      (field ?? focusable()[0] ?? dialogRef.current)?.focus({
        preventScroll: true,
      });
    }
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (event.defaultPrevented || event.isComposing || event.keyCode === 229) {
          return;
        }
        event.preventDefault();
        requestClose();
      }
      if (event.key !== "Tab") return;
      const items = focusable();
      const first = items[0];
      const last = items[items.length - 1];
      if (!first) {
        event.preventDefault();
        dialogRef.current?.focus({ preventScroll: true });
        return;
      }
      if (
        event.shiftKey &&
        (document.activeElement === first ||
          !dialogRef.current?.contains(document.activeElement))
      ) {
        event.preventDefault();
        last.focus();
      } else if (
        !event.shiftKey &&
        (document.activeElement === last ||
          !dialogRef.current?.contains(document.activeElement))
      ) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", handler);
    const previous = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    return () => {
      window.removeEventListener("keydown", handler);
      document.body.style.overflow = previous;
      if (previousFocus?.isConnected) {
        previousFocus.focus({ preventScroll: true });
      }
    };
  }, [requestClose, previousFocus]);

  const handleDragEnd = (_event: MouseEvent | TouchEvent | PointerEvent, info: PanInfo) => {
    const projectedX = projectDrawerMomentum(info.offset.x, info.velocity.x);
    if (
      canCloseRef.current &&
      (info.offset.x > DRAWER_DISMISS_OFFSET_PX ||
        projectedX > DRAWER_DISMISS_PROJECTED_PX)
    ) {
      requestClose();
    }
  };

  return createPortal(
    <ModalCloseContext.Provider value={requestClose}>
      <motion.div
        className={cx("spatial-workbench-layer", exiting && "exiting")}
        role="presentation"
        initial={{ opacity: 0 }}
        animate={{ opacity: exiting ? 0 : 1 }}
        transition={{
          duration: exiting ? 0.2 : 0.24,
          ease: VELA_EASE_DRAWER,
        }}
        onMouseDown={requestClose}
      >
        <motion.aside
          ref={dialogRef}
          tabIndex={-1}
          className={cx(
            "spatial-workbench",
            wide && "wide",
            exiting && "exiting",
            className,
          )}
          style={{ ...style, x: dragX }}
          role="dialog"
          aria-modal="true"
          aria-label={title}
          variants={velaDrawerVariants}
          initial="initial"
          animate={exiting ? "exit" : "animate"}
          drag={canClose ? "x" : false}
          dragListener={false}
          dragControls={dragControls}
          dragConstraints={{ left: 0, right: 0 }}
          dragElastic={{ left: 0.02, right: 0.5 }}
          dragSnapToOrigin={!exiting}
          dragTransition={{ bounceStiffness: 360, bounceDamping: 30 }}
          onDragEnd={handleDragEnd}
          onMouseDown={(event) => event.stopPropagation()}
        >
          {canClose && (
            <div
              className="spatial-drag-rail"
              title="向右拖拽可关闭工作台"
              aria-hidden="true"
              onPointerDown={(event) => dragControls.start(event)}
            >
              <span />
            </div>
          )}
          <header
            className="spatial-workbench-header"
            onPointerDown={(event) => {
              if (!canClose) return;
              const target = event.target as HTMLElement;
              if (target.closest("button, input, a, select, textarea")) return;
              dragControls.start(event);
            }}
          >
            <div>
              {eyebrow && <div className="eyebrow">{eyebrow}</div>}
              <h2>{title}</h2>
              {description && <p>{description}</p>}
            </div>
            <button
              className="icon-button"
              type="button"
              onClick={requestClose}
              disabled={!canClose}
              aria-label="关闭"
            >
              <X size={18} />
            </button>
          </header>
          <ModalPortalContext.Provider value={portalHost}>
            <div className="spatial-workbench-body">{children}</div>
            {footer && <footer className="spatial-workbench-footer">{footer}</footer>}
          </ModalPortalContext.Provider>
          <div ref={setPortalHost} className="spatial-workbench-portals" />
        </motion.aside>
      </motion.div>
    </ModalCloseContext.Provider>,
    document.body,
  );
}

/**
 * Tier 4: In-Page Spatial Master-Detail Drill-Down View.
 * Used for card-owned inspectors, rule import logs, node filter, refresh preview, snapshots & cloud history.
 * Preserves the top bar and bottom Living Dynamic Island while gliding horizontally into the stage.
 */
export function SpatialDrillDown({
  title,
  backLabel = "返回",
  description,
  headerActions,
  children,
  footer,
  onClose,
  canClose = true,
  className,
}: {
  title: string;
  backLabel?: string;
  description?: string;
  headerActions?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  onClose: () => void;
  canClose?: boolean;
  className?: string;
}) {
  const stage = useOptionalSpatialStage();
  const pushRecessed = stage?.pushRecessed;
  const panelRef = useRef<HTMLElement>(null);
  const closeRef = useRef(onClose);
  const canCloseRef = useRef(canClose);
  const closingRef = useRef(false);
  const mountedRef = useRef(true);
  const closeTimerRef = useRef<number | null>(null);
  const recoverTimerRef = useRef<number | null>(null);
  const [exiting, setExiting] = useState(false);
  const [portalHost, setPortalHost] = useState<HTMLElement | null>(null);

  const [previousFocus] = useState(() =>
    document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null,
  );
  closeRef.current = onClose;
  canCloseRef.current = canClose;

  useEffect(() => {
    return pushRecessed?.();
  }, [pushRecessed]);

  const requestClose = useCallback(() => {
    if (!canCloseRef.current || closingRef.current) return;
    if (prefersReducedMotion()) {
      closeRef.current();
      return;
    }
    closingRef.current = true;
    setExiting(true);
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = null;
      if (!canCloseRef.current) {
        if (mountedRef.current) {
          closingRef.current = false;
          setExiting(false);
        }
        return;
      }
      closeRef.current();
      recoverTimerRef.current = window.setTimeout(() => {
        recoverTimerRef.current = null;
        if (mountedRef.current) {
          closingRef.current = false;
          setExiting(false);
        }
      }, 0);
    }, 175);
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (closeTimerRef.current) window.clearTimeout(closeTimerRef.current);
      if (recoverTimerRef.current) window.clearTimeout(recoverTimerRef.current);
    };
  }, []);

  useEffect(() => {
    const field = [
      ...(panelRef.current?.querySelectorAll<HTMLElement>(
        'input:not(:disabled):not([type="hidden"]), textarea:not(:disabled)',
      ) ?? []),
    ].find((element) => element.getClientRects().length > 0);
    if (!panelRef.current?.contains(document.activeElement)) {
      (field ?? panelRef.current)?.focus({ preventScroll: true });
    }
    const handler = (event: KeyboardEvent) => {
      if (
        event.key !== "Escape" ||
        event.defaultPrevented ||
        event.isComposing ||
        event.keyCode === 229
      ) {
        return;
      }
      event.preventDefault();
      requestClose();
    };
    window.addEventListener("keydown", handler);
    return () => {
      window.removeEventListener("keydown", handler);
      if (previousFocus?.isConnected) {
        previousFocus.focus({ preventScroll: true });
      }
    };
  }, [requestClose, previousFocus]);

  return createPortal(
    <ModalCloseContext.Provider value={requestClose}>
      <motion.div
        className={cx("spatial-drilldown-stage", exiting && "exiting")}
        initial={{ opacity: 0 }}
        animate={{ opacity: exiting ? 0 : 1 }}
        transition={{ duration: exiting ? 0.16 : 0.2, ease: VELA_EASE_OUT }}
        onClick={(event) => {
          if (event.target === event.currentTarget && canClose) requestClose();
        }}
      >
        <motion.section
          ref={panelRef}
          tabIndex={-1}
          role="dialog"
          aria-modal="true"
          aria-label={title}
          className={cx("spatial-drilldown-card", className)}
          variants={velaDrillDownVariants}
          initial="initial"
          animate={exiting ? "exit" : "animate"}
        >
          <header className="spatial-drilldown-head">
            <button
              type="button"
              className="spatial-back-pill"
              disabled={!canClose}
              onClick={requestClose}
              aria-label="关闭"
            >
              <ArrowLeft size={14} aria-hidden="true" />
              <span>{backLabel}</span>
            </button>
            <div className="spatial-drilldown-titles">
              <h2>{title}</h2>
              {description && <p>{description}</p>}
            </div>
            {headerActions && (
              <div className="spatial-drilldown-tools">{headerActions}</div>
            )}
          </header>
          <div className="spatial-drilldown-body">{children}</div>
          {footer && <footer className="spatial-drilldown-footer">{footer}</footer>}
        </motion.section>
      </motion.div>
    </ModalCloseContext.Provider>,
    document.body,
  );
}

function ModalDismissButton({
  className = "button ghost",
  disabled,
  children,
  onFallback,
}: {
  className?: string;
  disabled?: boolean;
  children: ReactNode;
  onFallback: () => void;
}) {
  const close = useModalClose(onFallback);
  return (
    <button
      className={className}
      type="button"
      disabled={disabled}
      onClick={close}
    >
      {children}
    </button>
  );
}

export { ModalDismissButton };

/**
 * Tier 2: Living Dynamic Island Confirmation (Zero Modal, Zero Backdrop).
 * Morphs the Bottom Dock itself into an interactive confirmation island.
 */
export function ConfirmDialog({
  title,
  description,
  confirmLabel = "确认",
  danger = false,
  busy = false,
  error,
  onConfirm,
  onClose,
}: {
  title: string;
  description: string;
  confirmLabel?: string;
  danger?: boolean;
  busy?: boolean;
  error?: string | null;
  onConfirm: () => void;
  onClose: () => void;
}) {
  const id = useId();
  const onConfirmRef = useRef(onConfirm);
  const onCloseRef = useRef(onClose);
  onConfirmRef.current = onConfirm;
  onCloseRef.current = onClose;

  const prompt = useMemo(
    () => ({
      tone: (danger ? "danger" : "warning") as "danger" | "warning",
      title,
      description,
      error,
      canClose: !busy,
      onClose: () => onCloseRef.current(),
      actions: [
        {
          label: "取消",
          tone: "ghost" as const,
          disabled: busy,
          onClick: () => onCloseRef.current(),
        },
        {
          label: confirmLabel,
          tone: (danger ? "danger" : "primary") as "danger" | "primary",
          disabled: busy,
          busy,
          onClick: () => onConfirmRef.current(),
        },
      ],
    }),
    [busy, confirmLabel, danger, description, error, title],
  );

  useIslandPromptRegistration(id, prompt);
  return null;
}

export function clearSearchOnEscape(
  event: ReactKeyboardEvent<HTMLElement>,
  value: string,
  onClear: () => void,
): boolean {
  if (
    event.nativeEvent.isComposing ||
    event.key !== "Escape" ||
    !value
  ) {
    return false;
  }
  event.preventDefault();
  event.stopPropagation();
  event.nativeEvent.stopPropagation();
  onClear();
  return true;
}

export function SearchClearButton({
  value,
  onClear,
  label = "清空搜索",
  className,
  disabled,
}: {
  value: string;
  onClear: () => void;
  label?: string;
  className?: string;
  disabled?: boolean;
}) {
  if (!value) return null;
  return (
    <button
      type="button"
      className={cx("search-clear-btn", className)}
      aria-label={label}
      title={label}
      disabled={disabled}
      onMouseDown={(event) => event.preventDefault()}
      onClick={onClear}
    >
      <X size={13} aria-hidden="true" />
    </button>
  );
}

/**
 * Integrated Dynamic Island Toast bridge.
 * Feeds the active toast into SpatialStageContext so CommandBar renders it
 * as an organic luminous lobe attached to the Bottom Dock.
 */
export function Toast({
  message,
  tone,
  action,
  onClose,
}: {
  message: string;
  tone: "success" | "error" | "neutral";
  action?: ToastAction;
  onClose: () => void;
}) {
  const stage = useOptionalSpatialStage();
  const setIslandToast = stage?.setIslandToast;
  const closeRef = useRef(onClose);
  const actionRef = useRef(action);
  const toastIdRef = useRef(Date.now());
  closeRef.current = onClose;
  actionRef.current = action;
  const hasAction = Boolean(action);

  useEffect(() => {
    const timer = window.setTimeout(
      () => closeRef.current(),
      tone === "error" ? 6500 : hasAction ? 6200 : 3800,
    );
    return () => window.clearTimeout(timer);
  }, [message, tone, hasAction]);

  useEffect(() => {
    if (!setIslandToast) return;
    const id = ++toastIdRef.current;
    const currentAction = actionRef.current;
    setIslandToast({
      id,
      message,
      tone,
      action: currentAction
        ? {
            label: currentAction.label,
            onClick: () => {
              closeRef.current();
              void currentAction.onClick();
            },
          }
        : undefined,
      onClose: () => closeRef.current(),
    });
    return () => {
      setIslandToast(null);
    };
  }, [setIslandToast, message, tone, hasAction]);

  if (setIslandToast) return null;

  return createPortal(
    <motion.div
      className={cx("toast", tone)}
      role="status"
      variants={velaToastVariants}
      initial="initial"
      animate="animate"
      exit="exit"
    >
      <span className="toast-icon">
        {tone === "error" ? <AlertCircle size={17} /> : <Check size={17} />}
      </span>
      <span>{message}</span>
      {action && (
        <button
          type="button"
          className="toast-action"
          onClick={() => {
            closeRef.current();
            void action.onClick();
          }}
        >
          {action.label}
        </button>
      )}
      <button
        type="button"
        className="toast-close"
        onClick={() => closeRef.current()}
        aria-label="关闭提示"
      >
        <X size={14} />
      </button>
    </motion.div>,
    document.body,
  );
}
