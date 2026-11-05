import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Download, FolderOpen, FolderInput, Globe2, X } from "lucide-react";
import { api } from "../api";
import type { ActionResult, GeoPreferences, GeoStatus } from "../types";
import { formatBytes, formatRelative } from "../utils";
import { Select, Spinner, Switch } from "./ui";

export default function GeoSettings({ busy, onAction, onToast }: {
  busy: boolean; onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
  onToast: (text: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [status, setStatus] = useState<GeoStatus | null>(null);
  const [draft, setDraft] = useState<GeoPreferences | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [localBusy, setLocalBusy] = useState(false);
  const updateStatus = useCallback((next: GeoStatus) => {
    setStatus((current) => current && next.revision < current.revision ? current : next);
  }, []);
  useEffect(() => {
    let active = true;
    const unlisten = listen<GeoStatus>("vela://geo", (event) => { if (active) updateStatus(event.payload); });
    void unlisten.then(() => api.geoStatus()).then((s) => { if (active) { updateStatus(s); setDraft(s.preferences); } }).catch((e) => { if (active) setError(String(e)); });
    return () => { active = false; void unlisten.then((stop) => stop()).catch(() => {}); };
  }, [updateStatus]);
  const savePreferences = async (preferences: GeoPreferences) => {
    const saved = await onAction("geo-settings", () => api.setGeoPreferences(preferences));
    if (saved) setError(null);
    return saved;
  };
  const operate = async (action: () => Promise<GeoStatus>) => {
    setLocalBusy(true); setError(null);
    try { updateStatus(await action()); } catch (e) { setError(String(e)); onToast(String(e), "error"); } finally { setLocalBusy(false); }
  };
  const blocked = busy || localBusy || Boolean(status?.busy);
  return <section className="setting-section geo-settings">
    <div className="settings-card-head"><span className="settings-icon"><Globe2 size={19} /></span><div><h2>IP 归属地资料</h2><p>为“IP 归属国”规则提供目标地址归属信息。</p></div></div>
    <p className="settings-explanation">缺少数据库时，订阅和节点仍可正常导入，IP 归属国规则会保留并暂停。先连接代理，再选择“当前 Vela 连接”下载；节点出口地区核验不依赖此文件。</p>
    {!draft ? <p role="status">{error || "正在读取数据库状态…"}</p> : <>
      <div className="form-grid">
        <div className="field"><span>使用方式</span><Select ariaLabel="GeoIP 使用方式" value={draft.enabled ? "onDemand" : "off"} onChange={(v) => setDraft({ ...draft, enabled: v === "onDemand" })} options={[{ value: "onDemand", label: "按需使用 · 推荐" }, { value: "off", label: "关闭 · 暂停相关规则" }]} disabled={blocked} /></div>
        <div className="field"><span>下载通道</span><Select ariaLabel="GeoIP 下载通道" value={draft.viaProxy ? "proxy" : "direct"} onChange={(v) => setDraft({ ...draft, viaProxy: v === "proxy" })} options={[{ value: "direct", label: "直连" }, { value: "proxy", label: "当前 Vela 连接" }]} disabled={blocked} /></div>
        <details className="field full"><summary>自定义下载来源</summary><label className="field"><span>下载源</span><input value={draft.url} onChange={(e) => setDraft({ ...draft, url: e.target.value })} disabled={blocked} spellCheck={false} /><small>默认来源通常无需修改。</small></label></details>
      </div>
      <div className="inline-field compact-inline"><div><span>自动更新</span><small>启用后检查文件，每 7 天更新一次；失败保留有效旧库。</small></div><Switch checked={draft.autoUpdate} onChange={(v) => setDraft({ ...draft, autoUpdate: v })} disabled={blocked} label="自动更新 GeoIP" /></div>
      <div className="settings-rows">
        <div><span>来源</span><strong title={status?.source || undefined}>{status?.source || (status?.available ? "应用管理的本地文件" : "—")}</strong></div>
        <div><span>数据库</span><strong>{status?.available ? status.databaseType : "尚未准备"}</strong></div>
        <div><span>文件大小</span><strong>{status?.available ? formatBytes(status.size) : "—"}</strong></div>
        <div><span>构建时间</span><strong>{status?.builtAt ? new Date(status.builtAt).toLocaleDateString() : "—"}</strong></div>
        <div><span>本地更新</span><strong>{status?.updatedAt ? formatRelative(status.updatedAt) : "—"}</strong></div>
      </div>
      {status?.busy && <div className="resource-progress" role="status"><Spinner /><span>正在下载 {formatBytes(status.received)}{status.total ? ` / ${formatBytes(status.total)}` : ""}</span><button className="text-button" onClick={() => void api.cancelGeo()}><X size={13} />取消</button></div>}
      {status?.pendingApply && <p className="settings-explanation" role="status">数据库已保存，等待当前核验完成或路由恢复后自动应用。</p>}
      {(error || status?.error) && <div className="form-error" role="alert">{error || status?.error}</div>}
      <div className="settings-actions">
        <button className="button subtle tiny" disabled={blocked} onClick={() => void savePreferences(draft)}>保存设置</button>
        <button className="button subtle tiny" disabled={blocked} onClick={() => void operate(async () => {
          const downloadPreferences = { ...draft, enabled: status?.preferences.enabled ?? draft.enabled };
          if (JSON.stringify(downloadPreferences) !== JSON.stringify(status?.preferences)) { if (!await savePreferences(downloadPreferences)) return await api.geoStatus(); }
          return api.downloadGeo();
        })}><Download size={14} />{status?.available ? "下载更新" : "立即下载"}</button>
        <button className="button subtle tiny" disabled={blocked} onClick={() => void operate(api.importGeo)}><FolderInput size={14} />导入本地数据库</button>
        <button className="button subtle tiny" onClick={() => void api.openGeoDir().catch((e) => onToast(String(e), "error"))}><FolderOpen size={14} />打开目录</button>
      </div>
      <small className="settings-explanation">数据库就绪后，按需使用的规则会自动尝试应用到当前连接；已关闭的 GeoIP 保持关闭。支持 MMDB 和兼容 MetaDB。下载失败保留有效旧文件。</small>
    </>}
  </section>;
}
