import { useCallback, useEffect, useRef, useState, type FocusEvent } from "react";
import { ChevronDown, Compass, Globe, Server, ShieldOff } from "lucide-react";
import { api } from "../api";
import type {
  ActionResult,
  DnsPreferences,
  DnsTestResult,
  NodeView,
} from "../types";
import { Select, Spinner, Switch } from "./ui";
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
  directNameserver: [],
  directNameserverFollowPolicy: false,
};

type Mapping = { domain: string; addresses: string[]; outboundNodeId?: string };
type Section = "service" | "policies" | "hosts" | "exceptions";

const draftOf = (p: DnsPreferences) => ({
  bootstrap: p.bootstrap,
  upstreams: p.upstreams,
  directNameserver: p.directNameserver || [],
  directNameserverFollowPolicy: Boolean(p.directNameserverFollowPolicy),
  policies: Object.entries(p.policies || {}).map(([domain, addresses]) => {
    const outboundNodeId =
      p.policyOutbounds?.[domain] ?? p.policyOutbounds?.[normalizedDomain(domain)];
    return {
      domain,
      addresses,
      ...(outboundNodeId ? { outboundNodeId } : {}),
    };
  }),
  hosts: Object.entries(p.hosts || {}).map(([domain, addresses]) => ({
    domain,
    addresses,
  })),
  exceptions: p.fakeIpFilter || [],
  fakeIpRange: p.fakeIpRange || "",
});

const defaultUpstreams = (p: { bootstrap: string[]; upstreams: string[] }) =>
  JSON.stringify([p.bootstrap, p.upstreams]) ===
  JSON.stringify([defaults.bootstrap, defaults.upstreams]);

const defaultService = (p: {
  bootstrap: string[];
  upstreams: string[];
  directNameserver?: string[];
  directNameserverFollowPolicy?: boolean;
}) =>
  JSON.stringify([
    p.bootstrap,
    p.upstreams,
    p.directNameserver || [],
    Boolean(p.directNameserverFollowPolicy),
  ]) === JSON.stringify([defaults.bootstrap, defaults.upstreams, [], false]);

const scopedPreferences = (
  p: DnsPreferences,
  section: Section,
): DnsPreferences =>
  section === "service"
    ? {
        bootstrap: p.bootstrap,
        upstreams: p.upstreams,
        ...(p.directNameserver?.length
          ? { directNameserver: p.directNameserver }
          : {}),
        ...(p.directNameserverFollowPolicy
          ? { directNameserverFollowPolicy: true }
          : {}),
      }
    : {
        ...defaults,
        ...(section === "policies"
          ? {
              policies: p.policies,
              ...(p.policyOutbounds && Object.keys(p.policyOutbounds).length
                ? { policyOutbounds: p.policyOutbounds }
                : {}),
            }
          : section === "hosts"
            ? { hosts: p.hosts }
            : {
                fakeIpFilter: p.fakeIpFilter,
                ...(p.fakeIpRange ? { fakeIpRange: p.fakeIpRange } : {}),
              }),
      };

const sections: Record<Section, { title: string; description: string }> = {
  service: {
    title: "普通网站解析",
    description: "这里只解析普通公网网站；公司内网域名请交给「内网直连」，不会使用这些公网加密 DNS。",
  },
  policies: {
    title: "指定网站解析",
    description: "高级：让个别域名改用指定 DNS、跟随系统或其他 VPN。",
  },
  hosts: {
    title: "设备网址",
    description: "高级：把内网域名固定映射到一个 IP（如 nas.home）。",
  },
  exceptions: {
    title: "解析兼容性",
    description: "高级：对不兼容智能 DNS 的网站或游戏改用真实 IP；通常只需在虚拟网段冲突时调整。",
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

function canonicalizeFakeIpRange(raw: string): string | null {
  const value = raw.trim();
  if (!value) return "";
  const parts = value.split("/");
  if (parts.length !== 2) return null;
  const octets = parts[0].split(".");
  if (octets.length !== 4) return null;
  let ipInt = 0;
  for (const part of octets) {
    if (!/^\d{1,3}$/.test(part)) return null;
    const num = Number(part);
    if (!Number.isInteger(num) || num < 0 || num > 255) return null;
    ipInt = ((ipInt << 8) | num) >>> 0;
  }
  if (!/^\d{1,2}$/.test(parts[1])) return null;
  const prefix = Number(parts[1]);
  if (!Number.isInteger(prefix) || prefix < 8 || prefix > 24) return null;
  const mask = (0xffffffff << (32 - prefix)) >>> 0;
  const firstHost = ((ipInt & mask) + 1) >>> 0;
  const canonical = `${(firstHost >>> 24) & 255}.${(firstHost >>> 16) & 255}.${(firstHost >>> 8) & 255}.${firstHost & 255}/${prefix}`;
  return canonical === "198.18.0.1/16" ? "" : canonical;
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
  row.addresses.some((a) => a !== "system" && a.trim() !== "") ||
  Boolean(row.outboundNodeId);

const hasHostContent = (row: Mapping) =>
  Boolean(website(row.domain)) || row.addresses.some((a) => a.trim() !== "");

const hasExceptionContent = (value: string) =>
  Boolean(website(value.replace(/^[+*]\./, "")));

export default function DnsSettings({
  section,
  preferences,
  enhanced,
  busy,
  tunConnected = false,
  directNodes = [],
  onAction,
  onSetEnhanced,
  hidden,
}: {
  section: Section;
  hidden?: boolean;
  preferences: DnsPreferences;
  enhanced: boolean;
  busy: boolean;
  tunConnected?: boolean;
  directNodes?: NodeView[];
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
  onSetEnhanced?: (enabled: boolean) => Promise<boolean>;
}) {
  const currentConfiguration = JSON.stringify(preferences);
  const saved = JSON.stringify(draftOf(scopedPreferences(preferences, section)));
  const [draft, setDraft] = useState(() =>
    draftOf(scopedPreferences(preferences, section)),
  );
  const [customService, setCustomService] = useState(!defaultUpstreams(preferences));
  const [customFakeIp, setCustomFakeIp] = useState(() => {
    const r = (preferences.fakeIpRange || "").trim();
    return Boolean(r && r !== "198.19.0.1/16");
  });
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
  const lastSavedKeyRef = useRef(saved);
  const localEditSeqRef = useRef(0);
  const dispatchedSeqRef = useRef(0);
  const inFlightCommitRef = useRef(false);
  const pendingCommitRef = useRef<{
    draft: typeof draft;
    forceDefaults: boolean;
    commitFakeIp: boolean;
  } | null>(null);
  const lastSavedFakeIpRef = useRef(preferences.fakeIpRange || "");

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
        directNameserver:
          isEcho && current.directNameserver.at(-1) === ""
            ? [...next.directNameserver, ""]
            : next.directNameserver,
      });
      setCustomService((prev) =>
        isEcho ? prev || !defaultUpstreams(next) : !defaultUpstreams(next),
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
      const nextFake = next.fakeIpRange || "";
      const fakeChanged = nextFake !== lastSavedFakeIpRef.current;
      lastSavedFakeIpRef.current = nextFake;
      setDraft((prev) => ({
        ...prev,
        exceptions: [...next.exceptions, ...trailingBlanks],
        fakeIpRange: isEcho && !fakeChanged ? prev.fakeIpRange : nextFake,
      }));
      if (!isEcho || fakeChanged) {
        setCustomFakeIp(Boolean(nextFake && nextFake !== "198.19.0.1/16"));
      }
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
    (
      sourceDraft: typeof draft,
      pruneEmptySlots: boolean,
      commitFakeIp = false,
    ): DnsPreferences | null => {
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

      let directNameserver = currentPrefs.directNameserver || [];
      let directNameserverFollowPolicy = Boolean(
        currentPrefs.directNameserverFollowPolicy,
      );
      if (section === "service") {
        const rawDirect = sourceDraft.directNameserver;
        const cleanedDirect: string[] = [];
        const seenDirect = new Set<string>();
        rawDirect.forEach((raw, i) => {
          if (/[\x00-\x1f\x7f]/.test(raw)) {
            nextErrors[`directNameserver-${i}`] = "直连 DNS 不能包含控制字符。";
            return;
          }
          const trimmed = raw.trim();
          if (!trimmed) return;
          if (!validResolver(trimmed)) {
            nextErrors[`directNameserver-${i}`] =
              "请填写 IP、IP:端口、HTTPS 地址或 system。";
            return;
          }
          if (!seenDirect.has(trimmed)) {
            seenDirect.add(trimmed);
            cleanedDirect.push(trimmed);
          }
        });
        if (cleanedDirect.length > 8) {
          nextErrors["directNameserver"] = "直连 DNS 最多 8 个。";
        }
        directNameserver = cleanedDirect;
        directNameserverFollowPolicy = Boolean(
          sourceDraft.directNameserverFollowPolicy,
        );
      }

      const mappings = (rows: Mapping[], kind: "policies" | "hosts") => {
        const result: Record<string, string[]> = Object.create(null);
        const outbounds: Record<string, string> = Object.create(null);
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
          const checkedAddresses = checkAddresses(
            row.addresses,
            `${path}-addresses`,
            kind === "hosts" ? validIp : validResolver,
            kind === "hosts"
              ? "请填写设备的 IP 地址，例如 192.168.1.10。"
              : "请填写所需的 DNS 地址，或选择跟随系统。支持 IP、IP:端口及 HTTPS 地址。",
          );
          result[key] = checkedAddresses;
          if (
            kind === "policies" &&
            row.outboundNodeId?.trim() &&
            !checkedAddresses.includes("system")
          ) {
            outbounds[key] = row.outboundNodeId.trim();
          }
        });
        return { result, outbounds };
      };

      const mappedPolicies =
        section === "policies"
          ? mappings(sourceDraft.policies, "policies")
          : {
              result: currentPrefs.policies || {},
              outbounds: currentPrefs.policyOutbounds || {},
            };
      const policies = mappedPolicies.result;
      const policyOutbounds = mappedPolicies.outbounds;

      const hosts =
        section === "hosts"
          ? mappings(sourceDraft.hosts, "hosts").result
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

      let fakeIpRange: string | undefined;
      if (section === "exceptions" && commitFakeIp) {
        const canonical = canonicalizeFakeIpRange(sourceDraft.fakeIpRange);
        if (canonical === null) {
          nextErrors["fakeIpRange"] =
            "请填写合法的 IPv4 CIDR 网段，前缀长度需在 /8 到 /24 之间（如 198.19.0.1/16）。";
        } else if (canonical) {
          fakeIpRange = canonical;
        }
      } else {
        const preserved = (currentPrefs.fakeIpRange || "").trim();
        fakeIpRange =
          preserved && preserved !== "198.18.0.1/16" ? preserved : undefined;
      }

      setErrors(nextErrors);
      setError(null);
      if (Object.keys(nextErrors).length) return null;
      return {
        bootstrap,
        upstreams,
        ...(directNameserver.length ? { directNameserver } : {}),
        ...(directNameserverFollowPolicy
          ? { directNameserverFollowPolicy: true }
          : {}),
        policies,
        ...(Object.keys(policyOutbounds).length ? { policyOutbounds } : {}),
        hosts,
        fakeIpFilter,
        ...(fakeIpRange ? { fakeIpRange } : {}),
      };
    },
    [section],
  );

  const commitDraft = useCallback(
    async (
      candidateDraft: typeof draft,
      forceDefaults = false,
      commitFakeIp = false,
    ) => {
      if (inFlightCommitRef.current || blocked) {
        pendingCommitRef.current = {
          draft: candidateDraft,
          forceDefaults,
          commitFakeIp,
        };
        return false;
      }
      pendingCommitRef.current = null;
      inFlightCommitRef.current = true;
      let currentDraft = candidateDraft;
      let currentForceDefaults = forceDefaults;
      let currentCommitFakeIp = commitFakeIp;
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
                directNameserver: undefined,
                directNameserverFollowPolicy: undefined,
              }
            : parseForCommit(currentDraft, true, currentCommitFakeIp);
          if (!next) {
            lastOk = false;
          } else {
            const candidateKey = JSON.stringify(draftOf(scopedPreferences(next, section)));
            if (candidateKey === lastSavedKeyRef.current) {
              dispatchedSeqRef.current = localEditSeqRef.current;
              ownCommitPendingRef.current = false;
              if (section === "exceptions" && currentCommitFakeIp) {
                const normalizedFake = next.fakeIpRange || "";
                lastSavedFakeIpRef.current = normalizedFake;
                setDraft((prev) => {
                  const updated = { ...prev, fakeIpRange: normalizedFake };
                  draftRef.current = updated;
                  return updated;
                });
                setCustomFakeIp(
                  Boolean(normalizedFake && normalizedFake !== "198.19.0.1/16"),
                );
              }
              lastOk = true;
            } else {
              const prevDispatched = dispatchedSeqRef.current;
              dispatchedSeqRef.current = localEditSeqRef.current;
              ownCommitPendingRef.current = true;
              let thrown = false;
              let returnedScopedKey: string | null = null;
              let returnedFakeRange = "";
              const ok = await onAction(`dns-${section}`, async () => {
                try {
                  const res = await api.setDnsPreferences(next);
                  returnedScopedKey = JSON.stringify(
                    draftOf(scopedPreferences(res.snapshot.dns, section)),
                  );
                  returnedFakeRange = res.snapshot.dns.fakeIpRange || "";
                  return res;
                } catch (cause) {
                  thrown = true;
                  setError(String(cause));
                  ownCommitPendingRef.current = false;
                  dispatchedSeqRef.current = prevDispatched;
                  throw cause;
                }
              });
              if (ok) {
                const prevSavedKey = lastSavedKeyRef.current;
                const finalKey = returnedScopedKey ?? candidateKey;
                lastSavedKeyRef.current = finalKey;
                if (finalKey === prevSavedKey) {
                  ownCommitPendingRef.current = false;
                  if (section === "exceptions" && currentCommitFakeIp) {
                    lastSavedFakeIpRef.current = returnedFakeRange;
                    setDraft((prev) => {
                      const updated = { ...prev, fakeIpRange: returnedFakeRange };
                      draftRef.current = updated;
                      return updated;
                    });
                    setCustomFakeIp(
                      Boolean(
                        returnedFakeRange && returnedFakeRange !== "198.19.0.1/16",
                      ),
                    );
                  }
                }
                markSaved();
              } else {
                ownCommitPendingRef.current = false;
                dispatchedSeqRef.current = prevDispatched;
                if (!thrown) {
                  pendingCommitRef.current = {
                    draft: draftRef.current,
                    forceDefaults: currentForceDefaults,
                    commitFakeIp: currentCommitFakeIp,
                  };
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
          currentCommitFakeIp = pending.commitFakeIp;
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
      void commitDraft(
        pending.forceDefaults ? pending.draft : draftRef.current,
        pending.forceDefaults,
        pending.commitFakeIp,
      );
    }
  }, [blocked, commitDraft]);

  const resetUpstreamsToRecommended = () => {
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
    setErrors((current) => {
      const copy = { ...current };
      for (const key of Object.keys(copy)) {
        if (key.startsWith("upstreams") || key.startsWith("bootstrap")) {
          delete copy[key];
        }
      }
      return copy;
    });
    setError(null);
    void commitDraft(nextDraft, false).then((ok) => {
      if (!ok && !pendingCommitRef.current) {
        draftRef.current = prevDraft;
        setDraft(prevDraft);
        setCustomService(prevCustom);
      }
    });
  };

  const resetToRecommended = () => {
    const prevDraft = draftRef.current;
    const prevCustom = customServiceRef.current;
    const nextDraft = {
      ...prevDraft,
      bootstrap: defaults.bootstrap,
      upstreams: defaults.upstreams,
      directNameserver: [],
      directNameserverFollowPolicy: false,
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
        <p className="form-note dns-enhanced-off-note">
          智能 DNS 已关闭：当前所有解析跟随系统 DNS，TUN 下同样可用。下方加密服务仅在重新开启后生效；内网域名始终自动使用当前网络 DNS。
        </p>
      )}

      {error && (
        <p className="form-error" role="alert" ref={errorRef} tabIndex={-1}>
          {error}
        </p>
      )}

      {section === "service" && (
        <div className="dns-section-body">
          {onSetEnhanced && (
            <div className="settings-item-row dns-enhanced-row">
              <div>
                <span>智能 DNS 解析</span>
                <small>
                  推荐开启。普通公网网站使用加密 DNS，既防篡改又能让代理在远端解析域名；关闭后全部跟随系统
                  DNS，TUN 下也能正常使用。内网域名始终自动走当前网络 DNS，不受这里影响。
                </small>
              </div>
              <Switch
                checked={enhanced}
                onChange={(enabled) => onSetEnhanced(enabled)}
                disabled={blocked}
                label="智能 DNS 解析"
              />
            </div>
          )}

          <div className="settings-item-row">
            <div>
              <span>普通网站查询方式</span>
              <small>推荐使用阿里与腾讯的加密查询服务；内网域名不会发往这里。</small>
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
                    resetUpstreamsToRecommended();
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

          <details className="settings-fold dns-service-advanced" data-setting-card="dns-service-advanced">
            <summary>
              <span>
                <strong>高级解析选项</strong>
                <small>直连出口 DNS、域名专用 DNS 与直连的配合 · 留空即自动，通常无需设置</small>
              </span>
              <ChevronDown size={15} aria-hidden="true" />
            </summary>
            <div className="dns-direct-block">
              <div className="tun-addresses-head">
                <span>直连出口 DNS（可选）</span>
                <small>
                  只用于直连连接的目标域名解析，留空时普通域名跟随默认加密服务，内网域名自动用当前网络
                  DNS。支持 IP、IP:端口、HTTPS 地址或 system。
                </small>
              </div>
              {list(
                "直连 DNS 地址",
                draft.directNameserver,
                "directNameserver",
                (directNameserver) => change({ directNameserver }),
                "例如 192.168.1.53",
                (directNameserver) =>
                  void commitDraft({ ...draftRef.current, directNameserver }),
              )}
              <div className="settings-item-row">
                <div>
                  <span>直连查询同时遵循域名专用 DNS</span>
                  <small>
                    开启后，若域名命中「指定网站解析」，直连流量也会优先使用对应的专用 DNS。
                  </small>
                </div>
                <div className="settings-row-select">
                  <Select
                    ariaLabel="直连查询同时遵循域名专用 DNS"
                    value={draft.directNameserverFollowPolicy ? "on" : "off"}
                    disabled={blocked}
                    options={[
                      { value: "off", label: "关闭（默认）" },
                      { value: "on", label: "启用" },
                    ]}
                    onChange={(value) => {
                      const nextFollow = value === "on";
                      const nextDraft = {
                        ...draftRef.current,
                        directNameserverFollowPolicy: nextFollow,
                      };
                      change({ directNameserverFollowPolicy: nextFollow });
                      void commitDraft(nextDraft);
                    }}
                  />
                </div>
              </div>
            </div>
          </details>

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
                      {r.boundInterface ? ` · 经网卡 ${r.boundInterface}` : ""}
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
                        ...(v === "system" ? { outboundNodeId: undefined } : {}),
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
                {!(row.addresses.length === 1 && row.addresses[0] === "system") && (
                  <>
                    {list(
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
                    {(directNodes.length > 0 || Boolean(row.outboundNodeId)) && (
                      <div className="field">
                        <span>查询出口（可选）</span>
                        <Select
                          ariaLabel={`网站 ${i + 1} 查询出口`}
                          value={row.outboundNodeId || ""}
                          disabled={working === "test"}
                          options={[
                            { value: "", label: "默认出口" },
                            ...directNodes.map((n) => ({
                              value: n.id,
                              label: `${n.name}${n.interfaceName ? ` (${n.interfaceName})` : ""}${n.interfaceOnline === false ? " · 离线" : ""}`,
                            })),
                            ...(row.outboundNodeId &&
                            !directNodes.some((n) => n.id === row.outboundNodeId)
                              ? [
                                  {
                                    value: row.outboundNodeId,
                                    label: "已选直连节点（当前不可用或已删除）",
                                  },
                                ]
                              : []),
                          ]}
                          onChange={(outboundNodeId) => {
                            const nextDraft = updateMapping("policies", i, {
                              outboundNodeId: outboundNodeId || undefined,
                            });
                            if (
                              website(row.domain.replace(/^[+*]\./, "")) &&
                              row.addresses.some(
                                (a) => a.trim() !== "" && validResolver(a.trim()),
                              )
                            ) {
                              void commitDraft(nextDraft);
                            }
                          }}
                        />
                      </div>
                    )}
                  </>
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
          <div className="settings-item-row">
            <div>
              <span>智能 DNS 虚拟地址段</span>
              <small>
                {tunConnected
                  ? "当前处于 TUN 连接状态，请先断开连接后再修改。"
                  : "当本机其他网络占用了 198.18.0.0/16 时，可切换为 198.19.0.1/16 或其他保留网段。"}
              </small>
            </div>
            <div className="settings-row-select">
              <Select
                ariaLabel="智能 DNS 虚拟地址段"
                disabled={tunConnected || working === "test"}
                value={
                  customFakeIp
                    ? "__custom__"
                    : draft.fakeIpRange === "198.19.0.1/16"
                      ? "198.19.0.1/16"
                      : ""
                }
                options={[
                  { value: "", label: "默认 (198.18.0.1/16)" },
                  { value: "198.19.0.1/16", label: "备用网段 (198.19.0.1/16)" },
                  { value: "__custom__", label: "自定义 IPv4 网段…" },
                ]}
                onChange={(next) => {
                  if (next === "__custom__") {
                    setCustomFakeIp(true);
                    return;
                  }
                  setCustomFakeIp(false);
                  const nextDraft = { ...draftRef.current, fakeIpRange: next };
                  change({ fakeIpRange: next });
                  void commitDraft(nextDraft, false, true);
                }}
              />
            </div>
          </div>
          {customFakeIp && (
            <div className="dns-fakeip-custom">
              <div className="dns-fakeip-custom-row">
                <input
                  type="text"
                  aria-label="自定义虚拟地址段"
                  aria-invalid={Boolean(errors["fakeIpRange"])}
                  disabled={tunConnected || working === "test"}
                  value={draft.fakeIpRange}
                  placeholder="例如 198.19.0.1/16"
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(e) => change({ fakeIpRange: e.target.value })}
                  onKeyDown={(e) => {
                    if (
                      e.key === "Enter" &&
                      !e.nativeEvent.isComposing &&
                      e.keyCode !== 229
                    ) {
                      e.preventDefault();
                      void commitDraft(draftRef.current, false, true);
                    }
                  }}
                />
                <button
                  type="button"
                  className="button subtle tiny"
                  disabled={blocked || tunConnected}
                  onClick={() => void commitDraft(draftRef.current, false, true)}
                >
                  应用
                </button>
              </div>
              {errors["fakeIpRange"] && (
                <p role="alert" className="field-error">
                  {errors["fakeIpRange"]}
                </p>
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
