import { useState } from "react";
import type { Snapshot } from "../types";

export default function TerminalProxySettings({ connection, platform, onToast }: {
  connection: Snapshot["connection"];
  platform: string;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [shell, setShell] = useState(platform.startsWith("windows") ? "powershell" : "posix");
  const [copying, setCopying] = useState(false);
  const port = connection.connected ? connection.proxyPort : null;
  const names = ["http_proxy", "https_proxy", "all_proxy", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"];
  const enable = port ? names.map(name => {
    const value = `${name.toLowerCase() === "all_proxy" ? "socks5h" : "http"}://127.0.0.1:${port}`;
    return shell === "posix" ? `export ${name}='${value}'` : `$env:${name} = '${value}'`;
  }).join("\n") : "";
  const disable = shell === "posix" ? `unset ${names.join(" ")}` : `Remove-Item ${names.map(name => `Env:${name}`).join(", ")} -ErrorAction SilentlyContinue`;
  const copy = async (value: string, action: string) => {
    if (!value || copying) return;
    setCopying(true);
    try { await navigator.clipboard.writeText(value); onToast(`${action}命令已复制，请在目标终端中粘贴运行`, "success"); }
    catch { onToast("复制失败，请选中下方命令手动复制", "error"); }
    finally { setCopying(false); }
  };
  return <details className="terminal-proxy">
    <summary>让终端工具使用 Vela</summary>
    <p className="settings-explanation">只影响运行命令的终端及其子进程，适用于读取代理环境变量的工具；不会写入 shell 配置文件。清除命令会移除当前终端的代理变量。</p>
    <label className="field"><span>终端类型</span><select aria-label="终端类型" value={shell} onChange={event => setShell(event.target.value)}>
      <option value="posix">zsh / bash（macOS、Linux）</option><option value="powershell">PowerShell（Windows 等）</option>
    </select></label>
    {port ? <><p className="settings-explanation">使用当前连接端口 {port}。断开或更改端口后，请清除或重新复制命令。</p><pre aria-label="启用终端代理命令"><code>{enable}</code></pre></> : <p className="form-note">连接 Vela 后可复制启用命令；清除命令随时可用。</p>}
    <pre aria-label="清除终端代理命令"><code>{disable}</code></pre>
    <div className="settings-actions">
      <button type="button" className="button subtle" disabled={!port || copying} onClick={() => void copy(enable, "启用代理")}>复制启用命令</button>
      <button type="button" className="button subtle" disabled={copying} onClick={() => void copy(disable, "清除代理")}>复制清除命令</button>
    </div>
  </details>;
}
