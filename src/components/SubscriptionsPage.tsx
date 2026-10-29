import { useMemo, useState } from "react";
import {
  Check,
  Info,
  Link2,
  Plus,
  RefreshCw,
  Rss,
  Server,
  Trash2,
  TriangleAlert,
} from "lucide-react";
import type {
  ManualNodeInput,
  ManualProtocol,
  NodeView,
  Snapshot,
  SubscriptionInput,
  SubscriptionTraffic,
  SubscriptionView,
} from "../types";
import {
  countryName,
  cx,
  dateOnly,
  dateTime,
  formatBytes,
  countryMark,
  formatRelative,
  locationLine,
} from "../utils";
import { ConfirmDialog, Modal, Select, Spinner, Switch } from "./ui";

export default function SubscriptionsPage({
  snapshot,
  busy,
  onAddSubscription,
  onRefreshSubscription,
  onDeleteSubscription,
  onSetSubscriptionRuleImport,
  onAddManualNode,
  onAddManualLinks,
  onDeleteManualNode,
}: {
  snapshot: Snapshot;
  busy: string | null;
  onAddSubscription: (input: SubscriptionInput) => Promise<boolean>;
  onRefreshSubscription: (id: string) => Promise<boolean>;
  onDeleteSubscription: (id: string) => Promise<boolean>;
  onSetSubscriptionRuleImport: (id: string, enabled: boolean) => Promise<boolean>;
  onAddManualNode: (input: ManualNodeInput) => Promise<boolean>;
  onAddManualLinks: (links: string, name?: string) => Promise<boolean>;
  onDeleteManualNode: (id: string) => Promise<boolean>;
}) {
  const [subscriptionModal, setSubscriptionModal] = useState(false);
  const [manualModal, setManualModal] = useState(false);
  const [deletingSource, setDeletingSource] = useState<SubscriptionView | null>(null);
  const [deletingNode, setDeletingNode] = useState<NodeView | null>(null);
  const manualNodes = snapshot.nodes.filter((node) => node.manual);
  const scanning = snapshot.scan.running;

  return (
    <div className="page subscriptions-page">
      <header className="page-heading">
        <div>
          <span className="tiny-index">05 / 来源</span>
          <h1>订阅</h1>
          <p>订阅与手动节点放在一处。导入后自动核验真实出口，不需要逐条配置。</p>
        </div>
        <div className="page-actions">
          <button
            className="button ghost"
            type="button"
            onClick={() => setManualModal(true)}
            disabled={scanning}
            title={scanning ? "节点检测完成后再修改节点" : undefined}
          >
            <Server size={16} />
            手动添加节点
          </button>
          <button
            className="button primary"
            type="button"
            onClick={() => setSubscriptionModal(true)}
            disabled={scanning}
            title={scanning ? "节点检测完成后再修改订阅" : undefined}
          >
            <Plus size={16} />
            添加订阅
          </button>
        </div>
      </header>

      <div className="subscription-schema-note">
        <Info size={14} />
        <span>
          订阅会被解析为 SwanRoute 本地节点与规则，再按当前设置生成 Mihomo
          配置；原始 YAML 不会直接作为内核配置运行，避免界面设置被覆盖。
        </span>
      </div>

      {scanning && (
        <div className="inline-notice">
          <TriangleAlert size={15} />
          节点检测正在进行，完成前暂时不能修改订阅或手动节点。
        </div>
      )}

      <div className="sources-layout">
      <section className="source-ledger">
        <div className="ledger-heading">
          <div>
            <span className="tiny-index">订阅源</span>
            <h2>持续更新的线路池</h2>
          </div>
          <span className="ledger-count">{snapshot.subscriptions.length} 条</span>
        </div>
        {snapshot.subscriptions.length === 0 ? (
          <button
            className="ledger-empty"
            type="button"
            onClick={() => setSubscriptionModal(true)}
            disabled={scanning}
          >
            <Rss size={22} />
            <span>
              <strong>还没有订阅源</strong>
              <small>支持 Clash/Mihomo YAML、Base64 与分享链接</small>
            </span>
            <Plus size={17} />
          </button>
        ) : (
          <div className="source-list">
            {snapshot.subscriptions.map((source, index) => (
              <article className="source-row" key={source.id}>
                <span className="source-index">{String(index + 1).padStart(2, "0")}</span>
                <div className="source-icon">
                  <Rss size={19} />
                </div>
                <div className="source-main">
                  <div className="source-title-line">
                    <strong>{source.name}</strong>
                    <span className="source-node-count">{source.nodeCount} 节点</span>
                    {source.importRules && (
                      <span className="source-node-count">{source.ruleCount} 规则</span>
                    )}
                    {source.lastError && (
                      <span className="error-badge">
                        <TriangleAlert size={12} />
                        更新失败
                      </span>
                    )}
                  </div>
                  <span className="source-url" title={source.url || "本地粘贴的订阅内容"}>
                    {source.url || "本地粘贴的订阅内容"}
                  </span>
                  <div className="source-meta">
                    <span>更新于 {formatRelative(source.updatedAt)}</span>
                    <span>创建于 {dateTime(source.createdAt)}</span>
                  </div>
                  {source.traffic && <SubscriptionTrafficMeter traffic={source.traffic} />}
                  {source.ruleImportNote && (
                    <p className="source-rule-note">{source.ruleImportNote}</p>
                  )}
                  <div className="source-rule-switch">
                    <span>订阅规则</span>
                    <Switch
                      checked={source.importRules}
                      onChange={(enabled) =>
                        onSetSubscriptionRuleImport(source.id, enabled)
                      }
                      disabled={busy === `subscription-rules:${source.id}`}
                      label={`${source.name} 订阅规则导入`}
                    />
                  </div>
                  {source.lastError && <p className="source-error">{source.lastError}</p>}
                </div>
                <div className="source-actions">
                  <button
                    className="icon-button small"
                    type="button"
                    disabled={scanning || busy === `refresh:${source.id}`}
                    onClick={() => onRefreshSubscription(source.id)}
                    title="刷新订阅"
                    aria-label="刷新订阅"
                  >
                    {busy === `refresh:${source.id}` ? <Spinner size={15} /> : <RefreshCw size={15} />}
                  </button>
                  <button
                    className="icon-button small danger-hover"
                    type="button"
                    disabled={scanning}
                    onClick={() => setDeletingSource(source)}
                    title="删除订阅"
                    aria-label="删除订阅"
                  >
                    <Trash2 size={15} />
                  </button>
                </div>
              </article>
            ))}
          </div>
        )}
      </section>

      <section className="manual-ledger">
        <div className="ledger-heading">
          <div>
            <span className="tiny-index">手动节点</span>
            <h2>单独维护的线路</h2>
          </div>
          <span className="ledger-count">{manualNodes.length} 条</span>
        </div>
        <div className="manual-list">
          {manualNodes.length === 0 ? (
            <button
              className="ledger-empty"
              type="button"
              onClick={() => setManualModal(true)}
              disabled={scanning}
            >
              <Server size={20} />
              <span>
                <strong>没有手动节点</strong>
                <small>填写协议参数，或直接粘贴分享链接</small>
              </span>
              <Plus size={17} />
            </button>
          ) : (
            manualNodes.map((node) => (
              <div className="manual-row" key={node.id}>
                <div className="manual-flag">
                  {node.geo ? countryMark(node.geo.countryCode) : <Server size={16} />}
                </div>
                <div className="manual-name">
                  <strong>{node.name}</strong>
                  <span>
                    {node.protocol.toUpperCase()} · {node.server}:{node.port}
                  </span>
                </div>
                <div className="manual-location">
                  <strong>{node.geo ? locationLine(node) : "等待检测"}</strong>
                  <span>{node.geo?.ip || "尚未验证真实出口"}</span>
                </div>
                <div className="manual-actions">
                  {node.selected && (
                    <span className="selected-label">
                      <Check size={11} />
                      {snapshot.connection.connected ? "当前出口" : "已选出口"}
                    </span>
                  )}
                  <button
                    className="icon-button small danger-hover"
                    type="button"
                    disabled={scanning}
                    onClick={() => setDeletingNode(node)}
                    aria-label="删除手动节点"
                  >
                    <Trash2 size={15} />
                  </button>
                </div>
              </div>
            ))
          )}
        </div>
      </section>
      </div>

      {subscriptionModal && (
        <SubscriptionModal
          busy={busy === "subscription"}
          onClose={() => setSubscriptionModal(false)}
          onSubmit={async (input) => {
            const ok = await onAddSubscription(input);
            if (ok) setSubscriptionModal(false);
            return ok;
          }}
        />
      )}

      {manualModal && (
        <ManualNodeModal
          busy={busy === "manual"}
          onClose={() => setManualModal(false)}
          onSubmitNode={async (input) => {
            const ok = await onAddManualNode(input);
            if (ok) setManualModal(false);
            return ok;
          }}
          onSubmitLinks={async (links, name) => {
            const ok = await onAddManualLinks(links, name);
            if (ok) setManualModal(false);
            return ok;
          }}
        />
      )}

      {deletingSource && (
        <ConfirmDialog
          title="删除订阅源？"
          description={`将移除「${deletingSource.name}」及其 ${deletingSource.nodeCount} 个节点${
            deletingSource.importRules ? `、${deletingSource.ruleCount} 条订阅规则` : ""
          }，相关本地节点规则也会删除。`}
          confirmLabel="删除订阅"
          danger
          busy={busy === "delete"}
          onClose={() => setDeletingSource(null)}
          onConfirm={async () => {
            const ok = await onDeleteSubscription(deletingSource.id);
            if (ok) setDeletingSource(null);
          }}
        />
      )}

      {deletingNode && (
        <ConfirmDialog
          title="删除手动节点？"
          description={`将移除「${deletingNode.name}」，如果它被规则引用，相关规则也会删除。`}
          confirmLabel="删除节点"
          danger
          busy={busy === "delete"}
          onClose={() => setDeletingNode(null)}
          onConfirm={async () => {
            const ok = await onDeleteManualNode(deletingNode.id);
            if (ok) setDeletingNode(null);
          }}
        />
      )}
    </div>
  );
}

function SubscriptionTrafficMeter({ traffic }: { traffic: SubscriptionTraffic }) {
  const total = traffic.totalBytes ?? null;
  const remaining = traffic.remainingBytes ?? null;
  const percent =
    total && total > 0 ? Math.min(100, Math.max(0, (traffic.usedBytes / total) * 100)) : 0;
  const expired = traffic.expiresAt
    ? new Date(traffic.expiresAt).getTime() < Date.now()
    : false;
  const tone = expired
    ? "critical"
    : total == null
      ? "unlimited"
      : percent >= 90
        ? "critical"
        : percent >= 70
          ? "warning"
          : "healthy";
  return (
    <div
      className={cx("source-traffic", tone)}
      title={`上传 ${formatBytes(traffic.uploadBytes)} · 下载 ${formatBytes(traffic.downloadBytes)}`}
    >
      <div className="source-traffic-head">
        <span>
          剩余 <strong>{total == null ? "不限" : formatBytes(remaining)}</strong>
        </span>
        <small>
          {total == null ? "不限流量" : `共 ${formatBytes(total)}`}
        </small>
      </div>
      {total != null && (
        <div className="source-traffic-track" aria-hidden="true">
          <span style={{ width: `${percent}%` }} />
        </div>
      )}
      <div className="source-traffic-meta">
        <span>已用 {formatBytes(traffic.usedBytes)}</span>
        <span>
          {traffic.expiresAt
            ? `${expired ? "已到期" : "到期"} ${dateOnly(traffic.expiresAt)}`
            : "长期有效"}
        </span>
      </div>
    </div>
  );
}

function SubscriptionModal({
  busy,
  onClose,
  onSubmit,
}: {
  busy: boolean;
  onClose: () => void;
  onSubmit: (input: SubscriptionInput) => Promise<boolean>;
}) {
  const [mode, setMode] = useState<"url" | "content">("url");
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [content, setContent] = useState("");
  const [importRules, setImportRules] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const submit = async () => {
    setError(null);
    if (mode === "url" && !url.trim()) {
      setError("请输入订阅链接");
      return;
    }
    if (mode === "content" && !content.trim()) {
      setError("请粘贴订阅内容");
      return;
    }
    await onSubmit({
      name: name.trim() || null,
      url: mode === "url" ? url.trim() : null,
      content: mode === "content" ? content : null,
      importRules,
    });
  };

  return (
    <Modal
      title="添加订阅"
      description="订阅会保存在本机，节点密码不会发送到任何第三方服务。"
      onClose={onClose}
      footer={
        <>
          <button className="button ghost" type="button" onClick={onClose}>
            取消
          </button>
          <button className="button primary" type="button" onClick={submit} disabled={busy}>
            {busy ? <Spinner /> : <Plus size={16} />}
            导入订阅
          </button>
        </>
      }
    >
      <div className="form-grid">
        {error && <div className="form-error">{error}</div>}
        <div className="field full">
          <span>导入方式</span>
          <div className="target-tabs">
            <button type="button" className={cx(mode === "url" && "active")} onClick={() => setMode("url")}>
              订阅链接
            </button>
            <button
              type="button"
              className={cx(mode === "content" && "active")}
              onClick={() => setMode("content")}
            >
              粘贴内容
            </button>
          </div>
        </div>
        <label className="field full">
          <span>名称 <em>可选</em></span>
          <input value={name} onChange={(event) => setName(event.target.value)} placeholder="例如：主机场" />
        </label>
        {mode === "url" ? (
          <label className="field full">
            <span>订阅链接</span>
            <div className="input-with-icon">
              <Link2 size={16} />
              <input
                value={url}
                onChange={(event) => setUrl(event.target.value)}
                placeholder="https://example.com/api/v1/client/subscribe?token=..."
                autoFocus
              />
            </div>
            <small>首次导入会直接下载；如果链接失效，可以改用“粘贴内容”。</small>
          </label>
        ) : (
          <label className="field full">
            <span>订阅内容</span>
            <textarea
              value={content}
              onChange={(event) => setContent(event.target.value)}
              placeholder="粘贴 Clash/Mihomo YAML，或 Base64/纯文本分享链接..."
              rows={8}
              autoFocus
            />
          </label>
        )}
        <div className="field full inline-field">
          <div>
            <span>导入订阅规则</span>
            <small>
              保留域名/IP 条件；兜底 MATCH 和不支持的规则会跳过，代理组目标使用当前默认代理出口。
            </small>
          </div>
          <Switch checked={importRules} onChange={setImportRules} label="导入订阅规则" />
        </div>
        <div className="format-note">
          <strong>支持格式</strong>
          <span>Clash/Mihomo YAML · Base64 URI 列表 · 纯文本分享链接</span>
          <span>SS / SSR / VMess / VLESS / Trojan / Hysteria / Hysteria2 / TUIC / AnyTLS / Snell</span>
        </div>
      </div>
    </Modal>
  );
}

function ManualNodeModal({
  busy,
  onClose,
  onSubmitNode,
  onSubmitLinks,
}: {
  busy: boolean;
  onClose: () => void;
  onSubmitNode: (input: ManualNodeInput) => Promise<boolean>;
  onSubmitLinks: (links: string, name?: string) => Promise<boolean>;
}) {
  const [mode, setMode] = useState<"form" | "link">("form");
  const [protocol, setProtocol] = useState<ManualProtocol>("shadowsocks");
  const [name, setName] = useState("");
  const [server, setServer] = useState("");
  const [port, setPort] = useState("443");
  const [password, setPassword] = useState("");
  const [uuid, setUuid] = useState("");
  const [cipher, setCipher] = useState("aes-128-gcm");
  const [sni, setSni] = useState("");
  const [tls, setTls] = useState(true);
  const [network, setNetwork] = useState("tcp");
  const [host, setHost] = useState("");
  const [path, setPath] = useState("/");
  const [links, setLinks] = useState("");
  const [linkName, setLinkName] = useState("");
  const [error, setError] = useState<string | null>(null);

  const needsUuid = protocol === "vmess" || protocol === "vless" || protocol === "tuic";
  const needsPassword =
    protocol === "shadowsocks" ||
    protocol === "trojan" ||
    protocol === "hysteria2" ||
    protocol === "tuic";
  const supportsTls =
    protocol === "trojan" || protocol === "vmess" || protocol === "vless";
  const supportsNetwork = protocol === "vmess" || protocol === "vless";

  const submit = async () => {
    setError(null);
    if (mode === "link") {
      if (!links.trim()) {
        setError("请粘贴至少一个分享链接");
        return;
      }
      await onSubmitLinks(links.trim(), linkName.trim() || undefined);
      return;
    }
    const portNumber = Number(port);
    if (!server.trim()) {
      setError("请输入服务器地址");
      return;
    }
    if (!Number.isInteger(portNumber) || portNumber < 1 || portNumber > 65535) {
      setError("端口需在 1–65535 之间");
      return;
    }
    if (needsUuid && !uuid.trim()) {
      setError("请输入 UUID");
      return;
    }
    if (needsPassword && !password) {
      setError("请输入密码");
      return;
    }
    await onSubmitNode({
      name: name.trim() || null,
      protocol,
      server: server.trim(),
      port: portNumber,
      password: needsPassword ? password : null,
      uuid: needsUuid ? uuid.trim() : null,
      cipher: protocol === "shadowsocks" || protocol === "vmess" ? cipher.trim() : null,
      sni: sni.trim() || null,
      tls: supportsTls ? tls : null,
      network: supportsNetwork ? network : null,
      host: supportsNetwork ? host.trim() || null : null,
      path: supportsNetwork ? path.trim() || "/" : null,
    });
  };

  return (
    <Modal
      title="手动添加节点"
      description="参数会完整保存在本机；添加后自动核验真实出口。"
      onClose={onClose}
      wide
      footer={
        <>
          <button className="button ghost" type="button" onClick={onClose}>
            取消
          </button>
          <button className="button primary" type="button" onClick={submit} disabled={busy}>
            {busy ? <Spinner /> : <Server size={16} />}
            添加节点
          </button>
        </>
      }
    >
      <div className="form-grid">
        {error && <div className="form-error">{error}</div>}
        <div className="field full">
          <span>添加方式</span>
          <div className="target-tabs">
            <button
              type="button"
              className={cx(mode === "form" && "active")}
              onClick={() => setMode("form")}
            >
              填写参数
            </button>
            <button
              type="button"
              className={cx(mode === "link" && "active")}
              onClick={() => setMode("link")}
            >
              分享链接
            </button>
          </div>
        </div>

        {mode === "link" ? (
          <>
            <label className="field full">
              <span>分享链接</span>
              <textarea
                rows={7}
                value={links}
                onChange={(event) => setLinks(event.target.value)}
                placeholder="ss://...&#10;vmess://...&#10;vless://..."
                autoFocus
              />
              <small>每行一个链接，支持常见分享链接格式。</small>
            </label>
            <label className="field">
              <span>统一名称 <em>可选</em></span>
              <input
                value={linkName}
                onChange={(event) => setLinkName(event.target.value)}
                placeholder="留空使用链接中的名称"
              />
            </label>
          </>
        ) : (
          <>
            <div className="field">
              <span>协议</span>
              <Select
                value={protocol}
                onChange={setProtocol}
                ariaLabel="节点协议"
                options={[
                  { value: "shadowsocks", label: "Shadowsocks" },
                  { value: "trojan", label: "Trojan" },
                  { value: "vmess", label: "VMess" },
                  { value: "vless", label: "VLESS" },
                  { value: "hysteria2", label: "Hysteria2" },
                  { value: "tuic", label: "TUIC" },
                ]}
              />
            </div>
            <label className="field">
              <span>名称 <em>可选</em></span>
              <input value={name} onChange={(event) => setName(event.target.value)} placeholder="例如：JP-01" />
            </label>
            <label className="field wide-field">
              <span>服务器</span>
              <input
                value={server}
                onChange={(event) => setServer(event.target.value)}
                placeholder="example.com 或 IP"
                autoFocus
              />
            </label>
            <label className="field narrow-field">
              <span>端口</span>
              <input
                value={port}
                onChange={(event) => setPort(event.target.value)}
                inputMode="numeric"
                placeholder="443"
              />
            </label>

            {protocol === "shadowsocks" && (
              <div className="field">
                <span>加密方式</span>
                <Select
                  value={cipher}
                  onChange={setCipher}
                  ariaLabel="Shadowsocks 加密方式"
                  options={[
                    { value: "aes-128-gcm", label: "aes-128-gcm" },
                    { value: "aes-256-gcm", label: "aes-256-gcm" },
                    { value: "chacha20-ietf-poly1305", label: "chacha20-ietf-poly1305" },
                    { value: "2022-blake3-aes-128-gcm", label: "2022-blake3-aes-128-gcm" },
                    { value: "2022-blake3-aes-256-gcm", label: "2022-blake3-aes-256-gcm" },
                  ]}
                />
              </div>
            )}

            {needsUuid && (
              <label className="field full">
                <span>UUID</span>
                <input
                  value={uuid}
                  onChange={(event) => setUuid(event.target.value)}
                  placeholder="xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
                />
              </label>
            )}

            {needsPassword && (
              <label className="field full">
                <span>{protocol === "tuic" ? "密码" : "密码 / 认证"}</span>
                <input
                  type="password"
                  value={password}
                  onChange={(event) => setPassword(event.target.value)}
                  placeholder="节点密码"
                />
              </label>
            )}

            {(supportsTls || supportsNetwork || protocol === "hysteria2" || protocol === "tuic") && (
              <details className="advanced-fields full">
                <summary>TLS 与传输设置</summary>
                <div className="advanced-grid">
                  {supportsTls && (
                    <div className="inline-field advanced-toggle">
                      <div>
                        <span>TLS</span>
                        <small>Trojan 默认启用。</small>
                      </div>
                      <Switch checked={tls} onChange={setTls} label="启用 TLS" />
                    </div>
                  )}
                  <label className="field">
                    <span>SNI <em>可选</em></span>
                    <input
                      value={sni}
                      onChange={(event) => setSni(event.target.value)}
                      placeholder="例如 www.example.com"
                    />
                  </label>
                  {supportsNetwork && (
                    <>
                      <div className="field">
                        <span>传输方式</span>
                        <Select
                          value={network}
                          onChange={setNetwork}
                          ariaLabel="传输方式"
                          options={[
                            { value: "tcp", label: "TCP" },
                            { value: "ws", label: "WebSocket" },
                            { value: "grpc", label: "gRPC" },
                            { value: "h2", label: "HTTP/2" },
                          ]}
                        />
                      </div>
                      {(network === "ws" || network === "h2") && (
                        <>
                          <label className="field">
                            <span>Host <em>可选</em></span>
                            <input
                              value={host}
                              onChange={(event) => setHost(event.target.value)}
                              placeholder="example.com"
                            />
                          </label>
                          <label className="field">
                            <span>路径</span>
                            <input
                              value={path}
                              onChange={(event) => setPath(event.target.value)}
                              placeholder="/ws"
                            />
                          </label>
                        </>
                      )}
                      {network === "grpc" && (
                        <label className="field">
                          <span>gRPC 服务名</span>
                          <input
                            value={path === "/" ? "" : path}
                            onChange={(event) => setPath(event.target.value || "/")}
                            placeholder="service-name"
                          />
                        </label>
                      )}
                    </>
                  )}
                </div>
              </details>
            )}
          </>
        )}
      </div>
    </Modal>
  );
}
