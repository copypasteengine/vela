import { useEffect, useId, useRef, useState } from "react";
import { api } from "../api";
import type { ActionResult, DnsPreferences, DnsTestResult } from "../types";
import { Spinner } from "./ui";

const defaults: DnsPreferences = {
  bootstrap: ["223.5.5.5", "119.29.29.29"],
  upstreams: ["https://dns.alidns.com/dns-query", "https://doh.pub/dns-query"],
};
const lines = (text: string) => [...new Set(text.split(/\r?\n/).map(s => s.trim()).filter(Boolean))];
type Field = "bootstrap" | "upstreams";

function validate(field: Field, text: string) {
  const values = lines(text);
  if (!values.length || values.length > 8) return "请填写 1 至 8 个地址，每行一个。";
  if (field === "bootstrap") {
    const validIp = (value: string) => {
      if (value.includes(":")) {
        try { return new URL(`http://[${value}]/`).hostname.startsWith("["); } catch { return false; }
      }
      const parts = value.split(".");
      return parts.length === 4 && parts.every(s => /^\d+$/.test(s) && String(Number(s)) === s && Number(s) <= 255);
    };
    if (values.some(value => !validIp(value))) return "请填写 IPv4 或 IPv6 地址，不要包含域名或端口。";
  } else {
    if (values.some(value => {
      try {
        const url = new URL(value);
        return value.length > 2048 || /\s/.test(value) || url.protocol !== "https:" || !url.hostname || url.port === "0" || Boolean(url.username || url.password || url.hash);
      } catch { return true; }
    })) return "请填写 HTTPS DNS 地址，不要包含账号、密码或 # 附加参数。";
  }
  return null;
}

export default function DnsSettings({ preferences, enhanced, busy, onAction }: {
  preferences: DnsPreferences;
  enhanced: boolean;
  busy: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
}) {
  const savedBootstrap = preferences.bootstrap.join("\n");
  const savedUpstreams = preferences.upstreams.join("\n");
  const [bootstrap, setBootstrap] = useState(savedBootstrap);
  const [upstreams, setUpstreams] = useState(savedUpstreams);
  const [errors, setErrors] = useState<Partial<Record<Field, string | null>>>({});
  const [error, setError] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const [results, setResults] = useState<DnsTestResult[] | null>(null);
  useEffect(() => setResults(null), [bootstrap, upstreams]);
  const [saving, setSaving] = useState(false);
  const bootstrapRef = useRef<HTMLTextAreaElement>(null);
  const upstreamsRef = useRef<HTMLTextAreaElement>(null);
  const errorRef = useRef<HTMLDivElement>(null);
  const id = useId();
  const blocked = busy || saving || testing;
  const dirty = bootstrap !== savedBootstrap || upstreams !== savedUpstreams;
  useEffect(() => {
    setBootstrap(savedBootstrap); setUpstreams(savedUpstreams); setErrors({}); setError(null);
  }, [savedBootstrap, savedUpstreams]);

  const save = async () => {
    if (blocked) return;
    const nextErrors = { bootstrap: validate("bootstrap", bootstrap), upstreams: validate("upstreams", upstreams) };
    setErrors(nextErrors); setError(null);
    if (nextErrors.bootstrap || nextErrors.upstreams) {
      (nextErrors.bootstrap ? bootstrapRef : upstreamsRef).current?.focus();
      return;
    }
    setSaving(true);
    try {
      const next = { bootstrap: lines(bootstrap), upstreams: lines(upstreams) };
      const ok = await onAction("dns-upstreams", async () => {
        try { return await api.setDnsPreferences(next); }
        catch (cause) { setError(String(cause)); throw cause; }
      });
      if (ok) { setBootstrap(next.bootstrap.join("\n")); setUpstreams(next.upstreams.join("\n")); }
      else requestAnimationFrame(() => errorRef.current?.focus());
    } finally { setSaving(false); }
  };

  const test = async () => {
    if (blocked) return;
    const nextErrors = { bootstrap: validate("bootstrap", bootstrap), upstreams: validate("upstreams", upstreams) };
    setErrors(nextErrors); setError(null); setResults(null);
    if (nextErrors.bootstrap || nextErrors.upstreams) { (nextErrors.bootstrap ? bootstrapRef : upstreamsRef).current?.focus(); return; }
    setTesting(true);
    try { setResults(await api.testDns({ bootstrap: lines(bootstrap), upstreams: lines(upstreams) })); }
    catch (cause) { setError(String(cause)); }
    finally { setTesting(false); }
  };

  return <details className="dns-settings">
    <summary>自定义 DNS 上游</summary>
    <p className="settings-explanation">默认使用阿里与腾讯的加密 DNS。可根据当前网络修改，节点核验也使用同一组地址。</p>
    {!enhanced && <p className="form-note">智能 DNS 已关闭：当前连接跟随系统 DNS；这里的设置仍用于独立节点核验。</p>}
    <form onSubmit={event => { event.preventDefault(); void save(); }}>
      {error && <div className="form-error" role="alert" tabIndex={-1} ref={errorRef}>{error}</div>}
      <div className="form-grid">
        <label className="field">
          <span>引导 DNS</span>
          <textarea ref={bootstrapRef} aria-label="引导 DNS" rows={3} value={bootstrap} disabled={blocked} spellCheck={false}
            aria-invalid={Boolean(errors.bootstrap)} aria-describedby={`${id}-bootstrap`}
            onChange={event => { setBootstrap(event.target.value); setErrors(current => ({ ...current, bootstrap: null })); setError(null); }}
            onBlur={() => setErrors(current => ({ ...current, bootstrap: validate("bootstrap", bootstrap) }))} />
          <small id={`${id}-bootstrap`} className={errors.bootstrap ? "field-error" : undefined}>{errors.bootstrap || "每行一个 IP 地址，用于解析加密 DNS 服务的域名。"}</small>
        </label>
        <label className="field">
          <span>加密 DNS（HTTPS）</span>
          <textarea ref={upstreamsRef} aria-label="加密 DNS 上游" rows={3} value={upstreams} disabled={blocked} spellCheck={false}
            aria-invalid={Boolean(errors.upstreams)} aria-describedby={`${id}-upstreams`}
            onChange={event => { setUpstreams(event.target.value); setErrors(current => ({ ...current, upstreams: null })); setError(null); }}
            onBlur={() => setErrors(current => ({ ...current, upstreams: validate("upstreams", upstreams) }))} />
          <small id={`${id}-upstreams`} className={errors.upstreams ? "field-error" : undefined}>{errors.upstreams || "每行一个 HTTPS DNS 地址，最多 8 个；使用能从当前网络访问的服务。"}</small>
        </label>
      </div>
      <div className="settings-actions">
        <button type="button" className="button subtle" disabled={blocked} onClick={() => {
          setBootstrap(defaults.bootstrap.join("\n")); setUpstreams(defaults.upstreams.join("\n")); setErrors({}); setError(null);
        }}>恢复默认地址</button>
        <button type="button" className="button subtle" disabled={blocked} onClick={() => void test()}>{testing && <Spinner />}测试 DNS 解析</button>
        <button type="submit" className="button primary" disabled={blocked || !dirty}>{saving && <Spinner />}保存 DNS 上游</button>
      </div>
      <p className="settings-explanation">测试当前填写的地址对 example.com 的 A 记录解析，HTTPS 服务域名使用指定引导 DNS 解析；通过当前网络直连，系统 TUN 仍可能影响路径。不会保存设置。</p>
      {results && <div role="status" className="dns-test-results">{results.map((result, index) => <div className="dns-test-result" key={index}><strong>{result.kind === "bootstrap" ? "引导 DNS" : "HTTPS DNS"} · {result.server}</strong><span>{result.error ? `失败：${result.error}` : `成功：${result.addresses.join("、")}`} · {result.elapsedMs} ms</span></div>)}</div>}
      <p className="settings-explanation">保存前会检查地址格式和内核兼容性，实际可达性取决于当前网络。DNS 上游属于本机偏好，云同步沿用各设备的设置。</p>
    </form>
  </details>;
}
