import { useEffect, useMemo, useState } from "react";
import { RotateCcw, ShieldOff } from "lucide-react";
import { api } from "../api";
import type { ActionResult, SystemProxyBypassPreferences } from "../types";
import { SavedIndicator, useTransientSaved } from "./SettingsFields";
import { Spinner, Switch } from "./ui";

const DEFAULT_PREFS: SystemProxyBypassPreferences = {
  useDefaults: true,
  customEntries: [],
};

function parseLines(raw: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const key = trimmed.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(trimmed);
  }
  return out;
}

function validateEntry(entry: string): string | null {
  if (entry.length > 255) return `忽略条目过长：${entry.slice(0, 32)}…`;
  if (/[\s;,'"`\\]/.test(entry)) {
    return `忽略条目「${entry}」不能包含空白、引号、分号或逗号`;
  }
  return null;
}

export default function SystemProxyBypassSettings({
  preferences = DEFAULT_PREFS,
  busy,
  activeSystemProxy,
  hidden,
  onAction,
}: {
  preferences?: SystemProxyBypassPreferences;
  busy: boolean;
  activeSystemProxy: boolean;
  hidden?: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
}) {
  const savedUseDefaults = preferences.useDefaults ?? true;
  const savedCustomEntries = preferences.customEntries ?? [];
  const savedKey = JSON.stringify({
    useDefaults: savedUseDefaults,
    customEntries: savedCustomEntries,
  });

  const [useDefaults, setUseDefaults] = useState(savedUseDefaults);
  const [text, setText] = useState(savedCustomEntries.join("\n"));
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [savedPulse, markSaved] = useTransientSaved();

  useEffect(() => {
    const next = JSON.parse(savedKey) as SystemProxyBypassPreferences;
    setUseDefaults(next.useDefaults);
    setText((next.customEntries ?? []).join("\n"));
    setError(null);
  }, [savedKey]);

  const parsedEntries = useMemo(() => parseLines(text), [text]);
  const dirty =
    useDefaults !== savedUseDefaults ||
    JSON.stringify(parsedEntries) !== JSON.stringify(savedCustomEntries);
  const isDefault =
    savedUseDefaults && savedCustomEntries.length === 0;
  const blocked = busy || saving;

  const resetDraftTo = (next: SystemProxyBypassPreferences) => {
    setUseDefaults(next.useDefaults);
    setText((next.customEntries ?? []).join("\n"));
    setError(null);
  };

  const commit = async (next: SystemProxyBypassPreferences) => {
    for (const entry of next.customEntries) {
      const problem = validateEntry(entry);
      if (problem) {
        setError(problem);
        return;
      }
    }
    setError(null);
    setSaving(true);
    try {
      const ok = await onAction("system-proxy-bypass", async () => {
        try {
          return await api.setSystemProxyBypass(next);
        } catch (cause) {
          setError(cause instanceof Error ? cause.message : String(cause));
          throw cause;
        }
      });
      if (ok) {
        resetDraftTo(next);
        markSaved();
      }
    } finally {
      setSaving(false);
    }
  };

  const handleRestoreDefaults = () => {
    if (isDefault) {
      resetDraftTo(DEFAULT_PREFS);
      return;
    }
    void commit(DEFAULT_PREFS);
  };

  return (
    <section
      className="setting-section system-proxy-bypass-card"
      hidden={hidden}
      data-setting-card="system-proxy-bypass"
    >
      <div className="settings-card-head">
        <span className="settings-card-icon" aria-hidden="true">
          <ShieldOff size={15} />
        </span>
        <div>
          <h3>系统代理忽略列表</h3>
          <p>
            指定不经过系统代理的本机、内网或企业域名（仅系统代理模式生效
            {activeSystemProxy ? "，保存后立即应用" : ""}）。
          </p>
        </div>
        <div className="settings-head-right">
          <SavedIndicator saved={savedPulse} />
        </div>
      </div>

      <div className="settings-item-row">
        <div>
          <span>默认忽略本机与局域网地址</span>
          <small>
            自动跳过 localhost、127.0.0.0/8、10.0.0.0/8、172.16.0.0/12、192.168.0.0/16、*.local 等内网地址。
          </small>
        </div>
        <Switch
          checked={useDefaults}
          onChange={(checked) => {
            setUseDefaults(checked);
            setError(null);
          }}
          disabled={blocked}
          label="默认忽略本机与局域网地址"
        />
      </div>

      <label className="field full bypass-textarea-field">
        <span>
          自定义忽略条目 <em>每行一项，支持通配符域名或 CIDR</em>
        </span>
        <textarea
          value={text}
          onChange={(event) => {
            setText(event.target.value);
            setError(null);
          }}
          rows={4}
          disabled={blocked}
          aria-label="系统代理自定义忽略列表"
          placeholder={"*.corp.internal\n10.88.0.0/16\nnas.home.arpa"}
        />
        <small>
          Windows 自动转换为分号列表，macOS 写入网络服务忽略域名，Linux 写入 GNOME ignore-hosts；断开或退出时完整还原系统原值。
        </small>
      </label>

      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}

      <div className="settings-actions bypass-actions">
        <button
          type="button"
          className="button ghost small"
          aria-label="恢复默认忽略列表"
          disabled={blocked || (isDefault && !dirty)}
          onClick={handleRestoreDefaults}
        >
          <RotateCcw size={13} aria-hidden="true" />
          恢复默认
        </button>
        <button
          type="button"
          className="button primary small"
          disabled={blocked || !dirty}
          onClick={() =>
            void commit({
              useDefaults,
              customEntries: parsedEntries,
            })
          }
        >
          {saving ? <Spinner size={13} /> : null}
          {activeSystemProxy ? "保存并立即应用" : "保存忽略列表"}
        </button>
      </div>
    </section>
  );
}
