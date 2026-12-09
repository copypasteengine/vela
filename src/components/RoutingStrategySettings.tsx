import { useEffect, useState } from "react";
import { Gauge, RotateCcw } from "lucide-react";
import { api } from "../api";
import type {
  ActionResult,
  AutoSelectStrategy,
  RoutingStrategyPreferences,
} from "../types";
import { cx } from "../utils";
import { SavedIndicator, useTransientSaved } from "./SettingsFields";
import { GlidingGroup, Spinner } from "./ui";

const DEFAULT_STRATEGY: RoutingStrategyPreferences = {
  strategy: "urlTest",
  healthCheckUrl: "https://www.gstatic.com/generate_204",
  intervalSecs: 60,
  toleranceMs: 100,
};

const PRESET_CHECK_URLS = [
  { label: "Google 204（默认）", url: "https://www.gstatic.com/generate_204" },
  { label: "Cloudflare 204", url: "https://cp.cloudflare.com/generate_204" },
  { label: "Apple Captive", url: "http://captive.apple.com/hotspot-detect.html" },
];

export default function RoutingStrategySettings({
  preferences = DEFAULT_STRATEGY,
  busy,
  connected,
  hidden,
  onAction,
}: {
  preferences?: RoutingStrategyPreferences;
  busy: boolean;
  connected: boolean;
  hidden?: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
}) {
  const saved: RoutingStrategyPreferences = {
    strategy: preferences.strategy ?? DEFAULT_STRATEGY.strategy,
    healthCheckUrl: preferences.healthCheckUrl || DEFAULT_STRATEGY.healthCheckUrl,
    intervalSecs: preferences.intervalSecs ?? DEFAULT_STRATEGY.intervalSecs,
    toleranceMs: preferences.toleranceMs ?? DEFAULT_STRATEGY.toleranceMs,
  };
  const savedKey = JSON.stringify(saved);

  const [strategy, setStrategy] = useState<AutoSelectStrategy>(saved.strategy);
  const [url, setUrl] = useState(saved.healthCheckUrl);
  const [interval, setIntervalDraft] = useState(String(saved.intervalSecs));
  const [tolerance, setToleranceDraft] = useState(String(saved.toleranceMs));
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [savedPulse, markSaved] = useTransientSaved();

  useEffect(() => {
    const next = JSON.parse(savedKey) as RoutingStrategyPreferences;
    setStrategy(next.strategy);
    setUrl(next.healthCheckUrl);
    setIntervalDraft(String(next.intervalSecs));
    setToleranceDraft(String(next.toleranceMs));
    setError(null);
  }, [savedKey]);

  const dirty =
    strategy !== saved.strategy ||
    url.trim() !== saved.healthCheckUrl ||
    interval.trim() !== String(saved.intervalSecs) ||
    (strategy === "urlTest" && tolerance.trim() !== String(saved.toleranceMs));
  const isDefault =
    saved.strategy === DEFAULT_STRATEGY.strategy &&
    saved.healthCheckUrl === DEFAULT_STRATEGY.healthCheckUrl &&
    saved.intervalSecs === DEFAULT_STRATEGY.intervalSecs &&
    saved.toleranceMs === DEFAULT_STRATEGY.toleranceMs;
  const blocked = busy || saving;

  const resetDraftTo = (next: RoutingStrategyPreferences) => {
    setStrategy(next.strategy);
    setUrl(next.healthCheckUrl);
    setIntervalDraft(String(next.intervalSecs));
    setToleranceDraft(String(next.toleranceMs));
    setError(null);
  };

  const commit = async (next: RoutingStrategyPreferences) => {
    const trimmedUrl = next.healthCheckUrl.trim();
    if (!/^https?:\/\/\S+$/i.test(trimmedUrl)) {
      setError("健康检查 URL 必须是有效的 http 或 https 地址");
      return;
    }
    if (!Number.isInteger(next.intervalSecs) || next.intervalSecs < 30 || next.intervalSecs > 600) {
      setError("巡检间隔需为 30–600 之间的整数秒");
      return;
    }
    if (
      next.strategy === "urlTest" &&
      (!Number.isInteger(next.toleranceMs) || next.toleranceMs < 0 || next.toleranceMs > 500)
    ) {
      setError("延迟切换容差需为 0–500 之间的整数毫秒");
      return;
    }
    setError(null);
    setSaving(true);
    try {
      const ok = await onAction("routing-strategy", async () => {
        try {
          return await api.setRoutingStrategyPreferences({
            ...next,
            healthCheckUrl: trimmedUrl,
          });
        } catch (cause) {
          setError(cause instanceof Error ? cause.message : String(cause));
          throw cause;
        }
      });
      if (ok) {
        resetDraftTo({ ...next, healthCheckUrl: trimmedUrl });
        markSaved();
      }
    } finally {
      setSaving(false);
    }
  };

  const handleRestoreDefaults = () => {
    if (isDefault) {
      resetDraftTo(DEFAULT_STRATEGY);
      return;
    }
    void commit(DEFAULT_STRATEGY);
  };

  const handleSave = () => {
    const trimmedInterval = interval.trim();
    if (!/^\d+$/.test(trimmedInterval)) {
      setError("巡检间隔需为 30–600 之间的整数秒");
      return;
    }
    const parsedInterval = Number.parseInt(trimmedInterval, 10);
    let parsedTolerance = saved.toleranceMs;
    if (strategy === "urlTest") {
      const trimmedTolerance = tolerance.trim();
      if (!/^\d+$/.test(trimmedTolerance)) {
        setError("延迟切换容差需为 0–500 之间的整数毫秒");
        return;
      }
      parsedTolerance = Number.parseInt(trimmedTolerance, 10);
    }
    void commit({
      strategy,
      healthCheckUrl: url,
      intervalSecs: parsedInterval,
      toleranceMs: parsedTolerance,
    });
  };

  return (
    <section
      className="setting-section routing-strategy-card"
      hidden={hidden}
      data-setting-card="routing-strategy"
    >
      <div className="settings-card-head">
        <span className="settings-card-icon" aria-hidden="true">
          <Gauge size={15} />
        </span>
        <div>
          <h3>自动选路与健康检查</h3>
          <p>
            控制地区策略组与自动出口的节点切换逻辑（{connected ? "保存后热重载生效" : "连接时自动应用"}）。
          </p>
        </div>
        <div className="settings-head-right">
          <SavedIndicator saved={savedPulse} />
        </div>
      </div>

      <div className="settings-item-row strategy-mode-row">
        <div>
          <span>自动选路策略</span>
          <small>
            {strategy === "urlTest"
              ? "最低延迟（url-test）：持续比较延迟并切到更快节点，适合日常浏览。"
              : "稳定主备（fallback）：优先坚守延迟排序首节点，仅故障时切换，减少登录态/风控 IP 抖动。"}
          </small>
        </div>
        <GlidingGroup
          activeKey={strategy}
          className="segmented compact-mode"
          role="group"
          ariaLabel="自动选路策略"
        >
          <button
            type="button"
            className={cx(strategy === "urlTest" && "active")}
            aria-pressed={strategy === "urlTest"}
            disabled={blocked}
            onClick={() => {
              setStrategy("urlTest");
              setError(null);
            }}
          >
            最低延迟
          </button>
          <button
            type="button"
            className={cx(strategy === "fallback" && "active")}
            aria-pressed={strategy === "fallback"}
            disabled={blocked}
            onClick={() => {
              setStrategy("fallback");
              setError(null);
            }}
          >
            稳定主备
          </button>
        </GlidingGroup>
      </div>

      <div className="strategy-fields-grid">
        <label className="field full">
          <span>健康检查 URL</span>
          <input
            type="url"
            value={url}
            disabled={blocked}
            aria-label="健康检查 URL"
            onChange={(event) => {
              setUrl(event.target.value);
              setError(null);
            }}
            placeholder={DEFAULT_STRATEGY.healthCheckUrl}
          />
          <div className="strategy-url-presets">
            {PRESET_CHECK_URLS.map((preset) => (
              <button
                key={preset.url}
                type="button"
                className={cx("strategy-url-chip", url.trim() === preset.url && "active")}
                disabled={blocked}
                onClick={() => {
                  setUrl(preset.url);
                  setError(null);
                }}
              >
                {preset.label}
              </button>
            ))}
          </div>
        </label>

        <label className="field">
          <span>巡检间隔（秒）</span>
          <input
            type="number"
            min={30}
            max={600}
            step={10}
            value={interval}
            disabled={blocked}
            aria-label="健康检查巡检间隔"
            onChange={(event) => {
              setIntervalDraft(event.target.value);
              setError(null);
            }}
          />
          <small>建议 60–180 秒；范围 30–600。</small>
        </label>

        {strategy === "urlTest" && (
          <label className="field">
            <span>延迟切换容差（ms）</span>
            <input
              type="number"
              min={0}
              max={500}
              step={10}
              value={tolerance}
              disabled={blocked}
              aria-label="延迟切换容差"
              onChange={(event) => {
                setToleranceDraft(event.target.value);
                setError(null);
              }}
            />
            <small>新节点延迟优势超过该值才切换，避免频繁抖动。</small>
          </label>
        )}
      </div>

      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}

      <div className="settings-actions bypass-actions">
        <button
          type="button"
          className="button ghost small"
          aria-label="恢复默认选路策略"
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
          onClick={handleSave}
        >
          {saving ? <Spinner size={13} /> : null}
          {connected ? "保存并热重载" : "保存策略"}
        </button>
      </div>
    </section>
  );
}
