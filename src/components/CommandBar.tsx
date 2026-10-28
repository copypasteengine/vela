import {
  Activity,
  Globe2,
  ListFilter,
  LoaderCircle,
  Power,
  Rss,
  Settings,
  Waypoints,
} from "lucide-react";
import type { Snapshot } from "../types";
import { countryMark, countryName, cx, selectedNode, selectedRegion } from "../utils";

export type Page =
  | "overview"
  | "connections"
  | "nodes"
  | "rules"
  | "subscriptions"
  | "settings";

const navItems: Array<{ id: Page; label: string; icon: typeof Activity }> = [
  { id: "overview", label: "出口", icon: Activity },
  { id: "connections", label: "连接", icon: Waypoints },
  { id: "nodes", label: "节点", icon: Globe2 },
  { id: "rules", label: "规则", icon: ListFilter },
  { id: "subscriptions", label: "订阅", icon: Rss },
  { id: "settings", label: "设置", icon: Settings },
];

export default function CommandBar({
  snapshot,
  page,
  busyAction,
  onNavigate,
  onConnect,
  onDisconnect,
}: {
  snapshot: Snapshot;
  page: Page;
  busyAction: string | null;
  onNavigate: (page: Page) => void;
  onConnect: () => void;
  onDisconnect: () => void;
}) {
  const fixed = selectedNode(snapshot);
  const region = selectedRegion(snapshot);
  const regionPinned = Boolean(region?.pinnedNodeId);
  const code = region?.code || fixed?.geo?.countryCode;
  const connected = snapshot.connection.connected;
  const ruleDirect = snapshot.mode === "ruleDirect";
  const starting = snapshot.connection.starting;
  const scanning = snapshot.scan.running;
  const modeLabel = snapshot.connectionMode === "tun" ? "TUN" : "系统代理";
  const connecting = starting || busyAction === "connect";
  const disconnecting = connected && busyAction === "disconnect";
  const controlBusy = connecting || disconnecting;
  const routeTitle = region
    ? `${countryName(region.code)} · ${regionPinned ? "固定" : "自动"}`
    : fixed
      ? `${countryName(fixed.geo?.countryCode)} · 固定`
      : "尚未指定出口";
  const routeDetail = disconnecting
    ? "正在停止内核并恢复系统设置"
    : connecting
      ? `正在启动${modeLabel}`
      : ruleDirect
        ? connected
          ? "未命中规则直连 · 规则出口见连接页"
          : region
            ? regionPinned
              ? `${region.pinnedNodeName || "当前线路"} · 不自动切换`
              : `${region.nodeCount} 个节点 · 供默认出口规则使用`
            : fixed?.name || "在地区或节点页选择"
        : region
          ? connected && snapshot.connection.exitIp
            ? `当前出口：${snapshot.connection.exitIp}`
            : regionPinned
              ? `${region.pinnedNodeName || "当前线路"} · 固定线路`
              : `${region.nodeCount} 个节点自动比速`
          : fixed?.name || "在地区或节点页选择";
  const routeState = disconnecting
    ? "断开中"
    : connecting
      ? "连接中"
      : connected
        ? ruleDirect
          ? "规则"
          : region
            ? regionPinned
              ? "固定"
              : "自动"
            : fixed
              ? "固定"
              : "待设置"
        : region || fixed
          ? "直连"
          : "待设置";

  return (
    <footer className="command-bar">
      <nav className="command-nav" aria-label="主导航">
        {navItems.map((item) => {
          const Icon = item.icon;
          const badge =
            item.id === "nodes"
              ? snapshot.nodes.length
              : item.id === "rules"
                ? snapshot.ruleCount
                : null;
          return (
            <button
              key={item.id}
              type="button"
              className={cx("command-nav-item", page === item.id && "active")}
              onClick={() => onNavigate(item.id)}
            >
              <Icon size={17} strokeWidth={1.8} />
              <span>{item.label}</span>
              {badge != null && badge > 0 && <em>{badge}</em>}
            </button>
          );
        })}
      </nav>

      <button
        type="button"
        className="command-route"
        onClick={() => onNavigate("nodes")}
        title="切换出口地区或固定节点"
      >
        <span className={cx("route-flag", code && "known")}>
          {countryMark(code)}
        </span>
        <span className="route-copy">
          <strong>{routeTitle}</strong>
          <small>{routeDetail}</small>
        </span>
        <span
          className={cx(
            "route-mode",
            controlBusy
              ? "connecting"
              : !connected && (region || fixed)
                ? "direct"
                : region
                  ? regionPinned
                    ? "fixed"
                    : "auto"
                  : fixed
                    ? "fixed"
                    : "empty",
          )}
        >
          {routeState}
        </span>
      </button>

      <button
        type="button"
        className={cx(
          "connect-control",
          connected && "connected",
          controlBusy && "starting",
          disconnecting && "disconnecting",
        )}
        disabled={Boolean(busyAction) || starting || scanning || !snapshot.coreAvailable}
        onClick={connected ? onDisconnect : onConnect}
        title={
          !snapshot.coreAvailable
            ? "找不到内置 Mihomo 内核"
            : scanning
              ? "请等待节点检测完成"
              : connecting
                ? `正在启动${modeLabel}`
                : disconnecting
                  ? "正在断开并恢复系统设置"
                  : busyAction
                    ? "正在处理其它操作"
                    : `以${modeLabel}方式接管网络`
        }
      >
        <span className="connect-icon">
          {controlBusy ? (
            <LoaderCircle size={18} className="spin" />
          ) : (
            <Power size={18} strokeWidth={2.2} />
          )}
        </span>
        <span>
          <strong>
            {connecting ? "正在连接" : disconnecting ? "正在断开" : connected ? "断开" : "连接"}
          </strong>
          <small>
            {connecting
              ? `启动${modeLabel}`
              : disconnecting
                ? "恢复系统设置"
                : connected
                  ? `${modeLabel}已接管`
                  : scanning
                    ? "正在测速"
                    : `启动${modeLabel}`}
          </small>
        </span>
      </button>
    </footer>
  );
}
