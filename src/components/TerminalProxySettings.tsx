import { useState } from "react";

export default function TerminalProxySettings({ endpoint, shared, onToast }: {
  endpoint: string | null;
  shared: boolean;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [copying, setCopying] = useState(false);
  const names = ["http_proxy", "https_proxy", "all_proxy", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"];
  const value = (name: string) => `${name.toLowerCase() === "all_proxy" ? "socks5h" : "http"}://${endpoint}`;
  const commands = [
    { id: "posix", name: "macOS / Linux · zsh、bash", enable: names.map(n => `export ${n}='${value(n)}'`).join("\n"), clear: `unset ${names.join(" ")}` },
    { id: "powershell", name: "Windows · PowerShell", enable: names.map(n => `$env:${n} = '${value(n)}'`).join("\n"), clear: `Remove-Item ${names.map(n => `Env:${n}`).join(", ")} -ErrorAction SilentlyContinue` },
    { id: "cmd", name: "Windows · 命令提示符（CMD）", enable: names.map(n => `set "${n}=${value(n)}"`).join("\n"), clear: names.map(n => `set "${n}="`).join("\n") },
  ];
  const copy = async (text: string) => {
    if (!text || copying) return;
    setCopying(true);
    try { await navigator.clipboard.writeText(text); onToast("整组命令已复制，在对应终端粘贴运行即可", "success"); }
    catch { onToast("复制失败，请选中命令手动复制", "error"); }
    finally { setCopying(false); }
  };
  return <details className="terminal-proxy">
    <summary>让终端工具使用 Vela</summary>
    <p className="settings-explanation">找到你使用的终端，复制整组命令即可。启用后需连接 Vela 才能联网；清除后恢复终端原本的联网方式。只影响当前终端，不修改系统设置。</p>
    {endpoint ? <p className="settings-explanation">当前地址 {endpoint}。{shared ? "已使用本机局域网 IP，同一网络内的设备也可使用。" : "局域网共享未开启，命令仅供这台设备使用。"}更换网络或端口后，请重新复制命令。</p>
      : <p className="form-note" role="status">暂未获取到本机局域网 IP。请连接 Wi-Fi 或有线网络，地址更新后即可复制启用命令；清除命令仍可使用。</p>}
    {commands.map(command => <section className="terminal-command-set" key={command.id} data-shell={command.id}>
      <h3>{command.name}</h3><div className="terminal-command-grid">
        {([["enable", "启用代理", command.enable], ["clear", "清除代理", command.clear]] as const).map(([action, label, text]) => <div key={action}>
          <div className="settings-actions"><strong>{label}</strong><button type="button" className="button subtle small" aria-label={`${command.name} · 复制${label}全集`} disabled={copying || (action === "enable" && !endpoint)} onClick={() => void copy(text)}>复制{label}全集</button></div>
          <pre aria-label={`${command.id}-${action}`}><code>{action === "enable" && !endpoint ? "等待本机局域网地址" : text}</code></pre>
        </div>)}
      </div>
    </section>)}
  </details>;
}
