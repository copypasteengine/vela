import { RefreshCw } from "lucide-react";
import { api } from "../api";
import type { ActionResult, MaintenancePreferences } from "../types";
import { Select, Switch } from "./ui";

export default function MaintenanceSettings({ preferences, busy, onAction }: {
  preferences: MaintenancePreferences;
  busy: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
}) {
  const save = (patch: Partial<MaintenancePreferences>) => void onAction("maintenance", () => api.setMaintenancePreferences({ ...preferences, ...patch }));
  return <section className="setting-section">
    <div className="settings-card-head"><span className="settings-icon"><RefreshCw size={19} /></span><div><h2>订阅与出口更新</h2><p>自动检查订阅，定期核对节点的真实出口。</p></div></div>
    <div className="inline-field compact-inline"><div><span>自动刷新订阅</span><small>只更新有变化的配置，保留节点身份、规则开关和有效核验结果。</small></div><Switch checked={preferences.subscriptionsEnabled} onChange={(value) => save({ subscriptionsEnabled: value })} disabled={busy} label="自动刷新订阅" /></div>
    <div className="field"><span>订阅检查间隔</span><Select ariaLabel="订阅检查间隔" value={String(preferences.subscriptionHours)} onChange={(value) => save({ subscriptionHours: Number(value) })} disabled={busy || !preferences.subscriptionsEnabled} options={[...new Set([1, 6, 12, 24, preferences.subscriptionHours])].sort((a, b) => a - b).map((value) => ({ value: String(value), label: `每 ${value} 小时` }))} /></div>
    <div className="inline-field compact-inline"><div><span>定时复核出口</span><small>订阅不变也会复核，及时发现域名后端和出口 IP 变化。</small></div><Switch checked={preferences.verificationEnabled} onChange={(value) => save({ verificationEnabled: value })} disabled={busy} label="定时复核出口" /></div>
    <div className="field"><span>出口复核间隔</span><Select ariaLabel="出口复核间隔" value={String(preferences.verificationMinutes)} onChange={(value) => save({ verificationMinutes: Number(value) })} disabled={busy || !preferences.verificationEnabled} options={[...new Set([15, 30, 60, 360, 1440, preferences.verificationMinutes])].sort((a, b) => a - b).map((value) => ({ value: String(value), label: value < 60 ? `每 ${value} 分钟` : `每 ${value / 60} 小时` }))} /></div>
    <p className="settings-explanation">每次刷新订阅都会安排真实出口检查，即使内容未变。核验最多 4 路并行，后台每批 8 个；IP 未变时复用地区资料，地区资料最长 24 小时重新查询。连接期间还会优先复核各策略正在使用的节点，这项地区保护始终启用。检查失败的节点保留历史资料，但暂停参与路由并在 15 分钟后重试。</p>
  </section>;
}
