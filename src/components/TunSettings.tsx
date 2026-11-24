import { useEffect, useRef, useState } from "react";
import { SlidersHorizontal } from "lucide-react";
import { api } from "../api";
import type { ActionResult, TunPreferences } from "../types";
import { Select, Spinner } from "./ui";
import { TextEntries, focusInvalid, validIp } from "./SettingsFields";

const defaults: TunPreferences = { mtu: 9000, excludedRoutes: [] };
// A single device stays an IP in the form, even after backend CIDR normalization.
const displayAddress = (value: string) => value.includes(":") ? value.replace(/\/128$/, "") : value.replace(/\/32$/, "");
function validAddress(value: string) {
  const [address, prefix, extra] = value.trim().split("/");
  return validIp(address) && extra === undefined && (prefix === undefined || (/^\d+$/.test(prefix) && Number(prefix) > 0 && Number(prefix) <= (address.includes(":") ? 128 : 32)));
}
export default function TunSettings({ preferences = defaults, busy, connected, onAction, hidden }: {
  preferences?: TunPreferences; busy: boolean; connected: boolean; hidden?: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
}) {
  const saved = JSON.stringify({ mtu: preferences.mtu, excludedRoutes: preferences.excludedRoutes.map(displayAddress) });
  const [mtu, setMtu] = useState(String(preferences.mtu));
  const [manual, setManual] = useState(![9000, 1500, 1400].includes(preferences.mtu));
  const [routes, setRoutes] = useState(preferences.excludedRoutes.map(displayAddress));
  const [errors, setErrors] = useState<(string | undefined)[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const form = useRef<HTMLFormElement>(null);
  const errorRef = useRef<HTMLParagraphElement>(null);
  useEffect(() => { const p = JSON.parse(saved) as TunPreferences; setMtu(String(p.mtu)); setManual(![9000, 1500, 1400].includes(p.mtu)); setRoutes(p.excludedRoutes); setErrors([]); setError(null); }, [saved]);
  const blocked = busy || saving;
  const mtuError = !/^\d+$/.test(mtu) || Number(mtu) < 1280 || Number(mtu) > 9000;
  const next = { mtu: Number(mtu), excludedRoutes: routes.map(s => s.trim()) };
  const dirty = JSON.stringify(next) !== saved;
  const save = async () => {
    if (blocked || connected) return;
    const invalid = routes.map(v => validAddress(v) ? undefined : "请输入设备 IP，例如 192.168.1.10；整段网络请使用管理员提供的地址和范围。");
    setErrors(invalid); if (invalid.some(Boolean) || mtuError) { focusInvalid(form.current); return; }
    setError(null); setSaving(true);
    try { const ok = await onAction("tun-settings", async () => { try { return await api.setTunPreferences(next); } catch (cause) { setError(String(cause)); throw cause; } }); if (!ok) requestAnimationFrame(() => errorRef.current?.focus()); }
    finally { setSaving(false); }
  };
  const explanation = manual ? "仅在管理员或排障说明给出了数值时填写。不知道填什么时，返回上面的普通选项。" : mtu === "9000" ? "保持原来的连接方式，网络正常时选这个。" : mtu === "1500" ? "尝试用较小的数据包传输，适合能连上但网页或下载经常卡住的情况。保存并重新连接后，再打开原来有问题的网站；无改善可恢复默认。" : "尝试更小的数据包，为另一条 VPN 连接留出空间。它不能自动解决所有 VPN 冲突；保存并重新连接后，检查原来有问题的网站，无改善可恢复默认。";
  return <section className="setting-section tun-settings" hidden={hidden} data-setting-card="tun-compat">
    <div className="settings-card-head"><span className="settings-icon"><SlidersHorizontal size={19} aria-hidden="true" /></span><div><h2>连接兼容性</h2><p>仅在使用 TUN 遇到连接问题时调整。</p></div></div>
    <p className="settings-explanation">只有使用 TUN 连接遇到问题时才需要调整。先选与你遇到的情况相符的一项，保存后重新连接再试。</p>
    <form ref={form} onSubmit={event => { event.preventDefault(); void save(); }}>
      {error && <p className="form-error" role="alert" tabIndex={-1} ref={errorRef}>{error}</p>}
      <div className="field"><span>你遇到的是哪种情况</span><Select ariaLabel="连接遇到的问题" value={manual ? "custom" : mtu} disabled={blocked} options={[{ value: "9000", label: "网络正常 · 保持默认" }, { value: "1500", label: "能连接，但网页或下载经常卡住" }, { value: "1400", label: "同时使用其他 VPN 时卡住" }, { value: "custom", label: "管理员提供了具体数值" }]} onChange={value => { setManual(value === "custom"); if (value !== "custom") setMtu(value); setError(null); }} /><small>{explanation}</small></div>
      {manual && <label className="field"><span>管理员提供的数据包大小（MTU）</span><input aria-label="TUN MTU" type="number" min={1280} max={9000} value={mtu} disabled={blocked} aria-invalid={mtuError} aria-describedby="tun-mtu-help" onChange={event => setMtu(event.target.value)} /><small id="tun-mtu-help">{mtuError ? "请输入 1280 至 9000 的整数。" : "仅影响本机，下次 TUN 连接生效。"}</small></label>}
      <details className="tun-addresses settings-form-group"><summary>内网访问{routes.length ? ` · ${routes.length} 个地址` : ""}</summary>
        <p className="settings-explanation">如果断开 Vela 后就能访问某台内网设备，可把它的 IP 加到这里，让系统或其他 VPN 继续连接它。例如 NAS 的地址是 192.168.1.10，就填写这个 IP。</p>
        <TextEntries label="内网地址" values={routes} onChange={values => { setRoutes(values); setErrors([]); setError(null); }} disabled={blocked} max={128} placeholder="例如 192.168.1.10" errors={errors} />
        <p className="settings-explanation">一条填写一个设备地址，无需编写规则。只有管理员明确给出了整段网络时才粘贴网段，例如 10.0.0.0/8。通过网址访问时，可在“指定网站解析”中选择跟随系统或其他 VPN。</p>
      </details>
      {connected && <p className="form-note">当前正在使用 TUN，请先断开，再保存并重新连接。</p>}
      <div className="settings-actions"><button type="button" className="button subtle" disabled={blocked} onClick={() => { setMtu("9000"); setManual(false); setRoutes([]); setErrors([]); setError(null); }}>恢复默认</button><button className="button primary" disabled={blocked || connected || mtuError || !dirty} type="submit">{saving && <Spinner />}保存兼容性设置</button></div>
    </form>
  </section>;
}
