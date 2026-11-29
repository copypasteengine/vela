import { useId, useMemo, useRef, useState } from "react";
import { ArrowRight, Check, Link2, Search, Server } from "lucide-react";
import { api } from "../api";
import { interactionState } from "../experience";
import { chainDependents, traceProxyChain } from "../proxyChain";
import type { ActionErrorHandler, NodeConfig, NodeView, Snapshot } from "../types";
import { countryName, cx, protocolLabel } from "../utils";
import { Modal, SearchClearButton, Spinner, clearSearchOnEscape } from "./ui";

export type SaveProxyChain = (
  id: string | null,
  value: NodeConfig,
  onError?: ActionErrorHandler,
) => Promise<NodeView | null>;

export default function ProxyChainDialog({
  snapshot,
  busy,
  initialNode,
  onClose,
  onSave,
  onUse,
  onVerify,
}: {
  snapshot: Snapshot;
  busy: string | null;
  initialNode?: NodeView;
  onClose: () => void;
  onSave: SaveProxyChain;
  onUse: (nodeId: string, onError?: ActionErrorHandler) => Promise<boolean>;
  onVerify: (nodeIds: string[]) => void;
}) {
  const editing = Boolean(initialNode?.manual && initialNode.dialerProxy);
  const [exitId, setExitId] = useState(initialNode?.id ?? "");
  const [entryId, setEntryId] = useState(() =>
    editing
      ? snapshot.nodes.find((node) => node.name === initialNode?.dialerProxy)?.id ??
        "missing"
      : "",
  );
  const [customName, setCustomName] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const savingRef = useRef(false);
  const [saved, setSaved] = useState<NodeView | null>(null);
  const nodes = snapshot.nodes;
  const exit = nodes.find((node) => node.id === exitId);
  const entry = nodes.find((node) => node.id === entryId);
  const blocked = useMemo(
    () => chainDependents(editing ? initialNode?.name : undefined, nodes),
    [editing, initialNode?.name, nodes],
  );
  const entryChain = useMemo(() => traceProxyChain(entry, nodes), [entry, nodes]);
  const name = editing
    ? initialNode!.name
    : customName ?? (exit && entry ? `${exit.name} · 经 ${entry.name}` : "");
  const { routingBusy } = interactionState(snapshot, busy);
  const disabled = routingBusy || saving;
  const validation = !exit
    ? "请选择落地节点。"
    : !exit.available
      ? "落地节点的来源已停用，请先启用来源。"
      : !entryId && !editing
        ? "请选择入口节点。"
        : entryId && !entry
          ? "原入口节点已不存在，请重新选择。"
          : entry && (entry.id === exit.id || blocked.has(entry.name))
            ? "入口不能是落地节点自身，也不能经过这条线路。"
            : entryChain.error ??
              (!name.trim()
                ? "请填写线路名称。"
                : !editing && nodes.some((node) => node.name === name.trim())
                  ? "已有同名线路，请换一个名称。"
                  : null);
  const savedNode = saved ? nodes.find((node) => node.id === saved.id) : undefined;
  const savedChain = traceProxyChain(savedNode, nodes);
  const ready = Boolean(
    savedNode?.available &&
      savedNode.geo &&
      !savedNode.probeError &&
      !savedChain.error,
  );
  const hops = savedNode
    ? savedChain.hops
    : [...entryChain.hops, ...(exit ? [exit] : [])];
  const errorId = useId();

  const save = async () => {
    if (disabled || savingRef.current || validation || !exit) return;
    savingRef.current = true;
    setSaving(true);
    setError(null);
    try {
      // Load the complete node only for the save; credentials never appear in this UI.
      const value = await api.nodeConfig(exit.id);
      value.name = name.trim();
      if (entry) value["dialer-proxy"] = entry.name;
      else delete value["dialer-proxy"];
      const result = await onSave(editing ? exit.id : null, value, setError);
      if (result) setSaved(result);
    } catch (cause) {
      setError(String(cause));
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  };

  return (
    <Modal
      wide
      className="proxy-chain-dialog"
      title={saved ? "线路已保存" : editing ? "编辑链式代理" : "新建链式代理"}
      description={
        saved
          ? "核验通过后，可将这条线路设为默认出口。"
          : "先经过入口节点，再由落地节点连接目标服务；目标服务看到的是落地出口。"
      }
      onClose={() => {
        if (!savingRef.current && !busy) onClose();
      }}
      footer={
        <>
          <button
            type="button"
            className="button ghost"
            disabled={saving || busy !== null}
            onClick={onClose}
          >
            {saved ? "完成" : "取消"}
          </button>
          {saved ? (
            <button
              type="button"
              className="button primary"
              disabled={disabled || !ready}
              onClick={async () => {
                setError(null);
                if (savedNode && (await onUse(savedNode.id, setError))) {
                  onClose();
                }
              }}
            >
              {busy === "use-chain" && <Spinner />}
              设为默认出口
            </button>
          ) : (
            <button
              type="button"
              className="button primary"
              disabled={disabled || Boolean(validation)}
              onClick={() => void save()}
            >
              {saving && <Spinner />}
              保存并核验
            </button>
          )}
        </>
      }
    >
      <div className="chain-route" aria-label="流量经过顺序">
        <span className="chain-endpoint">本机</span>
        {hops.length ? (
          hops.map((node, index) => (
            <span className="chain-route-hop" key={`${node.id}-${index}`}>
              <ArrowRight size={16} aria-hidden="true" />
              <span
                className={cx(
                  "chain-hop",
                  index === hops.length - 1 && "chain-hop-exit",
                )}
              >
                <small>{index === hops.length - 1 ? "落地" : "入口"}</small>
                <strong title={node.name}>{node.name}</strong>
              </span>
            </span>
          ))
        ) : (
          <span className="chain-route-hop">
            <ArrowRight size={16} aria-hidden="true" />
            <span className="chain-placeholder">选择入口与落地</span>
          </span>
        )}
        <ArrowRight size={16} aria-hidden="true" />
        <span className="chain-endpoint">目标服务</span>
      </div>
      {saved ? (
        <div className="chain-result" role="status">
          <div className="chain-result-heading">
            <Check size={20} aria-hidden="true" />
            <strong>{saved.name}</strong>
          </div>
          {snapshot.scan.running ? (
            <p>
              <Spinner size={14} />
              正在核验整条线路，可以关闭窗口，稍后在节点页查看。
            </p>
          ) : savedChain.error ? (
            <p className="chain-failure">{savedChain.error}</p>
          ) : savedNode?.probeError ? (
            <>
              <p className="chain-failure">核验失败：{savedNode.probeError}</p>
              <button
                type="button"
                className="button subtle"
                disabled={disabled}
                onClick={() => onVerify([saved.id])}
              >
                重新核验
              </button>
            </>
          ) : ready ? (
            <p>核验通过，出口位于{countryName(savedNode!.geo!.countryCode)}。</p>
          ) : (
            <>
              <p>线路已保存，尚未完成出口核验。</p>
              <button
                type="button"
                className="button subtle"
                disabled={disabled}
                onClick={() => onVerify([saved.id])}
              >
                核验线路
              </button>
            </>
          )}
          <p>
            设为默认出口会固定对应地区的线路，使用该地区的规则也会跟随。
            {snapshot.directOnly
              ? "当前为全部直连，使用后将切换为分流。"
              : "分流时，直连规则继续生效。"}
            {!snapshot.connection.connected && "选择后，点击底部连接按钮开始使用。"}
          </p>
        </div>
      ) : (
        <>
          <fieldset className="chain-fields" disabled={disabled}>
            <div className="chain-picker-grid">
              <ChainNodePicker
                title="入口节点"
                hint="负责连接落地节点"
                nodes={nodes}
                value={entryId}
                allowNone={editing}
                onChange={(id) => {
                  setEntryId(id);
                  setError(null);
                }}
                unavailable={(node) =>
                  !node.available
                    ? "来源已停用"
                    : node.id === exitId
                      ? "已选为落地"
                      : blocked.has(node.name)
                        ? "会形成循环"
                        : null
                }
              />
              {editing ? (
                <section className="chain-fixed-exit">
                  <h3>落地节点</h3>
                  <p>最后一跳，决定目标服务看到的出口</p>
                  <Server size={22} aria-hidden="true" />
                  <strong>{exit?.name ?? "节点已不存在"}</strong>
                  <span>{exit && protocolLabel(exit.protocol)}</span>
                  <small>修改入口会重新核验这条线路。</small>
                </section>
              ) : (
                <ChainNodePicker
                  title="落地节点"
                  hint="最后一跳，决定目标服务看到的出口"
                  nodes={nodes}
                  value={exitId}
                  onChange={(id) => {
                    setExitId(id);
                    setError(null);
                  }}
                  unavailable={(node) =>
                    !node.available
                      ? "来源已停用"
                      : node.id === entryId
                        ? "已选为入口"
                        : null
                  }
                />
              )}
            </div>
            <label className="field chain-name">
              <span>线路名称</span>
              <input
                value={name}
                readOnly={editing}
                aria-label="线路名称"
                onChange={(event) => setCustomName(event.target.value)}
              />
              {!editing && (
                <small>
                  保存为独立手动线路，使用落地节点当前的参数；订阅更新不会同步更新这份落地参数。
                </small>
              )}
            </label>
          </fieldset>
          {entryChain.hops.length > 1 && (
            <p className="chain-hint">
              入口已有前置节点，将按上方顺序一起经过。
            </p>
          )}
          {!editing && exit?.dialerProxy && (
            <p className="chain-hint">
              新线路将使用本次选择的入口替代落地节点原有的前置链路。
            </p>
          )}
          {editing && !entryId && (
            <p className="chain-hint">保存后将移除前置入口，作为普通节点连接。</p>
          )}
          {validation && exitId && entryId && (
            <p className="chain-failure" role="status">
              {validation}
            </p>
          )}
        </>
      )}
      {error && (
        <p id={errorId} className="form-error" role="alert">
          {error}
        </p>
      )}
    </Modal>
  );
}

function ChainNodePicker({
  title,
  hint,
  nodes,
  value,
  allowNone,
  unavailable,
  onChange,
}: {
  title: string;
  hint: string;
  nodes: NodeView[];
  value: string;
  allowNone?: boolean;
  unavailable: (node: NodeView) => string | null;
  onChange: (value: string) => void;
}) {
  const [query, setQuery] = useState("");
  const id = useId();
  const matches = useMemo(() => {
    const INFO_PSEUDO_NODE_RE =
      /^(?:剩余)?流量[:：\s]|^到期[:：\s]|^重置[:：\s]|^获取[:：\s]|^套餐[:：\s]|^(?:官网|最新网址|更新订阅|通知|群组)/i;
    const needle = query.trim().toLocaleLowerCase();
    const filtered = nodes.filter((node) =>
      `${node.name} ${node.subscriptionName ?? "手动节点"} ${node.geo?.countryCode ?? ""} ${node.geo ? countryName(node.geo.countryCode) : ""} ${node.protocol}`
        .toLocaleLowerCase()
        .includes(needle),
    );
    const tierFor = (node: NodeView) => {
      if (!node.available) return 4;
      if (INFO_PSEUDO_NODE_RE.test(node.name.trim())) return 3;
      if (Boolean(node.geo) && !node.probeError) return 0;
      if (Boolean(node.geo)) return 1;
      return 2;
    };
    return [...filtered].sort((a, b) => {
      const ta = tierFor(a);
      const tb = tierFor(b);
      if (ta !== tb) return ta - tb;
      if (ta <= 1) {
        const da = a.latencyMs ?? Number.POSITIVE_INFINITY;
        const db = b.latencyMs ?? Number.POSITIVE_INFINITY;
        if (da !== db) return da - db;
      }
      return 0;
    });
  }, [nodes, query]);
  const selected = nodes.find((node) => node.id === value);
  const shown = matches.slice(0, 60);
  if (selected && !shown.some((node) => node.id === value)) {
    shown.unshift(selected);
  }

  return (
    <section className="chain-picker" aria-labelledby={`${id}-title`}>
      <h3 id={`${id}-title`}>{title}</h3>
      <p>{hint}</p>
      <label className="chain-search">
        <Search size={15} aria-hidden="true" />
        <input
          type="search"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => clearSearchOnEscape(event, query, () => setQuery(""))}
          aria-label={`搜索${title}`}
          placeholder="搜索名称、来源或地区"
        />
        <SearchClearButton value={query} onClear={() => setQuery("")} />
      </label>
      <div className="chain-options" role="radiogroup" aria-label={title}>
        {allowNone && (
          <label className={cx("chain-option", !value && "selected")}>
            <input
              type="radio"
              name={id}
              aria-label={`${title}：不使用前置节点`}
              checked={!value}
              onChange={() => onChange("")}
            />
            <span>
              <strong>不使用前置节点</strong>
              <small>移除这条线路的入口</small>
            </span>
          </label>
        )}
        {shown.map((node) => {
          const reason = unavailable(node);
          return (
            <label
              className={cx(
                "chain-option",
                value === node.id && "selected",
                Boolean(reason) && "unavailable",
              )}
              key={node.id}
            >
              <input
                type="radio"
                name={id}
                aria-label={`${title}：${node.name}`}
                value={node.id}
                checked={value === node.id}
                disabled={Boolean(reason)}
                onChange={() => onChange(node.id)}
              />
              <span>
                <strong title={node.name}>{node.name}</strong>
                <small>
                  {reason ??
                    `${node.subscriptionName || "手动节点"} · ${protocolLabel(node.protocol)}`}
                </small>
              </span>
              {node.dialerProxy && (
                <Link2 size={14} aria-label="已有前置节点" />
              )}
            </label>
          );
        })}
        {!matches.length && (
          <p className="chain-picker-empty">没有匹配的节点，试试其他名称或来源。</p>
        )}
      </div>
      <small className="chain-picker-count">
        {matches.length > 60
          ? `共 ${matches.length} 个结果，显示前 60 个，请搜索缩小范围。`
          : `${matches.length} 个节点`}
      </small>
    </section>
  );
}
