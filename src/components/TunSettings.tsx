import { useEffect, useId, useRef, useState } from "react";
import { api } from "../api";
import type { ActionResult, TunPreferences } from "../types";
import { Select, Spinner } from "./ui";

const defaults: TunPreferences = { mtu: 9000, excludedRoutes: [] };
export default function TunSettings({ preferences = defaults, busy, connected, onAction }: {
  preferences?: TunPreferences; busy: boolean; connected: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
}) {
  const saved = JSON.stringify({ mtu: preferences.mtu, excludedRoutes: preferences.excludedRoutes });
  const [mtu, setMtu] = useState(String(preferences.mtu));
  const [customMtu, setCustomMtu] = useState(![9000, 1500, 1400].includes(preferences.mtu));
  const [routes, setRoutes] = useState(preferences.excludedRoutes.join("\n"));
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const errorRef = useRef<HTMLParagraphElement>(null);
  const id = useId();
  useEffect(() => { const p = JSON.parse(saved) as TunPreferences; setMtu(String(p.mtu)); setCustomMtu(![9000, 1500, 1400].includes(p.mtu)); setRoutes(p.excludedRoutes.join("\n")); setError(null); }, [saved]);
  const blocked = busy || saving;
  const mtuError = !/^\d+$/.test(mtu) || Number(mtu) < 1280 || Number(mtu) > 9000;
  const next = { mtu: Number(mtu), excludedRoutes: routes.split(/\r?\n/).map(s => s.trim()).filter(Boolean) };
  const dirty = JSON.stringify(next) !== saved;
  const save = async () => {
    if (blocked || connected) return;
    setError(null); setSaving(true);
    try {
      const ok = await onAction("tun-settings", async () => {
        try { return await api.setTunPreferences(next); }
        catch (cause) { setError(String(cause)); throw cause; }
      });
      if (!ok) requestAnimationFrame(() => errorRef.current?.focus());
    } finally { setSaving(false); }
  };
  return <details className="tun-settings dns-settings-layout">
    <summary>连接兼容性</summary>
    <p className="settings-explanation">网络正常时无需调整。网页经常卡住、或需要同时使用其他 VPN 时，可尝试下方设置；只影响 TUN 连接。</p>
    <form onSubmit={event => { event.preventDefault(); void save(); }}>
      {error && <p className="form-error" role="alert" tabIndex={-1} ref={errorRef}>{error}</p>}
      <div className="field"><span>网络适配</span><Select ariaLabel="网络适配" value={customMtu ? "custom" : mtu} disabled={blocked} options={[{ value: "9000", label: "默认 · 推荐" }, { value: "1500", label: "标准网络" }, { value: "1400", label: "VPN 兼容" }, { value: "custom", label: "手动设置…" }]} onChange={value => { setCustomMtu(value === "custom"); if (value !== "custom") setMtu(value); }} /><small>调整传输时的数据包大小。无改善时恢复默认即可。</small></div>
      {customMtu && <label className="field"><span>数据包大小（MTU）</span><input aria-label="TUN MTU" type="number" min={1280} max={9000} value={mtu} disabled={blocked} aria-invalid={mtuError} aria-describedby={`${id}-mtu`} onChange={event => setMtu(event.target.value)} />
        <small id={`${id}-mtu`} className={mtuError ? "field-error" : undefined}>{mtuError ? "请输入 1280 至 9000 的整数。" : "默认 9000；遇到分片或 VPN 兼容问题可尝试 1500 或 1400。"}</small></label>}
      <details className="dns-advanced"><summary>让指定地址沿用原来的连接{next.excludedRoutes.length ? ` · ${next.excludedRoutes.length} 条` : ""}</summary><label className="field"><span>不经过 Vela 的地址</span><textarea aria-label="TUN 排除网段" rows={3} value={routes} disabled={blocked} spellCheck={false} placeholder={"192.168.1.10\n10.0.0.0/8"} aria-describedby={`${id}-routes`} onChange={event => { setRoutes(event.target.value); setError(null); }} />
        <small id={`${id}-routes`}>例如公司 VPN 或内网设备的 IP 地址，每行一条，也支持 10.0.0.0/8 这样的网段。Vela 不接管这些地址，保留系统或其他 VPN 的连接方式；最多 128 条。</small></label><p className="settings-explanation">如果还需要通过公司域名访问，请在下方“网站与内网解析”中设置内网 DNS。</p></details>
      {connected && <p className="form-note">请先断开 TUN 连接再保存，重新连接后生效。</p>}
      <div className="settings-actions"><button type="button" className="button subtle" disabled={blocked} onClick={() => { setMtu("9000"); setCustomMtu(false); setRoutes(""); setError(null); }}>恢复默认</button><button className="button primary" disabled={blocked || connected || mtuError || !dirty} type="submit">{saving && <Spinner />}保存兼容性设置</button></div>
    </form>
  </details>;
}
