import { useEffect, useState } from "react";
import { Check, Copy, FileCode2, QrCode, TriangleAlert } from "lucide-react";
import { api } from "../api";
import type { NodeShareExport, NodeView } from "../types";
import { cx, isDirectNode, protocolLabel } from "../utils";
import QrCodeSvg from "./QrCodeSvg";
import { GlidingGroup, Modal, ModalDismissButton, Spinner } from "./ui";

export default function NodeShareDrawer({
  node,
  onClose,
  onToast,
}: {
  node: NodeView;
  onClose: () => void;
  onToast?: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [data, setData] = useState<NodeShareExport | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<"qr" | "yaml">("qr");
  const [copied, setCopied] = useState<"link" | "yaml" | null>(null);

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError(null);
    void api
      .exportNodeShareLink(node.id)
      .then((exported) => {
        if (!active) return;
        setData(exported);
        setTab(exported.shareLink ? "qr" : "yaml");
      })
      .catch((cause) => {
        if (active) setError(cause instanceof Error ? cause.message : String(cause));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [node.id]);

  const copyText = async (kind: "link" | "yaml", text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(kind);
      onToast?.(kind === "link" ? "节点分享链接已复制" : "节点 YAML 已复制", "success");
      window.setTimeout(() => setCopied((cur) => (cur === kind ? null : cur)), 1600);
    } catch {
      onToast?.("复制失败", "error");
    }
  };

  return (
    <Modal
      title="分享节点"
      description={
        isDirectNode(node)
          ? `${node.name} · ${protocolLabel(node.protocol)}${node.interfaceName ? ` · ${node.interfaceName}` : ""}`
          : `${node.name} · ${protocolLabel(node.protocol)} · ${node.server}:${node.port}`
      }
      onClose={onClose}
      footer={
        <>
          <ModalDismissButton onFallback={onClose}>关闭</ModalDismissButton>
          {data?.shareLink ? (
            tab === "yaml" ? (
              <>
                <button
                  type="button"
                  className="button subtle"
                  onClick={() => void copyText("link", data.shareLink!)}
                >
                  {copied === "link" ? <Check size={14} /> : <Copy size={14} />}
                  {copied === "link" ? "已复制链接" : "复制分享链接"}
                </button>
                <button
                  type="button"
                  className="button primary"
                  onClick={() => void copyText("yaml", data.yaml)}
                >
                  {copied === "yaml" ? <Check size={14} /> : <FileCode2 size={14} />}
                  {copied === "yaml" ? "已复制 YAML" : "复制单节点 YAML"}
                </button>
              </>
            ) : (
              <>
                <button
                  type="button"
                  className="button subtle"
                  onClick={() => void copyText("yaml", data.yaml)}
                >
                  {copied === "yaml" ? <Check size={14} /> : <FileCode2 size={14} />}
                  {copied === "yaml" ? "已复制 YAML" : "复制单节点 YAML"}
                </button>
                <button
                  type="button"
                  className="button primary"
                  onClick={() => void copyText("link", data.shareLink!)}
                >
                  {copied === "link" ? <Check size={14} /> : <Copy size={14} />}
                  {copied === "link" ? "已复制链接" : "复制分享链接"}
                </button>
              </>
            )
          ) : data ? (
            <button
              type="button"
              className="button primary"
              onClick={() => void copyText("yaml", data.yaml)}
            >
              {copied === "yaml" ? <Check size={14} /> : <FileCode2 size={14} />}
              {copied === "yaml" ? "已复制 YAML" : "复制单节点 YAML"}
            </button>
          ) : null}
        </>
      }
    >
      {loading ? (
        <div className="preset-loading">
          <Spinner />
          <span>正在生成分享信息…</span>
        </div>
      ) : error ? (
        <p className="form-error" role="alert">
          <TriangleAlert size={14} aria-hidden="true" /> {error}
        </p>
      ) : data ? (
        <div className="node-share-stack">
          {data.shareLink && (
            <GlidingGroup
              activeKey={tab}
              className="segmented compact-mode node-share-tabs"
              role="tablist"
              ariaLabel="分享格式"
            >
              <button
                type="button"
                role="tab"
                aria-selected={tab === "qr"}
                className={cx(tab === "qr" && "active")}
                onClick={() => setTab("qr")}
              >
                <QrCode size={13} aria-hidden="true" />
                二维码与分享链接
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={tab === "yaml"}
                className={cx(tab === "yaml" && "active")}
                onClick={() => setTab("yaml")}
              >
                <FileCode2 size={13} aria-hidden="true" />
                Mihomo YAML
              </button>
            </GlidingGroup>
          )}

          {data.note && (
            <div className="inline-notice node-share-note">
              <TriangleAlert size={14} aria-hidden="true" />
              <span>{data.note}</span>
            </div>
          )}

          {tab === "qr" && data.shareLink ? (
            <div className="node-share-qr-stage">
              <QrCodeSvg value={data.shareLink} size={204} label={`${node.name} 分享二维码`} />
              <div className="node-share-uri-box">
                <code>{data.shareLink}</code>
              </div>
              <small className="node-share-privacy-tip">
                二维码与链接均在本地离线生成，包含节点密钥，请仅分享给信任设备。
              </small>
            </div>
          ) : (
            <pre className="log-view node-share-yaml">{data.yaml}</pre>
          )}
        </div>
      ) : null}
    </Modal>
  );
}
