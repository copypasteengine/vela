import { useCallback, useEffect, useRef, useState } from "react";
import { Shield } from "lucide-react";
import { api } from "../api";
import type { ActionResult, TunPreferences } from "../types";
import { Select } from "./ui";
import {
  SavedIndicator,
  TextEntries,
  useTransientSaved,
  validIp,
} from "./SettingsFields";

const defaults: TunPreferences = { mtu: 9000, excludedRoutes: [] };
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
  });
  const [mtu, setMtu] = useState(String(preferences.mtu));
  const [manual, setManual] = useState(![9000, 1500, 1400].includes(preferences.mtu));
  const [routes, setRoutes] = useState(
    preferences.excludedRoutes.map(displayAddress),
  );
  const [errors, setErrors] = useState<(string | undefined)[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [savedPulse, markSaved] = useTransientSaved();

  const errorRef = useRef<HTMLParagraphElement>(null);
  const routesRef = useRef(routes);
  routesRef.current = routes;
  const mtuRef = useRef(mtu);
  mtuRef.current = mtu;
  const lastCommittedRef = useRef<string | null>(null);
  const localEditSeqRef = useRef(0);
  const dispatchedSeqRef = useRef(0);
  const pendingCommitRef = useRef(false);
  const ownCommitPendingRef = useRef(false);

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
    setErrors([]);
    setError(null);
  }, [savedJson]);

  const blocked = busy || saving;
  const mtuError = !/^\d+$/.test(mtu) || Number(mtu) < 1280 || Number(mtu) > 9000;
  const isDefault =
    preferences.mtu === 9000 && preferences.excludedRoutes.length === 0;

  const commitTun = useCallback(
    async (nextMtu: string, nextRoutes: string[]) => {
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
      const nextPayload: TunPreferences = {
        mtu: Number(nextMtu),
        excludedRoutes: cleanedRoutes,
      };
      const nextJson = JSON.stringify(nextPayload);
      const currentSavedDisplay = JSON.stringify({
        mtu: preferences.mtu,
        excludedRoutes: preferences.excludedRoutes.map(displayAddress),
      });
      const candidateDisplay = JSON.stringify({
        mtu: nextPayload.mtu,
        excludedRoutes: cleanedRoutes.map(displayAddress),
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
    [blocked, connected, markSaved, onAction, preferences.excludedRoutes, preferences.mtu],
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
          <Shield size={15} />
        </span>
        <div>
          <h2>连接兼容性</h2>
          <p>仅在 TUN 连接异常时调整，修改后自动保存。</p>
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
                setErrors([]);
                setError(null);
                lastCommittedRef.current = null;
                void commitTun("9000", []);
              }}
            >
              恢复默认
            </button>
          )}
        </div>
      </div>

      {connected && (
        <p className="form-note">当前正在使用 TUN，请先断开连接后再调整兼容设置。</p>
      )}
      {error && (
        <p className="form-error" role="alert" tabIndex={-1} ref={errorRef}>
          {error}
        </p>
      )}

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
              内网访问{routes.length ? ` · ${routes.filter((r) => r.trim()).length} 个地址` : ""}
            </span>
            <small>
              需要绕过 TUN 直连的内网设备 IP 或网段（如 192.168.1.10、10.0.0.0/8）。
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
      </div>
    </section>
  );
}
