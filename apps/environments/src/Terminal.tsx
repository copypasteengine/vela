import { useEffect, useRef } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { invoke } from "@tauri-apps/api/core";
import "@xterm/xterm/css/xterm.css";
export function TerminalPanel({
  id,
  onError,
}: {
  id: string;
  onError: (s: string) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const terminal = new Terminal({
      fontFamily: "Menlo, Consolas, monospace",
      fontSize: 13,
      scrollback: 3000,
      theme: { background: "#152633", foreground: "#e5edf2" },
      allowProposedApi: false,
    });
    const fit = new FitAddon();
    terminal.loadAddon(fit);
    terminal.open(el);
    fit.fit();
    let alive = true,
      inFlight = false,
      cursor = 0;
    const call = (action: string, args: object) =>
      invoke("execute", { action, args });
    const input = terminal.onData((data) => {
      void call("terminal_write", { id, data }).catch((e) =>
        onError(String(e)),
      );
    });
    const resize = new ResizeObserver(() => {
      fit.fit();
      void call("terminal_resize", {
        id,
        cols: terminal.cols,
        rows: terminal.rows,
      }).catch(() => {});
    });
    resize.observe(el);
    const tick = async () => {
      if (inFlight || !alive || document.hidden) return;
      inFlight = true;
      try {
        const result = (await call("terminal_read", { id, cursor })) as {
          cursor: number;
          data: number[];
        };
        if (alive) {
          cursor = result.cursor;
          if (result.data.length) terminal.write(new Uint8Array(result.data));
        }
      } catch (e) {
        if (alive) onError(String(e));
      } finally {
        inFlight = false;
      }
    };
    const timer = setInterval(() => void tick(), 150);
    terminal.focus();
    return () => {
      alive = false;
      clearInterval(timer);
      resize.disconnect();
      input.dispose();
      terminal.dispose();
    };
  }, [id]);
  return <div className="terminal" ref={ref} aria-label="环境交互终端" />;
}
