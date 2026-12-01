import { useCallback, useEffect, useRef, useState } from "react";
import { Check, ChevronDown, ChevronRight, Sparkles, TriangleAlert } from "lucide-react";
import { api } from "../api";
import type {
  ActionErrorHandler,
  RulePresetView,
  RuleTarget,
  Snapshot,
  TargetKind,
} from "../types";
import { countryMark, countryName, cx, matchTypeLabels } from "../utils";
import { Modal, ModalDismissButton, Select, Spinner } from "./ui";

export default function RulePresetsDrawer({
  snapshot,
  busy,
  onClose,
  onApply,
}: {
  snapshot: Snapshot;
  busy: boolean;
  onClose: () => void;
  onApply: (
    presetId: string,
    target?: RuleTarget | null,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
}) {
  const [presets, setPresets] = useState<RulePresetView[] | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [applyingId, setApplyingId] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [targets, setTargets] = useState<Record<string, { kind: TargetKind; region: string }>>({});
  const defaultRegionRef = useRef(snapshot.selectedRegion || snapshot.regions[0]?.code || "");
  defaultRegionRef.current = snapshot.selectedRegion || snapshot.regions[0]?.code || "";

  const loadPresets = useCallback(async () => {
    setLoading(true);
    try {
      const next = await api.listRulePresets();
      setPresets(next);
      setTargets((prev) => {
        const updated = { ...prev };
        for (const item of next) {
          if (!updated[item.id]) {
            updated[item.id] = {
              kind: item.defaultTarget.kind,
              region: defaultRegionRef.current,
            };
          }
        }
        return updated;
      });
      setError(null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadPresets();
  }, [loadPresets]);

  const handleApply = async (preset: RulePresetView) => {
    if (busy || applyingId) return;
    setError(null);
    let target: RuleTarget | null = null;
    if (preset.targetConfigurable) {
      const choice = targets[preset.id] ?? {
        kind: preset.defaultTarget.kind,
        region: defaultRegionRef.current,
      };
      if (choice.kind === "region") {
        const validRegion = snapshot.regions.some((r) => r.code === choice.region)
          ? choice.region
          : snapshot.regions[0]?.code || "";
        if (!validRegion) {
          setError("请先在节点页核验至少一个地区，或改选「默认出口」");
          return;
        }
        target = { kind: "region", value: validRegion };
      } else {
        target = { kind: choice.kind, value: null };
      }
    }
    setApplyingId(preset.id);
    try {
      const ok = await onApply(preset.id, target, setError);
      if (ok) {
        await loadPresets();
      }
    } finally {
      setApplyingId(null);
    }
  };

  return (
    <Modal
      title="场景规则预设"
      description="透明可预览的一键分流规则包。按精确条件自动去重，绝不覆盖已有的本地自定义规则。"
      wide
      onClose={onClose}
      canClose={!applyingId}
      footer={
        <ModalDismissButton onFallback={onClose} disabled={Boolean(applyingId)}>
          完成
        </ModalDismissButton>
      }
    >
      {error && (
        <p className="form-error" role="alert">
          <TriangleAlert size={14} aria-hidden="true" /> {error}
        </p>
      )}
      {loading && !presets ? (
        <div className="preset-loading">
          <Spinner />
          <span>正在加载场景预设…</span>
        </div>
      ) : (
        <div className="rule-preset-list">
          {(presets ?? []).map((preset) => {
            const isExpanded = Boolean(expanded[preset.id]);
            const choice = targets[preset.id] ?? {
              kind: preset.defaultTarget.kind,
              region: snapshot.selectedRegion || snapshot.regions[0]?.code || "",
            };
            const allInstalled = preset.newCount === 0;
            const isApplying = applyingId === preset.id;
            return (
              <article className="rule-preset-card" key={preset.id}>
                <div className="rule-preset-head">
                  <div className="rule-preset-copy">
                    <div className="rule-preset-title-row">
                      <strong>{preset.name}</strong>
                      <span className={cx("preset-count-pill", allInstalled && "done")}>
                        {allInstalled
                          ? `已全部添加 (${preset.totalCount})`
                          : preset.duplicateCount > 0
                            ? `将新增 ${preset.newCount} · 跳过 ${preset.duplicateCount}`
                            : `共 ${preset.totalCount} 条`}
                      </span>
                      {preset.requiresGeosite && (
                        <span className="preset-dep-pill">GeoSite</span>
                      )}
                      {preset.requiresGeoip && (
                        <span className="preset-dep-pill">GeoIP</span>
                      )}
                    </div>
                    <p>{preset.summary}</p>
                  </div>
                  <button
                    type="button"
                    className={cx("button small", allInstalled ? "ghost" : "primary")}
                    disabled={busy || Boolean(applyingId) || allInstalled}
                    onClick={() => void handleApply(preset)}
                  >
                    {isApplying ? (
                      <Spinner size={13} />
                    ) : allInstalled ? (
                      <Check size={13} aria-hidden="true" />
                    ) : (
                      <Sparkles size={13} aria-hidden="true" />
                    )}
                    {allInstalled ? "已应用" : "一键导入"}
                  </button>
                </div>

                {preset.targetConfigurable && (
                  <div className="rule-preset-target-row">
                    <span>目标出口</span>
                    <div className="rule-preset-target-controls">
                      <Select
                        value={choice.kind}
                        onChange={(value) =>
                          setTargets((prev) => ({
                            ...prev,
                            [preset.id]: {
                              ...choice,
                              kind: value as TargetKind,
                            },
                          }))
                        }
                        disabled={busy || Boolean(applyingId)}
                        ariaLabel={`${preset.name} 目标类型`}
                        options={[
                          { value: "default", label: "默认出口" },
                          ...(snapshot.regions.length > 0
                            ? [{ value: "region", label: "指定地区" }]
                            : []),
                          { value: "direct", label: "直连" },
                          { value: "reject", label: "拒绝" },
                        ]}
                      />
                      {choice.kind === "region" && snapshot.regions.length > 0 && (
                        <Select
                          value={choice.region}
                          onChange={(value) =>
                            setTargets((prev) => ({
                              ...prev,
                              [preset.id]: {
                                ...choice,
                                region: value,
                              },
                            }))
                          }
                          disabled={busy || Boolean(applyingId)}
                          ariaLabel={`${preset.name} 目标地区`}
                          options={snapshot.regions.map((region) => ({
                            value: region.code,
                            label: `${countryMark(region.code)} ${countryName(region.code)}`,
                          }))}
                        />
                      )}
                    </div>
                  </div>
                )}

                <button
                  type="button"
                  className="preset-preview-toggle"
                  aria-expanded={isExpanded}
                  onClick={() =>
                    setExpanded((prev) => ({ ...prev, [preset.id]: !prev[preset.id] }))
                  }
                >
                  {isExpanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                  <span>查看具体规则条目（{preset.totalCount}）</span>
                </button>

                {isExpanded && (
                  <ul className="preset-entry-list">
                    {preset.entries.map((entry, idx) => (
                      <li
                        key={`${entry.matchType}-${entry.value}-${idx}`}
                        className={cx(entry.alreadyExists && "exists")}
                      >
                        <span className="preset-entry-kind">
                          {matchTypeLabels[entry.matchType]}
                        </span>
                        <code>{entry.value}</code>
                        {entry.alreadyExists && <em>已存在</em>}
                      </li>
                    ))}
                  </ul>
                )}
              </article>
            );
          })}
        </div>
      )}
    </Modal>
  );
}
