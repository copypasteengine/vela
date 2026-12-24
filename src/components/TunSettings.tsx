import { useCallback, useEffect, useRef, useState } from "react";
import { ChevronDown, ShieldCheck } from "lucide-react";
import { api } from "../api";
import type { ActionResult, NetworkInterfaceView, TunPreferences } from "../types";
import { Select } from "./ui";
import {
  SavedIndicator,
  TextEntries,
  useTransientSaved,
  validIp,
} from "./SettingsFields";

type TunInterfaceMode = "all" | "exclude" | "include";
const defaults: TunPreferences = {
  mtu: 9000,
  excludedRoutes: [],
  excludeInterfaces: [],
  includeInterfaces: [],
};

const modeOf = (p: TunPreferences): TunInterfaceMode =>
  p.includeInterfaces?.length
    ? "include"
    : p.excludeInterfaces?.length
      ? "exclude"
      : "all";

const cleanIfaceList = (list?: string[]) =>
  Array.from(new Set((list || []).map((item) => item.trim()).filter(Boolean)));
// A single device stays an IP in the form, even after backend CIDR normalization.
const displayAddress = (value: string) =>
  value.includes(":") ? value.replace(/\/128$/, "") : value.replace(/\/32$/, "");

function validAddress(value: string) {
  const [address, prefix, extra] = value.trim().split("/");
  return (
    validIp(address) &&
    extra === undefined &&
    (prefix === undefined ||
      (/^\d+$/.test(prefix) &&
        Number(prefix) > 0 &&
        Number(prefix) <= (address.includes(":") ? 128 : 32)))
  );
}

export default function TunSettings({
  preferences = defaults,
  busy,
  connected,
  onAction,
  hidden,
}: {
  preferences?: TunPreferences;
  busy: boolean;
  connected: boolean;
  hidden?: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
}) {
  const savedJson = JSON.stringify({
    mtu: preferences.mtu,
    excludedRoutes: preferences.excludedRoutes.map(displayAddress),
    excludeInterfaces: cleanIfaceList(preferences.excludeInterfaces),
    includeInterfaces: cleanIfaceList(preferences.includeInterfaces),
  });
  const [mtu, setMtu] = useState(String(preferences.mtu));
  const [manual, setManual] = useState(![9000, 1500, 1400].includes(preferences.mtu));
  const [routes, setRoutes] = useState(
    preferences.excludedRoutes.map(displayAddress),
  );
  const [interfaceMode, setInterfaceMode] = useState<TunInterfaceMode>(() =>
    modeOf(preferences),
  );
  const [excludeIfaces, setExcludeIfaces] = useState<string[]>(() =>
    cleanIfaceList(preferences.excludeInterfaces),
  );
  const [includeIfaces, setIncludeIfaces] = useState<string[]>(() =>
    cleanIfaceList(preferences.includeInterfaces),
  );
  const [manualIface, setManualIface] = useState("");
  const [availableIfaces, setAvailableIfaces] = useState<NetworkInterfaceView[]>([]);
  const [errors, setErrors] = useState<(string | undefined)[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [savedPulse, markSaved] = useTransientSaved();
  // TUN works without any tuning. Keep expert controls folded for a fresh or
  // default setup; people who already customised something see their values.
  const [advancedOpen, setAdvancedOpen] = useState(
    () =>
      !(
        preferences.mtu === 9000 &&
        preferences.excludedRoutes.length === 0 &&
        !preferences.excludeInterfaces?.length &&
        !preferences.includeInterfaces?.length
      ),
  );

  const errorRef = useRef<HTMLParagraphElement>(null);
  const routesRef = useRef(routes);
  routesRef.current = routes;
  const mtuRef = useRef(mtu);
  mtuRef.current = mtu;
  const excludeIfacesRef = useRef(excludeIfaces);
  excludeIfacesRef.current = excludeIfaces;
  const includeIfacesRef = useRef(includeIfaces);
  includeIfacesRef.current = includeIfaces;
  const lastCommittedRef = useRef<string | null>(null);
  const localEditSeqRef = useRef(0);
  const dispatchedSeqRef = useRef(0);
  const pendingCommitRef = useRef(false);
  const ownCommitPendingRef = useRef(false);

  useEffect(() => {
    if (hidden) return;
    let active = true;
    void api
      .listNetworkInterfaces(false)
      .then((list) => {
        if (active) setAvailableIfaces(list);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [hidden]);

  useEffect(() => {
    const p = JSON.parse(savedJson) as TunPreferences;
    const isEcho = ownCommitPendingRef.current;
    ownCommitPendingRef.current = false;
    if (localEditSeqRef.current > dispatchedSeqRef.current && isEcho) {
      return;
    }
    setMtu(String(p.mtu));
    setManual(![9000, 1500, 1400].includes(p.mtu));
    const currentLast = routesRef.current.at(-1);
    const keepTrailingBlank =
      isEcho &&
      currentLast !== undefined &&
      currentLast.trim() === "" &&
      routesRef.current.length > p.excludedRoutes.length;
    setRoutes(keepTrailingBlank ? [...p.excludedRoutes, ""] : p.excludedRoutes);
    const nextEx = cleanIfaceList(p.excludeInterfaces);
    const nextIn = cleanIfaceList(p.includeInterfaces);
    setExcludeIfaces(nextEx);
    setIncludeIfaces(nextIn);
    if (!isEcho) {
      setInterfaceMode(modeOf(p));
    }
    setErrors([]);
    setError(null);
  }, [savedJson]);

  const blocked = busy || saving;
  const mtuError = !/^\d+$/.test(mtu) || Number(mtu) < 1280 || Number(mtu) > 9000;
  const isDefault =
    preferences.mtu === 9000 &&
    preferences.excludedRoutes.length === 0 &&
    !(preferences.excludeInterfaces?.length) &&
    !(preferences.includeInterfaces?.length);

  const commitTun = useCallback(
    async (
      nextMtu: string,
      nextRoutes: string[],
      nextExclude = excludeIfacesRef.current,
      nextInclude = includeIfacesRef.current,
    ) => {
      if (connected) return;
      if (blocked) {
        pendingCommitRef.current = true;
        return;
      }
      const badMtu =
        !/^\d+$/.test(nextMtu) || Number(nextMtu) < 1280 || Number(nextMtu) > 9000;
      const routeErrors = nextRoutes.map((value) => {
        const trimmed = value.trim();
        if (!trimmed) return undefined;
        return validAddress(trimmed)
          ? undefined
          : "请输入设备 IP，例如 192.168.1.10；整段网络请使用管理员提供的地址和范围。";
      });
      setErrors(routeErrors);
      if (routeErrors.some(Boolean) || badMtu) {
        pendingCommitRef.current = false;
        return;
      }

      const cleanedRoutes = nextRoutes.map((s) => s.trim()).filter(Boolean);
      const cleanedExclude = cleanIfaceList(nextExclude);
      const cleanedInclude = cleanIfaceList(nextInclude);
      const nextPayload: TunPreferences = {
        mtu: Number(nextMtu),
        excludedRoutes: cleanedRoutes,
        ...(cleanedExclude.length ? { excludeInterfaces: cleanedExclude } : {}),
        ...(cleanedInclude.length ? { includeInterfaces: cleanedInclude } : {}),
      };
      const nextJson = JSON.stringify(nextPayload);
      const currentSavedDisplay = JSON.stringify({
        mtu: preferences.mtu,
        excludedRoutes: preferences.excludedRoutes.map(displayAddress),
        excludeInterfaces: cleanIfaceList(preferences.excludeInterfaces),
        includeInterfaces: cleanIfaceList(preferences.includeInterfaces),
      });
      const candidateDisplay = JSON.stringify({
        mtu: nextPayload.mtu,
        excludedRoutes: cleanedRoutes.map(displayAddress),
        excludeInterfaces: cleanedExclude,
        includeInterfaces: cleanedInclude,
      });
      if (
        candidateDisplay === currentSavedDisplay ||
        lastCommittedRef.current === nextJson
      ) {
        if (candidateDisplay === currentSavedDisplay) {
          dispatchedSeqRef.current = localEditSeqRef.current;
        }
        pendingCommitRef.current = false;
        return;
      }

      const seq = localEditSeqRef.current;
      const prevDispatched = dispatchedSeqRef.current;
      dispatchedSeqRef.current = seq;
      ownCommitPendingRef.current = true;
      lastCommittedRef.current = nextJson;
      pendingCommitRef.current = false;
      setError(null);
      setSaving(true);
      let thrown = false;
      try {
        const ok = await onAction("tun-settings", async () => {
          try {
            return await api.setTunPreferences(nextPayload);
          } catch (cause) {
            thrown = true;
            setError(String(cause));
            lastCommittedRef.current = null;
            ownCommitPendingRef.current = false;
            dispatchedSeqRef.current = prevDispatched;
            throw cause;
          }
        });
        if (ok) {
          // The next preferences prop is the backend echo of this commit.
          // Keep ownCommitPendingRef armed until the sync effect consumes that
          // echo; clearing it from rAF races ahead on slower machines and can
          // wipe a draft added while the save was still finishing.
          markSaved();
        } else {
          lastCommittedRef.current = null;
          ownCommitPendingRef.current = false;
          dispatchedSeqRef.current = prevDispatched;
          if (!thrown && !connected) {
            pendingCommitRef.current = true;
          } else if (!connected) {
            requestAnimationFrame(() => errorRef.current?.focus());
          }
        }
      } finally {
        setSaving(false);
      }
    },
    [
      blocked,
      connected,
      markSaved,
      onAction,
      preferences.excludeInterfaces,
      preferences.excludedRoutes,
      preferences.includeInterfaces,
      preferences.mtu,
    ],
  );

  useEffect(() => {
    if (!blocked && !connected && pendingCommitRef.current) {
      pendingCommitRef.current = false;
      void commitTun(mtuRef.current, routesRef.current);
    }
  }, [blocked, connected, commitTun]);

  const explanation = manual
    ? "仅在管理员提供具体数值时填写。"
    : mtu === "9000"
      ? "默认数据包大小，网络正常时保持此项。"
      : mtu === "1500"
        ? "较小数据包，缓解能连上但网页或下载卡顿（重连生效）。"
        : "更小数据包，兼容其他 VPN 并存场景（重连生效）。";

  return (
    <section className="setting-section tun-settings" hidden={hidden} data-setting-card="tun-compat">
      <div className="settings-card-head">
        <span className="settings-card-icon" aria-hidden="true">
          <ShieldCheck size={15} />
        </span>
        <div>
          <h2>TUN 兼容性</h2>
          <p>默认自动兼容内网与常见 VPN。网络正常时无需修改。</p>
        </div>
        <div className="settings-head-right">
          <SavedIndicator saved={savedPulse} />
          {!isDefault && (
            <button
              type="button"
              className="button subtle small"
              disabled={blocked || connected}
              onClick={() => {
                localEditSeqRef.current += 1;
                setMtu("9000");
                setManual(false);
                setRoutes([]);
                setInterfaceMode("all");
                setExcludeIfaces([]);
                setIncludeIfaces([]);
                excludeIfacesRef.current = [];
                includeIfacesRef.current = [];
                setManualIface("");
                setErrors([]);
                setError(null);
                lastCommittedRef.current = null;
                setAdvancedOpen(false);
                void commitTun("9000", [], [], []);
              }}
            >
              恢复默认
            </button>
          )}
        </div>
      </div>

      <div className="tun-assurance" role="note">
        <span className="tun-assurance-mark" aria-hidden="true">
          <ShieldCheck size={15} />
        </span>
        <div>
          <strong>内网流量默认不进入 TUN</strong>
          <p>
            本机、局域网、打印机 / NAS 发现和公司内网域名会自动直连，内网域名由当前网络的 DNS
            解析。遇到不常见的公司域名时，只需到「内网与 DNS → 内网直连」添加域名，无需改这里。
          </p>
        </div>
      </div>

      {connected && (
        <p className="form-note">当前正在使用 TUN，请先断开连接后再调整高级选项。</p>
      )}
      {error && (
        <p className="form-error" role="alert" tabIndex={-1} ref={errorRef}>
          {error}
        </p>
      )}

      <details
        className="settings-fold tun-advanced"
        open={advancedOpen}
        onToggle={(event) => setAdvancedOpen(event.currentTarget.open)}
      >
        <summary>
          <span>
            <strong>高级 TUN 选项</strong>
            <small>数据包大小、额外放行地址与网卡接管范围 · 仅特殊网络或排障时需要</small>
          </span>
          <ChevronDown size={15} aria-hidden="true" />
        </summary>
      <div className="tun-fields-stack">
        <div className="field">
          <span>你遇到的是哪种情况</span>
          <Select
            ariaLabel="连接遇到的问题"
            value={manual ? "custom" : mtu}
            disabled={connected}
            options={[
              { value: "9000", label: "网络正常 · 保持默认" },
              { value: "1500", label: "能连接，但网页或下载经常卡住" },
              { value: "1400", label: "同时使用其他 VPN 时卡住" },
              { value: "custom", label: "管理员提供了具体数值" },
            ]}
            onChange={(value) => {
              const nextManual = value === "custom";
              localEditSeqRef.current += 1;
              setManual(nextManual);
              setError(null);
              if (!nextManual) {
                setMtu(value);
                lastCommittedRef.current = null;
                void commitTun(value, routesRef.current);
              }
            }}
          />
          <small>{explanation}</small>
        </div>

        {manual && (
          <label className="field">
            <span>管理员提供的数据包大小（MTU）</span>
            <input
              aria-label="TUN MTU"
              type="number"
              min={1280}
              max={9000}
              value={mtu}
              disabled={connected}
              aria-invalid={mtuError}
              aria-describedby="tun-mtu-help"
              onChange={(event) => {
                localEditSeqRef.current += 1;
                setMtu(event.target.value);
                lastCommittedRef.current = null;
              }}
              onBlur={(event) => {
                void commitTun(event.currentTarget.value, routesRef.current);
              }}
              onKeyDown={(event) => {
                if (event.nativeEvent.isComposing) return;
                if (event.key === "Enter") {
                  event.preventDefault();
                  void commitTun(event.currentTarget.value, routesRef.current);
                } else if (event.key === "Escape") {
                  event.preventDefault();
                  setMtu(String(preferences.mtu));
                  setManual(![9000, 1500, 1400].includes(preferences.mtu));
                }
              }}
            />
            <small id="tun-mtu-help">
              {mtuError
                ? "请输入 1280 至 9000 的整数。"
                : "仅影响本机，下次 TUN 连接生效。"}
            </small>
          </label>
        )}

        <div className="tun-addresses">
          <div className="tun-addresses-head">
            <span>
              额外放行地址{routes.length ? ` · ${routes.filter((r) => r.trim()).length} 个` : ""}
            </span>
            <small>
              常见内网网段已自动直连，这里只需补充其他希望绕过 TUN 的设备 IP 或网段（如 192.168.1.10、10.0.0.0/8）。
            </small>
          </div>
          <TextEntries
            label="内网地址"
            values={routes}
            onChange={(values) => {
              localEditSeqRef.current += 1;
              routesRef.current = values;
              setRoutes(values);
              setErrors([]);
              setError(null);
              lastCommittedRef.current = null;
            }}
            onCommit={(nextValues) => {
              void commitTun(mtuRef.current, nextValues);
            }}
            onRemoveCommit={(nextValues) => {
              localEditSeqRef.current += 1;
              routesRef.current = nextValues;
              lastCommittedRef.current = null;
              void commitTun(mtuRef.current, nextValues);
            }}
            disabled={connected}
            addDisabled={connected}
            max={128}
            placeholder="例如 192.168.1.10"
            errors={errors}
          />
        </div>

        <div className="tun-addresses tun-nic-scope">
          <div className="tun-addresses-head">
            <span>网卡接管范围</span>
            <small>
              控制 TUN 接管哪些本机网卡的流量。排除与仅接管互斥，下次 TUN 连接生效。
            </small>
          </div>
          <Select
            ariaLabel="TUN 网卡接管范围"
            value={interfaceMode}
            disabled={connected || blocked}
            options={[
              { value: "all", label: "全部网卡（默认）" },
              { value: "exclude", label: "排除指定网卡（其他网卡照常接管）" },
              { value: "include", label: "仅接管指定网卡" },
            ]}
            onChange={(value) => {
              const nextMode = value as TunInterfaceMode;
              localEditSeqRef.current += 1;
              setInterfaceMode(nextMode);
              setError(null);
              lastCommittedRef.current = null;
              if (nextMode === "all") {
                setExcludeIfaces([]);
                setIncludeIfaces([]);
                excludeIfacesRef.current = [];
                includeIfacesRef.current = [];
                void commitTun(mtuRef.current, routesRef.current, [], []);
              } else if (nextMode === "exclude") {
                const carry =
                  excludeIfacesRef.current.length > 0
                    ? excludeIfacesRef.current
                    : includeIfacesRef.current;
                setExcludeIfaces(carry);
                setIncludeIfaces([]);
                excludeIfacesRef.current = carry;
                includeIfacesRef.current = [];
                if (carry.length > 0) {
                  void commitTun(mtuRef.current, routesRef.current, carry, []);
                }
              } else {
                const carry =
                  includeIfacesRef.current.length > 0
                    ? includeIfacesRef.current
                    : excludeIfacesRef.current;
                setIncludeIfaces(carry);
                setExcludeIfaces([]);
                includeIfacesRef.current = carry;
                excludeIfacesRef.current = [];
                if (carry.length > 0) {
                  void commitTun(mtuRef.current, routesRef.current, [], carry);
                }
              }
            }}
          />
          {interfaceMode !== "all" && (() => {
            const activeList = interfaceMode === "exclude" ? excludeIfaces : includeIfaces;
            const knownNames = new Set(availableIfaces.map((n) => n.name));
            const staleNames = activeList.filter((name) => !knownNames.has(name));
            const applyList = (nextList: string[]) => {
              const cleaned = cleanIfaceList(nextList);
              localEditSeqRef.current += 1;
              lastCommittedRef.current = null;
              setError(null);
              if (interfaceMode === "exclude") {
                setExcludeIfaces(cleaned);
                setIncludeIfaces([]);
                excludeIfacesRef.current = cleaned;
                includeIfacesRef.current = [];
                void commitTun(mtuRef.current, routesRef.current, cleaned, []);
              } else {
                setIncludeIfaces(cleaned);
                setExcludeIfaces([]);
                includeIfacesRef.current = cleaned;
                excludeIfacesRef.current = [];
                void commitTun(mtuRef.current, routesRef.current, [], cleaned);
              }
            };
            const addManual = () => {
              if (/[\x00-\x1f\x7f]/.test(manualIface)) {
                setError("网卡名称不能包含控制字符");
                return;
              }
              const trimmed = manualIface.trim();
              if (!trimmed) return;
              if (activeList.length >= 32 && !activeList.includes(trimmed)) {
                setError("最多选择 32 个网卡");
                return;
              }
              setManualIface("");
              if (!activeList.includes(trimmed)) {
                applyList([...activeList, trimmed]);
              }
            };
            return (
              <div className="tun-nic-body">
                <div className="tun-nic-chips" role="group" aria-label={interfaceMode === "exclude" ? "选择要排除的网卡" : "选择仅接管的网卡"}>
                  {availableIfaces.map((nic) => {
                    const selected = activeList.includes(nic.name);
                    return (
                      <button
                        key={nic.name}
                        type="button"
                        className={`tun-nic-chip${selected ? " is-selected" : ""}`}
                        aria-pressed={selected}
                        disabled={connected || blocked}
                        onClick={() =>
                          applyList(
                            selected
                              ? activeList.filter((name) => name !== nic.name)
                              : [...activeList, nic.name],
                          )
                        }
                      >
                        <strong>{nic.name}</strong>
                        {nic.displayName && <small>{nic.displayName}</small>}
                      </button>
                    );
                  })}
                  {staleNames.map((name) => (
                    <button
                      key={`stale-${name}`}
                      type="button"
                      className="tun-nic-chip is-selected is-offline"
                      aria-pressed="true"
                      disabled={connected || blocked}
                      title="当前未检测到该网卡，点击移除"
                      onClick={() => applyList(activeList.filter((item) => item !== name))}
                    >
                      <strong>{name}</strong>
                      <small>未在线 · 移除</small>
                    </button>
                  ))}
                </div>
                <div className="tun-nic-add-row">
                  <input
                    type="text"
                    aria-label="手动输入网卡名称"
                    value={manualIface}
                    disabled={connected || blocked}
                    placeholder="手动输入网卡名，例如 en5 或 Ethernet"
                    autoComplete="off"
                    spellCheck={false}
                    onChange={(e) => setManualIface(e.target.value)}
                    onKeyDown={(e) => {
                      if (!e.nativeEvent.isComposing && e.key === "Enter") {
                        e.preventDefault();
                        addManual();
                      }
                    }}
                  />
                  <button
                    type="button"
                    className="button subtle tiny"
                    disabled={connected || blocked || !manualIface.trim()}
                    onClick={addManual}
                  >
                    添加
                  </button>
                </div>
              </div>
            );
          })()}
        </div>
      </div>
      </details>
    </section>
  );
}
