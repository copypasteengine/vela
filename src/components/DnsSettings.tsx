import { useEffect, useRef, useState } from "react";
import { Compass, Globe, Server, ShieldAlert } from "lucide-react";
import { api } from "../api";
import type { ActionResult, DnsPreferences, DnsTestResult } from "../types";
import { Select, Spinner } from "./ui";
import {
  DomainEntry,
  TextEntries,
  focusInvalid,
  validDomain,
  validIp,
  website,
} from "./SettingsFields";

const defaults: DnsPreferences = {
  bootstrap: ["223.5.5.5", "119.29.29.29"],
  upstreams: [
    "https://dns.alidns.com/dns-query",
    "https://doh.pub/dns-query",
  ],
};

type Mapping = { domain: string; addresses: string[] };

const draftOf = (p: DnsPreferences) => ({
  bootstrap: p.bootstrap,
  upstreams: p.upstreams,
  policies: Object.entries(p.policies || {}).map(([domain, addresses]) => ({
    domain,
    addresses,
  })),
  hosts: Object.entries(p.hosts || {}).map(([domain, addresses]) => ({
    domain,
    addresses,
  })),
  exceptions: p.fakeIpFilter || [],
});

const defaultService = (p: { bootstrap: string[]; upstreams: string[] }) =>
  JSON.stringify([p.bootstrap, p.upstreams]) ===
  JSON.stringify([defaults.bootstrap, defaults.upstreams]);

type Section = "service" | "policies" | "hosts" | "exceptions";

// Each card owns its draft. Saving one card must neither save nor discard another draft.
const scopedPreferences = (
  p: DnsPreferences,
  section: Section,
): DnsPreferences =>
  section === "service"
    ? { bootstrap: p.bootstrap, upstreams: p.upstreams }
    : {
        ...defaults,
        ...(section === "policies"
          ? { policies: p.policies }
          : section === "hosts"
            ? { hosts: p.hosts }
            : { fakeIpFilter: p.fakeIpFilter }),
      };

const sections = {
  service: {
    title: "网站解析",
    description: "把网站名称找到对应地址。日常使用推荐服务即可。",
    save: "保存解析服务",
  },
  policies: {
    title: "指定网站解析",
    description: "让指定网站跟随系统、其他 VPN，或使用你提供的查询服务。",
    save: "保存网站设置",
  },
  hosts: {
    title: "设备网址",
    description:
      "为已知 IP 的设备指定一个好记的网址，例如把 nas.home 对应到 NAS。",
    save: "保存设备网址",
  },
  exceptions: {
    title: "解析兼容性",
    description:
      "个别网站、游戏或设备在智能 DNS 开启后连接异常时，可让它使用真实地址。",
    save: "保存解析例外",
  },
};

function validHttps(text: string) {
  try {
    const url = new URL(text);
    return (
      text.length <= 2048 &&
      !/\s/.test(text) &&
      url.protocol === "https:" &&
      !!url.hostname &&
      url.port !== "0" &&
      !url.username &&
      !url.password &&
      !url.hash
    );
  } catch {
    return false;
  }
}

function validResolver(value: string): boolean {
  if (value === "system" || validIp(value) || validHttps(value)) return true;
  const match = /^(?:\[([^\]]+)\]|([^:]+)):(\d+)$/.exec(value);
  return (
    !!match &&
    validIp(match[1] || match[2]) &&
    Number(match[3]) > 0 &&
    Number(match[3]) <= 65535
  );
}

const normalizedDomain = (value: string) => {
  const prefix = value.startsWith("+.")
    ? "+."
    : value.startsWith("*.")
      ? "*."
      : "";
  return prefix + website(value.slice(prefix.length));
};

export default function DnsSettings({
  section,
  preferences,
  enhanced,
  busy,
  onAction,
  hidden,
}: {
  section: Section;
  hidden?: boolean;
  preferences: DnsPreferences;
  enhanced: boolean;
  busy: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
}) {
  const currentConfiguration = JSON.stringify(preferences);
  const saved = JSON.stringify(draftOf(scopedPreferences(preferences, section)));
  const [draft, setDraft] = useState(() =>
    draftOf(scopedPreferences(preferences, section)),
  );
  const [customService, setCustomService] = useState(!defaultService(preferences));
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  const [testDomain, setTestDomain] = useState("example.com");
  const [recordType, setRecordType] = useState<"A" | "AAAA">("A");
  const [results, setResults] = useState<DnsTestResult[] | null>(null);
  const [working, setWorking] = useState<"save" | "test" | null>(null);
  const form = useRef<HTMLFormElement>(null);
  const errorRef = useRef<HTMLParagraphElement>(null);
  const blocked = busy || working !== null;
  const dirty = JSON.stringify(draft) !== saved;

  useEffect(() => {
    const next = JSON.parse(saved) as ReturnType<typeof draftOf>;
    setDraft(next);
    setCustomService(!defaultService(next));
    setErrors({});
    setError(null);
  }, [saved]);

  useEffect(() => setResults(null), [
    draft,
    testDomain,
    recordType,
    currentConfiguration,
  ]);

  const change = (patch: Partial<typeof draft>) => {
    setDraft((current) => ({ ...current, ...patch }));
    setErrors({});
    setError(null);
  };

  const parsed = (): DnsPreferences | null => {
    const nextErrors: Record<string, string> = {};
    const checkAddresses = (
      values: string[],
      path: string,
      valid: (v: string) => boolean,
      hint: string,
    ) => {
      if (!values.length) nextErrors[path] = "请至少添加一个地址。";
      return values.map((v, i) => {
        const value = v.trim();
        if (!valid(value)) nextErrors[`${path}-${i}`] = hint;
        return value;
      });
    };
    const bootstrap =
      section === "service"
        ? checkAddresses(
            draft.bootstrap,
            "bootstrap",
            validIp,
            "请填写 DNS 服务的 IP 地址，例如 223.5.5.5。",
          )
        : preferences.bootstrap;
    const upstreams =
      section === "service"
        ? checkAddresses(
            draft.upstreams,
            "upstreams",
            validHttps,
            "请填写服务商提供的 HTTPS 查询地址，例如 https://dns.alidns.com/dns-query。",
          )
        : preferences.upstreams;
    const mappings = (rows: Mapping[], kind: "policies" | "hosts") => {
      const result: Record<string, string[]> = Object.create(null);
      rows.forEach((row, index) => {
        const path = `${kind}-${index}`;
        const key = normalizedDomain(row.domain);
        if (!validDomain(key) || (kind === "hosts" && /^[+*]\./.test(key))) {
          nextErrors[path] = "请填写网站域名，例如 home.example。";
        } else if (Object.hasOwn(result, key)) {
          nextErrors[path] = "这个网站已添加，请在原条目中修改。";
        }
        result[key] = checkAddresses(
          row.addresses,
          `${path}-addresses`,
          kind === "hosts" ? validIp : validResolver,
          kind === "hosts"
            ? "请填写设备的 IP 地址，例如 192.168.1.10。"
            : "请填写所需的 DNS 地址，或选择跟随系统。支持 IP、IP:端口及 HTTPS 地址。",
        );
      });
      return result;
    };
    const policies =
      section === "policies"
        ? mappings(draft.policies, "policies")
        : preferences.policies || {};
    const hosts =
      section === "hosts"
        ? mappings(draft.hosts, "hosts")
        : preferences.hosts || {};
    const fakeIpFilter =
      section === "exceptions"
        ? draft.exceptions.map((v, i) => {
            const value = normalizedDomain(v);
            if (!validDomain(value)) {
              nextErrors[`exception-${i}`] = "请填写网站域名。";
            }
            return value;
          })
        : preferences.fakeIpFilter || [];
    setErrors(nextErrors);
    setError(null);
    if (Object.keys(nextErrors).length) {
      focusInvalid(form.current);
      return null;
    }
    return { bootstrap, upstreams, policies, hosts, fakeIpFilter };
  };

  const save = async () => {
    if (blocked) return;
    const next = parsed();
    if (!next) return;
    setWorking("save");
    try {
      const ok = await onAction(`dns-${section}`, async () => {
        try {
          return await api.setDnsPreferences(next);
        } catch (cause) {
          setError(String(cause));
          throw cause;
        }
      });
      if (!ok) requestAnimationFrame(() => errorRef.current?.focus());
    } finally {
      setWorking(null);
    }
  };

  const test = async () => {
    if (blocked) return;
    const next = parsed();
    if (!next) return;
    const target = website(testDomain);
    if (!validDomain(target) || /^[+*]\./.test(target)) {
      setErrors((current) => ({
        ...current,
        domain: "请填写一个具体网站，例如 example.com。",
      }));
      focusInvalid(form.current);
      return;
    }
    setWorking("test");
    setResults(null);
    try {
      setResults(await api.testDns(next, target, recordType));
    } catch (cause) {
      setError(String(cause));
      requestAnimationFrame(() => errorRef.current?.focus());
    } finally {
      setWorking(null);
    }
  };

  const list = (
    label: string,
    values: string[],
    path: string,
    onChange: (v: string[]) => void,
    placeholder: string,
  ) => (
    <>
      {errors[path] && (
        <p role="alert" className="field-error" aria-invalid="true" tabIndex={-1}>
          {errors[path]}
        </p>
      )}
      <TextEntries
        label={label}
        values={values}
        onChange={onChange}
        disabled={blocked}
        placeholder={placeholder}
        errors={values.map((_, i) => errors[`${path}-${i}`])}
      />
    </>
  );

  const updateMapping = (
    kind: "policies" | "hosts",
    index: number,
    patch: Partial<Mapping>,
  ) =>
    change({
      [kind]: draft[kind].map((r, i) => (i === index ? { ...r, ...patch } : r)),
    });

  const SectionIcon =
    section === "service"
      ? Globe
      : section === "policies"
        ? Compass
        : section === "hosts"
          ? Server
          : ShieldAlert;

  return (
    <section
      className={`setting-section dns-settings dns-${section}`}
      hidden={hidden}
      data-setting-card={`dns-${section}`}
    >
      <div className="settings-card-head">
        <span className="settings-icon">
          <SectionIcon size={19} aria-hidden="true" />
        </span>
        <div>
          <h2>{sections[section].title}</h2>
          <p>{sections[section].description}</p>
        </div>
      </div>
      {!enhanced && (
        <p className="form-note">
          智能 DNS 已关闭：当前连接跟随系统 DNS；这里的设置仍用于独立节点核验。
        </p>
      )}
      <form
        ref={form}
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        {error && (
          <p className="form-error" role="alert" ref={errorRef} tabIndex={-1}>
            {error}
          </p>
        )}
        {section === "service" && (
          <>
            <div className="field">
              <span>普通网站怎么查询</span>
              <Select
                ariaLabel="网站查询方式"
                value={customService ? "custom" : "default"}
                disabled={blocked}
                options={[
                  { value: "default", label: "使用推荐服务 · 无需填写地址" },
                  { value: "custom", label: "使用自己提供的查询服务" },
                ]}
                onChange={(value) => {
                  setCustomService(value === "custom");
                  if (value === "default") {
                    change({
                      bootstrap: defaults.bootstrap,
                      upstreams: defaults.upstreams,
                    });
                  }
                }}
              />
              <small>推荐使用阿里与腾讯的加密查询服务。</small>
            </div>
            {customService && (
              <div className="settings-form-group">
                {list(
                  "加密查询地址",
                  draft.upstreams,
                  "upstreams",
                  (upstreams) => change({ upstreams }),
                  "https://dns.alidns.com/dns-query",
                )}
                <details>
                  <summary>查询服务本身的备用地址</summary>
                  <p className="settings-explanation">
                    用于找到上方查询服务，一般保留默认 IP 即可。
                  </p>
                  {list(
                    "备用 DNS 地址",
                    draft.bootstrap,
                    "bootstrap",
                    (bootstrap) => change({ bootstrap }),
                    "223.5.5.5",
                  )}
                </details>
              </div>
            )}
          </>
        )}
        {section === "policies" && (
          <>
            {!draft.policies.length && (
              <p className="settings-explanation">
                只添加需要单独查询的网站。例如连接其他 VPN 后才可访问的内网站点，可先选“跟随系统或其他 VPN”。
              </p>
            )}
            {draft.policies.map((row, i) => (
              <div className="settings-form-row" key={i}>
                <DomainEntry
                  label={`网站 ${i + 1}`}
                  value={row.domain}
                  onChange={(domain) => updateMapping("policies", i, { domain })}
                  disabled={blocked}
                  error={errors[`policies-${i}`]}
                  onRemove={() =>
                    change({
                      policies: draft.policies.filter((_, n) => n !== i),
                    })
                  }
                />
                <div className="field">
                  <span>通过哪里查询</span>
                  <Select
                    ariaLabel={`网站 ${i + 1} 查询方式`}
                    value={
                      row.addresses.length === 1 && row.addresses[0] === "system"
                        ? "system"
                        : "custom"
                    }
                    disabled={blocked}
                    options={[
                      { value: "system", label: "跟随系统或其他 VPN" },
                      { value: "custom", label: "填写指定的 DNS 地址" },
                    ]}
                    onChange={(v) =>
                      updateMapping("policies", i, {
                        addresses: v === "system" ? ["system"] : [""],
                      })
                    }
                  />
                </div>
                {!(row.addresses.length === 1 && row.addresses[0] === "system") &&
                  list(
                    `网站 ${i + 1} 的 DNS 地址`,
                    row.addresses,
                    `policies-${i}-addresses`,
                    (addresses) => updateMapping("policies", i, { addresses }),
                    "例如 192.168.1.53",
                  )}
              </div>
            ))}
            <button
              type="button"
              className="button subtle small"
              disabled={blocked || draft.policies.length >= 64}
              onClick={() =>
                change({
                  policies: [
                    ...draft.policies,
                    { domain: "+.", addresses: ["system"] },
                  ],
                })
              }
            >
              添加网站
            </button>
          </>
        )}
        {section === "hosts" && (
          <>
            {!draft.hosts.length && (
              <p className="settings-explanation">
                填写设备的实际 IP，例如 192.168.1.10。需要你已知这个地址，Vela 不会自动寻找设备。
              </p>
            )}
            {draft.hosts.map((row, i) => (
              <div className="settings-form-row" key={i}>
                <DomainEntry
                  label={`设备网址 ${i + 1}`}
                  value={row.domain}
                  onChange={(domain) => updateMapping("hosts", i, { domain })}
                  disabled={blocked}
                  scope={false}
                  error={errors[`hosts-${i}`]}
                  onRemove={() =>
                    change({ hosts: draft.hosts.filter((_, n) => n !== i) })
                  }
                />
                {list(
                  `设备 ${i + 1} 的 IP`,
                  row.addresses,
                  `hosts-${i}-addresses`,
                  (addresses) => updateMapping("hosts", i, { addresses }),
                  "192.168.1.10",
                )}
              </div>
            ))}
            <button
              type="button"
              className="button subtle small"
              disabled={blocked || draft.hosts.length >= 128}
              onClick={() =>
                change({
                  hosts: [...draft.hosts, { domain: "", addresses: [""] }],
                })
              }
            >
              添加设备网址
            </button>
          </>
        )}
        {section === "exceptions" && (
          <>
            <p className="settings-explanation">
              只添加受影响的域名。“指定网站解析”和“设备网址”已自动使用真实地址，无需重复添加。
            </p>
            {draft.exceptions.map((value, i) => (
              <div className="settings-form-row" key={i}>
                <DomainEntry
                  label={`例外网站 ${i + 1}`}
                  value={value}
                  onChange={(v) =>
                    change({
                      exceptions: draft.exceptions.map((old, n) =>
                        n === i ? v : old,
                      ),
                    })
                  }
                  disabled={blocked}
                  error={errors[`exception-${i}`]}
                  onRemove={() =>
                    change({
                      exceptions: draft.exceptions.filter((_, n) => n !== i),
                    })
                  }
                />
              </div>
            ))}
            <button
              type="button"
              className="button subtle small"
              disabled={blocked || draft.exceptions.length >= 128}
              onClick={() =>
                change({ exceptions: [...draft.exceptions, "+."] })
              }
            >
              添加例外网站
            </button>
          </>
        )}
        <div className="settings-actions">
          {section === "service" && (
            <button
              type="button"
              className="button subtle"
              disabled={blocked}
              onClick={() => {
                setDraft(draftOf(defaults));
                setCustomService(false);
                setErrors({});
                setError(null);
              }}
            >
              恢复推荐服务
            </button>
          )}
          <button
            type="submit"
            className="button primary"
            disabled={blocked || !dirty}
          >
            {working === "save" && <Spinner />}
            {sections[section].save}
          </button>
        </div>
        {section === "service" && (
          <details className="dns-test settings-form-group">
            <summary>检查网站能否找到地址</summary>
            <label className="field">
              <span>要检查的网站</span>
              <input
                aria-label="DNS 测试域名"
                value={testDomain}
                disabled={blocked}
                aria-invalid={Boolean(errors.domain)}
                aria-describedby="dns-domain-error"
                onChange={(e) => {
                  setTestDomain(e.target.value);
                  setErrors({});
                }}
              />
              <small id="dns-domain-error">
                {errors.domain ||
                  "可以填写域名或粘贴网址。使用已保存的网站与设备设置，以及本卡片的查询服务草稿，不保存修改。"}
              </small>
            </label>
            <label className="field">
              <span>查询哪种地址</span>
              <select
                aria-label="DNS 记录类型"
                value={recordType}
                disabled={blocked}
                onChange={(e) =>
                  setRecordType(e.target.value as "A" | "AAAA")
                }
              >
                <option value="A">常用地址（IPv4）</option>
                <option value="AAAA">IPv6 地址</option>
              </select>
            </label>
            <button
              type="button"
              className="button subtle"
              disabled={blocked}
              onClick={() => void test()}
            >
              {working === "test" && <Spinner />}
              检查网站地址
            </button>
            {results && (
              <div role="status" className="dns-test-results">
                {results.map((r, i) => (
                  <div className="dns-test-result" key={i}>
                    <strong>
                      {r.error ? "未能找到地址" : "已找到地址"}
                    </strong>
                    <span>
                      {r.domain}：{r.error || r.addresses.join("、")}
                    </span>
                    <small>
                      {r.server} · {r.elapsedMs} ms
                      {r.matchedRule ? ` · 命中：${r.matchedRule}` : ""}
                    </small>
                  </div>
                ))}
              </div>
            )}
            <p className="settings-explanation">
              找到地址不代表网站一定能连通，访问方式仍由分流规则决定。检查通过当前网络进行，当前 VPN 或 TUN 也可能影响结果。
            </p>
          </details>
        )}
      </form>
    </section>
  );
}
