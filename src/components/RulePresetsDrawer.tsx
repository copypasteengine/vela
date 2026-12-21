import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, ChevronRight, Sparkles, TriangleAlert } from "lucide-react";
import { api } from "../api";
import type {
  ActionErrorHandler,
  NetworkInterfaceView,
  RulePresetView,
  RuleTarget,
  Snapshot,
  TargetKind,
} from "../types";
import { countryMark, countryName, cx, isDirectNode, matchTypeLabels } from "../utils";
import InterfacePicker from "./InterfacePicker";
import { Modal, ModalDismissButton, Select, Spinner } from "./ui";

export default function RulePresetsDrawer({
  snapshot,
  interfaces,
  busy,
  onClose,
  onApply,
}: {
  snapshot: Snapshot;
  interfaces?: NetworkInterfaceView[];
  busy: boolean;
  onClose: () => void;
  onApply: (
    presetId: string,
    target?: RuleTarget | null,
    outboundInterface?: string | null,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
}) {
  const [presets, setPresets] = useState<RulePresetView[] | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [applyingId, setApplyingId] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [fetchedInterfaces, setFetchedInterfaces] = useState<
    NetworkInterfaceView[] | null
  >(null);
  useEffect(() => {
    if (interfaces !== undefined) return;
    let active = true;
    void api
      .listNetworkInterfaces(false)
      .then((list) => {
        if (active) setFetchedInterfaces(list);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [interfaces]);
  const resolvedInterfaces = interfaces ?? fetchedInterfaces ?? undefined;
  const selectableNodes = useMemo(
    () =>
      snapshot.nodes.filter(
        (node) => node.available && (isDirectNode(node) || Boolean(node.geo)),
      ),
    [snapshot.nodes],
  );
  const [targets, setTargets] = useState<
    Record<
      string,
      {
        kind: TargetKind;
        region: string;
        nodeId: string;
        outboundInterface: string;
      }
    >
  >({});
  const defaultRegionRef = useRef(snapshot.selectedRegion || snapshot.regions[0]?.code || "");
  defaultRegionRef.current = snapshot.selectedRegion || snapshot.regions[0]?.code || "";
  const defaultNodeRef = useRef(selectableNodes[0]?.id || "");
  defaultNodeRef.current = selectableNodes[0]?.id || "";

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
              nodeId: defaultNodeRef.current,
              outboundInterface: "",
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
    const choice = targets[preset.id] ?? {
      kind: preset.defaultTarget.kind,
      region: defaultRegionRef.current,
      nodeId: defaultNodeRef.current,
      outboundInterface: "",
    };
    const effectiveKind = preset.targetConfigurable
      ? choice.kind
      : preset.defaultTarget.kind;
    if (preset.targetConfigurable) {
      if (choice.kind === "region") {
        const validRegion = snapshot.regions.some((r) => r.code === choice.region)
          ? choice.region
          : snapshot.regions[0]?.code || "";
        if (!validRegion) {
          setError("请先在节点页核验至少一个地区，或改选「默认出口」");
          return;
        }
        target = { kind: "region", value: validRegion };
      } else if (choice.kind === "node") {
        const validNode = selectableNodes.some((n) => n.id === choice.nodeId)
          ? choice.nodeId
          : selectableNodes[0]?.id || "";
        if (!validNode) {
          setError("没有可用的目标节点，请先添加直连网卡节点或完成代理节点核验");
          return;
        }
        target = { kind: "node", value: validNode };
      } else {
        target = { kind: choice.kind, value: null };
      }
    }
    const outboundInterface =
      effectiveKind === "reject"
        ? null
        : choice.outboundInterface.trim() || null;
    setApplyingId(preset.id);
    try {
      const ok = await onApply(preset.id, target, outboundInterface, setError);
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
              nodeId: selectableNodes[0]?.id || "",
              outboundInterface: "",
            };
            const effectiveKind = preset.targetConfigurable
              ? choice.kind
              : preset.defaultTarget.kind;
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
                          ...(selectableNodes.length > 0
                            ? [{ value: "node", label: "指定节点" }]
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
                      {choice.kind === "node" && selectableNodes.length > 0 && (
                        <Select
                          value={choice.nodeId}
                          onChange={(value) =>
                            setTargets((prev) => ({
                              ...prev,
                              [preset.id]: {
                                ...choice,
                                nodeId: value,
                              },
                            }))
                          }
                          disabled={busy || Boolean(applyingId)}
                          ariaLabel={`${preset.name} 目标节点`}
                          options={selectableNodes.map((node) => ({
                            value: node.id,
                            label: isDirectNode(node)
                              ? `直连 · ${node.name}${node.interfaceName ? ` (${node.interfaceName})` : ""}`
                              : `${countryMark(node.geo?.countryCode)} ${node.name}`,
                          }))}
                        />
                      )}
                    </div>
                  </div>
                )}

                {effectiveKind !== "reject" && (
                  <div className="rule-preset-target-row">
                    <span>出站网卡（可选）</span>
                    <div className="rule-preset-nic-controls">
                      <InterfacePicker
                        allowAuto
                        autoLabel="跟随默认出站网卡"
                        osDefaultInterface={snapshot.osOutboundInterface}
                        interfaces={resolvedInterfaces}
                        value={choice.outboundInterface}
                        onChange={(value) =>
                          setTargets((prev) => ({
                            ...prev,
                            [preset.id]: {
                              ...choice,
                              outboundInterface: value,
                            },
                          }))
                        }
                        disabled={busy || Boolean(applyingId)}
                        ariaLabel={`${preset.name} 出站网卡`}
                      />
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
