import { useEffect, useState, type KeyboardEvent } from "react";
import { api } from "../api";
import { X } from "lucide-react";
import type { ShortcutPreferences, ShortcutStatus } from "../types";

const labels: [keyof ShortcutPreferences, string][] = [["show", "显示主窗口"], ["connection", "连接 / 断开（连接中则取消）"], ["policy", "轮换路由模式（分流 → 全局 → 直连）"]];
export default function ShortcutSettings({ platform }: { platform: string }) {
  const [status, setStatus] = useState<ShortcutStatus | null>(null);
  const [draft, setDraft] = useState<ShortcutPreferences>({ show: "", connection: "", policy: "" });
  const [recording, setRecording] = useState<keyof ShortcutPreferences | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  useEffect(() => { let active = true; void api.shortcuts().then(value => { if (active) { setStatus(value); setDraft(value.preferences); setError(value.error); } }).catch(cause => { if (active) setError(String(cause)); }); return () => { active = false; }; }, []);
  useEffect(() => {
    let active = true; let timer: ReturnType<typeof setTimeout>;
    const poll = async () => { try { const next = await api.shortcuts(); if (active) { setStatus(next); if (next.error) setError(next.error); } } catch { /* explicit save reports errors */ } finally { if (active) timer = setTimeout(() => void poll(), 2000); } };
    timer = setTimeout(() => void poll(), 2000);
    return () => { active = false; clearTimeout(timer); };
  }, []);
  const save = async () => {
    if (busy) return; setBusy(true); setError(null); setMessage(null);
    try { const value = await api.setShortcuts(draft); setStatus(value); setDraft(value.preferences); setMessage(`已保存，${value.activeCount} 个快捷键生效`); }
    catch (cause) { setError(String(cause)); void api.shortcuts().then(setStatus).catch(() => {}); }
    finally { setBusy(false); }
  };
  return <section className="setting-section shortcut-settings">
    <div className="settings-card-head"><div><h2>全局快捷键</h2><p>窗口隐藏时也可使用，仅保存在本机。</p></div></div>
    <p className="settings-explanation">点击配置框，再按下组合键。按 Esc 取消录入，点击框内清除按钮可恢复未设置；保存后生效。</p>
    {status?.backend === "desktop-portal" && <p className="settings-explanation">当前桌面会在保存时请求系统授权，系统可能调整实际按键，以下方生效列表为准。</p>}
    {status?.backend === "desktop-portal" && <ul>{status.assigned?.map(value => <li key={value}>{value}</li>)}</ul>}
    {status && !status.available && <p className="form-note">当前桌面会话不支持全局快捷键。请安装匹配桌面的 GlobalShortcuts 门户，或使用 X11；仍可通过托盘操作。</p>}
    {error && <div role="alert" className="form-error">{error}</div>}
    {message && <p role="status" className="settings-explanation">{message}</p>}
    {labels.map(([key, label]) => {
      const record = (event: KeyboardEvent<HTMLInputElement>) => {
        if (event.key === "Tab" || recording !== key) return;
        event.preventDefault(); event.stopPropagation();
        if (event.key === "Escape") { setRecording(null); event.currentTarget.blur(); return; }
        if (["Control", "Alt", "Shift", "Meta"].includes(event.key) || event.repeat || event.nativeEvent.isComposing) return;
        if (!event.ctrlKey && !event.altKey && !event.metaKey) { setError("请同时按住 Ctrl、Alt 或 Command，再按一个键。"); return; }
        const code = event.code;
        if (!/^(Key[A-Z]|Digit[0-9]|F([1-9]|1[0-9]|2[0-4])|Arrow(Up|Down|Left|Right)|Space|Enter|Escape|Backspace|Delete|Insert|Home|End|PageUp|PageDown|Minus|Equal|BracketLeft|BracketRight|Backslash|Semicolon|Quote|Comma|Period|Slash|Backquote)$/.test(code)) { setError("这个按键暂不支持，请换一个组合。"); return; }
        const value = [event.ctrlKey && "Ctrl", event.altKey && "Alt", event.shiftKey && "Shift", event.metaKey && "Super", code].filter(Boolean).join("+");
        setDraft(current => ({ ...current, [key]: value })); setError(null); setMessage(null); setRecording(null); event.currentTarget.blur();
      };
      const display = draft[key].replaceAll("CmdOrCtrl", platform.startsWith("macos") ? "⌘" : "Ctrl").replaceAll("Super", platform.startsWith("macos") ? "⌘" : "Win").replace(/Key([A-Z])/g, "$1").replace(/Digit([0-9])/g, "$1").replaceAll("+", " + ");
      return <div className="field shortcut-field" key={key}>
        <label className="field-label" htmlFor={`shortcut-${key}`}>{label}</label>
        <div className="shortcut-recorder">
          <input id={`shortcut-${key}`} aria-label={`设置${label}快捷键`} readOnly value={recording === key ? "" : display} placeholder={recording === key ? "请按下组合键…" : "未设置"} disabled={busy || !status?.available} onFocus={() => { setRecording(key); setError(null); }} onClick={() => setRecording(key)} onBlur={() => setRecording(null)} onKeyDown={record} />
          {draft[key] && recording !== key && <button type="button" className="shortcut-clear icon-button small" aria-label={`清除${label}快捷键`} title="清除快捷键" disabled={busy || !status?.available} onMouseDown={event => event.preventDefault()} onClick={() => { setDraft(current => ({ ...current, [key]: "" })); setError(null); setMessage(null); }}><X size={14} aria-hidden="true" /></button>}
        </div>
      </div>;
    })}
    <div className="settings-actions"><button className="button primary" disabled={busy || !status?.available} onClick={() => void save()}>{busy ? "正在保存…" : "保存快捷键"}</button><button className="button subtle" disabled={busy || !status?.available} onClick={() => { setDraft({ show: "", connection: "", policy: "" }); setRecording(null); setMessage("已清空草稿，保存后禁用快捷键"); }}>清空全部</button></div>
  </section>;
}
