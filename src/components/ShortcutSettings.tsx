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
    <p className="settings-explanation">默认关闭，留空表示禁用。填写组合键，例如 Ctrl+Shift+V；macOS 可用 Command，跨系统组合可用 CmdOrCtrl。保存时检查系统占用冲突。</p>
    <p className="settings-explanation">Wayland 使用桌面 GlobalShortcuts 门户，保存时可能弹出系统授权窗口。系统可以调整实际按键，以下方生效列表为准；X11 使用原生注册。</p>
    {status?.backend === "desktop-portal" && <ul>{status.assigned?.map(value => <li key={value}>{value}</li>)}</ul>}
    {status && !status.available && <p className="form-note">当前桌面会话不支持全局快捷键。请安装匹配桌面的 GlobalShortcuts 门户，或使用 X11；仍可通过托盘操作。</p>}
    {error && <div role="alert" className="form-error">{error}</div>}
    {message && <p role="status" className="settings-explanation">{message}</p>}
    {labels.map(([key, label]) => <label className="field" key={key}><span>{label}</span><input value={draft[key]} maxLength={99} autoComplete="off" placeholder="未设置" disabled={busy || !status?.available} onChange={event => setDraft({ ...draft, [key]: event.target.value })} /></label>)}
    <div className="settings-actions"><button className="button primary" disabled={busy || !status?.available} onClick={() => void save()}>{busy ? "正在保存…" : "保存快捷键"}</button><button className="button subtle" disabled={busy || !status?.available} onClick={() => { setDraft({ show: "", connection: "", policy: "" }); setMessage("已清空草稿，保存后禁用快捷键"); }}>清空全部</button></div>
  </section>;
}
