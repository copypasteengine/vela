import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  BarChart3,
  Check,
  Cloud,
  Download,
  FolderOpen,
  HardDrive,
  History,
  ShieldAlert,
  Upload,
} from "lucide-react";
import CloudHistory from "./CloudHistory";
import { SavedIndicator, useTransientSaved } from "./SettingsFields";
import SyncConflictDialog from "./SyncConflictDialog";
import SyncRecovery from "./SyncRecovery";
import { api } from "../api";
import type {
  ActionResult,
  RestorePreview,
  SnapshotView,
  SyncPreferences,
  SyncProvider,
  SyncStatus,
  TelemetryStorageStats,
} from "../types";
import { cx, dateTimeSeconds, formatBytes, formatRelative } from "../utils";
import { ConfirmDialog, GlidingGroup, Modal, Select, SpatialDrillDown, Spinner, Switch } from "./ui";

const EMPTY: SyncPreferences = {
  active: null,
  autoSync: false,
  webdavUrl: "",
  webdavUsername: "",
  icloudDir: null,
};

export default function DataSettings({
  platform,
  busy,
  connected,
  onAction,
  onToast,
  onRestored,
}: {
  platform: string;
  busy: boolean;
  connected: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
  onRestored: () => void;
}) {
  const supportsIcloud =
    platform.startsWith("macos-") || platform.startsWith("windows-");
  const [status, setStatus] = useState<SyncStatus | null>(null);
  const statusRevision = useRef(-1);
  const latestStatus = useRef<SyncStatus | null>(null);
  const updateStatus = useCallback((next: SyncStatus) => {
    if (next.revision < statusRevision.current) return false;
    statusRevision.current = next.revision;
    const previous = latestStatus.current;
    setPrefs((current) =>
      !previous || JSON.stringify(current) === JSON.stringify(previous.preferences)
        ? next.preferences
        : current,
    );
    latestStatus.current = next;
    setStatus(next);
    return true;
  }, []);
  const operationRef = useRef(false);
  const [ready, setReady] = useState(false);
  const [prefs, setPrefs] = useState<SyncPreferences>(EMPTY);
  const [provider, setProvider] = useState<SyncProvider>("webdav");
  const [webdavPassword, setWebdavPassword] = useState("");
  const [encryptionPassword, setEncryptionPassword] = useState("");
  const [operation, setOperation] = useState<string | null>(null);
  const [connectionTest, setConnectionTest] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [backupMode, setBackupMode] = useState<"export" | "import" | null>(null);
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [encryptBackup, setEncryptBackup] = useState(true);
  const [useSavedKey, setUseSavedKey] = useState(false);
  const [includeDevice, setIncludeDevice] = useState(false);
  const [includeFiles, setIncludeFiles] = useState(true);
  const [preview, setPreview] = useState<RestorePreview | null>(null);
  const previewToken = useRef<string | null>(null);

  useEffect(() => {
    previewToken.current = preview?.token ?? null;
  }, [preview]);

  useEffect(
    () => () => {
      // Settings unmounts when the user switches tabs. Release any pending
      // restore preview so cloud sync and key rotation are not blocked.
      if (previewToken.current) {
        void api.discardRestore(previewToken.current).catch(() => undefined);
        previewToken.current = null;
      }
    },
    [],
  );

  const [snapshots, setSnapshots] = useState<SnapshotView[] | null>(null);
  const [confirmLocal, setConfirmLocal] = useState(false);
  const [confirmRotate, setConfirmRotate] = useState<SyncProvider | null>(null);
  const [historyProvider, setHistoryProvider] = useState<SyncProvider | null>(null);
  const [recoveryOpen, setRecoveryOpen] = useState(false);
  const [conflictOpen, setConflictOpen] = useState(false);
  const [syncSaved, markSyncSaved] = useTransientSaved();
  const [telemetryStats, setTelemetryStats] = useState<TelemetryStorageStats | null>(null);
  const [confirmClearTelemetry, setConfirmClearTelemetry] = useState(false);
  const [telemetrySaved, markTelemetrySaved] = useTransientSaved();

  useEffect(() => {
    let active = true;
    const stop = listen<SyncStatus>("vela://sync", (event) => {
      if (active) updateStatus(event.payload);
    });
    void stop.catch((e) => {
      if (active) setError(String(e));
    });
    void api
      .syncStatus()
      .then((s) => {
        if (active) {
          updateStatus(s);
          const current = latestStatus.current || s;
          setPrefs(current.preferences);
          if (
            current.preferences.active &&
            (current.preferences.active !== "icloud" || supportsIcloud)
          ) {
            setProvider(current.preferences.active);
          }
          setReady(true);
        }
      })
      .catch((e) => {
        if (active) setError(String(e));
      });
    return () => {
      active = false;
      void stop.then((fn) => fn()).catch(() => {});
    };
  }, [supportsIcloud, updateStatus]);

  useEffect(() => {
    let active = true;
    void api
      .getTelemetryStorageStats()
      .then((stats) => {
        if (active) setTelemetryStats(stats);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  const perform = async (name: string, action: () => Promise<void>) => {
    if (operationRef.current) return;
    operationRef.current = true;
    setOperation(name);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    } finally {
      operationRef.current = false;
      setOperation(null);
    }
  };

  const blocked = !ready || busy || operation !== null || Boolean(status?.busy);
  const dirty =
    Boolean(status) &&
    (JSON.stringify(prefs) !== JSON.stringify(status?.preferences) ||
      Boolean(webdavPassword || encryptionPassword));
  const orderedSnapshots = snapshots
    ? [...snapshots].sort((a, b) => Date.parse(b.createdAt) - Date.parse(a.createdAt))
    : [];
  const snapshotBytes = orderedSnapshots.reduce((sum, snapshot) => sum + snapshot.size, 0);
  const credentialsReadyFor = (target: SyncProvider) =>
    Boolean(
      status?.credentials?.encryptionPasswordSaved &&
        (target !== "webdav" || status?.credentials?.webdavPasswordSaved) &&
        !status?.credentials?.error,
    );
  const credentialsReady = credentialsReadyFor(provider);

  useEffect(() => setConnectionTest(null), [
    prefs.webdavUrl,
    prefs.webdavUsername,
    webdavPassword,
  ]);

  const closeBackup = () => {
    if (busy || operation !== null) return;
    setBackupMode(null);
    setPassword("");
    setConfirmation("");
  };
  const closePreview = () => {
    if (busy || operation !== null) return;
    if (preview) {
      void api.discardRestore(preview.token).catch((e) => setError(String(e)));
    }
    setPreview(null);
  };
  const openBackup = (mode: "export" | "import") => {
    setError(null);
    setPassword("");
    setConfirmation("");
    setEncryptBackup(true);
    setUseSavedKey(
      mode === "export" && Boolean(status?.credentials?.encryptionPasswordSaved),
    );
    setBackupMode(mode);
  };
  const sync = (resolution?: "local" | "remote", revision?: string) =>
    perform("sync", async () => {
      const target = resolution && status?.provider ? status.provider : provider;
      const next = await api.syncNow(target, resolution, revision);
      if (updateStatus(next)) {
        setPrefs(next.preferences);
        if (next.pendingPreview) setPreview(next.pendingPreview);
      }
    });

  const commitSync = (nextPrefs: SyncPreferences, toastMessage?: string) =>
    perform("save-sync", async () => {
      const next = await api.configureSync(
        nextPrefs,
        webdavPassword,
        encryptionPassword,
        !status?.credentials?.encryptionPasswordSaved && !encryptionPassword,
      );
      updateStatus(next);
      setPrefs(next.preferences);
      setWebdavPassword("");
      setEncryptionPassword("");
      markSyncSaved();
      if (toastMessage) onToast(toastMessage);
    });

  return (
    <>
      <section className="setting-section data-settings">
        <div className="settings-card-head">
          <span className="settings-card-icon" aria-hidden="true">
            <HardDrive size={15} />
          </span>
          <div>
            <h2>备份与恢复</h2>
            <p>备份订阅、节点、规则与偏好；变更自动保留 20 份本地快照。</p>
          </div>
          <div className="settings-head-right">
            <button
              className="button subtle tiny"
              disabled={blocked}
              onClick={() => openBackup("export")}
            >
              <Upload size={14} />
              导出备份
            </button>
            <button
              className="button subtle tiny"
              disabled={blocked}
              onClick={() => openBackup("import")}
            >
              <Download size={14} />
              导入备份
            </button>
            <button
              className="button subtle tiny"
              disabled={blocked}
              onClick={() =>
                void perform("snapshots", async () => setSnapshots(await api.snapshots()))
              }
            >
              <History size={14} />
              自动快照
            </button>
          </div>
        </div>
        <p className="settings-explanation">
          支持 <code>.velabackup</code> 与旧 <code>.prbackup</code>，不含本机凭据与缓存。
        </p>
      </section>

      <section className="setting-section telemetry-settings">
        <div className="settings-card-head">
          <span className="settings-card-icon" aria-hidden="true">
            <BarChart3 size={15} />
          </span>
          <div>
            <h2>本地统计与节点画像</h2>
            <p>仅保存在本机 SQLite 数据库中，不进入备份文件或云端同步。</p>
          </div>
          <div className="settings-head-right">
            <SavedIndicator saved={telemetrySaved} />
            <button
              type="button"
              className="button subtle tiny destructive"
              disabled={
                blocked ||
                operation === "clear-telemetry" ||
                !telemetryStats ||
                (telemetryStats.sampleCount === 0 &&
                  telemetryStats.probeCacheCount === 0 &&
                  telemetryStats.trafficDayCount === 0)
              }
              onClick={() => setConfirmClearTelemetry(true)}
            >
              清空统计历史
            </button>
          </div>
        </div>
        <div className="telemetry-stats-row">
          <div className="telemetry-stat-item">
            <span>数据库占用</span>
            <strong>{telemetryStats ? formatBytes(telemetryStats.dbBytes) : "—"}</strong>
          </div>
          <div className="telemetry-stat-item">
            <span>稳定度样本</span>
            <strong>{telemetryStats ? `${telemetryStats.sampleCount} 条` : "—"}</strong>
          </div>
          <div className="telemetry-stat-item">
            <span>已缓存节点画像</span>
            <strong>{telemetryStats ? `${telemetryStats.probeCacheCount} 个` : "—"}</strong>
          </div>
          <div className="telemetry-stat-item">
            <span>历史流量天数</span>
            <strong>{telemetryStats ? `${telemetryStats.trafficDayCount} 天` : "—"}</strong>
          </div>
          <div className="telemetry-retention-control">
            <span>流量保留天数</span>
            <Select
              ariaLabel="流量统计保留天数"
              value={String(telemetryStats?.retentionDays ?? 90)}
              disabled={blocked || !telemetryStats}
              onChange={(value) => {
                const days = Number(value);
                void perform("telemetry-retention", async () => {
                  const next = await api.setTelemetryRetentionDays(days);
                  setTelemetryStats(next);
                  markTelemetrySaved();
                });
              }}
              options={[
                { value: "7", label: "7 天" },
                { value: "30", label: "30 天" },
                { value: "90", label: "90 天" },
                { value: "180", label: "180 天" },
                { value: "365", label: "365 天" },
              ]}
            />
          </div>
        </div>
      </section>

      <section className="setting-section sync-settings">
        <div className="settings-card-head">
          <span className="settings-card-icon" aria-hidden="true">
            <Cloud size={15} />
          </span>
          <div>
            <h2>云同步</h2>
            <p>
              {supportsIcloud
                ? "WebDAV 与 iCloud Drive 共用加密版本，冲突时保留双方配置。"
                : "通过 WebDAV 同步加密配置，支持坚果云、NAS 与自建服务。"}
            </p>
          </div>
          <div className="settings-head-right">
            <SavedIndicator saved={syncSaved} />
            <GlidingGroup activeKey={provider} className="segmented sync-provider-tabs" ariaLabel="同步服务">
              <button
                type="button"
                className={cx(provider === "webdav" && "active")}
                aria-pressed={provider === "webdav"}
                disabled={blocked}
                onClick={() => setProvider("webdav")}
              >
                WebDAV
              </button>
              {supportsIcloud && (
                <button
                  type="button"
                  className={cx(provider === "icloud" && "active")}
                  aria-pressed={provider === "icloud"}
                  disabled={blocked}
                  onClick={() => setProvider("icloud")}
                >
                  iCloud Drive
                </button>
              )}
            </GlidingGroup>
          </div>
        </div>
        {status?.state === "conflict" && (
          <div className="sync-conflict-banner" role="alert">
            <span className="sync-conflict-banner-icon">
              <ShieldAlert size={17} aria-hidden="true" />
            </span>
            <div>
              <strong>发现同步冲突</strong>
              <span>本机与云端都有新的配置版本，请选择要保留的版本。</span>
            </div>
            <button
              className="button subtle tiny"
              type="button"
              disabled={blocked}
              onClick={() => setConflictOpen(true)}
            >
              处理冲突
            </button>
          </div>
        )}
        <div className="form-grid">
          {provider === "webdav" ? (
            <>
              <label className="field full">
                <span>WebDAV 专用目录地址</span>
                <input
                  value={prefs.webdavUrl}
                  onChange={(e) => setPrefs({ ...prefs, webdavUrl: e.target.value })}
                  placeholder="https://dav.example.com/Vela/"
                  spellCheck={false}
                  disabled={blocked}
                />
                <small>坚果云、NAS 或自建 WebDAV 的专用目录。</small>
              </label>
              <label className="field">
                <span>用户名</span>
                <input
                  autoComplete="off"
                  value={prefs.webdavUsername}
                  onChange={(e) =>
                    setPrefs({ ...prefs, webdavUsername: e.target.value })
                  }
                  disabled={blocked}
                />
              </label>
              <label className="field">
                <span>WebDAV 登录密码</span>
                <input
                  type="password"
                  autoComplete="new-password"
                  value={webdavPassword}
                  onChange={(e) => setWebdavPassword(e.target.value)}
                  placeholder="留空保留系统凭据库中的密码"
                  disabled={blocked}
                />
                <small>
                  {status?.credentials?.webdavPasswordSaved
                    ? "已保存；留空保留原密码。"
                    : "尚未保存，请填写服务商提供的登录密码或应用密码。"}
                </small>
              </label>
            </>
          ) : (
            <div className="field full">
              <span>iCloud Drive 专用目录</span>
              <div className="sync-directory">
                <code>{prefs.icloudDir || "尚未选择"}</code>
                <button
                  className="button subtle tiny"
                  disabled={blocked}
                  onClick={() =>
                    void perform("directory", async () => {
                      const path = await api.pickIcloudDir();
                      if (path) {
                        const nextPrefs = { ...prefs, icloudDir: path };
                        setPrefs(nextPrefs);
                        const next = await api.configureSync(
                          nextPrefs,
                          webdavPassword,
                          encryptionPassword,
                          !status?.credentials?.encryptionPasswordSaved &&
                            !encryptionPassword,
                        );
                        updateStatus(next);
                        setPrefs(next.preferences);
                        setWebdavPassword("");
                        setEncryptionPassword("");
                        markSyncSaved();
                      }
                    })
                  }
                >
                  <FolderOpen size={14} />
                  选择目录
                </button>
              </div>
              <small>新库将在所选目录下创建 Vela-configuration。</small>
            </div>
          )}
          <label className="field full">
            <span>
              {status?.credentials?.encryptionPasswordSaved
                ? "改用已有同步库（可选恢复密钥）"
                : "恢复密钥或加密密码（可选，留空自动生成）"}
            </span>
            <input
              type="password"
              autoComplete="new-password"
              value={encryptionPassword}
              onChange={(e) => setEncryptionPassword(e.target.value)}
              placeholder="日常无需填写；已有另一台设备时粘贴原恢复密钥或至少 8 位密码"
              disabled={blocked}
            />
            <small>
              {status?.credentials?.encryptionPasswordSaved
                ? "本机密钥已由系统安全保存，日常同步无需填写。"
                : "连接启用时将自动生成加密密钥。"}
            </small>
          </label>
          <div className="field full">
            <span>什么时候同步</span>
            <Select
              ariaLabel="同步方式"
              value={prefs.autoSync && prefs.active ? prefs.active : "off"}
              onChange={(v) => {
                const nextPrefs: SyncPreferences = {
                  ...prefs,
                  active: v === "off" ? null : (v as SyncProvider),
                  autoSync: v !== "off",
                };
                setPrefs(nextPrefs);
                if (
                  (v === "off"
                    ? Boolean(status?.credentials?.encryptionPasswordSaved && !status?.credentials?.error)
                    : credentialsReadyFor(v as SyncProvider)) &&
                  !webdavPassword &&
                  !encryptionPassword &&
                  (v === "off" ||
                    (v === "webdav"
                      ? Boolean(nextPrefs.webdavUrl.trim())
                      : Boolean(nextPrefs.icloudDir)))
                ) {
                  void commitSync(nextPrefs);
                }
              }}
              options={[
                { value: "off", label: "我自己点击“立即同步” · 默认" },
                { value: "webdav", label: "配置修改后自动同步到 WebDAV" },
                ...(supportsIcloud
                  ? [{ value: "icloud", label: "配置修改后自动同步到 iCloud Drive" }]
                  : prefs.active === "icloud"
                    ? [{ value: "icloud", label: "iCloud Drive（此平台不可用）" }]
                    : []),
              ]}
              disabled={blocked}
            />
            <small>仅自动上传本机修改，远端新版本需预览确认。</small>
          </div>
        </div>
        <div className="settings-actions">
          <button
            className="button subtle"
            disabled={blocked}
            onClick={() => void commitSync(prefs, "同步设置已生效")}
          >
            {operation === "save-sync" && <Spinner />}
            {provider === "webdav" && !status?.credentials?.webdavPasswordSaved
              ? "连接并启用"
              : "更新同步配置"}
          </button>
          {provider === "webdav" && (
            <button
              className="button subtle"
              disabled={
                blocked || !prefs.webdavUrl.trim() || !prefs.webdavUsername.trim()
              }
              onClick={() =>
                void perform("test-webdav", async () => {
                  setConnectionTest(null);
                  const result = await api.testWebdav(prefs, webdavPassword);
                  setConnectionTest(`${result.message}（${result.elapsedMs} ms）`);
                })
              }
            >
              {operation === "test-webdav" && <Spinner />}
              测试连接
            </button>
          )}
          <button
            className="button subtle"
            disabled={blocked || dirty}
            onClick={() =>
              void perform("check-sync", async () => {
                updateStatus(await api.checkSync(provider));
              })
            }
          >
            检查目录
          </button>
          <button
            className="button subtle"
            disabled={blocked || dirty || !credentialsReady}
            onClick={() => {
              const target = provider;
              void perform("history", async () => {
                updateStatus(await api.checkSync(target));
                setHistoryProvider(target);
              });
            }}
          >
            <History size={15} />
            云端历史
          </button>
          {status?.credentials?.encryptionPasswordSaved && (
            <button
              type="button"
              className="button subtle"
              disabled={blocked || dirty}
              onClick={() => setRecoveryOpen(true)}
            >
              其他设备与同步恢复
            </button>
          )}
          <button
            className="button primary"
            disabled={blocked || dirty || !credentialsReady}
            onClick={() => void sync()}
          >
            {status?.busy || operation === "sync" ? <Spinner /> : <Cloud size={15} />}
            立即同步
          </button>
        </div>
        {provider === "webdav" && (
          <p className="settings-explanation">
            测试仅验证目录读写并自动清理，不上传配置。
          </p>
        )}
        {connectionTest && (
          <p className="form-note" role="status">
            {connectionTest}
          </p>
        )}
        {!credentialsReady && ready && (
          <p className="form-note">
            请先连接并启用同步；新配置库的加密密钥会自动生成。
            {status?.credentials?.error}
          </p>
        )}
        {dirty && (
          <p className="form-note">凭据已调整，请先测试连接并更新同步配置。</p>
        )}
        {status && (
          <div className="sync-status" role="status">
            <span>
              {status.provider === "icloud"
                ? "iCloud Drive"
                : status.provider === "webdav"
                  ? "WebDAV"
                  : "同步状态"}
            </span>
            <strong>
              {status.busy ? "同步进行中…" : status.message || "尚未同步"}
            </strong>
            <small>
              最近成功 {status.lastSuccess ? formatRelative(status.lastSuccess) : "—"}
            </small>
          </div>
        )}
        {status && status.provider === provider && (
          <p className="settings-explanation">
            {status.history
              ? `自动保留最近 ${status.history.keep} 份，另有 ${status.history.protected} 份重要版本。`
              : "旧版配置库完整保留；可在云端历史中开启自动管理。"}
          </p>
        )}
        {status?.pendingPreview && (
          <button
            className="button subtle"
            disabled={blocked}
            onClick={() => setPreview(status.pendingPreview!)}
          >
            查看待应用配置
          </button>
        )}
        {(error || status?.error) && !backupMode && !preview && (
          <div className="form-error" role="alert">
            {error || status?.error}
          </div>
        )}
      </section>

      {backupMode && (
        <Modal
          title={
            backupMode === "export"
              ? encryptBackup
                ? "导出加密备份"
                : "导出未加密备份"
              : "导入配置备份"
          }
          description={
            backupMode === "import"
              ? "加密备份需输入密码；未加密备份可直接预览。"
              : !encryptBackup
                ? "不设置密码，配置文件会以明文保存。"
                : useSavedKey
                  ? "使用本机已保存的同步密钥，无需再设一个密码。"
                  : "设置备份密码，或使用已保存的同步密钥。"
          }
          canClose={!busy && operation === null}
          onClose={closeBackup}
          footer={
            <>
              <button
                className="button ghost"
                disabled={busy || operation !== null}
                onClick={closeBackup}
              >
                取消
              </button>
              <button
                className="button primary"
                disabled={blocked}
                onClick={() =>
                  void perform("backup", async () => {
                    if (backupMode === "export") {
                      const backupKey =
                        encryptBackup && useSavedKey
                          ? await api.syncRecoveryKey()
                          : password;
                      if (encryptBackup) {
                        if (!backupKey) {
                          throw new Error("请输入备份密码或恢复密钥");
                        }
                        if (backupKey.length < 8) {
                          throw new Error("密码至少 8 位");
                        }
                        if (!useSavedKey && password !== confirmation) {
                          throw new Error("两次密码不一致");
                        }
                      }
                      const path = await api.exportBackup(
                        encryptBackup ? backupKey : null,
                        encryptBackup,
                        includeDevice,
                        includeFiles,
                      );
                      if (path) {
                        onToast(
                          encryptBackup ? "加密备份已导出" : "未加密备份已导出",
                        );
                        setBackupMode(null);
                        setPassword("");
                        setConfirmation("");
                      }
                    } else {
                      const backupKey = useSavedKey
                        ? await api.syncRecoveryKey()
                        : password;
                      const result = await api.previewBackup(backupKey || null);
                      if (result) {
                        setPreview(result);
                        setBackupMode(null);
                        setPassword("");
                      }
                    }
                  })
                }
              >
                {operation === "backup" && <Spinner />}
                {backupMode === "export" ? "选择保存位置" : "选择备份并预览"}
              </button>
            </>
          }
        >
          <div className="form-grid">
            {backupMode === "export" && (
              <div className="field full inline-field">
                <div>
                  <span>加密备份</span>
                  <small>
                    关闭后不设置密码，任何拿到文件的人都能读取订阅地址和节点密码。
                  </small>
                </div>
                <Switch
                  checked={encryptBackup}
                  onChange={(value) => {
                    setEncryptBackup(value);
                    setError(null);
                  }}
                  label="加密备份"
                  disabled={blocked}
                />
              </div>
            )}
            {status?.credentials?.encryptionPasswordSaved &&
              (backupMode === "import" || encryptBackup) && (
                <div className="field full inline-field">
                  <div>
                    <span>使用已保存的同步密钥</span>
                    <small>
                      换设备或重装前，请在“其他设备与同步恢复”中保存恢复资料。
                    </small>
                  </div>
                  <Switch
                    checked={useSavedKey}
                    onChange={setUseSavedKey}
                    label="使用已保存的同步密钥"
                    disabled={blocked}
                  />
                </div>
              )}
            {!useSavedKey && (backupMode === "import" || encryptBackup) && (
              <label className="field full">
                <span>
                  {backupMode === "import"
                    ? "备份密码或恢复密钥（未加密备份可留空）"
                    : "备份密码或恢复密钥"}
                </span>
                <input
                  type="password"
                  autoComplete="new-password"
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  autoFocus={backupMode === "export" ? encryptBackup : true}
                />
              </label>
            )}
            {backupMode === "export" && encryptBackup && !useSavedKey && (
              <label className="field full">
                <span>再次输入密码</span>
                <input
                  type="password"
                  autoComplete="new-password"
                  value={confirmation}
                  onChange={(e) => setConfirmation(e.target.value)}
                />
              </label>
            )}
            {backupMode === "export" && (
              <>
                <div className="field full inline-field">
                  <div>
                    <span>包含本机偏好</span>
                    <small>接管方式、DNS、IPv6、局域网和启动偏好。</small>
                  </div>
                  <Switch
                    checked={includeDevice}
                    onChange={setIncludeDevice}
                    label="备份包含本机偏好"
                  />
                </div>
                <div className="field full inline-field">
                  <div>
                    <span>包含引用的证书文件</span>
                    <small>
                      可读取的证书和私钥会放入备份；缺失文件会在恢复预览中列出。
                    </small>
                  </div>
                  <Switch
                    checked={includeFiles}
                    onChange={setIncludeFiles}
                    label="备份包含引用文件"
                  />
                </div>
                {encryptBackup ? (
                  <p className="form-note">
                    请妥善保存密码或恢复资料；密钥丢失后无法解密备份。
                  </p>
                ) : (
                  <p className="form-note">
                    未加密备份可直接导入，但配置文件会以明文保存敏感信息。
                  </p>
                )}
              </>
            )}
            {error && (
              <div className="form-error field full" role="alert">
                {error}
              </div>
            )}
          </div>
          {backupMode === "import" && (
            <p className="settings-explanation">
              选好备份文件后会先显示配置差异；应用时会保留当前配置快照。
            </p>
          )}
        </Modal>
      )}

      {preview && (
        <SpatialDrillDown
          className="restore-preview"
          title="恢复配置预览"
          backLabel="返回数据与同步"
          description={`${preview.source} · ${dateTimeSeconds(preview.createdAt)}`}
          canClose={!busy && operation === null}
          onClose={closePreview}
          footer={
            <>
              <button
                className="button ghost"
                disabled={busy || operation !== null}
                onClick={closePreview}
              >
                取消
              </button>
              <button
                className="button primary"
                disabled={busy || operation !== null}
                onClick={() =>
                  void perform("restore", async () => {
                    const ok = await onAction("restore", () =>
                      api.applyRestore(preview.token),
                    );
                    if (ok) {
                      setPreview(null);
                      onRestored();
                      updateStatus(await api.syncStatus());
                    }
                  })
                }
              >
                保留快照并恢复
              </button>
            </>
          }
        >
          <div className="preview-summary restore-summary">
            {[
              ["订阅", preview.currentSubscriptions, preview.subscriptions],
              ["节点", preview.currentNodes, preview.nodes],
              ["规则", preview.currentRules, preview.rules],
            ].map(([name, current, next]) => (
              <div className="preview-stat" key={name}>
                <span>{name}</span>
                <strong>
                  {current}
                  <i>→</i>
                  {next}
                </strong>
              </div>
            ))}
          </div>
          <p className="preview-note">
            此操作替换整套用户配置，原配置会保留快照。
            {connected ? "应用时将先断开当前连接。" : ""}
          </p>
          <p className="restore-scope">
            <Check size={13} aria-hidden="true" />
            {preview.devicePreferences
              ? "包含备份中的本机偏好"
              : "沿用当前设备偏好"}
          </p>
          {preview.warnings.length > 0 && (
            <div className="restore-warnings">
              {preview.warnings.map((warning, i) => (
                <p className="restore-warning" key={i}>
                  <ShieldAlert size={13} aria-hidden="true" />
                  <span>{warning}</span>
                </p>
              ))}
            </div>
          )}
          {error && (
            <div className="form-error" role="alert">
              {error}
            </div>
          )}
        </SpatialDrillDown>
      )}

      {snapshots && (
        <SpatialDrillDown
          className="snapshot-dialog"
          title="自动配置快照"
          backLabel="返回数据与同步"
          description="配置变更时自动保留在本机。选择版本后先预览，再决定是否恢复。"
          onClose={() => setSnapshots(null)}
        >
          {orderedSnapshots.length ? (
            <>
              <div className="snapshot-summary">
                <div>
                  <span>可用快照</span>
                  <strong>{orderedSnapshots.length} 个</strong>
                </div>
                <small>仅保存在本机 · 共 {formatBytes(snapshotBytes)}</small>
              </div>
              <div className="snapshot-list">
                {orderedSnapshots.map((snapshot, index) => (
                  <div className="snapshot-version" key={snapshot.name}>
                    <div className="snapshot-copy">
                      <strong
                        title={new Date(snapshot.createdAt).toLocaleString()}
                      >
                        {dateTimeSeconds(snapshot.createdAt)}
                      </strong>
                      <small>
                        <span>{formatRelative(snapshot.createdAt)}</span>
                        <span>{formatBytes(snapshot.size)}</span>
                      </small>
                    </div>
                    {index === 0 && <span className="snapshot-latest">最近</span>}
                    <button
                      className="button subtle tiny"
                      disabled={blocked}
                      onClick={() =>
                        void perform("snapshot-preview", async () => {
                          setPreview(await api.previewSnapshot(snapshot.name));
                          setSnapshots(null);
                        })
                      }
                    >
                      预览
                    </button>
                  </div>
                ))}
              </div>
              <p className="snapshot-note">
                快照包含节点参数与规则，仅保存在本机；恢复前会先预览。
              </p>
            </>
          ) : (
            <div className="snapshot-empty">
              <History size={24} aria-hidden="true" />
              <strong>还没有自动快照</strong>
              <p>下一次配置变更时会自动保留上一版本。</p>
            </div>
          )}
          {error && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}
        </SpatialDrillDown>
      )}

      {historyProvider && (
        <CloudHistory
          provider={historyProvider}
          onClose={() => setHistoryProvider(null)}
          onStatus={updateStatus}
          onPreview={(next) => {
            updateStatus(next);
            setPreview(next.pendingPreview || null);
            setHistoryProvider(null);
          }}
          onUpgrade={() => {
            setConfirmRotate(historyProvider);
            setHistoryProvider(null);
          }}
        />
      )}

      {conflictOpen && status?.state === "conflict" && (
        <SyncConflictDialog
          status={status}
          busy={blocked}
          error={error || status.error}
          onClose={() => setConflictOpen(false)}
          onAdoptLocal={() => {
            setConflictOpen(false);
            setConfirmLocal(true);
          }}
          onPreviewRemote={(versionId) => {
            setConflictOpen(false);
            void sync("remote", versionId);
          }}
        />
      )}

      {recoveryOpen && (
        <SyncRecovery
          onClose={() => setRecoveryOpen(false)}
          onStatus={(next) => {
            updateStatus(next);
            setPrefs(next.preferences);
          }}
        />
      )}

      {confirmRotate && (
        <ConfirmDialog
          title="开启历史自动管理？"
          description="将当前本机配置加密写入新目录，并切换本机同步位置。旧目录、历史和其他设备的版本都会保留。其他设备需手动改用新目录；当前未合并的修改仍在旧库中。"
          confirmLabel="开启并切换"
          busy={blocked}
          error={error}
          onClose={() => {
            if (!operation) setConfirmRotate(null);
          }}
          onConfirm={() =>
            perform("rotate", async () => {
              const next = await api.rotateSyncLibrary(confirmRotate);
              updateStatus(next);
              setPrefs(next.preferences);
              setPreview(null);
              setConfirmRotate(null);
              onToast("已切换新配置库，请在其他设备更新同步目录");
            })
          }
        />
      )}

      {confirmLocal && (
        <ConfirmDialog
          title="采用本机配置？"
          description="将本机配置保存为新的加密版本，云端历史版本继续保留。其它设备需要同步后再确认应用。"
          confirmLabel="生成新版本"
          busy={blocked}
          onClose={() => setConfirmLocal(false)}
          onConfirm={async () => {
            setConfirmLocal(false);
            await sync("local");
          }}
        />
      )}

      {confirmClearTelemetry && (
        <ConfirmDialog
          title="清空本地统计历史？"
          description="将清除本机保存的节点稳定度样本、历史测速/解锁缓存以及每日流量统计；不会影响订阅、节点、规则或备份。"
          confirmLabel="确认清空"
          busy={blocked}
          error={error}
          onClose={() => {
            if (!operation) setConfirmClearTelemetry(false);
          }}
          onConfirm={() =>
            perform("clear-telemetry", async () => {
              const next = await api.clearTelemetryHistory();
              setTelemetryStats(next);
              setConfirmClearTelemetry(false);
              onToast("本地统计历史已清空");
            })
          }
        />
      )}
    </>
  );
}
