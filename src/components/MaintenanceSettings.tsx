import { useRef } from "react";
import { RefreshCw } from "lucide-react";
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
  // Accumulate edits made in quick succession: each queued save carries every
  // earlier pending change instead of re-sending the stale `preferences` prop.
  const pendingRef = useRef<Partial<MaintenancePreferences>>({});
  const inflightRef = useRef(0);
  const save = (patch: Partial<MaintenancePreferences>) => {
    pendingRef.current = { ...pendingRef.current, ...patch };
    const merged = { ...preferences, ...pendingRef.current };
    inflightRef.current += 1;
    return onAction("maintenance", () => api.setMaintenancePreferences(merged))
      .then((ok) => {
        if (ok) markSaved();
        return ok;
      })
      .finally(() => {
        inflightRef.current -= 1;
        if (inflightRef.current === 0) pendingRef.current = {};
      });
  };
  return (
    <section className="setting-section maintenance-settings">
      <div className="settings-card-head">
        <span className="settings-card-icon" aria-hidden="true">
          <RefreshCw size={15} />
        </span>
        <div>
          <h2>订阅与出口更新</h2>
          <p>后台定期更新订阅并复核节点真实出口。</p>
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
          <small>后台检查周期。</small>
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
          <small>定期核对出口地区与 IP；关闭后连接时仍会核验。</small>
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
          <small>后台复核不影响使用，异常节点自动避让。</small>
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
