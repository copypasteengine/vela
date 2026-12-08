import { useCallback, useEffect, useId, useRef, useState } from "react";
import { Check, X } from "lucide-react";
import { cx } from "../utils";
import { Select } from "./ui";

export function useTransientSaved(durationMs = 1600): [boolean, () => void] {
  const [saved, setSaved] = useState(false);
  const timer = useRef<number | null>(null);
  useEffect(() => () => {
    if (timer.current !== null) window.clearTimeout(timer.current);
  }, []);
  const markSaved = useCallback(() => {
    setSaved(true);
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setSaved(false), durationMs);
  }, [durationMs]);
  return [saved, markSaved];
}

export function SavedIndicator({ saved }: { saved: boolean }) {
  if (!saved) return null;
  return (
    <span className="settings-saved-pill" role="status" aria-live="polite">
      <Check size={11.5} aria-hidden="true" />
      已生效
    </span>
  );
}

export function TextEntries({
  label,
  values,
  onChange,
  onCommit,
  onEnterCommit,
  onBlurCommit,
  onRemoveCommit,
  disabled,
  addDisabled,
  placeholder,
  errors = [],
  max = 8,
}: {
  label: string;
  values: string[];
  onChange: (values: string[]) => void;
  onCommit?: (values: string[]) => void;
  onEnterCommit?: (values: string[]) => void;
  onBlurCommit?: (values: string[]) => void;
  onRemoveCommit?: (values: string[]) => void;
  disabled: boolean;
  addDisabled?: boolean;
  placeholder?: string;
  errors?: (string | undefined)[];
  max?: number;
}) {
  const id = useId();
  return (
    <div className="settings-entry-list">
      {values.map((value, index) => (
        <div className="field settings-entry" key={index}>
          <label className="field-label" htmlFor={`${id}-input-${index}`}>
            {label} {index + 1}
          </label>
          <div className="settings-input-row">
            <input
              id={`${id}-input-${index}`}
              aria-label={`${label} ${index + 1}`}
              value={value}
              disabled={disabled}
              placeholder={placeholder}
              spellCheck={false}
              aria-invalid={Boolean(errors[index])}
              aria-describedby={errors[index] ? `${id}-${index}` : undefined}
              onChange={(e) =>
                onChange(values.map((v, i) => (i === index ? e.target.value : v)))
              }
              onBlur={(e) => {
                const next = values.map((v, i) =>
                  i === index ? e.currentTarget.value : v,
                );
                (onBlurCommit ?? onCommit)?.(next);
              }}
              onKeyDown={(e) => {
                if (e.nativeEvent.isComposing || e.key !== "Enter") return;
                e.preventDefault();
                const next = values.map((v, i) =>
                  i === index ? e.currentTarget.value : v,
                );
                (onEnterCommit ?? onCommit)?.(next);
              }}
            />
            <button
              type="button"
              className="icon-button settings-remove"
              aria-label={`移除${label} ${index + 1}`}
              title="移除这个地址"
              disabled={disabled}
              onClick={() => {
                const next = values.filter((_, i) => i !== index);
                onChange(next);
                (onRemoveCommit ?? onCommit)?.(next);
              }}
            >
              <X size={15} aria-hidden="true" />
            </button>
          </div>
          {errors[index] && (
            <small className="field-error" id={`${id}-${index}`}>
              {errors[index]}
            </small>
          )}
        </div>
      ))}
      <button
        type="button"
        className="text-button"
        disabled={(addDisabled ?? disabled) || values.length >= max}
        onClick={() => onChange([...values, ""])}
      >
        添加{label}
      </button>
    </div>
  );
}

export function website(value: string) {
  const text = value.trim();
  if (/^https?:\/\//i.test(text)) {
    try { const url = new URL(text); if (!url.username && !url.password) return url.hostname.replace(/\.$/, "").toLowerCase(); } catch { /* keep the draft for validation */ }
  }
  return text.replace(/\.$/, "").toLowerCase();
}
export function validIp(value: string) {
  if (value.includes(":")) { try { return new URL(`http://[${value}]/`).hostname.startsWith("["); } catch { return false; } }
  const parts = value.split(".");
  return parts.length === 4 && parts.every(s => /^\d+$/.test(s) && String(Number(s)) === s && Number(s) <= 255);
}
export function validDomain(value: string) {
  const host = value.replace(/^[+*]\./, "");
  return host.length > 0 && host.length <= 253 && !validIp(host) && host.split(".").every(s => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i.test(s));
}
export function DomainEntry({
  label,
  value,
  onChange,
  onCommit,
  onEnterCommit,
  onBlurCommit,
  onScopeChangeCommit,
  disabled,
  error,
  scope = true,
  onRemove,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  onCommit?: (value: string) => void;
  onEnterCommit?: (value: string) => void;
  onBlurCommit?: (value: string) => void;
  onScopeChangeCommit?: (value: string) => void;
  disabled: boolean;
  error?: string;
  scope?: boolean;
  onRemove?: () => void;
}) {
  const id = useId();
  const prefix = value.startsWith("+.") ? "+." : value.startsWith("*.") ? "*." : "";
  const host = value.slice(prefix.length);
  return (
    <div className={cx("domain-entry", !scope && "no-scope")}>
      <div className="field">
        <label className="field-label" htmlFor={`${id}-input`}>
          {label}
        </label>
        <div className="settings-input-row">
          <input
            id={`${id}-input`}
            aria-label={label}
            value={host}
            disabled={disabled}
            placeholder="例如 home.example，也可以粘贴网址"
            spellCheck={false}
            aria-invalid={Boolean(error)}
            aria-describedby={error ? id : undefined}
            onChange={(e) => onChange(prefix + e.target.value)}
            onBlur={(e) => {
              const normalized = prefix + website(e.currentTarget.value);
              onChange(normalized);
              (onBlurCommit ?? onCommit)?.(normalized);
            }}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.key !== "Enter") return;
              e.preventDefault();
              const normalized = prefix + website(e.currentTarget.value);
              onChange(normalized);
              (onEnterCommit ?? onCommit)?.(normalized);
            }}
          />
          {onRemove && (
            <button
              type="button"
              className="icon-button settings-remove"
              aria-label={`移除${label}`}
              title="移除这个条目"
              disabled={disabled}
              onClick={onRemove}
            >
              <X size={15} aria-hidden="true" />
            </button>
          )}
        </div>
        {error && (
          <small className="field-error" id={id}>
            {error}
          </small>
        )}
      </div>
      {scope && (
        <div className="field">
          <span>包含哪些网站</span>
          <Select
            ariaLabel={`${label} 匹配范围`}
            value={prefix}
            disabled={disabled}
            onChange={(next) => {
              const updated = next + host;
              onChange(updated);
              (onScopeChangeCommit ?? onCommit)?.(updated);
            }}
            options={[
              { value: "+.", label: "这个域名及所有子域名" },
              { value: "", label: "仅这个域名" },
              { value: "*.", label: "仅一级子域名" },
            ]}
          />
        </div>
      )}
    </div>
  );
}
export function focusInvalid(form: HTMLFormElement | null) {
  requestAnimationFrame(() => {
    const field = form?.querySelector<HTMLElement>('[aria-invalid="true"]');
    if (!field) return;
    field.focus();
  });
}
