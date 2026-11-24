import { api } from "../api";
import type { ActionResult, MaintenancePreferences } from "../types";
import { SavedIndicator, useTransientSaved } from "./SettingsFields";
import { Select, Switch } from "./ui";

export default function MaintenanceSettings({
  preferences,
  busy,
  onAction,
}: {
  preferences: MaintenancePreferences;
  busy: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
}) {
  const [saved, markSaved] = useTransientSaved();
  const save = (patch: Partial<MaintenancePreferences>) => {
    void onAction("maintenance", () =>
      api.setMaintenancePreferences({ ...preferences, ...patch }),
    ).then((ok) => {
      if (ok) markSaved();
    });
  };
  return (
    <section className="setting-section maintenance-settings">
      <div className="settings-card-head">
        <div>
          <h2>订阅与出口更新</h2>
          <p>自动检查订阅并定期核对节点真实出口；同地区 IP 变化静默更新，异常线路自动暂停。</p>
        </div>
        <SavedIndicator saved={saved} />
      </div>
      <div className="settings-item-row">
        <div>
          <span>自动刷新订阅</span>
          <small>保留已有设置，仅同步变化的节点与规则。</small>
        </div>
        <Switch
          checked={preferences.subscriptionsEnabled}
          onChange={(value) => save({ subscriptionsEnabled: value })}
          disabled={busy}
          label="自动刷新订阅"
        />
      </div>
      <div className="settings-item-row">
        <div>
          <span>订阅检查间隔</span>
          <small>后台检查周期，手动刷新不受限制。</small>
        </div>
        <div className="settings-row-select">
          <Select
            ariaLabel="订阅检查间隔"
            value={String(preferences.subscriptionHours)}
            onChange={(value) => save({ subscriptionHours: Number(value) })}
            disabled={busy || !preferences.subscriptionsEnabled}
            options={[...new Set([1, 6, 12, 24, preferences.subscriptionHours])]
              .sort((a, b) => a - b)
              .map((value) => ({ value: String(value), label: `每 ${value} 小时` }))}
          />
        </div>
      </div>
      <div className="settings-item-row">
        <div>
          <span>定时复核出口</span>
          <small>周期性核对出口地区与 IP 变化；关闭后连接与切换时仍会自动核验。</small>
        </div>
        <Switch
          checked={preferences.verificationEnabled}
          onChange={(value) => save({ verificationEnabled: value })}
          disabled={busy}
          label="定时复核出口"
        />
      </div>
      <div className="settings-item-row">
        <div>
          <span>出口复核间隔</span>
          <small>后台检测时已核验线路可正常使用，跨区或失效节点会自动避让。</small>
        </div>
        <div className="settings-row-select">
          <Select
            ariaLabel="出口复核间隔"
            value={String(preferences.verificationMinutes)}
            onChange={(value) => save({ verificationMinutes: Number(value) })}
            disabled={busy || !preferences.verificationEnabled}
            options={[...new Set([15, 30, 60, 360, 1440, preferences.verificationMinutes])]
              .sort((a, b) => a - b)
              .map((value) => ({
                value: String(value),
                label: value < 60 ? `每 ${value} 分钟` : `每 ${value / 60} 小时`,
              }))}
          />
        </div>
      </div>
    </section>
  );
}
