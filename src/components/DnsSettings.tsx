import { useCallback, useEffect, useRef, useState, type FocusEvent } from "react";
import { Compass, Globe, Server, ShieldOff } from "lucide-react";
import { api } from "../api";
import type { ActionResult, DnsPreferences, DnsTestResult } from "../types";
import { Select, Spinner } from "./ui";
import {
  DomainEntry,
  SavedIndicator,
  TextEntries,
  useTransientSaved,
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
type Section = "service" | "policies" | "hosts" | "exceptions";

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

const sections: Record<Section, { title: string; description: string }> = {
  service: {
    title: "网站解析",
    description: "自定义加密域名查询服务。",
  },
  policies: {
    title: "指定网站解析",
    description: "让指定域名跟随系统、其他 VPN 或特定 DNS。",
  },
  hosts: {
    title: "设备网址",
    description: "将内网域名直接映射到固定 IP（如 nas.home）。",
  },
  exceptions: {
    title: "解析兼容性",
    description: "对智能 DNS 不兼容的网站或游戏改用真实 IP。",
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

const hasPolicyContent = (row: Mapping) =>
  Boolean(website(row.domain.replace(/^[+*]\./, ""))) ||
  row.addresses.some((a) => a !== "system" && a.trim() !== "");

const hasHostContent = (row: Mapping) =>
  Boolean(website(row.domain)) || row.addresses.some((a) => a.trim() !== "");

const hasExceptionContent = (value: string) =>
  Boolean(website(value.replace(/^[+*]\./, "")));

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
  const [savedPulse, markSaved] = useTransientSaved();

  const errorRef = useRef<HTMLParagraphElement>(null);
  const preferencesRef = useRef(preferences);
  preferencesRef.current = preferences;
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const customServiceRef = useRef(customService);
  customServiceRef.current = customService;
  const ownCommitPendingRef = useRef(false);
  const commitIdRef = useRef(0);
  const lastSavedKeyRef = useRef(saved);
  const localEditSeqRef = useRef(0);
  const dispatchedSeqRef = useRef(0);
  const inFlightCommitRef = useRef(false);
  const pendingCommitRef = useRef<{ draft: typeof draft; forceDefaults: boolean } | null>(null);

  const blocked = busy || working !== null;

  useEffect(() => {
    const next = JSON.parse(saved) as ReturnType<typeof draftOf>;
    const current = draftRef.current;
    const isEcho = ownCommitPendingRef.current;
    ownCommitPendingRef.current = false;
    lastSavedKeyRef.current = saved;

    if (localEditSeqRef.current > dispatchedSeqRef.current && isEcho) {
      return;
    }

    if (section === "service") {
      setDraft({
        ...next,
        upstreams:
          isEcho && current.upstreams.at(-1) === ""
            ? [...next.upstreams, ""]
            : next.upstreams,
        bootstrap:
          isEcho && current.bootstrap.at(-1) === ""
            ? [...next.bootstrap, ""]
            : next.bootstrap,
      });
      setCustomService((prev) =>
        isEcho ? prev || !defaultService(next) : !defaultService(next),
      );
    } else if (section === "policies") {
      const trailingBlanks = isEcho
        ? current.policies.filter((r) => !hasPolicyContent(r))
        : [];
      setDraft((prev) => ({
        ...prev,
        policies: [...next.policies, ...trailingBlanks],
      }));
    } else if (section === "hosts") {
      const trailingBlanks = isEcho
        ? current.hosts.filter((r) => !hasHostContent(r))
        : [];
      setDraft((prev) => ({
        ...prev,
        hosts: [...next.hosts, ...trailingBlanks],
      }));
    } else {
      const trailingBlanks = isEcho
        ? current.exceptions.filter((v) => !hasExceptionContent(v))
        : [];
      setDraft((prev) => ({
        ...prev,
        exceptions: [...next.exceptions, ...trailingBlanks],
      }));
    }
    setErrors({});
    setError(null);
  }, [saved, section]);

  const draftKey = JSON.stringify(draft);
  useEffect(() => setResults(null), [
    draftKey,
    testDomain,
    recordType,
    currentConfiguration,
  ]);

  const change = (patch: Partial<typeof draft>) => {
    localEditSeqRef.current += 1;
    setDraft((current) => {
      const next = { ...current, ...patch };
      draftRef.current = next;
      return next;
    });
    setErrors({});
    setError(null);
  };

  const parseForCommit = useCallback(
    (sourceDraft: typeof draft, pruneEmptySlots: boolean): DnsPreferences | null => {
      const nextErrors: Record<string, string> = {};
      const currentPrefs = preferencesRef.current;

      const checkAddresses = (
        values: string[],
        path: string,
        valid: (v: string) => boolean,
        hint: string,
      ) => {
        const cleaned = values.map((v) => v.trim());
        const nonEmptyCount = cleaned.filter(Boolean).length;
        if (!nonEmptyCount) {
          nextErrors[path] = "请至少添加一个地址。";
        }
        const seen = new Set<string>();
        const output: string[] = [];
        cleaned.forEach((v, i) => {
          if (!v) {
            if (nonEmptyCount === 0 || !pruneEmptySlots) {
              nextErrors[`${path}-${i}`] = hint;
            }
            return;
          }
          if (!valid(v)) {
            nextErrors[`${path}-${i}`] = hint;
            return;
          }
          if (!seen.has(v)) {
            seen.add(v);
            output.push(v);
          }
        });
        return output;
      };

      const bootstrap =
        section === "service"
          ? checkAddresses(
              sourceDraft.bootstrap,
              "bootstrap",
              validIp,
              "请填写 DNS 服务的 IP 地址，例如 223.5.5.5。",
            )
          : currentPrefs.bootstrap;

      const upstreams =
        section === "service"
          ? checkAddresses(
              sourceDraft.upstreams,
              "upstreams",
              validHttps,
              "请填写服务商提供的 HTTPS 查询地址，例如 https://dns.alidns.com/dns-query。",
            )
          : currentPrefs.upstreams;

      const mappings = (rows: Mapping[], kind: "policies" | "hosts") => {
        const result: Record<string, string[]> = Object.create(null);
        rows.forEach((row, index) => {
          const active =
            kind === "policies" ? hasPolicyContent(row) : hasHostContent(row);
          if (!active && pruneEmptySlots) return;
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
          ? mappings(sourceDraft.policies, "policies")
          : currentPrefs.policies || {};

      const hosts =
        section === "hosts"
          ? mappings(sourceDraft.hosts, "hosts")
          : currentPrefs.hosts || {};

      const fakeIpFilter =
        section === "exceptions"
          ? Array.from(
              new Set(
                sourceDraft.exceptions.flatMap((v, i) => {
                  if (!hasExceptionContent(v) && pruneEmptySlots) return [];
                  const value = normalizedDomain(v);
                  if (!validDomain(value)) {
                    nextErrors[`exception-${i}`] = "请填写网站域名。";
                  }
                  return [value];
                }),
              ),
            )
          : currentPrefs.fakeIpFilter || [];

      setErrors(nextErrors);
      setError(null);
      if (Object.keys(nextErrors).length) return null;
      return { bootstrap, upstreams, policies, hosts, fakeIpFilter };
    },
    [section],
  );

  const commitDraft = useCallback(
    async (candidateDraft: typeof draft, forceDefaults = false) => {
      if (inFlightCommitRef.current || blocked) {
        pendingCommitRef.current = { draft: candidateDraft, forceDefaults };
        return false;
      }
      pendingCommitRef.current = null;
      inFlightCommitRef.current = true;
      let currentDraft = candidateDraft;
      let currentForceDefaults = forceDefaults;
      let lastOk = false;
      let requeuedForExternalBusy = false;
      setWorking("save");
      try {
        while (true) {
          const next = currentForceDefaults
            ? {
                ...preferencesRef.current,
                bootstrap: defaults.bootstrap,
                upstreams: defaults.upstreams,
              }
            : parseForCommit(currentDraft, true);
          if (!next) {
            lastOk = false;
          } else {
            const candidateKey = JSON.stringify(draftOf(scopedPreferences(next, section)));
            if (candidateKey === lastSavedKeyRef.current) {
              dispatchedSeqRef.current = localEditSeqRef.current;
              ownCommitPendingRef.current = false;
              lastOk = true;
            } else {
              const prevDispatched = dispatchedSeqRef.current;
              const commitId = ++commitIdRef.current;
              dispatchedSeqRef.current = localEditSeqRef.current;
              ownCommitPendingRef.current = true;
              let thrown = false;
              const ok = await onAction(`dns-${section}`, async () => {
                try {
                  return await api.setDnsPreferences(next);
                } catch (cause) {
                  thrown = true;
                  setError(String(cause));
                  ownCommitPendingRef.current = false;
                  dispatchedSeqRef.current = prevDispatched;
                  throw cause;
                }
              });
              if (ok) {
                lastSavedKeyRef.current = candidateKey;
                markSaved();
                requestAnimationFrame(() => {
                  if (commitIdRef.current === commitId) {
                    ownCommitPendingRef.current = false;
                  }
                });
              } else {
                ownCommitPendingRef.current = false;
                dispatchedSeqRef.current = prevDispatched;
                if (!thrown) {
                  // Sibling action held the single controller lock; retry when idle.
                  pendingCommitRef.current = { draft: draftRef.current, forceDefaults: currentForceDefaults };
                  requeuedForExternalBusy = true;
                } else {
                  requestAnimationFrame(() => errorRef.current?.focus());
                }
              }
              lastOk = ok;
            }
          }
          if (requeuedForExternalBusy || !pendingCommitRef.current) {
            break;
          }
          const pending = pendingCommitRef.current;
          pendingCommitRef.current = null;
          currentDraft = pending.forceDefaults ? pending.draft : draftRef.current;
          currentForceDefaults = pending.forceDefaults;
        }
        return lastOk;
      } finally {
        inFlightCommitRef.current = false;
        setWorking(null);
      }
    },
    [blocked, markSaved, onAction, parseForCommit, section],
  );

  useEffect(() => {
    if (!blocked && !inFlightCommitRef.current && pendingCommitRef.current) {
      const pending = pendingCommitRef.current;
      pendingCommitRef.current = null;
      void commitDraft(pending.forceDefaults ? pending.draft : draftRef.current, pending.forceDefaults);
    }
  }, [blocked, commitDraft]);

  const resetToRecommended = () => {
    const prevDraft = draftRef.current;
    const prevCustom = customServiceRef.current;
    const nextDraft = {
      ...prevDraft,
      bootstrap: defaults.bootstrap,
      upstreams: defaults.upstreams,
    };
    draftRef.current = nextDraft;
    setDraft(nextDraft);
    setCustomService(false);
    setErrors({});
    setError(null);
    void commitDraft(nextDraft, true).then((ok) => {
      if (!ok && !pendingCommitRef.current) {
        draftRef.current = prevDraft;
        setDraft(prevDraft);
        setCustomService(prevCustom);
      }
    });
  };

  const test = async () => {
    if (blocked) return;
    const next = parseForCommit(draftRef.current, true);
    if (!next) return;
    const target = website(testDomain);
    if (!validDomain(target) || /^[+*]\./.test(target)) {
      setErrors((current) => ({
        ...current,
        domain: "请填写一个具体网站，例如 example.com。",
      }));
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
    onCommitValues?: (v: string[]) => void,
    onEnterOnly?: (v: string[]) => void,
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
        onCommit={onCommitValues}
        onEnterCommit={onEnterOnly}
        onRemoveCommit={onCommitValues ?? onEnterOnly}
        disabled={working === "test"}
        addDisabled={working === "test"}
        placeholder={placeholder}
        errors={values.map((_, i) => errors[`${path}-${i}`])}
      />
    </>
  );

  const updateMapping = (
    kind: "policies" | "hosts",
    index: number,
    patch: Partial<Mapping>,
  ) => {
    const nextRows = draftRef.current[kind].map((r, i) =>
      i === index ? { ...r, ...patch } : r,
    );
    change({ [kind]: nextRows });
    return { ...draftRef.current, [kind]: nextRows };
  };

  const handleRowBlur = (event: FocusEvent<HTMLDivElement>) => {
    const nextTarget = event.relatedTarget as HTMLElement | null;
    if (
      event.currentTarget.contains(nextTarget) ||
      nextTarget?.closest?.(".ui-select-menu")
    ) {
      return;
    }
    void commitDraft(draftRef.current);
  };

  return (
    <section
      className={`setting-section dns-settings dns-${section}`}
      hidden={hidden}
      data-setting-card={`dns-${section}`}
    >
      <div className="settings-card-head">
        <span className="settings-card-icon" aria-hidden="true">
          {section === "service" ? (
            <Globe size={15} />
          ) : section === "policies" ? (
            <Compass size={15} />
          ) : section === "hosts" ? (
            <Server size={15} />
          ) : (
            <ShieldOff size={15} />
          )}
        </span>
        <div>
          <h2>{sections[section].title}</h2>
          <p>{sections[section].description}</p>
        </div>
        <div className="settings-head-right">
          <SavedIndicator saved={savedPulse} />
          {section === "service" &&
            (!defaultService(preferences) || customService) && (
              <button
                type="button"
                className="button subtle small"
                disabled={blocked}
                onClick={resetToRecommended}
              >
                恢复推荐服务
              </button>
            )}
          {section === "policies" && (
            <button
              type="button"
              className="button subtle tiny"
              disabled={working === "test" || draft.policies.length >= 64}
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
          )}
          {section === "hosts" && (
            <button
              type="button"
              className="button subtle tiny"
              disabled={working === "test" || draft.hosts.length >= 128}
              onClick={() =>
                change({
                  hosts: [...draft.hosts, { domain: "", addresses: [""] }],
                })
              }
            >
              添加设备网址
            </button>
          )}
          {section === "exceptions" && (
            <button
              type="button"
              className="button subtle tiny"
              disabled={working === "test" || draft.exceptions.length >= 128}
              onClick={() =>
                change({ exceptions: [...draft.exceptions, "+."] })
              }
            >
              添加例外网站
            </button>
          )}
        </div>
      </div>

      {!enhanced && section === "service" && (
        <p className="form-note">
          智能 DNS 已关闭，当前跟随系统 DNS；下列配置仍用于节点核验。
        </p>
      )}

      {error && (
        <p className="form-error" role="alert" ref={errorRef} tabIndex={-1}>
          {error}
        </p>
      )}

      {section === "service" && (
        <div className="dns-section-body">
          <div className="settings-item-row">
            <div>
              <span>普通网站查询方式</span>
              <small>推荐使用阿里与腾讯的加密查询服务。</small>
            </div>
            <div className="settings-row-select">
              <Select
                ariaLabel="网站查询方式"
                value={customService ? "custom" : "default"}
                disabled={blocked}
                options={[
                  { value: "default", label: "使用推荐服务 · 无需填写地址" },
                  { value: "custom", label: "使用自己提供的查询服务" },
                ]}
                onChange={(value) => {
                  const isCustom = value === "custom";
                  if (isCustom) {
                    setCustomService(true);
                  } else {
                    resetToRecommended();
                  }
                }}
              />
            </div>
          </div>

          {customService && (
            <div className="dns-custom-stack">
              <div>
                {list(
                  "加密查询地址",
                  draft.upstreams,
                  "upstreams",
                  (upstreams) => change({ upstreams }),
                  "https://dns.alidns.com/dns-query",
                  (upstreams) =>
                    void commitDraft({ ...draftRef.current, upstreams }),
                )}
              </div>
              <div className="dns-bootstrap-inline">
                <p className="settings-explanation">
                  备用 DNS 地址（用于解析上方查询服务域名，一般保留默认 IP）：
                </p>
                {list(
                  "备用 DNS 地址",
                  draft.bootstrap,
                  "bootstrap",
                  (bootstrap) => change({ bootstrap }),
                  "223.5.5.5",
                  (bootstrap) =>
                    void commitDraft({ ...draftRef.current, bootstrap }),
                )}
              </div>
            </div>
          )}

          <div className="dns-test">
            <div className="dns-test-head">
              <strong>检查网站能否找到地址</strong>
              <small>按上方查询服务与已保存规则测试解析，不保存草稿。</small>
            </div>
            <div className="dns-test-bar">
              <input
                aria-label="DNS 测试域名"
                value={testDomain}
                disabled={blocked}
                placeholder="输入域名，例如 example.com"
                aria-invalid={Boolean(errors.domain)}
                aria-describedby="dns-domain-error"
                onChange={(e) => {
                  setTestDomain(e.target.value);
                  setErrors((prev) => {
                    if (!prev.domain) return prev;
                    const copy = { ...prev };
                    delete copy.domain;
                    return copy;
                  });
                }}
                onKeyDown={(e) => {
                  if (!e.nativeEvent.isComposing && e.key === "Enter") {
                    e.preventDefault();
                    void test();
                  }
                }}
              />
              <div className="dns-test-type">
                <Select
                  ariaLabel="DNS 记录类型"
                  value={recordType}
                  disabled={blocked}
                  onChange={(value) => setRecordType(value as "A" | "AAAA")}
                  options={[
                    { value: "A", label: "IPv4 地址" },
                    { value: "AAAA", label: "IPv6 地址" },
                  ]}
                />
              </div>
              <button
                type="button"
                className="button subtle"
                disabled={blocked}
                onClick={() => void test()}
              >
                {working === "test" && <Spinner />}
                检查网站地址
              </button>
            </div>
            {errors.domain && (
              <small className="field-error" id="dns-domain-error">
                {errors.domain}
              </small>
            )}
            {results && (
              <div role="status" className="dns-test-results">
                {results.map((r, i) => (
                  <div className="dns-test-result" key={i}>
                    <strong>{r.error ? "未能找到地址" : "已找到地址"}</strong>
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
          </div>
        </div>
      )}

      {section === "policies" && (
        <div className="dns-section-body">
          {!draft.policies.length ? (
            <p className="settings-empty-hint">暂未添加指定网站；点击右上角“添加网站”可为特定域名指定查询服务。</p>
          ) : (
            draft.policies.map((row, i) => (
              <div className="settings-form-row" key={i} onBlur={handleRowBlur}>
                <DomainEntry
                  label={`网站 ${i + 1}`}
                  value={row.domain}
                  onChange={(domain) => updateMapping("policies", i, { domain })}
                  onEnterCommit={(domain) => {
                    const next = updateMapping("policies", i, { domain });
                    void commitDraft(next);
                  }}
                  onScopeChangeCommit={(domain) => {
                    const next = updateMapping("policies", i, { domain });
                    if (
                      website(domain.replace(/^[+*]\./, "")) &&
                      row.addresses.some((a) => a.trim() !== "")
                    ) {
                      void commitDraft(next);
                    }
                  }}
                  disabled={working === "test"}
                  error={errors[`policies-${i}`]}
                  onRemove={() => {
                    const nextDraft = {
                      ...draftRef.current,
                      policies: draftRef.current.policies.filter((_, n) => n !== i),
                    };
                    change({ policies: nextDraft.policies });
                    void commitDraft(nextDraft);
                  }}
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
                    disabled={working === "test"}
                    options={[
                      { value: "system", label: "跟随系统或其他 VPN" },
                      { value: "custom", label: "填写指定的 DNS 地址" },
                    ]}
                    onChange={(v) => {
                      const nextAddresses = v === "system" ? ["system"] : [""];
                      const nextDraft = updateMapping("policies", i, {
                        addresses: nextAddresses,
                      });
                      if (
                        v === "system" &&
                        website(row.domain.replace(/^[+*]\./, ""))
                      ) {
                        void commitDraft(nextDraft);
                      }
                    }}
                  />
                </div>
                {!(row.addresses.length === 1 && row.addresses[0] === "system") &&
                  list(
                    `网站 ${i + 1} 的 DNS 地址`,
                    row.addresses,
                    `policies-${i}-addresses`,
                    (addresses) => updateMapping("policies", i, { addresses }),
                    "例如 192.168.1.53",
                    undefined,
                    (addresses) => {
                      const nextDraft = updateMapping("policies", i, { addresses });
                      void commitDraft(nextDraft);
                    },
                  )}
              </div>
            ))
          )}
        </div>
      )}

      {section === "hosts" && (
        <div className="dns-section-body">
          {!draft.hosts.length ? (
            <p className="settings-empty-hint">
              暂未添加设备网址（Vela 不会扫描局域网）；可点击“添加设备网址”手动映射内网主机。
            </p>
          ) : (
            draft.hosts.map((row, i) => (
              <div className="settings-form-row" key={i} onBlur={handleRowBlur}>
                <DomainEntry
                  label={`设备网址 ${i + 1}`}
                  value={row.domain}
                  onChange={(domain) => updateMapping("hosts", i, { domain })}
                  onEnterCommit={(domain) => {
                    const next = updateMapping("hosts", i, { domain });
                    void commitDraft(next);
                  }}
                  disabled={working === "test"}
                  scope={false}
                  error={errors[`hosts-${i}`]}
                  onRemove={() => {
                    const nextDraft = {
                      ...draftRef.current,
                      hosts: draftRef.current.hosts.filter((_, n) => n !== i),
                    };
                    change({ hosts: nextDraft.hosts });
                    void commitDraft(nextDraft);
                  }}
                />
                {list(
                  `设备 ${i + 1} 的 IP`,
                  row.addresses,
                  `hosts-${i}-addresses`,
                  (addresses) => updateMapping("hosts", i, { addresses }),
                  "192.168.1.10",
                  undefined,
                  (addresses) => {
                    const nextDraft = updateMapping("hosts", i, { addresses });
                    void commitDraft(nextDraft);
                  },
                )}
              </div>
            ))
          )}
        </div>
      )}

      {section === "exceptions" && (
        <div className="dns-section-body">
          {!draft.exceptions.length ? (
            <p className="settings-empty-hint">
              暂未添加解析例外；上方两项已自动使用真实 IP。
            </p>
          ) : (
            draft.exceptions.map((value, i) => (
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
                  onCommit={(v) => {
                    const nextExceptions = draftRef.current.exceptions.map((old, n) =>
                      n === i ? v : old,
                    );
                    const nextDraft = { ...draftRef.current, exceptions: nextExceptions };
                    change({ exceptions: nextExceptions });
                    void commitDraft(nextDraft);
                  }}
                  disabled={working === "test"}
                  error={errors[`exception-${i}`]}
                  onRemove={() => {
                    const nextExceptions = draftRef.current.exceptions.filter(
                      (_, n) => n !== i,
                    );
                    const nextDraft = { ...draftRef.current, exceptions: nextExceptions };
                    change({ exceptions: nextExceptions });
                    void commitDraft(nextDraft);
                  }}
                />
              </div>
            ))
          )}
        </div>
      )}
    </section>
  );
}
