import { useState } from "react";
import { api } from "../api";
import type { SyncStatus } from "../types";
import { cx } from "../utils";
import { GlidingGroup, Modal, Spinner } from "./ui";

export default function SyncRecovery({
  onClose,
  onStatus,
}: {
  onClose: () => void;
  onStatus: (status: SyncStatus) => void;
}) {
  const [tab, setTab] = useState<"recovery" | "rotate">("recovery");
  const [key, setKey] = useState<string | null>(null);
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const run = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title="其他设备与同步恢复"
      description="日常无需输入密钥；换设备或重装前请先保存一份恢复资料。"
      canClose={!busy}
      onClose={() => {
        if (!busy) onClose();
      }}
    >
      <GlidingGroup activeKey={tab} className="segmented" ariaLabel="同步恢复操作">
        <button
          type="button"
          className={cx(tab === "recovery" && "active")}
          aria-pressed={tab === "recovery"}
          disabled={busy}
          onClick={() => {
            setTab("recovery");
            setError(null);
          }}
        >
          恢复资料与密钥
        </button>
        <button
          type="button"
          className={cx(tab === "rotate" && "active")}
          aria-pressed={tab === "rotate"}
          disabled={busy}
          onClick={() => {
            setTab("rotate");
            setError(null);
          }}
        >
          更换同步密钥
        </button>
      </GlidingGroup>

      {tab === "recovery" ? (
        <div className="sync-recovery-pane">
          <p className="settings-explanation">
            换设备时：先保存恢复资料；在新设备填写同一云端目录和账号后，填入恢复密钥即可打开同一份配置。
          </p>
          <div className="settings-actions">
            <button
              className="button primary"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  if (await api.exportSyncRecovery()) setMessage("恢复资料已保存");
                })
              }
            >
              保存恢复资料
            </button>
            <button
              className="button subtle"
              disabled={busy}
              onClick={() =>
                void run(async () => setKey(key ? null : await api.syncRecoveryKey()))
              }
            >
              {key ? "隐藏恢复密钥" : "查看恢复密钥"}
            </button>
          </div>
          {key && (
            <label className="field">
              <span>恢复密钥</span>
              <input
                readOnly
                value={key}
                aria-label="恢复密钥"
                autoComplete="off"
                onFocus={(e) => e.target.select()}
              />
              <small>请妥善保管；任何人拿到密钥都能解密你的云端配置。</small>
            </label>
          )}
        </div>
      ) : (
        <div className="sync-recovery-pane">
          <p className="settings-explanation">
            仅在怀疑密钥泄露时更换。日常加设备无需更换。系统会先保存旧恢复资料并创建新配置库（旧库完整保留）。
          </p>
          <div className="form-grid">
            <label className="field">
              <span>自定义新密码（可选，留空自动生成）</span>
              <input
                type="password"
                autoComplete="new-password"
                placeholder="至少 8 位或留空"
                value={password}
                disabled={busy}
                onChange={(e) => setPassword(e.target.value)}
              />
            </label>
            <label className="field">
              <span>再次输入新密码</span>
              <input
                type="password"
                autoComplete="new-password"
                placeholder="仅自设密码时填写"
                value={confirmation}
                disabled={busy}
                onChange={(e) => setConfirmation(e.target.value)}
              />
            </label>
          </div>
          <div className="settings-actions">
            <button
              className="button subtle"
              disabled={
                busy ||
                Boolean(password && (password.length < 8 || password !== confirmation))
              }
              onClick={() =>
                void run(async () => {
                  const next = await api.changeSyncKey(password);
                  onStatus(next);
                  setKey(null);
                  setPassword("");
                  setConfirmation("");
                  setMessage(next.message || "已返回同步设置");
                })
              }
            >
              保存旧恢复资料并开始更换
            </button>
          </div>
        </div>
      )}

      {busy && (
        <p role="status">
          <Spinner />
          正在处理…
        </p>
      )}
      {message && (
        <p role="status" className="form-note">
          {message}
        </p>
      )}
      {error && (
        <p role="alert" className="form-error">
          {error}
        </p>
      )}
    </Modal>
  );
}
