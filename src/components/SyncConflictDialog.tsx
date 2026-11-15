import { Check, ChevronRight, Cloud, Laptop, ShieldAlert } from "lucide-react";
import type { SyncStatus } from "../types";
import { dateTime, formatRelative } from "../utils";
import { Modal } from "./ui";

export default function SyncConflictDialog({
  status,
  busy,
  error,
  onClose,
  onAdoptLocal,
  onPreviewRemote,
}: {
  status: SyncStatus;
  busy: boolean;
  error?: string | null;
  onClose: () => void;
  onAdoptLocal: () => void;
  onPreviewRemote: (versionId: string) => void;
}) {
  const providerLabel = status.provider === "icloud" ? "iCloud Drive" : "WebDAV";
  return (
    <Modal
      className="sync-conflict-dialog"
      title="同步冲突"
      description={`${providerLabel} · 本机和云端都有新的配置版本。Vela 不会自动覆盖任何一方，请选择要保留的版本。`}
      onClose={onClose}
      footer={<button className="button ghost" type="button" onClick={onClose}>稍后处理</button>}
    >
      <div className="sync-conflict-intro">
        <ShieldAlert size={16} aria-hidden="true" />
        <span>未选择的版本仍会保留在云端历史中；应用后会生成新的配置版本，并保留当前本机快照。</span>
      </div>
      <div className="sync-conflict-choices">
        <section className="sync-conflict-choice">
          <header>
            <span className="sync-choice-icon"><Laptop size={17} aria-hidden="true" /></span>
            <div>
              <h3>本机配置</h3>
              <p>采用当前设备上的配置，生成新的云端版本。云端旧版本不会被删除。</p>
            </div>
          </header>
          <ul className="sync-choice-points">
            <li><Check size={12} aria-hidden="true" />保留当前设备配置</li>
            <li><Check size={12} aria-hidden="true" />云端历史版本继续保留</li>
            <li><Check size={12} aria-hidden="true" />生成新的配置版本</li>
          </ul>
          <button className="button primary" type="button" disabled={busy} onClick={onAdoptLocal}>
            采用本机并生成新版本
          </button>
        </section>
        <section className="sync-conflict-choice">
          <header>
            <span className="sync-choice-icon"><Cloud size={17} aria-hidden="true" /></span>
            <div>
              <h3>云端版本</h3>
              <p>选择一个版本先预览内容，确认后再应用到本机。</p>
            </div>
          </header>
          <div className="sync-conflict-heads">
            {status.heads.length ? status.heads.map((version) => (
              <div className="sync-conflict-head" key={version.id}>
                <div className="sync-conflict-head-copy">
                  <strong>{dateTime(version.createdAt)}</strong>
                  <small>
                    {formatRelative(version.createdAt)}
                    <span className="sync-conflict-id">{version.id.slice(0, 8)}</span>
                  </small>
                </div>
                <button className="button subtle tiny" type="button" disabled={busy} onClick={() => onPreviewRemote(version.id)}>
                  预览
                  <ChevronRight size={13} aria-hidden="true" />
                </button>
              </div>
            )) : <p className="sync-conflict-hint">没有可用的云端版本，请先检查同步目录。</p>}
          </div>
          <p className="sync-conflict-hint">预览不会立即修改本机配置。</p>
        </section>
      </div>
      {error && <p className="form-error" role="alert">{error}</p>}
    </Modal>
  );
}
