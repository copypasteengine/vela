import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { ClientUpdateStatus } from "../types";
import { Spinner } from "./ui";

export default function ClientUpdateSettings({ currentVersion }: { currentVersion: string }) {
  const [status, setStatus] = useState<ClientUpdateStatus | null>(null);
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const errorRef = useRef<HTMLDivElement>(null);
  useEffect(() => { let active = true; void api.clientUpdateStatus().then(value => { if (active) setStatus(value); }).catch(cause => { if (active) setError(String(cause)); }); return () => { active = false; }; }, []);
  const run = async (label: string, action: () => Promise<void>) => {
    if (busy) return;
    setBusy(label); setError(null); setMessage(null);
    try { await action(); }
    catch (cause) { setError(String(cause)); requestAnimationFrame(() => errorRef.current?.focus()); }
    finally { setBusy(null); }
  };
  return <section className="setting-section client-update-settings">
    <div className="settings-card-head"><div><h2>客户端更新</h2><p>当前版本 {currentVersion}。检查 Vela 安装包和更新说明。</p></div></div>
    {error && <div className="form-error" role="alert" tabIndex={-1} ref={errorRef}>{error}</div>}
    {message && <p role="status" className="settings-explanation">{message}</p>}
    <details><summary>私有仓库访问设置{status?.tokenSaved ? " · 已保存令牌" : " · 尚未配置"}</summary>
      <p className="settings-explanation">使用可访问 copypasteengine/vela、具有 Contents 只读权限的 GitHub 令牌。令牌保存在本机系统凭据库，不进入配置备份或云同步。</p>
      <label className="field"><span>GitHub 只读令牌</span><input type="password" autoComplete="off" aria-label="GitHub 更新令牌" value={token} disabled={!!busy} placeholder={status?.tokenSaved ? "已保存，替换时填写" : "github_pat_…"} onChange={event => setToken(event.target.value)} /></label>
      <div className="settings-actions"><button className="button subtle" disabled={!!busy || !token.trim()} onClick={() => void run("save", async () => { setStatus(await api.setClientUpdateToken(token)); setToken(""); setMessage("令牌已保存到系统凭据库"); })}>保存令牌</button>
        <button className="button subtle" disabled={!!busy || !status?.tokenSaved} onClick={() => void run("clear", async () => { setStatus(await api.setClientUpdateToken(null)); setToken(""); setMessage("更新令牌已清除"); })}>清除令牌</button></div>
    </details>
    <div className="settings-actions"><button className="button primary" disabled={!!busy || !status?.tokenSaved} onClick={() => void run("check", async () => { const next = await api.checkClientUpdate(); setStatus(next); setMessage(next.release?.updateAvailable ? `发现新版本 ${next.release.version}` : "当前已是最新正式版本"); })}>{busy === "check" && <Spinner />}检查客户端更新</button>
      <button className="button subtle" disabled={!!busy} onClick={() => void run("page", () => api.openClientRelease(false))}>浏览器查看版本</button>
      {status?.release?.downloadUrl && <button className="button subtle" disabled={!!busy} onClick={() => void run("download", () => api.openClientRelease(true))}>下载适合本机的安装包</button>}
    </div>
    <p className="settings-explanation">下载在浏览器中进行，需要登录有仓库权限的 GitHub 账号。安装前退出 Vela；这里不会自动安装或中断当前连接。</p>
    {status?.release && <details className="client-release-notes"><summary>{status.release.version} 更新说明</summary>
      {!status.release.assetName && <p className="form-note">此版本未提供适合本机系统和架构的安装包，请在版本页核对。</p>}
      <pre>{status.release.notes}</pre></details>}
  </section>;
}
