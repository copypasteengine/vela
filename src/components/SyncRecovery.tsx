import { useState } from "react";
import { api } from "../api";
import type { SyncStatus } from "../types";
import { Modal, Spinner } from "./ui";
export default function SyncRecovery({ onClose, onStatus }: { onClose: () => void; onStatus: (status: SyncStatus) => void }) {
  const [key, setKey] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const run = async (action: () => Promise<void>) => { if (busy) return; setBusy(true); setError(null); setMessage(null); try { await action(); } catch (e) { setError(String(e)); } finally { setBusy(false); } };
  return <Modal title="其他设备与同步恢复" description="日常无需输入密钥。换设备或重装前，请保存一份恢复资料。" onClose={() => { if (!busy) onClose(); }}>
    <p className="settings-explanation">换设备时：先保存恢复资料；在新设备填写同一个云端目录和服务登录信息；再把恢复资料中的密钥填入“使用已有密钥”。这样才能打开同一份配置。恢复资料含解密密钥，请妥善保管。</p>
    <div className="settings-actions"><button className="button primary" disabled={busy} onClick={() => void run(async () => { if (await api.exportSyncRecovery()) setMessage("恢复资料已保存"); })}>保存恢复资料</button><button className="button subtle" disabled={busy} onClick={() => void run(async () => setKey(key ? null : await api.syncRecoveryKey()))}>{key ? "隐藏恢复密钥" : "查看恢复密钥"}</button></div>
    {key && <label className="field"><span>恢复密钥</span><input readOnly value={key} aria-label="恢复密钥" autoComplete="off" onFocus={e => e.target.select()} /><small>不要把密钥发给他人；它可以解密你的云端配置。</small></label>}
    <details><summary>更换同步密钥</summary><p className="settings-explanation">只有怀疑密钥泄露、或确实需要更换时才使用。日常同步和增加设备无需更换。先保存旧恢复资料，再自动创建新配置库和新密钥。旧库完整保留；其他设备需要改用新目录和新密钥。取消文件保存即可取消更换。</p>
      <details><summary>自己设置密码（可选）</summary><label className="field"><span>新密码</span><input type="password" autoComplete="new-password" value={password} disabled={busy} onChange={e => setPassword(e.target.value)} /></label><label className="field"><span>再次输入新密码</span><input type="password" autoComplete="new-password" value={confirmation} disabled={busy} onChange={e => setConfirmation(e.target.value)} /></label></details>
      <button className="button subtle" disabled={busy || Boolean(password && (password.length < 8 || password !== confirmation))} onClick={() => void run(async () => { const next = await api.changeSyncKey(password); onStatus(next); setKey(null); setPassword(""); setConfirmation(""); setMessage(next.message || "已返回同步设置"); })}>保存旧恢复资料并开始更换</button>
    </details>
    {busy && <p role="status"><Spinner />正在处理…</p>}{message && <p role="status" className="form-note">{message}</p>}{error && <p role="alert" className="form-error">{error}</p>}
  </Modal>;
}
