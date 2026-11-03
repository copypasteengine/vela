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
  return <section className="setting-section maintenance-settings">
    <div className="settings-card-head"><span className="settings-icon"><RefreshCw size={19} /></span><div><h2>订阅与出口更新</h2><p>自动检查订阅，定期核对节点的真实出口。</p></div></div>
    <div className="maintenance-policies"><div className="maintenance-policy">
    <div className="inline-field compact-inline"><div><span>自动刷新订阅</span><small>保留已有设置，仅同步变化的节点与规则。</small></div><Switch checked={preferences.subscriptionsEnabled} onChange={(value) => save({ subscriptionsEnabled: value })} disabled={busy} label="自动刷新订阅" /></div>
    <div className="field"><span>订阅检查间隔</span><Select ariaLabel="订阅检查间隔" value={String(preferences.subscriptionHours)} onChange={(value) => save({ subscriptionHours: Number(value) })} disabled={busy || !preferences.subscriptionsEnabled} options={[...new Set([1, 6, 12, 24, preferences.subscriptionHours])].sort((a, b) => a - b).map((value) => ({ value: String(value), label: `每 ${value} 小时` }))} /></div>
    </div><div className="maintenance-policy">
    <div className="inline-field compact-inline"><div><span>定时复核出口</span><small>核对真实出口，发现域名后端和出口 IP 变化。</small></div><Switch checked={preferences.verificationEnabled} onChange={(value) => save({ verificationEnabled: value })} disabled={busy} label="定时复核出口" /></div>
    <div className="field"><span>出口复核间隔</span><Select ariaLabel="出口复核间隔" value={String(preferences.verificationMinutes)} onChange={(value) => save({ verificationMinutes: Number(value) })} disabled={busy || !preferences.verificationEnabled} options={[...new Set([15, 30, 60, 360, 1440, preferences.verificationMinutes])].sort((a, b) => a - b).map((value) => ({ value: String(value), label: value < 60 ? `每 ${value} 分钟` : `每 ${value / 60} 小时` }))} /></div>
    </div></div>
    <p className="settings-explanation">后台更新时可以继续使用已核验线路，手动操作会优先执行。订阅刷新后会复核出口，日常复核按设置的间隔进行。</p>
    <details className="maintenance-details"><summary>异常时如何处理</summary><p className="settings-explanation">同地区的 IP 变化会安静更新。确认跨区或核验未通过的线路会暂停使用。自动选择时切到同地区候选；固定线路不会擅自替换，无可用线路时阻断相关请求，恢复后提示自动消失。关闭定时复核后，连接和线路切换仍会检查实际出口。失败重试会等待，手动核验可立即开始。</p></details>
  </section>;
}
