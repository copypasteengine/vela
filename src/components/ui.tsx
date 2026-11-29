import {
  useEffect,
  useId,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { AlertCircle, Check, ChevronDown, LoaderCircle, X } from "lucide-react";
import { useGlideIndicator } from "../hooks/useGlideIndicator";
import { cx, latencyTone } from "../utils";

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
  const glide = useGlideIndicator(groupRef, "button.active", [activeKey]);

  return (
    <div
      ref={groupRef}
      className={cx("hz0-glide-group", className)}
      role={role}
      aria-label={ariaLabel}
    >
      <i
        className="hz0-glide-pill"
        aria-hidden="true"
        style={{
          width: `${glide.width}px`,
          transform: `translate3d(${glide.left}px, 0, 0)`,
          opacity: glide.visible ? 1 : 0,
        }}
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
  onChange: (value: boolean) => void;
  disabled?: boolean;
  label: string;
  title?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      title={title}
      disabled={disabled}
      className={cx("switch", checked && "on")}
      onClick={() => onChange(!checked)}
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
  const listId = useId();
  const selectedIndex = options.findIndex((option) => option.value === value);
  const selected = selectedIndex >= 0 ? options[selectedIndex] : null;

  const show = () => {
    if (disabled || !triggerRef.current) return;
    setRect(triggerRef.current.getBoundingClientRect());
    setActiveIndex(selectedIndex >= 0 ? selectedIndex : 0);
    setOpen(true);
  };

  const close = () => setOpen(false);

  const choose = (index: number) => {
    const option = options[index];
    if (!option || option.disabled) return;
    onChange(option.value);
    close();
    triggerRef.current?.focus();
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
      close();
    };
    const onResize = () => close();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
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
  }, [open]);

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

  const placeAbove = rect
    ? rect.bottom + 280 > window.innerHeight && rect.top > 300
    : false;
  const menuWidth = Math.min(
    Math.max(rect?.width ?? 0, 180),
    window.innerWidth - 32,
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
      {open &&
        rect &&
        createPortal(
          <div
            ref={menuRef}
            id={listId}
            className="ui-select-menu"
            role="listbox"
            aria-label={ariaLabel}
            style={{
              left: Math.max(
                16,
                Math.min(rect.left, window.innerWidth - menuWidth - 16),
              ),
              width: menuWidth,
              top: placeAbove ? undefined : rect.bottom + 6,
              bottom: placeAbove
                ? window.innerHeight - rect.top + 6
                : undefined,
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
          </div>,
          document.body,
        )}
    </div>
  );
}

export function Modal({
  title,
  eyebrow,
  description,
  children,
  footer,
  onClose,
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
  wide?: boolean;
  className?: string;
  style?: CSSProperties;
}) {
  const dialogRef = useRef<HTMLDivElement>(null);
  const closeRef = useRef(onClose);
  // Capture before children auto-focus during the commit phase.
  const [previousFocus] = useState(() =>
    document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null,
  );
  closeRef.current = onClose;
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
    const field = dialogRef.current?.querySelector<HTMLElement>(
      "input:not(:disabled), textarea:not(:disabled)",
    );
    if (!dialogRef.current?.contains(document.activeElement)) {
      (field ?? focusable()[0] ?? dialogRef.current)?.focus();
    }
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (event.defaultPrevented) return;
        event.preventDefault();
        closeRef.current();
      }
      if (event.key !== "Tab") return;
      const items = focusable();
      const first = items[0],
        last = items[items.length - 1];
      if (!first) {
        event.preventDefault();
        dialogRef.current?.focus();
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
      if (previousFocus?.isConnected) previousFocus.focus();
    };
  }, []);

  return createPortal(
    <div className="modal-backdrop" role="presentation" onMouseDown={onClose}>
      <div
        ref={dialogRef}
        tabIndex={-1}
        className={cx("modal", wide && "modal-wide", className)}
        style={style}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onMouseDown={(event) => event.stopPropagation()}
      >
        <header className="modal-header">
          <div>
            {eyebrow && <div className="eyebrow">{eyebrow}</div>}
            <h2>{title}</h2>
            {description && <p>{description}</p>}
          </div>
          <button
            className="icon-button"
            type="button"
            onClick={onClose}
            aria-label="关闭"
          >
            <X size={18} />
          </button>
        </header>
        <div className="modal-body">{children}</div>
        {footer && <footer className="modal-footer">{footer}</footer>}
      </div>
    </div>,
    document.body,
  );
}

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
  return (
    <Modal
      title={title}
      description={description}
      onClose={onClose}
      footer={
        <>
          <button className="button ghost" type="button" onClick={onClose}>
            取消
          </button>
          <button
            className={cx("button", danger ? "danger" : "primary")}
            type="button"
            disabled={busy}
            onClick={onConfirm}
          >
            {busy ? (
              <Spinner />
            ) : danger ? (
              <AlertCircle size={16} />
            ) : (
              <Check size={16} />
            )}
            {confirmLabel}
          </button>
        </>
      }
    >
      {error ? <div className="form-error" role="alert">{error}</div> : <div className="confirm-spacer" />}
    </Modal>
  );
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

export function Toast({
  message,
  tone,
  onClose,
}: {
  message: string;
  tone: "success" | "error" | "neutral";
  onClose: () => void;
}) {
  const closeRef = useRef(onClose);
  closeRef.current = onClose;

  useEffect(() => {
    const timer = window.setTimeout(
      () => closeRef.current(),
      tone === "error" ? 6500 : 3800,
    );
    return () => window.clearTimeout(timer);
  }, [message, tone]);
  return createPortal(
    <div className={cx("toast", tone)} role="status">
      <span className="toast-icon">
        {tone === "error" ? <AlertCircle size={17} /> : <Check size={17} />}
      </span>
      <span>{message}</span>
      <button
        type="button"
        className="toast-close"
        onClick={onClose}
        aria-label="关闭提示"
      >
        <X size={14} />
      </button>
    </div>,
    document.body,
  );
}
