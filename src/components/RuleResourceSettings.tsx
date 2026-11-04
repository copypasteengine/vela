import { useEffect, useState } from "react";
import { api } from "../api";
import type { ActionResult, RuleResource, RuleResourceInput } from "../types";
import { dateTime } from "../utils";
import { ConfirmDialog, Select } from "./ui";

export default function RuleResourceSettings({ busy, onAction }: { busy: boolean; onAction: (key: string, action: () => Promise<ActionResult>) => Promise<boolean> }) {
  const [resources, setResources] = useState<RuleResource[]>([]);
  const [draft, setDraft] = useState<RuleResourceInput>({ name: "", behavior: "domain", format: "yaml", url: "", content: "" });
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<RuleResource | null>(null);
  useEffect(() => { let active = true; void api.ruleResources().then(value => { if (active) setResources(value); }).catch(cause => { if (active) setError(String(cause)); }); return () => { active = false; }; }, []);
  const run = async (action: () => Promise<ActionResult>, clear = false) => {
    if (working || busy) return; setWorking(true); setError(null);
    try {
      const ok = await onAction("rule-resource", async () => { try { return await action(); } catch (cause) { setError(String(cause)); throw cause; } });
      if (ok) { setResources(await api.ruleResources()); setDeleting(null); if (clear) setDraft({ name: "", behavior: "domain", format: "yaml", url: "", content: "" }); }
    } catch (cause) { setError(String(cause)); } finally { setWorking(false); }
  };
  const disabled = working || busy;
  return <section className="setting-section rule-resource-settings">
    <div className="settings-card-head"><div><h2>规则资源</h2><p>管理 RULE-SET 与 GEOSITE 的本地快照，支持配置备份和云同步。</p></div></div>
    {error && <div role="alert" className="form-error">{error}</div>}
    <p className="settings-explanation">订阅引用的资源随订阅刷新；新建 GEOSITE 规则时自动下载所需分类。下载、验证或应用失败会保留旧配置。MRS 和本地路径引用暂不支持。</p>
    {resources.length === 0 ? <p className="settings-explanation">尚未导入规则资源。</p> : <ul className="rule-resource-list">{resources.map(resource => <li key={resource.id}>
      <div><strong>{resource.name}</strong><small>{resource.behavior} · {resource.entries.toLocaleString()} 条 · {resource.references} 处引用 · {dateTime(resource.updatedAt)}</small></div>
      <div className="settings-actions"><button className="button subtle small" disabled={disabled || !resource.refreshable} onClick={() => void run(() => api.refreshRuleResource(resource.id))} aria-label={`刷新 ${resource.name}`}>刷新</button><button className="button subtle small" disabled={disabled || resource.references > 0} title={resource.references ? "请先删除引用此资源的规则或订阅" : undefined} onClick={() => setDeleting(resource)} aria-label={`删除 ${resource.name}`}>删除</button></div>
    </li>)}</ul>}
    <details><summary>导入规则资源</summary>
      <label className="field"><span>名称</span><input value={draft.name} disabled={disabled} maxLength={160} onChange={event => { const value = event.currentTarget.value; setDraft(current => ({ ...current, name: value })); }} /></label>
      <label className="field"><span>规则类型</span><Select value={draft.behavior} onChange={behavior => setDraft(current => ({ ...current, behavior }))} disabled={disabled} options={[{ value: "domain", label: "domain · 域名" }, { value: "ipcidr", label: "ipcidr · IP 网段" }, { value: "classical", label: "classical · 混合规则" }]} /></label>
      <label className="field"><span>资源格式</span><Select value={draft.format} onChange={format => setDraft(current => ({ ...current, format }))} disabled={disabled} options={[{ value: "yaml", label: "YAML · payload 列表" }, { value: "text", label: "Text · 每行一条" }]} /></label>
      <label className="field"><span>下载网址</span><input value={draft.url ?? ""} type="url" disabled={disabled} placeholder="https://…" onChange={event => { const value = event.currentTarget.value; setDraft(current => ({ ...current, url: value })); }} /></label>
      <label className="field"><span>或粘贴内容（优先使用粘贴内容）</span><textarea rows={5} value={draft.content ?? ""} disabled={disabled} placeholder={draft.format === "yaml" ? "payload:\n  - '+.example.com'" : "+.example.com"} onChange={event => { const value = event.currentTarget.value; setDraft(current => ({ ...current, content: value })); }} /></label>
      <button className="button primary" disabled={disabled || !draft.name.trim() || !(draft.url?.trim() || draft.content?.trim())} onClick={() => void run(() => api.addRuleResource(draft), true)}>{working ? "正在验证…" : "验证并导入"}</button>
    </details>
    {deleting && <ConfirmDialog title="删除规则资源" description={`删除未被引用的“${deleting.name}”。`} confirmLabel="删除" busy={disabled} onClose={() => setDeleting(null)} onConfirm={() => void run(() => api.deleteRuleResource(deleting.id))} />}
  </section>;
}
