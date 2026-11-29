import { useState } from "react";
import {
  buildExtraSettingsCommandSets,
  buildSettingsCommandSets,
  loadPreferredTerminalShell,
  savePreferredTerminalShell,
  terminalShellOptions,
  type TerminalShellId,
} from "../terminalProxy";
import { cx } from "../utils";
import { GlidingGroup } from "./ui";

function inferPort(endpoint: string | null, fallback = 7890): number {
  if (!endpoint) return fallback;
  const lastColon = endpoint.lastIndexOf(":");
  if (lastColon < 0) return fallback;
  const parsed = Number.parseInt(endpoint.slice(lastColon + 1), 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : fallback;
}

export default function TerminalProxySettings({
  endpoint,
  port,
  shared,
  platform = "",
  visible = true,
  onToast,
}: {
  endpoint: string | null;
  port?: number;
  shared: boolean;
  platform?: string;
  visible?: boolean;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [copying, setCopying] = useState(false);
  const [shell, setShell] = useState<TerminalShellId>(() =>
    loadPreferredTerminalShell(platform),
  );
  const resolvedPort = port ?? inferPort(endpoint);
  const options = terminalShellOptions(platform);
  const primarySets = buildSettingsCommandSets(endpoint);
  const extraSets = buildExtraSettingsCommandSets(resolvedPort, endpoint, shared);
  const allSets = new Map<
    TerminalShellId,
    { id: TerminalShellId; name: string; note?: string; enable: string; clear: string; enableBlocked: boolean }
  >();
  for (const s of primarySets) {
    allSets.set(s.id, { ...s, enableBlocked: !endpoint });
  }
  for (const s of extraSets) {
    allSets.set(s.id, {
      ...s,
      enableBlocked: s.id === "fish" && !endpoint,
    });
  }
  const active = allSets.get(shell) ?? allSets.get("posix")!;

  const selectShell = (next: TerminalShellId) => {
    setShell(next);
    savePreferredTerminalShell(next);
  };

  const copy = async (text: string) => {
    if (!text || copying) return;
    setCopying(true);
    try {
      await navigator.clipboard.writeText(text);
      onToast("整组命令已复制，在对应终端粘贴运行即可", "success");
    } catch {
      onToast("复制失败，请选中命令手动复制", "error");
    } finally {
      setCopying(false);
    }
  };

  return (
    <div className="terminal-proxy">
      {endpoint ? (
        <p className="settings-explanation">
          当前地址 <code>{endpoint}</code> ·{" "}
          {shared
            ? "已使用本机局域网 IP，同网段设备可用。"
            : "局域网共享未开启，仅供本机终端使用。"}
        </p>
      ) : (
        <p className="form-note" role="status">
          暂未获取到本机局域网 IP，连接网络后即可复制启用命令；清除命令仍可使用。
        </p>
      )}

      <GlidingGroup activeKey={`${shell}:${visible}`} className="segmented terminal-shell-tabs" ariaLabel="终端环境选择">
        {options.map((opt) => (
          <button
            key={opt.id}
            type="button"
            data-shell-tab={opt.id}
            className={cx(shell === opt.id && "active")}
            aria-pressed={shell === opt.id}
            onClick={() => selectShell(opt.id)}
          >
            {opt.shortLabel}
          </button>
        ))}
      </GlidingGroup>

      {active.note && <p className="settings-explanation">{active.note}</p>}

      <div className="terminal-command-grid" data-shell={active.id}>
        {(
          [
            ["enable", "启用代理", active.enable, active.enableBlocked],
            ["clear", "清除代理", active.clear, false],
          ] as const
        ).map(([action, label, text, blocked]) => (
          <div className="terminal-command-block" key={action}>
            <div className="terminal-command-head">
              <strong>{label}</strong>
              <button
                type="button"
                className="button subtle small"
                aria-label={`${active.name} · 复制${label}全集`}
                disabled={copying || blocked}
                onClick={() => void copy(text)}
              >
                复制{label}
              </button>
            </div>
            <pre aria-label={`${active.id}-${action}`}>
              <code>{blocked ? "等待本机局域网地址" : text}</code>
            </pre>
          </div>
        ))}
      </div>
    </div>
  );
}
