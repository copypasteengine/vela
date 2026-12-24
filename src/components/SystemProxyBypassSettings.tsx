import { useCallback, useEffect, useMemo, useState } from "react";
import { RefreshCw, RotateCcw, ShieldCheck } from "lucide-react";
import { api } from "../api";
import type {
  ActionResult,
  SystemDnsInfo,
  SystemProxyBypassPreferences,
} from "../types";
import { SavedIndicator, useTransientSaved } from "./SettingsFields";
import { Spinner, Switch } from "./ui";

const DEFAULT_PREFS: SystemProxyBypassPreferences = {
  useDefaults: true,
  customEntries: [],
};

/** Suffixes that are always handled by the automatic mode, shown as examples. */
const BUILT_IN_HINT = ".local · .lan · .home.arpa · .internal";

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
  if (entry.length > 253) return `直连条目过长：${entry.slice(0, 32)}…`;
  if (/[\s;,'"`\\]/.test(entry)) {
    return `直连条目「${entry}」不能包含空白、引号、分号或逗号`;
  }
  const host = entry.replace(/^\*\.|^\./, "");
  if (!host) return "请填写域名、*.域名后缀或 IP / 网段";
  if (/[^a-zA-Z0-9._*:/\-\[\]]/.test(entry)) {
    return `直连条目「${entry}」格式不正确`;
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
  const [systemDns, setSystemDns] = useState<SystemDnsInfo | null>(null);
  const [dnsLoading, setDnsLoading] = useState(false);

  const refreshSystemDns = useCallback(async () => {
    setDnsLoading(true);
    try {
      setSystemDns(await api.getSystemDnsInfo());
    } catch {
      setSystemDns(null);
    } finally {
      setDnsLoading(false);
    }
  }, []);

  useEffect(() => {
    if (hidden) return;
    void refreshSystemDns();
  }, [hidden, refreshSystemDns]);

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
  const isDefault = savedUseDefaults && savedCustomEntries.length === 0;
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
      const ok = await onAction("intranet-bypass", async () => {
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

  const servers = systemDns?.servers ?? [];
  const searchDomains = systemDns?.searchDomains ?? [];

  return (
    <section
      className="setting-section system-proxy-bypass-card intranet-direct-card"
      hidden={hidden}
      data-setting-card="intranet-bypass"
    >
      <div className="settings-card-head">
        <span className="settings-card-icon" aria-hidden="true">
          <ShieldCheck size={15} />
        </span>
        <div>
          <h2>内网直连</h2>
          <p>
            公司内网、NAS、打印机等内网服务始终直连，不经过代理。系统代理与 TUN 同时生效。
          </p>
        </div>
        <div className="settings-head-right">
          <SavedIndicator saved={savedPulse} />
        </div>
      </div>

      <div className="settings-item-row intranet-auto-switch">
        <div>
          <span>自动放行本机、局域网和内网域名</span>
          <small>
            推荐开启，无需填写。私有网段、组播与 mDNS、常用内网后缀全部直连；TUN
            下还会自动使用当前网络的 DNS 解析公司域名。关闭后只应用下方手动填写的条目。
          </small>
        </div>
        <Switch
          checked={useDefaults}
          onChange={(checked) => {
            setUseDefaults(checked);
            setError(null);
          }}
          disabled={blocked}
          label="自动放行本机、局域网和内网域名"
        />
      </div>

      <div
        className={`intranet-detected${useDefaults ? "" : " is-manual"}`}
        role="group"
        aria-label="当前网络自动识别结果"
      >
        <div className="intranet-detected-head">
          <div>
            <strong>当前网络</strong>
            <small>
              {useDefaults
                ? "切换 Wi‑Fi 或连接公司 VPN 后自动读取，无需手动抄写 DNS。"
                : "自动识别已暂停，以下信息仅供参考；手动条目仍会生效。"}
            </small>
          </div>
          <button
            type="button"
            className="button ghost tiny intranet-refresh"
            onClick={() => void refreshSystemDns()}
            disabled={dnsLoading}
            aria-label="重新读取当前网络的 DNS"
            title="重新读取当前网络的 DNS"
          >
            {dnsLoading ? <Spinner size={12} /> : <RefreshCw size={12} aria-hidden="true" />}
            刷新
          </button>
        </div>
        <dl className="intranet-facts">
          <div>
            <dt>当前网络 DNS</dt>
            <dd>
              {servers.length ? (
                servers.map((server) => (
                  <code key={server} className="intranet-token is-server">
                    {server}
                  </code>
                ))
              ) : (
                <span className="intranet-empty">未读取到，将直接跟随系统解析</span>
              )}
            </dd>
          </div>
          <div>
            <dt>自动识别的内网域名</dt>
            <dd>
              {searchDomains.length ? (
                searchDomains.map((domain) => (
                  <code key={domain} className="intranet-token">
                    {domain}
                  </code>
                ))
              ) : (
                <span className="intranet-empty">当前网络未下发额外搜索域</span>
              )}
              <span className="intranet-builtin">内置 {BUILT_IN_HINT} 始终生效</span>
            </dd>
          </div>
        </dl>
      </div>

      <label className="field full bypass-textarea-field intranet-extra-field">
        <span>
          还需要额外直连的域名或地址 <em>每行一项，可选</em>
        </span>
        <textarea
          value={text}
          onChange={(event) => {
            setText(event.target.value);
            setError(null);
          }}
          rows={4}
          disabled={blocked}
          aria-label="内网直连额外域名或地址"
          placeholder={"*.corp.company.com\n*.internal.example\n192.168.50.0/24"}
          spellCheck={false}
        />
        <small>
          公司域名不在自动识别范围内时再添加。域名（如{" "}
          <code>*.corp.company.com</code>
          ）会用当前网络 DNS 解析并直连；IP 或网段（如{" "}
          <code>10.88.0.0/16</code>
          ）不进入 TUN。精确域名只匹配该主机，<code>*.域名</code> 匹配其子域名。
        </small>
      </label>

      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}

      <div className="settings-actions bypass-actions">
        <span className="intranet-apply-note">
          {activeSystemProxy ? "当前为系统代理，保存后立即生效" : "保存后对之后的连接生效"}
        </span>
        <button
          type="button"
          className="button ghost small"
          aria-label="恢复默认内网直连名单"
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
          保存直连名单
        </button>
      </div>
    </section>
  );
}
