import { useEffect, useState } from "react";
import { api } from "../api";
import type { ShortcutPreferences, ShortcutStatus } from "../types";

const labels: [keyof ShortcutPreferences, string][] = [["show", "显示主窗口"], ["connection", "连接 / 断开（连接中则取消）"], ["policy", "轮换路由模式（分流 → 全局 → 直连）"]];
export default function ShortcutSettings() {
  const [status, setStatus] = useState<ShortcutStatus | null>(null);
  const [draft, setDraft] = useState<ShortcutPreferences>({ show: "", connection: "", policy: "" });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  useEffect(() => { let active = true; void api.shortcuts().then(value => { if (active) { setStatus(value); setDraft(value.preferences); setError(value.error); } }).catch(cause => { if (active) setError(String(cause)); }); return () => { active = false; }; }, []);
  const save = async () => {
    if (busy) return; setBusy(true); setError(null); setMessage(null);
    try { const value = await api.setShortcuts(draft); setStatus(value); setDraft(value.preferences); setMessage(`已保存，${value.activeCount} 个快捷键生效`); }
    catch (cause) { setError(String(cause)); void api.shortcuts().then(setStatus).catch(() => {}); }
    finally { setBusy(false); }
  };
  return <section className="setting-section shortcut-settings">
    <div className="settings-card-head"><div><h2>全局快捷键</h2><p>窗口隐藏时也可使用，仅保存在本机。</p></div></div>
    <p className="settings-explanation">默认关闭，留空表示禁用。填写组合键，例如 Ctrl+Shift+V；macOS 可用 Command，跨系统组合可用 CmdOrCtrl。保存时检查系统占用冲突。</p>
    <p className="settings-explanation">Linux 使用 X11 快捷键接口；Wayland 桌面即使启用了 XWayland，也可能无法在原生 Wayland 窗口中触发。</p>
    {status && !status.available && <p className="form-note">当前桌面会话不支持全局快捷键。Linux 需要 X11 / XWayland；仍可通过托盘操作。</p>}
    {error && <div role="alert" className="form-error">{error}</div>}
    {message && <p role="status" className="settings-explanation">{message}</p>}
    {labels.map(([key, label]) => <label className="field" key={key}><span>{label}</span><input value={draft[key]} maxLength={99} autoComplete="off" placeholder="未设置" disabled={busy || !status?.available} onChange={event => setDraft({ ...draft, [key]: event.target.value })} /></label>)}
    <div className="settings-actions"><button className="button primary" disabled={busy || !status?.available} onClick={() => void save()}>{busy ? "正在保存…" : "保存快捷键"}</button><button className="button subtle" disabled={busy || !status?.available} onClick={() => { setDraft({ show: "", connection: "", policy: "" }); setMessage("已清空草稿，保存后禁用快捷键"); }}>清空全部</button></div>
  </section>;
}
