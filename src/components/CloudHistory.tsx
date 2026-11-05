import { useEffect, useState } from "react";
import { api } from "../api";
import type { CloudHistoryItem, SyncProvider, SyncStatus } from "../types";
import { Modal, Select, Spinner } from "./ui";
export default function CloudHistory({ provider, status, onClose, onStatus, onPreview, onUpgrade }: {
  provider: SyncProvider; status: SyncStatus; onClose: () => void;
  onStatus: (status: SyncStatus) => void; onPreview: (status: SyncStatus) => void; onUpgrade: () => void;
}) {
  const [items, setItems] = useState<CloudHistoryItem[]>([]);
  const [keep, setKeep] = useState(String(status.history?.keep ?? 50));
  const [customKeep, setCustomKeep] = useState(![20, 50, 100, 200].includes(status.history?.keep ?? 50));
  const [count, setCount] = useState(20);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => { let active = true; void api.cloudHistory(provider).then(next => { if (active) setItems(next); }).catch(e => { if (active) setError(String(e)); }).finally(() => { if (active) setBusy(false); }); return () => { active = false; }; }, [provider]);
  const run = async (action: () => Promise<void>) => { if (busy) return; setBusy(true); setError(null); try { await action(); } catch (e) { setError(String(e)); } finally { setBusy(false); } };
  return <Modal title="云端历史" description="需要时可以预览旧配置，再决定是否恢复。恢复会生成新版本。" onClose={() => { if (!busy) onClose(); }}>
    {error && <p className="form-error" role="alert">{error}</p>}
    {status.history ? <details><summary>自动保留最近 {status.history.keep} 份 · 重要版本额外保留</summary>
      <p className="settings-explanation">保留数量在所有设备间共用。有冲突时暂停整理；超出的旧文件至少等待 7 天后清理。</p>
      <div className="field"><span>想保留多少次修改记录</span><Select ariaLabel="云端历史保留方式" value={customKeep ? "custom" : keep} disabled={busy} options={[{value:"20",label:"最近 20 次 · 少占空间"},{value:"50",label:"最近 50 次 · 推荐"},{value:"100",label:"最近 100 次"},{value:"200",label:"最近 200 次"},{value:"custom",label:"自己填写次数…"}]} onChange={value => { setCustomKeep(value === "custom"); if (value !== "custom") setKeep(value); }} /><small>每次配置有修改并成功同步，才会增加一份记录；反复点击同步不会重复保存。需要长期留存的配置可标为“重要”。</small></div>
      {customKeep && <label className="field"><span>保留次数</span><input type="number" aria-label="云端历史保留份数" value={keep} min={1} max={10000} disabled={busy} onChange={e => setKeep(e.target.value)} /><small>填写 1 至 10000；这是配置版本的份数，不是保留天数。</small></label>}
      <div className="settings-actions"><button className="button primary" disabled={busy || !/^\d+$/.test(keep) || Number(keep) < 1 || Number(keep) > 10000 || Number(keep) === status.history.keep} onClick={() => void run(async () => onStatus(await api.setHistoryRetention(provider, Number(keep))))}>保存</button></div>
      {status.history.pendingCleanup > 0 && <p className="settings-explanation">有 {status.history.pendingCleanup} 份旧文件等待清理，不影响当前配置。</p>}
    </details> : <div><p className="settings-explanation">这是旧版配置库。开启自动管理后，会把当前配置放入新目录，默认保留最近 50 份；旧目录和全部历史完整保留。其他设备需更新同步目录。</p><button className="button subtle" disabled={busy} onClick={onUpgrade}>开启历史自动管理</button></div>}
    {busy && <p role="status"><Spinner />正在处理…</p>}
    {!busy && !items.length && <p className="settings-explanation">暂无云端历史。首次同步后会自动保存。</p>}
    {items.slice(0, count).map(item => <div className="snapshot-row" key={item.version.id}><span>{new Date(item.version.createdAt).toLocaleString()}{item.protected ? " · 重要版本" : ""}</span><div className="settings-actions">
      {status.history && <button className="button subtle tiny" disabled={busy} onClick={() => void run(async () => { if (item.protected) await api.unprotectCloudVersion(provider, item.version.id); else await api.protectCloudVersion(provider, item.version.id); setItems(await api.cloudHistory(provider)); onStatus(await api.syncStatus()); })}>{item.protected ? "取消重要标记" : "设为重要"}</button>}
      <button className="button subtle tiny" disabled={busy} onClick={() => void run(async () => onPreview(await api.previewCloudVersion(provider, item.version.id)))}>预览</button></div></div>)}
    {items.length > count && <button className="button subtle" disabled={busy} onClick={() => setCount(n => n + 20)}>查看更多</button>}
  </Modal>;
}
