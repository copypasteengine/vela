import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Cloud, Download, FolderOpen, History, LockKeyhole, Upload } from "lucide-react";
import { api } from "../api";
import type { ActionResult, RestorePreview, SnapshotView, SyncPreferences, SyncProvider, SyncStatus } from "../types";
import { cx, formatRelative } from "../utils";
import { ConfirmDialog, Modal, Select, Spinner, Switch } from "./ui";

const EMPTY: SyncPreferences = { active: null, autoSync: false, webdavUrl: "", webdavUsername: "", icloudDir: null };
export default function DataSettings({ platform, busy, connected, onAction, onToast }: {
  platform: string; busy: boolean; connected: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const supportsIcloud = platform.startsWith("macos-") || platform.startsWith("windows-");
  const [status, setStatus] = useState<SyncStatus | null>(null);
  const statusRevision = useRef(-1);
  const latestStatus = useRef<SyncStatus | null>(null);
  const updateStatus = useCallback((next: SyncStatus) => {
    if (next.revision < statusRevision.current) return false;
    statusRevision.current = next.revision;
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
  const [includeDevice, setIncludeDevice] = useState(false);
  const [includeFiles, setIncludeFiles] = useState(true);
  const [preview, setPreview] = useState<RestorePreview | null>(null);
  const [snapshots, setSnapshots] = useState<SnapshotView[] | null>(null);
  const [confirmLocal, setConfirmLocal] = useState(false);
  const [confirmRotate, setConfirmRotate] = useState(false);
  useEffect(() => {
    let active = true;
    const stop = listen<SyncStatus>("vela://sync", (event) => { if (active) updateStatus(event.payload); });
    void stop.catch((e) => { if (active) setError(String(e)); });
    void api.syncStatus().then((s) => { if (active) { updateStatus(s); const current = latestStatus.current || s; setPrefs(current.preferences); if (current.preferences.active && (current.preferences.active !== "icloud" || supportsIcloud)) setProvider(current.preferences.active); setReady(true); } }).catch((e) => { if (active) setError(String(e)); });
    return () => { active = false; void stop.then((fn) => fn()).catch(() => {}); };
  }, [supportsIcloud, updateStatus]);
  const perform = async (name: string, action: () => Promise<void>) => {
    if (operationRef.current) return;
    operationRef.current = true;
    setOperation(name); setError(null);
    try { await action(); } catch (e) { setError(String(e)); } finally { operationRef.current = false; setOperation(null); }
  };
  const blocked = !ready || busy || operation !== null || Boolean(status?.busy);
  const dirty = Boolean(status) && (JSON.stringify(prefs) !== JSON.stringify(status?.preferences) || Boolean(webdavPassword || encryptionPassword));
  const credentialsReady = Boolean(status?.credentials?.encryptionPasswordSaved && (provider !== "webdav" || status?.credentials?.webdavPasswordSaved) && !status?.credentials?.error);
  useEffect(() => setConnectionTest(null), [prefs.webdavUrl, prefs.webdavUsername, webdavPassword]);
  const closeBackup = () => { setBackupMode(null); setPassword(""); setConfirmation(""); };
  const closePreview = () => { if (preview) void api.discardRestore(preview.token).catch((e) => setError(String(e))); setPreview(null); };
  const openBackup = (mode: "export" | "import") => { setError(null); setPassword(""); setConfirmation(""); setBackupMode(mode); };
  const sync = (resolution?: "local" | "remote", revision?: string) => perform("sync", async () => {
    const target = resolution && status?.provider ? status.provider : provider;
    const next = await api.syncNow(target, resolution, revision);
    if (updateStatus(next) && next.pendingPreview) setPreview(next.pendingPreview);
  });
  return <>
    <section className="setting-section data-settings">
      <div className="settings-card-head"><span className="settings-icon"><LockKeyhole size={19} /></span><div><h2>备份与恢复</h2><p>订阅、完整节点参数、规则顺序与地区偏好一起保存。</p></div></div>
      <p className="settings-explanation">导出为 .velabackup 加密文件，也可导入旧 .prbackup 备份。助手令牌、管理员授权、云服务密码和运行会话保留在本机。恢复前先预览，应用时保留原配置快照。</p>
      <div className="settings-actions">
        <button className="button subtle" disabled={blocked} onClick={() => openBackup("export")}><Upload size={15} />导出备份</button>
        <button className="button subtle" disabled={blocked} onClick={() => openBackup("import")}><Download size={15} />导入备份</button>
        <button className="button subtle" disabled={blocked} onClick={() => void perform("snapshots", async () => setSnapshots(await api.snapshots()))}><History size={15} />自动快照</button>
      </div>
      <small className="settings-explanation">配置变更时保留最近 20 个本地快照；实时流量和节点核验缓存不进入云同步。</small>
    </section>
    <section className="setting-section sync-settings">
      <div className="settings-card-head"><span className="settings-icon"><Cloud size={19} /></span><div><h2>云同步</h2><p>{supportsIcloud ? "WebDAV 与 iCloud Drive 共用加密版本，冲突时保留双方配置。" : "通过 WebDAV 同步加密配置，支持坚果云、NAS 与自建服务。"}</p></div></div>
      <div className="segmented sync-provider-tabs" role="group" aria-label="同步服务">
        <button type="button" className={cx(provider === "webdav" && "active")} aria-pressed={provider === "webdav"} onClick={() => setProvider("webdav")}>WebDAV</button>
        {supportsIcloud && <button type="button" className={cx(provider === "icloud" && "active")} aria-pressed={provider === "icloud"} onClick={() => setProvider("icloud")}>iCloud Drive</button>}
      </div>
      <div className="form-grid">
        {provider === "webdav" ? <>
          <label className="field full"><span>WebDAV 专用目录地址</span><input value={prefs.webdavUrl} onChange={(e) => setPrefs({ ...prefs, webdavUrl: e.target.value })} placeholder="https://dav.example.com/Vela/" spellCheck={false} disabled={blocked} /><small>可使用坚果云、NAS 或自建服务；此目录用于 Vela 配置版本。</small></label>
          <label className="field"><span>用户名</span><input autoComplete="off" value={prefs.webdavUsername} onChange={(e) => setPrefs({ ...prefs, webdavUsername: e.target.value })} disabled={blocked} /></label>
          <label className="field"><span>WebDAV 登录密码</span><input type="password" autoComplete="new-password" value={webdavPassword} onChange={(e) => setWebdavPassword(e.target.value)} placeholder="留空保留系统凭据库中的密码" disabled={blocked} /><small>{status?.credentials?.webdavPasswordSaved ? "已保存；留空保留原密码。" : "尚未保存，请填写服务商提供的登录密码或应用密码。"}</small></label>
        </> : <div className="field full"><span>iCloud Drive 专用目录</span><div className="sync-directory"><code>{prefs.icloudDir || "尚未选择"}</code><button className="button subtle tiny" disabled={blocked} onClick={() => void perform("directory", async () => { const path = await api.pickIcloudDir(); if (path) setPrefs({ ...prefs, icloudDir: path }); })}><FolderOpen size={14} />选择目录</button></div><small>新库会创建 Vela-configuration 子目录；使用已有库时请选择包含版本文件的目录。文件写入后，系统继续上传；离线时保留本地版本。</small></div>}
        <label className="field full"><span>配置加密密码</span><input type="password" autoComplete="new-password" value={encryptionPassword} onChange={(e) => setEncryptionPassword(e.target.value)} placeholder="首次设置至少 8 位；留空保留已存密码" disabled={blocked} /><small>{status?.credentials?.encryptionPasswordSaved ? "已保存。" : "尚未保存；首次使用必须填写。"}这是独立的配置加密密码，两种服务共用，请在其它设备输入同一密码。密码保存在系统凭据库，更改密码不会重新加密历史版本。</small></label>
        <div className="field"><span>自动同步来源</span><Select ariaLabel="自动同步来源" value={prefs.active || "off"} onChange={(v) => setPrefs({ ...prefs, active: v === "off" ? null : v as SyncProvider, autoSync: v === "off" ? false : prefs.autoSync })} options={[{ value: "off", label: "不启用自动同步" }, { value: "webdav", label: "WebDAV" }, ...(supportsIcloud ? [{ value: "icloud", label: "iCloud Drive" }] : prefs.active === "icloud" ? [{ value: "icloud", label: "iCloud Drive（此平台不可用）" }] : [])]} disabled={blocked} /></div>
        <div className="inline-field compact-inline"><div><span>自动同步配置</span><small>配置变更后后台同步；远端修改先等待确认。</small></div><Switch checked={prefs.autoSync} onChange={(v) => setPrefs({ ...prefs, autoSync: v })} disabled={blocked || !prefs.active} label="自动同步配置" /></div>
      </div>
      <p className="settings-explanation">启用自动同步后会向所选服务上传加密配置；首次发现云端已有内容时先显示差异。连接期间不会自动套用远端配置。</p>
      <div className="settings-actions">
        <button className="button subtle" disabled={blocked} onClick={() => void perform("save-sync", async () => { const next = await api.configureSync(prefs, webdavPassword, encryptionPassword); updateStatus(next); setPrefs(next.preferences); setWebdavPassword(""); setEncryptionPassword(""); onToast("同步设置已保存"); })}>{operation === "save-sync" && <Spinner />}保存同步设置</button>
        {provider === "webdav" && <button className="button subtle" disabled={blocked || !prefs.webdavUrl.trim() || !prefs.webdavUsername.trim()} onClick={() => void perform("test-webdav", async () => { setConnectionTest(null); const result = await api.testWebdav(prefs, webdavPassword); setConnectionTest(`${result.message}（${result.elapsedMs} ms）`); })}>{operation === "test-webdav" && <Spinner />}测试连接</button>}
        <button className="button subtle" disabled={blocked || dirty} onClick={() => void perform("check-sync", async () => { updateStatus(await api.checkSync(provider)); })}>检查目录</button>
        <button className="button subtle" disabled={blocked || dirty || !credentialsReady} onClick={() => setConfirmRotate(true)}>创建新配置库</button>
        <button className="button primary" disabled={blocked || dirty || !credentialsReady} onClick={() => void sync()}>{status?.busy || operation === "sync" ? <Spinner /> : <Cloud size={15} />}立即同步</button>
      </div>
      {provider === "webdav" && <p className="settings-explanation">测试连接使用当前输入内容，会创建专用目录及临时测试文件并清理文件；不会上传配置，无需填写配置加密密码。</p>}
      {connectionTest && <p className="form-note" role="status">{connectionTest}</p>}
      {!credentialsReady && ready && <p className="form-note">请填写并保存所需密码后同步。{status?.credentials?.error}</p>}
      {dirty && <p className="form-note">设置已修改，请先保存，再检查目录或同步。</p>}
      {status && <div className="sync-status" role="status"><span>{status.provider === "icloud" ? "iCloud Drive" : status.provider === "webdav" ? "WebDAV" : "同步状态"}</span><strong>{status.busy ? "同步进行中…" : status.message || "尚未同步"}</strong><small>最近成功 {status.lastSuccess ? formatRelative(status.lastSuccess) : "—"}</small></div>}
      {status && status.provider === provider && <p className="settings-explanation">当前配置库 {status.versionCount} / 2000 个版本。接近上限时可创建新配置库，旧目录保留全部历史。</p>}
      {status?.pendingPreview && <button className="button subtle" disabled={blocked} onClick={() => setPreview(status.pendingPreview!)}>查看待应用配置</button>}
      {status?.state === "conflict" && <div className="sync-conflict"><p>本机配置已另存加密副本，云端版本仍保留。请选择要应用的配置：</p><button className="button subtle" disabled={blocked} onClick={() => setConfirmLocal(true)}>采用本机并生成新版本</button>{status.heads.map((version) => <div className="sync-version" key={version.id}><span>{new Date(version.createdAt).toLocaleString()}<small>{version.id.slice(0, 8)}</small></span><button className="text-button" disabled={blocked} onClick={() => { if (status.provider) setProvider(status.provider); void perform("sync", async () => { const s = await api.syncNow(status.provider || provider, "remote", version.id); if (updateStatus(s) && s.pendingPreview) setPreview(s.pendingPreview); }); }}>预览云端版本</button></div>)}</div>}
      {(error || status?.error) && !backupMode && !preview && <div className="form-error" role="alert">{error || status?.error}</div>}
    </section>
    {backupMode && <Modal title={backupMode === "export" ? "导出加密备份" : "导入配置备份"} description="密码用于加密或解密整个配置包。" onClose={closeBackup} footer={<><button className="button ghost" onClick={closeBackup}>取消</button><button className="button primary" disabled={blocked} onClick={() => void perform("backup", async () => {
      if (!password) throw new Error("请输入备份密码");
      if (backupMode === "export") { if (password.length < 8) throw new Error("密码至少 8 位"); if (password !== confirmation) throw new Error("两次密码不一致"); const path = await api.exportBackup(password, includeDevice, includeFiles); if (path) { onToast("加密备份已导出"); setBackupMode(null); setPassword(""); setConfirmation(""); } }
      else { const result = await api.previewBackup(password); if (result) { setPreview(result); setBackupMode(null); setPassword(""); } }
    })}>{operation === "backup" && <Spinner />}{backupMode === "export" ? "选择保存位置" : "选择备份并预览"}</button></>}>
      <div className="form-grid"><label className="field full"><span>备份密码</span><input type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} autoFocus /></label>
      {backupMode === "export" && <><label className="field full"><span>再次输入密码</span><input type="password" autoComplete="new-password" value={confirmation} onChange={(e) => setConfirmation(e.target.value)} /></label><div className="field full inline-field"><div><span>包含本机偏好</span><small>接管方式、DNS、IPv6、局域网和启动偏好。</small></div><Switch checked={includeDevice} onChange={setIncludeDevice} label="备份包含本机偏好" /></div><div className="field full inline-field"><div><span>包含引用的证书文件</span><small>可读取的证书和私钥会放入加密包；缺失文件会在恢复预览中列出。</small></div><Switch checked={includeFiles} onChange={setIncludeFiles} label="备份包含引用文件" /></div><p className="form-note">请妥善保存密码；Vela 无法找回忘记的备份密码。</p></>}
      {error && <div className="form-error field full" role="alert">{error}</div>}</div>
    </Modal>}
    {preview && <Modal title="恢复配置预览" description={`${preview.source} · ${new Date(preview.createdAt).toLocaleString()}`} onClose={closePreview} footer={<><button className="button ghost" onClick={closePreview}>取消</button><button className="button primary" disabled={busy || operation !== null} onClick={() => void perform("restore", async () => { const ok = await onAction("restore", () => api.applyRestore(preview.token)); if (ok) { setPreview(null); updateStatus(await api.syncStatus()); } })}>保留快照并恢复</button></>}>
      <table className="restore-comparison"><thead><tr><th>配置</th><th>当前</th><th>恢复后</th></tr></thead><tbody>{[["订阅", preview.currentSubscriptions, preview.subscriptions], ["节点", preview.currentNodes, preview.nodes], ["规则", preview.currentRules, preview.rules]].map(([name, current, next]) => <tr key={name}><td>{name}</td><td>{current}</td><td>{next}</td></tr>)}</tbody></table>
      <p className="settings-explanation">此操作替换整套用户配置，原配置会保留快照。{connected ? "应用时将先断开当前连接。" : ""}{preview.devicePreferences ? "包含备份中的本机偏好。" : "沿用当前设备偏好。"}</p>
      {preview.warnings.map((warning, i) => <p className="form-note" key={i}>{warning}</p>)}
    </Modal>}
    {snapshots && <Modal title="自动配置快照" description="最近 20 个配置版本。选择后先预览，再决定是否恢复。" onClose={() => setSnapshots(null)}>
      {snapshots.length ? snapshots.map((snapshot) => <div className="snapshot-row" key={snapshot.name}><span>{new Date(snapshot.createdAt).toLocaleString()}</span><button className="button subtle tiny" disabled={blocked} onClick={() => void perform("snapshot-preview", async () => { setPreview(await api.previewSnapshot(snapshot.name)); setSnapshots(null); })}>预览</button></div>) : <p className="settings-explanation">暂无快照。下一次配置变更时会自动保留原版本。</p>}
      {error && <p className="form-error" role="alert">{error}</p>}
    </Modal>}
    {confirmRotate && <ConfirmDialog title="创建新的同步配置库？" description="将当前本机配置加密写入新目录，并切换本机同步位置。旧目录、历史和其他设备的版本都会保留。其他设备需手动改用新目录；当前未合并的修改仍在旧库中。" confirmLabel="创建并切换" busy={blocked} error={error} onClose={() => { if (!operation) setConfirmRotate(false); }} onConfirm={() => perform("rotate", async () => {
      const next = await api.rotateSyncLibrary(provider);
      updateStatus(next); setPrefs(next.preferences); setPreview(null); setConfirmRotate(false);
      onToast("已切换新配置库，请在其他设备更新同步目录");
    })} />}
    {confirmLocal && <ConfirmDialog title="采用本机配置？" description="将本机配置保存为新的加密版本，云端历史版本继续保留。其它设备需要同步后再确认应用。" confirmLabel="生成新版本" busy={blocked} onClose={() => setConfirmLocal(false)} onConfirm={async () => { setConfirmLocal(false); await sync("local"); }} />}
  </>;
}
