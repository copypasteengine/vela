import { useEffect, useRef, useState } from "react";
import { Layers } from "lucide-react";
import { api } from "../api";
import type { ActionResult, RuleResource, RuleResourceInput } from "../types";
import { dateTime } from "../utils";
import { ConfirmDialog, Select } from "./ui";

const empty = (): RuleResourceInput => ({
  name: "",
  behavior: "domain",
  format: "auto",
  url: "",
  content: "",
});

export default function RuleResourceSettings({
  busy,
  onAction,
  revision,
  onResourceRules,
}: {
  revision: number;
  busy: boolean;
  onAction: (key: string, action: () => Promise<ActionResult>) => Promise<boolean>;
  onResourceRules: (id: string) => void;
}) {
  const [resources, setResources] = useState<RuleResource[]>([]);
  const [draft, setDraft] = useState<RuleResourceInput>(empty);
  const [editing, setEditing] = useState<{ id: string; revision: string } | null>(null);
  const [expanded, setExpanded] = useState(false);
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<RuleResource | null>(null);
  const [cleaning, setCleaning] = useState<RuleResource[] | null>(null);
  const sequence = useRef(0);
  const editorRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const request = ++sequence.current;
    void api
      .ruleResources()
      .then((value) => {
        if (request === sequence.current) setResources(value);
      })
      .catch((cause) => {
        if (request === sequence.current) setError(String(cause));
      });
    return () => {
      sequence.current++;
    };
  }, [revision]);

  const run = async (action: () => Promise<ActionResult>, clear = false) => {
    if (working || busy) return;
    setWorking(true);
    setError(null);
    try {
      const ok = await onAction("rule-resource", async () => {
        try {
          return await action();
        } catch (cause) {
          setError(String(cause));
          throw cause;
        }
      });
      if (ok) {
        const request = ++sequence.current;
        const next = await api.ruleResources();
        if (request === sequence.current) setResources(next);
        setDeleting(null);
        setCleaning(null);
        if (clear) {
          setDraft(empty());
          setEditing(null);
          setExpanded(false);
        }
      }
    } catch (cause) {
      setError(String(cause));
    } finally {
      setWorking(false);
    }
  };

  const edit = async (resource: RuleResource) => {
    if (working || busy || editing) return;
    setWorking(true);
    setError(null);
    try {
      const data = await api.ruleResourceEdit(resource.id);
      setDraft(data.input);
      setEditing({ id: resource.id, revision: data.revision });
      setExpanded(true);
      requestAnimationFrame(() => {
        editorRef.current?.scrollIntoView({ block: "nearest" });
        editorRef.current?.querySelector("input")?.focus();
      });
    } catch (cause) {
      setError(String(cause));
    } finally {
      setWorking(false);
    }
  };

  const disabled = working || busy;

  return (
    <section className="setting-section rule-resource-settings" data-setting-card="rule-resources">
      <div className="settings-card-head">
        <span className="settings-card-icon" aria-hidden="true">
          <Layers size={15} />
        </span>
        <div>
          <h2>规则资源</h2>
          <p>管理订阅与手动导入的规则集，缓存按 30 天 / 256 MiB 自动清理。</p>
        </div>
        <div className="settings-head-right">
          <button
            type="button"
            className="button subtle tiny"
            disabled={disabled || !!editing}
            onClick={() => {
              const next = !expanded;
              setExpanded(next);
              if (next) {
                requestAnimationFrame(() => editorRef.current?.querySelector("input")?.focus());
              }
            }}
          >
            {expanded && !editing ? "收起导入" : "导入规则资源"}
          </button>
          <button
            type="button"
            className="button subtle tiny"
            disabled={disabled}
            onClick={() => setCleaning(resources.filter((r) => r.references === 0))}
          >
            清理未使用资源与下载缓存
          </button>
        </div>
      </div>

      {error && (
        <div role="alert" className="form-error">
          {error}
        </div>
      )}

      {resources.length === 0 ? (
        <p className="settings-empty-hint">
          暂无规则资源（支持 YAML / Text / MRS）；可通过“规则”页规则绑定或右上角“导入规则资源”添加。
        </p>
      ) : (
        <ul className="rule-resource-list">
          {resources.map((resource) => (
            <li key={resource.id}>
              <div>
                <strong>{resource.name}</strong>
                <small>
                  {{
                    domain: "网站清单",
                    ipcidr: "地址清单",
                    classical: "混合规则",
                  }[resource.behavior] || resource.behavior}{" "}
                  · {resource.entries.toLocaleString()} 条 · {resource.references} 处引用 ·{" "}
                  {dateTime(resource.updatedAt)}
                </small>
                {resource.references > 0 && (
                  <button
                    type="button"
                    className="text-button rule-resource-ref-btn"
                    title={resource.rules
                      .slice(0, 8)
                      .map((rule) => `${rule.source} · ${rule.enabled ? "启用" : "停用"} · ${rule.value}`)
                      .join("\n")}
                    onClick={() => onResourceRules(resource.id)}
                  >
                    在规则页查看
                  </button>
                )}
              </div>
              <div className="settings-actions">
                <button
                  className="button subtle small"
                  disabled={disabled || !!editing || resource.id.startsWith("geosite-")}
                  onClick={() => void edit(resource)}
                  aria-label={`编辑 ${resource.name}`}
                >
                  编辑
                </button>
                <button
                  className="button subtle small"
                  disabled={disabled || !resource.refreshable}
                  onClick={() => void run(() => api.refreshRuleResource(resource.id))}
                  aria-label={`刷新 ${resource.name}`}
                >
                  刷新
                </button>
                <button
                  className="button subtle small"
                  disabled={disabled || resource.references > 0}
                  title={
                    resource.references ? "请先删除引用此资源的规则或订阅" : undefined
                  }
                  onClick={() => setDeleting(resource)}
                  aria-label={`删除 ${resource.name}`}
                >
                  删除
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}

      {(expanded || editing) && (
        <div ref={editorRef} className="rule-resource-editor">
          <div className="rule-resource-editor-head">
            <strong>{editing ? "编辑规则资源" : "导入规则资源"}</strong>
            {editing && (
              <small>
                保留资源标识与现有引用；网址资源将重新下载，粘贴内容改为本地快照。
              </small>
            )}
          </div>
          <label className="field">
            <span>名称</span>
            <input
              value={draft.name}
              disabled={disabled}
              maxLength={160}
              onChange={(event) => {
                const value = event.currentTarget.value;
                setDraft((current) => ({ ...current, name: value }));
              }}
            />
          </label>
          <div className="form-grid">
            <div className="field">
              <span>规则类型</span>
              <Select
                value={draft.behavior}
                onChange={(behavior) =>
                  setDraft((current) => ({ ...current, behavior }))
                }
                disabled={disabled}
                options={[
                  { value: "domain", label: "网站清单" },
                  { value: "ipcidr", label: "地址清单" },
                  { value: "classical", label: "混合规则" },
                ]}
              />
            </div>
            <div className="field">
              <span>资源格式</span>
              <Select
                value={draft.format}
                onChange={(format) => setDraft((current) => ({ ...current, format }))}
                disabled={disabled}
                options={[
                  { value: "auto", label: "自动识别 · 默认" },
                  { value: "yaml", label: "YAML · payload 列表" },
                  { value: "text", label: "Text · 每行一条" },
                  { value: "mrs", label: "MRS · 压缩规则集" },
                ]}
              />
            </div>
          </div>
          <label className="field">
            <span>下载网址</span>
            <input
              value={draft.url ?? ""}
              type="url"
              disabled={disabled}
              placeholder="https://…"
              onChange={(event) => {
                const value = event.currentTarget.value;
                setDraft((current) => ({ ...current, url: value }));
              }}
            />
          </label>
          {draft.format !== "mrs" && (
            <label className="field">
              <span>或粘贴内容（优先使用粘贴内容）</span>
              <textarea
                rows={5}
                value={draft.content ?? ""}
                disabled={disabled}
                placeholder={
                  draft.format === "yaml"
                    ? "payload:\n  - '+.example.com'"
                    : "+.example.com"
                }
                onChange={(event) => {
                  const value = event.currentTarget.value;
                  setDraft((current) => ({ ...current, content: value }));
                }}
              />
            </label>
          )}
          <div className="settings-actions">
            <button
              className="button primary"
              disabled={
                disabled ||
                !draft.name.trim() ||
                !(draft.url?.trim() || draft.content?.trim()) ||
                (draft.format === "mrs" &&
                  (draft.behavior === "classical" || !draft.url?.trim()))
              }
              onClick={() => {
                const input =
                  draft.format === "mrs" ? { ...draft, content: null } : draft;
                void run(
                  () =>
                    editing
                      ? api.saveRuleResource(editing.id, editing.revision, input)
                      : api.addRuleResource(input),
                  true,
                );
              }}
            >
              {working ? "正在验证…" : editing ? "验证并保存" : "验证并导入"}
            </button>
            <button
              type="button"
              className="button ghost"
              disabled={disabled}
              onClick={() => {
                setEditing(null);
                setDraft(empty());
                setExpanded(false);
              }}
            >
              {editing ? "取消编辑" : "取消"}
            </button>
          </div>
        </div>
      )}
      {deleting && (
        <ConfirmDialog
          title="删除规则资源"
          description={`删除未被引用的“${deleting.name}”。`}
          confirmLabel="删除"
          busy={disabled}
          onClose={() => setDeleting(null)}
          onConfirm={() => void run(() => api.deleteRuleResource(deleting.id))}
        />
      )}
      {cleaning && (
        <ConfirmDialog
          title="清理规则资源"
          description={`将删除 ${cleaning.length} 个无引用资源：${cleaning.map((r) => r.name).join("、") || "无"}。同时清空下载缓存，下次刷新会重新下载；有引用的本地快照会保留。`}
          confirmLabel="确认清理"
          busy={disabled}
          onClose={() => setCleaning(null)}
          onConfirm={() =>
            void run(() =>
              api.cleanRuleResources(
                cleaning.map((r) => r.id),
                true,
              ),
            )
          }
        />
      )}
    </section>
  );
}
