import { useEffect, useId, useRef, useState } from "react";
import { api } from "../api";
import type { ActionResult, DnsPreferences, DnsTestResult } from "../types";
import { Spinner } from "./ui";

const defaults: DnsPreferences = {
  bootstrap: ["223.5.5.5", "119.29.29.29"],
  upstreams: ["https://dns.alidns.com/dns-query", "https://doh.pub/dns-query"],
};
const lines = (text: string) => [...new Set(text.split(/\r?\n/).map(s => s.trim()).filter(Boolean))];
const mapText = (map: Record<string, string[]> = {}) => Object.entries(map).map(([key, values]) => `${key} = ${values.join(", ")}`).join("\n");
const draftOf = (prefs: DnsPreferences) => ({ bootstrap: prefs.bootstrap.join("\n"), upstreams: prefs.upstreams.join("\n"), policies: mapText(prefs.policies), fakeIpFilter: (prefs.fakeIpFilter || []).join("\n"), hosts: mapText(prefs.hosts) });
type Field = keyof ReturnType<typeof draftOf>;
const fields: { key: Field; label: string; hint: string; placeholder?: string }[] = [
  { key: "bootstrap", label: "引导 DNS", hint: "每行一个 IP 地址，用于解析加密 DNS 服务的域名。" },
  { key: "upstreams", label: "加密 DNS 上游", hint: "每行一个 HTTPS DNS 地址，最多 8 个。" },
  { key: "policies", label: "域名专用 DNS", hint: "每行：域名 = 解析器。支持 IP、IP:端口、HTTPS 或 system；多个解析器用英文逗号分隔。+. 匹配域名及全部子域，*. 匹配一级子域。", placeholder: "+.corp.example = 192.168.1.53\nvpn.example = system" },
  { key: "fakeIpFilter", label: "Fake-IP 例外", hint: "每行一个域名、+.域名或 *.域名。例外返回真实 IP；域名专用 DNS 和静态 hosts 会自动加入例外。", placeholder: "+.device.example" },
  { key: "hosts", label: "静态 hosts", hint: "每行：完整域名 = IP。多个 IPv4 / IPv6 地址用英文逗号分隔，不支持通配符。", placeholder: "nas.corp.example = 192.168.1.10" },
];
function validIp(value: string) {
  if (value.includes(":")) {
    try { return new URL(`http://[${value}]/`).hostname.startsWith("["); } catch { return false; }
  }
  const parts = value.split(".");
  return parts.length === 4 && parts.every(s => /^\d+$/.test(s) && String(Number(s)) === s && Number(s) <= 255);
}
function validHttps(value: string) {
  try {
    const url = new URL(value);
    return value.length <= 2048 && !/\s/.test(value) && url.protocol === "https:" && !!url.hostname && url.port !== "0" && !url.username && !url.password && !url.hash;
  } catch { return false; }
}
function domain(value: string, pattern: boolean) {
  const normalized = value.trim().replace(/\.$/, "").toLowerCase();
  const host = pattern ? normalized.replace(/^[+*]\./, "") : normalized;
  if (!host || host.length > 253 || validIp(host) || !host.split(".").every(label => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))) throw new Error("请使用有效域名；国际域名请填写 Punycode，通配规则仅支持 +. 或 *. 前缀。");
  return normalized;
}
function validResolver(value: string) {
  if (value === "system" || validIp(value) || validHttps(value)) return true;
  const match = /^(?:\[([^\]]+)\]|([^:]+)):(\d+)$/.exec(value);
  return !!match && validIp(match[1] || match[2]) && Number(match[3]) > 0 && Number(match[3]) <= 65535;
}
function parseMap(text: string, field: "policies" | "hosts") {
  const result: Record<string, string[]> = Object.create(null);
  const values = lines(text);
  if (values.length > (field === "policies" ? 64 : 128)) throw new Error(`最多 ${field === "policies" ? 64 : 128} 条。`);
  for (const [index, line] of values.entries()) {
    try {
      const separator = line.indexOf("=");
      if (separator < 1) throw new Error("格式应为：域名 = 地址。");
      const key = domain(line.slice(0, separator), field === "policies");
      if (Object.hasOwn(result, key)) throw new Error("域名重复，请合并到同一行。");
      const addresses = line.slice(separator + 1).split(",").map(s => s.trim());
      if (!addresses.length || addresses.length > 8 || addresses.some(value => !(field === "policies" ? validResolver(value) : validIp(value)))) throw new Error(field === "policies" ? "需要 1 至 8 个 IP、IP:端口、HTTPS 地址或 system。" : "需要 1 至 8 个 IP 地址。");
      result[key] = [...new Set(addresses)];
    } catch (error) { throw new Error(`第 ${index + 1} 行：${(error as Error).message}`); }
  }
  return result;
}
function validate(field: Field, text: string): string | null {
  try {
    const values = lines(text);
    if (field === "policies" || field === "hosts") parseMap(text, field);
    else if (field === "fakeIpFilter") {
      if (values.length > 128) return "最多 128 条域名例外。";
      values.forEach(value => domain(value, true));
    } else {
      if (!values.length || values.length > 8) return "请填写 1 至 8 个地址，每行一个。";
      if (field === "bootstrap" && values.some(value => !validIp(value))) return "请填写 IPv4 或 IPv6 地址，不要包含域名或端口。";
      if (field === "upstreams" && values.some(value => !validHttps(value))) return "请填写 HTTPS DNS 地址，不要包含账号、密码或 # 附加参数。";
    }
    return null;
  } catch (error) { return (error as Error).message; }
}

export default function DnsSettings({ preferences, enhanced, busy, onAction }: {
  preferences: DnsPreferences;
  enhanced: boolean;
  busy: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
}) {
  const saved = JSON.stringify(draftOf(preferences));
  const [draft, setDraft] = useState(() => draftOf(preferences));
  const [errors, setErrors] = useState<Partial<Record<Field | "domain", string | null>>>({});
  const [error, setError] = useState<string | null>(null);
  const [recordType, setRecordType] = useState<"A" | "AAAA">("A");
  const [testDomain, setTestDomain] = useState("example.com");
  const [testing, setTesting] = useState(false);
  const [results, setResults] = useState<DnsTestResult[] | null>(null);
  const [saving, setSaving] = useState(false);
  const refs = useRef<Partial<Record<Field, HTMLTextAreaElement | null>>>({});
  const advancedRef = useRef<HTMLDetailsElement>(null);
  const domainRef = useRef<HTMLInputElement>(null);
  const errorRef = useRef<HTMLDivElement>(null);
  const id = useId();
  const blocked = busy || saving || testing;
  const dirty = JSON.stringify(draft) !== saved;
  useEffect(() => { setDraft(JSON.parse(saved)); setErrors({}); setError(null); }, [saved]);
  useEffect(() => setResults(null), [draft, testDomain, recordType]);

  const parsed = (): DnsPreferences | null => {
    const nextErrors = Object.fromEntries(fields.map(({ key }) => [key, validate(key, draft[key])]));
    setErrors(nextErrors); setError(null);
    const first = fields.find(({ key }) => nextErrors[key]);
    if (first) {
      if (fields.indexOf(first) >= 2 && advancedRef.current) advancedRef.current.open = true;
      refs.current[first.key]?.focus();
      return null;
    }
    return { bootstrap: lines(draft.bootstrap), upstreams: lines(draft.upstreams), policies: parseMap(draft.policies, "policies"), fakeIpFilter: lines(draft.fakeIpFilter), hosts: parseMap(draft.hosts, "hosts") };
  };
  const save = async () => {
    if (blocked) return;
    const next = parsed(); if (!next) return;
    setSaving(true);
    try {
      const ok = await onAction("dns-upstreams", async () => {
        try { return await api.setDnsPreferences(next); }
        catch (cause) { setError(String(cause)); throw cause; }
      });
      if (!ok) requestAnimationFrame(() => errorRef.current?.focus());
    } finally { setSaving(false); }
  };
  const test = async () => {
    if (blocked) return;
    const next = parsed(); setResults(null); if (!next) return;
    let target: string;
    try { target = domain(testDomain, false); }
    catch { setErrors(current => ({ ...current, domain: "请输入完整域名，不含协议、端口或通配符。" })); domainRef.current?.focus(); return; }
    setTesting(true);
    try { setResults(await api.testDns(next, target, recordType)); }
    catch (cause) { setError(String(cause)); requestAnimationFrame(() => errorRef.current?.focus()); }
    finally { setTesting(false); }
  };
  const field = ({ key, label, hint, placeholder }: typeof fields[number]) => <label className="field" key={key}>
    <span>{label}</span>
    <textarea ref={el => { refs.current[key] = el; }} aria-label={label} rows={3} value={draft[key]} disabled={blocked} spellCheck={false} placeholder={placeholder}
      aria-invalid={Boolean(errors[key])} aria-describedby={`${id}-${key}`}
      onChange={event => { setDraft(current => ({ ...current, [key]: event.target.value })); setErrors(current => ({ ...current, [key]: null })); setError(null); }}
      onBlur={() => setErrors(current => ({ ...current, [key]: validate(key, draft[key]) }))} />
    <small id={`${id}-${key}`} className={errors[key] ? "field-error" : undefined}>{errors[key] || hint}</small>
  </label>;

  return <details className="dns-settings">
    <summary>自定义 DNS 与内网解析</summary>
    <p className="settings-explanation">默认使用阿里与腾讯的加密 DNS。专用策略和静态 hosts 同时用于连接与独立节点核验；DNS 例外不改变分流规则，需要直连的内网地址请另行添加直连规则。</p>
    {!enhanced && <p className="form-note">智能 DNS 已关闭：当前连接跟随系统 DNS；这里的设置仍用于独立节点核验。</p>}
    <form onSubmit={event => { event.preventDefault(); void save(); }}>
      {error && <div className="form-error" role="alert" tabIndex={-1} ref={errorRef}>{error}</div>}
      <div className="form-grid">{fields.slice(0, 2).map(field)}</div>
      <details className="dns-advanced" ref={advancedRef}>
        <summary>内网 DNS 与域名例外</summary>
        <div className="dns-advanced-fields">{fields.slice(2).map(field)}</div>
      </details>
      <label className="field dns-test-domain">
        <span>测试域名</span>
        <input ref={domainRef} aria-label="DNS 测试域名" value={testDomain} disabled={blocked} spellCheck={false} aria-invalid={Boolean(errors.domain)} aria-describedby={`${id}-domain`}
          onChange={event => { setTestDomain(event.target.value); setErrors(current => ({ ...current, domain: null })); }} />
        <small id={`${id}-domain`} className={errors.domain ? "field-error" : undefined}>{errors.domain || "优先静态 hosts，其次匹配专用 DNS；无匹配时测试默认地址。测试不保存配置。"}</small>
      </label>
      <label className="field"><span>DNS 记录类型</span><select aria-label="DNS 记录类型" value={recordType} disabled={blocked} onChange={event => setRecordType(event.target.value as "A" | "AAAA")}><option value="A">A / IPv4</option><option value="AAAA">AAAA / IPv6</option></select><small>查询 IPv6 记录不代表当前网络或节点具备 IPv6 连通性。</small></label>
      <div className="settings-actions">
        <button type="button" className="button subtle" disabled={blocked} onClick={() => { setDraft(draftOf(defaults)); setErrors({}); setError(null); }}>恢复默认 DNS 设置</button>
        <button type="button" className="button subtle" disabled={blocked} onClick={() => void test()}>{testing && <Spinner />}测试 DNS 解析</button>
        <button type="submit" className="button primary" disabled={blocked || !dirty}>{saving && <Spinner />}保存 DNS 设置</button>
      </div>
      <p className="settings-explanation">恢复默认会清空专用策略、额外例外与静态 hosts，保存后生效。测试通过当前网络直连，系统 TUN 仍可能影响路径；system 使用系统解析器。HTTPS 服务域名仍由引导 DNS 解析。</p>
      {results && <div role="status" className="dns-test-results">{results.map((result, index) => <div className="dns-test-result" key={index}>
        <strong>{({ bootstrap: "引导 DNS", https: "HTTPS DNS", udp: "UDP DNS", system: "系统 DNS", hosts: "静态 hosts" } as Record<string, string>)[result.kind] || result.kind} · {result.server}</strong>
        <span>{result.domain} · {result.recordType} · {result.matchedRule ? `命中：${result.matchedRule}` : "默认解析测试"}</span>
        <span>{result.error ? `失败：${result.error}` : `成功：${result.addresses.join("、")}`} · {result.elapsedMs} ms</span>
      </div>)}</div>}
      <p className="settings-explanation">保存前检查格式和内核兼容性，实际可达性取决于当前网络。DNS 设置属于本机偏好，云同步沿用各设备的设置。</p>
    </form>
  </details>;
}
