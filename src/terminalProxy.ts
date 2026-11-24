export type TerminalShellId = "posix" | "powershell" | "cmd" | "wsl" | "fish";

export interface TerminalShellOption {
  id: TerminalShellId;
  label: string;
  shortLabel: string;
  hint: string;
  group: "primary" | "other";
  requiresAllowLan?: boolean;
}

export interface SettingsTerminalCommandSet {
  id: "posix" | "powershell" | "cmd";
  name: string;
  enable: string;
  clear: string;
}

export interface ExtraTerminalCommandSet {
  id: "wsl" | "fish";
  name: string;
  note: string;
  enable: string;
  clear: string;
}

export const PROXY_ENV_LOWER = [
  "http_proxy",
  "https_proxy",
  "all_proxy",
] as const;

export const PROXY_ENV_NAMES = [
  "http_proxy",
  "https_proxy",
  "all_proxy",
  "HTTP_PROXY",
  "HTTPS_PROXY",
  "ALL_PROXY",
] as const;

const TERMINAL_SHELL_STORAGE_KEY = "vela.terminalShell";
const VALID_SHELLS = new Set<TerminalShellId>([
  "posix",
  "powershell",
  "cmd",
  "wsl",
  "fish",
]);

function proxyUrlForVar(name: string, endpoint: string): string {
  const scheme = name.toLowerCase() === "all_proxy" ? "socks5h" : "http";
  return `${scheme}://${endpoint}`;
}

export function isWindowsPlatform(platform: string): boolean {
  return platform.toLowerCase().startsWith("windows");
}

export function isMacPlatform(platform: string): boolean {
  return platform.toLowerCase().startsWith("macos");
}

export function defaultTerminalShell(platform: string): TerminalShellId {
  return isWindowsPlatform(platform) ? "powershell" : "posix";
}

export function loadPreferredTerminalShell(platform: string): TerminalShellId {
  if (typeof window === "undefined") {
    return defaultTerminalShell(platform);
  }
  try {
    const saved = window.localStorage.getItem(TERMINAL_SHELL_STORAGE_KEY);
    if (saved && VALID_SHELLS.has(saved as TerminalShellId)) {
      return saved as TerminalShellId;
    }
  } catch {
    // Ignore storage access errors in restricted runtimes.
  }
  return defaultTerminalShell(platform);
}

export function savePreferredTerminalShell(shell: TerminalShellId): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(TERMINAL_SHELL_STORAGE_KEY, shell);
  } catch {
    // Ignore storage access errors in restricted runtimes.
  }
}

export function terminalShellOptions(platform: string): TerminalShellOption[] {
  if (isWindowsPlatform(platform)) {
    return [
      {
        id: "powershell",
        label: "PowerShell",
        shortLabel: "PS",
        hint: "Windows 默认 · 单行 $env: 设置",
        group: "primary",
      },
      {
        id: "cmd",
        label: "命令提示符（CMD）",
        shortLabel: "CMD",
        hint: "单行 set && 拼接，回车即生效",
        group: "primary",
      },
      {
        id: "wsl",
        label: "WSL2（NAT 自动宿主机）",
        shortLabel: "WSL",
        hint: "自动读取默认网关宿主机 IP",
        group: "primary",
        requiresAllowLan: true,
      },
      {
        id: "posix",
        label: "WSL 镜像 / Git Bash",
        shortLabel: "Bash",
        hint: "Win11 镜像网络、WSL1 与 Git Bash",
        group: "primary",
      },
      {
        id: "fish",
        label: "fish",
        shortLabel: "fish",
        hint: "WSL / POSIX set -gx 语法",
        group: "other",
      },
    ];
  }

  const mac = isMacPlatform(platform);
  return [
    {
      id: "posix",
      label: mac ? "zsh / bash" : "bash / zsh",
      shortLabel: mac ? "zsh" : "bash",
      hint: "macOS / Linux 默认 · 6 变量 export",
      group: "primary",
    },
    {
      id: "fish",
      label: "fish",
      shortLabel: "fish",
      hint: "set -gx 环境变量语法",
      group: "primary",
    },
    {
      id: "powershell",
      label: "PowerShell",
      shortLabel: "PS",
      hint: "Windows · 单行 $env: 语法",
      group: "other",
    },
    {
      id: "cmd",
      label: "命令提示符（CMD）",
      shortLabel: "CMD",
      hint: "Windows · 单行 set && 语法",
      group: "other",
    },
    {
      id: "wsl",
      label: "WSL2（NAT 自动宿主机）",
      shortLabel: "WSL",
      hint: "Windows WSL2 NAT 自动宿主机",
      group: "other",
      requiresAllowLan: true,
    },
  ];
}

export function findTerminalShellOption(
  platform: string,
  shell: TerminalShellId,
): TerminalShellOption {
  const options = terminalShellOptions(platform);
  return options.find((item) => item.id === shell) ?? options[0];
}

export function buildQuickTerminalCommand(
  shell: TerminalShellId,
  params: { endpoint: string; port: number },
): string {
  const { endpoint, port } = params;
  switch (shell) {
    case "posix":
      return `export ${PROXY_ENV_NAMES.map((name) => `${name}="${proxyUrlForVar(name, endpoint)}"`).join(" ")}`;
    case "powershell":
      return PROXY_ENV_LOWER.map(
        (name) => `$env:${name}="${proxyUrlForVar(name, endpoint)}"`,
      ).join("; ");
    case "cmd":
      return PROXY_ENV_LOWER.map(
        (name) => `set "${name}=${proxyUrlForVar(name, endpoint)}"`,
      ).join(" && ");
    case "wsl": {
      const wslEndpoint = `\${HOST_IP}:${port}`;
      return `HOST_IP=$(ip route show | awk '/default/ {print $3; exit}') && export ${PROXY_ENV_NAMES.map((name) => `${name}="${proxyUrlForVar(name, wslEndpoint)}"`).join(" ")}`;
    }
    case "fish":
      return PROXY_ENV_NAMES.map(
        (name) => `set -gx ${name} "${proxyUrlForVar(name, endpoint)}"`,
      ).join("; ");
  }
}

export function buildClearTerminalCommand(shell: TerminalShellId): string {
  switch (shell) {
    case "posix":
    case "wsl":
      return `unset ${PROXY_ENV_NAMES.join(" ")}`;
    case "powershell":
      return `Remove-Item ${PROXY_ENV_NAMES.map((name) => `Env:${name}`).join(", ")} -ErrorAction SilentlyContinue`;
    case "cmd":
      return PROXY_ENV_NAMES.map((name) => `set "${name}="`).join(" && ");
    case "fish":
      return `set -e ${PROXY_ENV_NAMES.join(" ")}`;
  }
}

export function buildSettingsCommandSets(
  endpoint: string | null,
): SettingsTerminalCommandSet[] {
  const resolved = endpoint ?? "";
  return [
    {
      id: "posix",
      name: "macOS / Linux · zsh、bash",
      enable: PROXY_ENV_NAMES.map(
        (name) => `export ${name}='${proxyUrlForVar(name, resolved)}'`,
      ).join("\n"),
      clear: `unset ${PROXY_ENV_NAMES.join(" ")}`,
    },
    {
      id: "powershell",
      name: "Windows · PowerShell",
      enable: PROXY_ENV_NAMES.map(
        (name) => `$env:${name} = '${proxyUrlForVar(name, resolved)}'`,
      ).join("\n"),
      clear: `Remove-Item ${PROXY_ENV_NAMES.map((name) => `Env:${name}`).join(", ")} -ErrorAction SilentlyContinue`,
    },
    {
      id: "cmd",
      name: "Windows · 命令提示符（CMD）",
      enable: PROXY_ENV_NAMES.map(
        (name) => `set "${name}=${proxyUrlForVar(name, resolved)}"`,
      ).join("\n"),
      clear: PROXY_ENV_NAMES.map((name) => `set "${name}="`).join("\n"),
    },
  ];
}

export function buildExtraSettingsCommandSets(
  port: number,
  endpoint: string | null,
  shared: boolean,
): ExtraTerminalCommandSet[] {
  const wslEndpoint = `\${HOST_IP}:${port}`;
  const fishResolved = endpoint ?? `127.0.0.1:${port}`;
  return [
    {
      id: "wsl",
      name: "Windows · WSL2（NAT 默认网关）",
      note: shared
        ? `通过默认路由读取 Windows 宿主机 IP（端口 ${port}）；若已启用 Win11 镜像网络（mirrored）或 WSL1，可直接使用上方 bash/zsh 命令。`
        : `通过默认路由读取 Windows 宿主机 IP（端口 ${port}）；默认 NAT 模式下需先开启「局域网共享」并允许防火墙放行。`,
      enable: [
        "HOST_IP=$(ip route show | awk '/default/ {print $3; exit}')",
        ...PROXY_ENV_NAMES.map(
          (name) => `export ${name}="${proxyUrlForVar(name, wslEndpoint)}"`,
        ),
      ].join("\n"),
      clear: `unset ${PROXY_ENV_NAMES.join(" ")}`,
    },
    {
      id: "fish",
      name: "macOS / Linux · fish",
      note: "fish Shell 专用语法；作用于当前会话并覆盖全部子进程。",
      enable: PROXY_ENV_NAMES.map(
        (name) => `set -gx ${name} "${proxyUrlForVar(name, fishResolved)}"`,
      ).join("\n"),
      clear: `set -e ${PROXY_ENV_NAMES.join(" ")}`,
    },
  ];
}
