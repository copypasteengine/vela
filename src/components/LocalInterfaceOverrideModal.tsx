import { useState } from "react";
import { RotateCcw, TriangleAlert } from "lucide-react";
import type { ActionErrorHandler } from "../types";
import InterfacePicker from "./InterfacePicker";
import { Modal, Spinner } from "./ui";

export const INTERFACE_OVERRIDE_DEFAULT = "__default__";

export default function LocalInterfaceOverrideModal({
  title,
  subjectLabel,
  configuredInterface,
  effectiveInterface,
  isOverridden,
  allowFollowDefault = true,
  onlineInterfaces,
  busy = false,
  onClose,
  onSave,
}: {
  title: string;
  subjectLabel: string;
  configuredInterface?: string | null;
  effectiveInterface?: string | null;
  isOverridden: boolean;
  allowFollowDefault?: boolean;
  onlineInterfaces: Set<string> | null;
  busy?: boolean;
  onClose: () => void;
  onSave: (
    interfaceName: string | null,
    onError?: ActionErrorHandler,
  ) => Promise<boolean>;
}) {
  const initialValue =
    isOverridden && effectiveInterface ? effectiveInterface : effectiveInterface || "";
  const [selectedInterface, setSelectedInterface] = useState(initialValue);
  const [error, setError] = useState<string | null>(null);

  const configuredMissing = Boolean(
    configuredInterface &&
      onlineInterfaces &&
      !onlineInterfaces.has(configuredInterface),
  );
  const followDefaultActive = isOverridden && !effectiveInterface;

  const submitValue = async (next: string | null) => {
    if (busy) return;
    setError(null);
    const ok = await onSave(next, setError);
    if (ok) onClose();
  };

  return (
    <Modal
      className="compact-modal"
      title={title}
      description={subjectLabel}
      canClose={!busy}
      onClose={busy ? () => undefined : onClose}
      footer={
        <div className="modal-footer-split">
          <div className="modal-footer-left">
            {isOverridden && (
              <button
                type="button"
                className="button subtle small"
                disabled={busy}
                onClick={() => void submitValue(null)}
              >
                <RotateCcw size={13} aria-hidden="true" />
                恢复原配置
              </button>
            )}
            {allowFollowDefault && !followDefaultActive && (
              <button
                type="button"
                className="button subtle small"
                disabled={busy}
                onClick={() => void submitValue(INTERFACE_OVERRIDE_DEFAULT)}
              >
                本机跟随默认
              </button>
            )}
          </div>
          <div className="modal-footer-right">
            <button
              type="button"
              className="button subtle"
              disabled={busy}
              onClick={onClose}
            >
              取消
            </button>
            <button
              type="button"
              className="button primary"
              disabled={busy || (!allowFollowDefault && !selectedInterface.trim())}
              onClick={() => {
                const trimmed = selectedInterface.trim();
                const configured = (configuredInterface || "").trim();
                if (!isOverridden && trimmed === configured) {
                  onClose();
                  return;
                }
                if (isOverridden && trimmed === configured && trimmed !== "") {
                  void submitValue(null);
                  return;
                }
                void submitValue(
                  trimmed || (allowFollowDefault ? INTERFACE_OVERRIDE_DEFAULT : null),
                );
              }}
            >
              {busy ? <Spinner size={14} /> : null}
              保存本机映射
            </button>
          </div>
        </div>
      }
    >
      <div className="form-grid">
        <p className="form-note field full">
          本机网卡映射仅在当前设备生效，不会改动原配置或触发云同步冲突。
        </p>
        <div className="field full">
          <span>原配置网卡</span>
          <div className="modal-static-value">
            {configuredInterface ? (
              <>
                <code>{configuredInterface}</code>
                {configuredMissing && (
                  <span className="inline-warning">
                    <TriangleAlert size={13} aria-hidden="true" /> 当前设备未检测到该网卡在线
                  </span>
                )}
              </>
            ) : (
              <span>未指定（跟随默认出站）</span>
            )}
          </div>
        </div>
        <div className="field full">
          <span>本机出站网卡</span>
          <InterfacePicker
            value={selectedInterface}
            onChange={(next) => {
              setSelectedInterface(next);
              setError(null);
            }}
            allowAuto={allowFollowDefault}
            autoLabel="跟随本机默认出站"
            ariaLabel="选择本机出站网卡"
            disabled={busy}
          />
          <small>
            {followDefaultActive
              ? "当前设备已覆盖为跟随默认出站，原配置仍会保留用于其他设备。"
              : allowFollowDefault
                ? "留空或点击「本机跟随默认」可在此设备上忽略原网卡绑定。"
                : "直连网卡节点必须在本机映射到一个具体出站网卡。"}
          </small>
        </div>
        {error && (
          <p className="field-error field full" role="alert">
            {error}
          </p>
        )}
      </div>
    </Modal>
  );
}
