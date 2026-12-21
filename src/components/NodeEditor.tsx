import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Eye, EyeOff } from "lucide-react";
import { parseDocument, stringify } from "yaml";
import { api } from "../api";
import { PROTOCOL_FIELDS, type NodeField } from "../data/protocolFields";
import type { ActionErrorHandler, NodeConfig } from "../types";
import { cx } from "../utils";
import InterfacePicker from "./InterfacePicker";
import { GlidingGroup, Modal, Select, Spinner } from "./ui";

export function getField(config: NodeConfig, path: string): unknown {
  return path.split(".").reduce<unknown>(
    (value, key) =>
      value && typeof value === "object"
        ? (value as NodeConfig)[key]
        : undefined,
    config,
  );
}

export function setField(
  config: NodeConfig,
  path: string,
  value: unknown,
): NodeConfig {
  const result = structuredClone(config);
  const keys = path.split(".");
  let target = result;
  const parents: [NodeConfig, string][] = [];
  for (const key of keys.slice(0, -1)) {
    if (
      !target[key] ||
      typeof target[key] !== "object" ||
      Array.isArray(target[key])
    ) {
      target[key] = {};
    }
    parents.push([target, key]);
    target = target[key] as NodeConfig;
  }
  if (value === undefined) delete target[keys.at(-1)!];
  else target[keys.at(-1)!] = value;
  for (const [parent, key] of parents.reverse()) {
    if (Object.keys(parent[key] as object).length === 0) delete parent[key];
  }
  return result;
}

function parseConfig(text: string): NodeConfig {
  const document = parseDocument(text, { uniqueKeys: true });
  if (document.errors.length) throw new Error(document.errors[0].message);
  const value = document.toJS({ maxAliasCount: 20 });
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("请输入一个单节点配置对象");
  }
  if (typeof value.type !== "string" || !value.type.trim()) {
    throw new Error("请填写节点协议 type");
  }
  return value;
}

function initialConfig(type: string): NodeConfig {
  if (type === "direct") {
    return {
      type,
      name: "",
      "interface-name": "",
    };
  }
  return {
    type,
    name: "",
    server: "",
    port: 443,
    ...(type === "ss"
      ? { cipher: "aes-128-gcm" }
      : type === "vmess"
        ? { cipher: "auto", alterId: 0 }
        : {}),
  };
}

export default function NodeEditor({
  nodeId,
  busy,
  onClose,
  onSave,
  onLinks,
}: {
  nodeId?: string | null;
  busy: boolean;
  onClose: () => void;
  onSave: (value: NodeConfig, onError?: ActionErrorHandler) => Promise<boolean>;
  onLinks?: (links: string, onError?: ActionErrorHandler) => Promise<boolean>;
}) {
  const [config, setConfig] = useState<NodeConfig>(() => initialConfig("ss"));
  const [drafts, setDrafts] = useState<Record<string, NodeConfig>>({});
  const [mode, setMode] = useState<"form" | "yaml" | "links">(
    !nodeId && onLinks ? "links" : "form",
  );
  const [yaml, setYaml] = useState("");
  const [links, setLinks] = useState("");
  const [loadFailed, setLoadFailed] = useState(false);
  const [loading, setLoading] = useState(Boolean(nodeId));
  const [error, setError] = useState<string | null>(null);
  const [fieldErrors, setFieldErrors] = useState<Record<string, string>>({});
  const [generation, setGeneration] = useState(0);
  const errorId = useId();
  const errorRef = useRef<HTMLDivElement>(null);
  const editorBodyRef = useRef<HTMLDivElement>(null);
  const prevLoadingRef = useRef(loading);
  const protocol = String(config.type);
  const fields = PROTOCOL_FIELDS[protocol]?.fields ?? [];
  const groups = useMemo(
    () => Array.from(new Set(fields.map((field) => field.group))),
    [fields],
  );
  const known = new Set(["type", ...fields.map((f) => f.path.split(".")[0])]);
  const extra = Object.keys(config).filter((key) => !known.has(key));

  useEffect(() => {
    if (!nodeId) return;
    let active = true;
    api
      .nodeConfig(nodeId)
      .then((value) => {
        if (!active) return;
        setConfig(value);
        setGeneration((n) => n + 1);
        if (!PROTOCOL_FIELDS[String(value.type)]) {
          setYaml(stringify(value));
          setMode("yaml");
        }
      })
      .catch((e) => {
        if (active) {
          setError(String(e));
          setLoadFailed(true);
        }
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [nodeId]);

  useEffect(() => {
    const justFinishedLoading = prevLoadingRef.current && !loading;
    prevLoadingRef.current = loading;
    if (loading || loadFailed) return;
    if (!justFinishedLoading && mode !== "yaml" && mode !== "links") return;
    const raf = window.requestAnimationFrame(() => {
      const root = editorBodyRef.current;
      if (!root) return;
      const target =
        mode === "yaml" || mode === "links"
          ? root.querySelector<HTMLElement>("textarea:not(:disabled)")
          : [...root.querySelectorAll<HTMLElement>('input:not(:disabled):not([type="hidden"]), textarea:not(:disabled)')].find(
              (el) => el.getClientRects().length > 0,
            );
      target?.focus({ preventScroll: true });
    });
    return () => window.cancelAnimationFrame(raf);
  }, [loading, loadFailed, mode]);

  useEffect(() => {
    if (!error) return;
    errorRef.current?.scrollIntoView({ block: "nearest" });
  }, [error]);

  const switchMode = (next: typeof mode) => {
    if (next === mode) return;
    try {
      if (mode === "yaml") {
        const parsed = parseConfig(yaml);
        if (next === "form" && !PROTOCOL_FIELDS[String(parsed.type)]) {
          throw new Error("此协议请使用完整 YAML 编辑，保存时由内核校验");
        }
        setConfig(parsed);
        setFieldErrors({});
        setGeneration((n) => n + 1);
      }
      if (next === "yaml") {
        if (Object.keys(fieldErrors).length) {
          throw new Error("请先修正参数格式错误");
        }
        setYaml(stringify(config));
      }
      setMode(next);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  };

  const submit = async () => {
    setError(null);
    if (mode === "links") {
      if (!links.trim()) {
        setError("请填写分享链接，每行一个");
        return;
      }
      await onLinks?.(links, setError);
      return;
    }
    try {
      if (mode === "form" && Object.keys(fieldErrors).length) {
        throw new Error("请先修正参数格式错误");
      }
      const value = mode === "yaml" ? parseConfig(yaml) : structuredClone(config);
      if (String(value.type || "").toLowerCase() === "direct") {
        if (!String(value["interface-name"] || "").trim()) {
          throw new Error("请选择或填写出站网卡");
        }
        delete value.server;
        delete value.port;
      } else {
        if (!String(value.server || "").trim()) {
          throw new Error("请输入服务器地址");
        }
        if (
          !Number.isInteger(value.port) ||
          Number(value.port) < 1 ||
          Number(value.port) > 65535
        ) {
          throw new Error("端口需为 1–65535 的整数");
        }
      }
      await onSave(value, setError);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  return (
    <Modal
      wide
      title={nodeId ? "编辑节点" : "添加节点"}
      description={
        protocol === "direct" && mode !== "links"
          ? "通过指定本机网卡直接发出流量，无需填写服务器地址，保存后即可在规则中选择。"
          : nodeId
            ? "保留现有参数，修改后自动检查配置并核验连接。"
            : "有分享链接时直接粘贴即可；没有链接时，再按服务商提供的信息手动填写。"
      }
      canClose={!busy}
      onClose={onClose}
      className="node-editor"
      footer={
        <>
          <button className="button ghost" type="button" disabled={busy} onClick={onClose}>
            取消
          </button>
          <button
            className="button primary"
            type="button"
            disabled={busy || loading || loadFailed}
            onClick={() => void submit()}
          >
            {busy && <Spinner />}
            {protocol === "direct" && mode !== "links"
              ? nodeId
                ? "保存"
                : "添加"
              : nodeId
                ? "保存并核验"
                : "添加并核验"}
          </button>
        </>
      }
    >
      {loading ? (
        <div className="editor-loading">
          <Spinner />
          正在读取完整节点配置
        </div>
      ) : (
        <div ref={editorBodyRef}>
          <div className="editor-toolbar">
            <GlidingGroup activeKey={`${mode}:${Boolean(!nodeId && onLinks)}`} className="segmented" ariaLabel="节点编辑方式">
              <button
                type="button"
                className={cx(mode === "form" && "active")}
                onClick={() => switchMode("form")}
              >
                手动填写
              </button>
              <button
                type="button"
                className={cx(mode === "yaml" && "active")}
                onClick={() => switchMode("yaml")}
              >
                高级配置（YAML）
              </button>
              {!nodeId && onLinks && (
                <button
                  type="button"
                  className={cx(mode === "links" && "active")}
                  onClick={() => switchMode("links")}
                >
                  分享链接
                </button>
              )}
            </GlidingGroup>
            {mode === "form" && (
              <div className="editor-protocol">
                <span>协议</span>
                <Select
                  value={protocol}
                  ariaLabel="节点协议"
                  options={Object.entries(PROTOCOL_FIELDS).map(
                    ([value, item]) => ({ value, label: item.label }),
                  )}
                  onChange={(next) => {
                    setDrafts((current) => ({ ...current, [protocol]: config }));
                    setConfig(drafts[next] ?? initialConfig(next));
                    setFieldErrors({});
                    setError(null);
                    setGeneration((n) => n + 1);
                  }}
                />
              </div>
            )}
          </div>
          {error && (
            <div
              className="form-error"
              id={errorId}
              role="alert"
              ref={errorRef}
              tabIndex={-1}
            >
              {error}
            </div>
          )}
          {mode === "links" ? (
            <label className="field">
              <span>分享链接</span>
              <textarea
                autoFocus
                rows={10}
                value={links}
                onChange={(e) => setLinks(e.target.value)}
                placeholder="每行一个链接，任何未识别行都会显示行号"
              />
            </label>
          ) : mode === "yaml" ? (
            <label className="field yaml-field">
              <span>
                完整单节点配置
                <em>{yaml ? yaml.split("\n").length : 0} 行</em>
              </span>
              <textarea
                className="code-editor"
                rows={18}
                spellCheck={false}
                autoCapitalize="off"
                autoCorrect="off"
                value={yaml}
                onChange={(e) => setYaml(e.target.value)}
              />
              <small>
                此视图包含节点凭据。只接受单节点对象，已有高级字段会完整保留。
              </small>
            </label>
          ) : (
            <>
              {groups.map((group) => {
                const groupFields = fields.filter(
                  (field) => field.group === group,
                );
                const configured = groupFields.filter(
                  (field) => getField(config, field.path) !== undefined,
                ).length;
                return (
                  <details
                    className="editor-section"
                    key={`${protocol}-${group}`}
                    open={group === "基本信息" || undefined}
                  >
                    <summary>
                      {group}
                      <span>
                        {configured ? `${configured} 项已配置` : "使用内核默认"}
                      </span>
                    </summary>
                    <div className="form-grid">
                      {groupFields.map((field) => (
                        <ParameterField
                          key={`${protocol}-${generation}-${field.path}`}
                          protocol={protocol}
                          field={field}
                          value={getField(config, field.path)}
                          onChange={(value) =>
                            setConfig((current) =>
                              setField(current, field.path, value),
                            )
                          }
                          onError={(message) =>
                            setFieldErrors((current) => {
                              const next = { ...current };
                              if (message) next[field.path] = message;
                              else delete next[field.path];
                              return next;
                            })
                          }
                        />
                      ))}
                    </div>
                  </details>
                );
              })}
              {extra.length > 0 && (
                <p className="form-note">
                  另保留 {extra.length} 项高级参数（{extra.join("、")}
                  ），可在 YAML 中查看；未核对字段的支持情况以内核为准。
                </p>
              )}
              <p className="form-note">
                {protocol === "direct"
                  ? "指定网卡直连会将命中的连接或特定域名 DNS 直接从所选本机网卡发出，不经过远端代理。"
                  : "TLS、传输和高级参数按服务端配置填写。隐藏或折叠参数不会丢失；配置通过校验后仍需完成真实握手和出口核验。"}
              </p>
            </>
          )}
        </div>
      )}
    </Modal>
  );
}

function ParameterField({
  protocol,
  field,
  value,
  onChange,
  onError,
}: {
  protocol: string;
  field: NodeField;
  value: unknown;
  onChange: (value: unknown) => void;
  onError: (message: string | null) => void;
}) {
  const id = useId();
  const help =
    field.help ||
    (/(^|\.)(certificate|private-key|ca)$/.test(field.path)
      ? "支持 PEM 内容或文件完整路径；备份时可选择包含引用文件。"
      : null);
  const [revealed, setRevealed] = useState(false);
  const [raw, setRaw] = useState(() =>
    value === undefined
      ? ""
      : field.type === "object"
        ? stringify(value)
        : field.type === "list" && Array.isArray(value)
          ? value.join("\n")
          : String(value),
  );
  const [error, setError] = useState<string | null>(null);

  const update = (text: string) => {
    setRaw(text);
    try {
      let parsed: unknown = text === "" ? undefined : text;
      if (text !== "" && field.type === "number") {
        parsed = Number(text);
        if (!Number.isSafeInteger(parsed)) {
          throw new Error("请输入安全范围内的整数");
        }
      } else if (text !== "" && field.type === "list") {
        parsed = text
          .split(/[\n,]/)
          .map((part) => part.trim())
          .filter(Boolean);
      } else if (text !== "" && field.type === "object") {
        const doc = parseDocument(text, { uniqueKeys: true });
        if (doc.errors.length) throw new Error(doc.errors[0].message);
        parsed = doc.toJS({ maxAliasCount: 20 });
        if (!parsed || typeof parsed !== "object") {
          throw new Error("请输入结构化 YAML 对象或数组");
        }
      }
      setError(null);
      onError(null);
      onChange(parsed);
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setError(message);
      onError(message);
    }
  };

  return (
    <div
      className={cx(
        "field",
        (field.type === "object" || field.type === "list") && "full",
      )}
    >
      <label htmlFor={id}>
        {field.label}
        {field.path !== field.label && (
          <span className="parameter-key">{field.path}</span>
        )}
      </label>
      {field.path === "interface-name" ? (
        <InterfacePicker
          ariaLabel={field.label}
          value={String(value ?? "")}
          allowAuto={protocol !== "direct"}
          autoLabel="跟随默认出站网卡"
          placeholder={protocol === "direct" ? "选择出站网卡" : "跟随默认出站网卡"}
          onChange={(next) => {
            setError(null);
            onError(null);
            onChange(next.trim() ? next.trim() : undefined);
          }}
        />
      ) : field.type === "bool" ? (
        <Select
          value={value === undefined ? "default" : value ? "true" : "false"}
          ariaLabel={field.label}
          options={[
            { value: "default", label: "未配置 · 内核默认" },
            { value: "true", label: "开启" },
            { value: "false", label: "关闭" },
          ]}
          onChange={(v) =>
            onChange(v === "default" ? undefined : v === "true")
          }
        />
      ) : field.choices ? (
        <Select
          value={String(value ?? "")}
          ariaLabel={field.label}
          options={[
            { value: "", label: "未配置 · 内核默认" },
            ...Array.from(
              new Set([...field.choices, ...(value ? [String(value)] : [])]),
            ).map((v) => ({ value: v, label: v })),
          ]}
          onChange={(v) => onChange(v || undefined)}
        />
      ) : field.type === "object" || field.type === "list" ? (
        <textarea
          id={id}
          rows={field.type === "object" ? 4 : 2}
          value={raw}
          onChange={(e) => update(e.target.value)}
          spellCheck={false}
          placeholder={
            field.type === "list"
              ? "每行一项或用逗号分隔；留空使用默认"
              : "YAML 结构；留空不配置"
          }
          aria-invalid={Boolean(error)}
        />
      ) : (
        <div className="parameter-input">
          <input
            id={id}
            type={field.secret && !revealed ? "password" : "text"}
            inputMode={field.type === "number" ? "numeric" : undefined}
            autoComplete="off"
            value={raw}
            onChange={(e) => update(e.target.value)}
            placeholder={field.path === "server" ? "example.com 或 IP" : "未配置"}
            aria-invalid={Boolean(error)}
          />
          {field.secret && (
            <button
              className="icon-button small"
              type="button"
              aria-label={revealed ? "隐藏参数" : "显示参数"}
              onClick={() => setRevealed((v) => !v)}
            >
              {revealed ? <EyeOff size={14} /> : <Eye size={14} />}
            </button>
          )}
        </div>
      )}
      {error ? (
        <small className="field-error" role="alert">
          {error}
        </small>
      ) : (
        help && <small>{help}</small>
      )}
    </div>
  );
}
