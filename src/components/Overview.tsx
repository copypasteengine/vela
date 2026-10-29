import {
  ArrowRight,
  Check,
  Copy,
  Globe2,
  Monitor,
  Moon,
  Pin,
  RefreshCw,
  Sun,
  X,
} from "lucide-react";
import type {
  ConnectionMode,
  DefaultFallback,
  Snapshot,
  ThemePreference,
} from "../types";
import {
  countryName,
  cx,
  countryMark,
  formatRate,
  formatRelative,
  latencyLabel,
  selectedRegion,
} from "../utils";
import type { Page } from "./CommandBar";
import { Spinner } from "./ui";

export default function Overview({
  snapshot,
  busy,
  onNavigate,
  onScan,
  onCancelScan,
  onSetFallback,
  onSetGlobalProxy,
  onSetConnectionMode,
  onSetTheme,
  onSelectRegion,
  onRefreshDirectExit,
  onToast,
}: {
  snapshot: Snapshot;
  busy: string | null;
  onNavigate: (page: Page) => void;
  onScan: () => void;
  onCancelScan: () => void;
  onSetFallback: (fallback: DefaultFallback) => void;
  onSetGlobalProxy: (enabled: boolean) => void;
  onSetConnectionMode: (mode: ConnectionMode) => void;
  onSetTheme: (theme: ThemePreference) => Promise<boolean>;
  onSelectRegion: (code: string) => void;
  onRefreshDirectExit: () => void;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const region = selectedRegion(snapshot);
  const regionPinned = Boolean(region?.pinnedNodeId);
  const code = region?.code || "";
  const connected = snapshot.connection.connected;
  const globalProxy = snapshot.globalProxy;
  const fallbackDirect = snapshot.fallback === "direct" && !globalProxy;
  const directExit = snapshot.directExit;
  const currentCode = connected
    ? code || snapshot.connection.exitCountry || directExit?.countryCode || ""
    : directExit?.countryCode || "";
  const currentName = currentCode
    ? countryName(currentCode)
    : connected
      ? "代理出口未就绪"
      : "直连";
  const fastestNode = region?.fastestNodeId
    ? snapshot.nodes.find((node) => node.id === region.fastestNodeId)
    : undefined;
  const pinnedNode = region?.pinnedNodeId
    ? snapshot.nodes.find((node) => node.id === region.pinnedNodeId)
    : undefined;
  const routeNode = pinnedNode || fastestNode;
  const starting = snapshot.connection.starting || busy === "connect";
  const disconnecting = connected && busy === "disconnect";
  const proxyExitIp =
    connected &&
    (!code ||
      snapshot.connection.exitCountry?.toUpperCase() === code.toUpperCase())
      ? snapshot.connection.exitIp
      : undefined;
  const displayedExitIp = connected
    ? proxyExitIp || routeNode?.geo?.ip
    : directExit?.ip;
  const scanning = snapshot.scan.running;
  const activeRules = snapshot.enabledRuleCount;
  const modeName = snapshot.connectionMode === "tun" ? "TUN" : "系统代理";
  const ThemeIcon =
    snapshot.theme === "light" ? Sun : snapshot.theme === "dark" ? Moon : Monitor;
  const themeLabel =
    snapshot.theme === "light" ? "浅色" : snapshot.theme === "dark" ? "深色" : "跟随系统";
  const nextTheme: ThemePreference =
    snapshot.theme === "system" ? "light" : snapshot.theme === "light" ? "dark" : "system";
  const nextThemeLabel =
    nextTheme === "light" ? "浅色" : nextTheme === "dark" ? "深色" : "跟随系统";
  const statusTitle = starting
    ? `正在建立${modeName}连接`
    : disconnecting
      ? "正在断开并恢复系统设置"
      : connected
        ? globalProxy
          ? "全局流量经过代理"
          : fallbackDirect
            ? "仅规则流量经过代理"
            : snapshot.connectionMode === "tun"
              ? "TUN 正在接管流量"
              : "系统代理已接管"
        : scanning
          ? `正在测速 ${snapshot.scan.done}/${snapshot.scan.total}`
          : "当前为直连状态";
  const statusDetail = starting
    ? "正在核验出口并应用网络设置"
    : disconnecting
      ? "正在停止内核、关闭代理并清理路由"
      : connected
        ? globalProxy
          ? "全部分流规则已暂停"
          : fallbackDirect
            ? "未命中规则直接使用本地网络"
            : snapshot.connectionMode === "tun"
              ? "所有流量经过虚拟网卡"
              : "遵循系统代理的应用经过当前出口"
        : "连接后按所选方式接管";
  const exitModeLabel = starting
    ? "正在连接"
    : disconnecting
      ? "正在断开"
      : connected
        ? globalProxy
          ? "全局代理出口"
          : fallbackDirect
            ? "规则代理出口"
            : region
            ? regionPinned
              ? "地区固定出口"
              : "地区自动出口"
            : "代理出口未选择"
        : "当前直连";
  const exitState = starting
    ? "CONNECTING"
    : disconnecting
      ? "DISCONNECTING"
      : connected
        ? globalProxy
          ? "GLOBAL"
          : fallbackDirect
            ? "RULES"
            : regionPinned
              ? "LOCKED"
              : "LIVE"
        : "DIRECT";
  const exitDescription = starting
    ? "正在建立连接并核验真实出口"
    : disconnecting
      ? "正在停止接管，完成后恢复直连"
      : connected
        ? globalProxy
          ? "全部流量使用此地区出口；规则暂时停用"
          : fallbackDirect
            ? region
            ? regionPinned
              ? "仅命中规则的流量走这条固定线路；未命中流量直连"
              : "仅命中规则的流量按地区自动出口；未命中流量直连"
              : "规则流量按各自目标；未命中流量直连"
            : region
              ? regionPinned
                ? "未命中规则使用此固定线路，不随测速切换"
                : "未命中规则使用同地区自动测速，节点故障自动切换"
              : "请选择一个代理地区"
        : directExit
          ? [directExit.city, directExit.region, currentName]
              .filter(Boolean)
              .filter((value, index, values) => values.indexOf(value) === index)
              .join(" · ")
          : "本地网络直连 · 正在检测出口";

  const copyIp = async () => {
    if (!displayedExitIp) return;
    try {
      await navigator.clipboard.writeText(displayedExitIp);
      onToast("出口 IP 已复制", "success");
    } catch {
      onToast("复制失败", "error");
    }
  };

  if (snapshot.nodes.length === 0) {
    return <FirstFlight onNavigate={onNavigate} />;
  }

  return (
    <div className="page overview-page">
      <header className="page-heading overview-heading">
        <div>
          <span className="tiny-index">01 / 出口</span>
          <h1>出口</h1>
          <p>当前线路、分流策略与实时流量都在这一屏完成。</p>
        </div>
        <div className="page-actions">
          <button
            className="button ghost theme-cycle"
            type="button"
            disabled={busy !== null}
            onClick={() => void onSetTheme(nextTheme)}
            title={`外观：${themeLabel}，点击切换为${nextThemeLabel}`}
            aria-label={`外观：${themeLabel}，切换为${nextThemeLabel}`}
          >
            <ThemeIcon size={16} />
            {themeLabel}
          </button>
          {scanning ? (
            <button className="button ghost" type="button" onClick={onCancelScan}>
              <X size={16} /> 停止测速
            </button>
          ) : (
            <button
              className="button ghost"
              type="button"
              onClick={onScan}
              disabled={snapshot.nodes.length === 0 || busy !== null || starting || disconnecting}
              title="重新核验所有节点的真实出口"
            >
              <RefreshCw size={16} /> 重新测速
            </button>
          )}
        </div>
      </header>

      <div className="overview-toolbar">
        <div className="live-status">
          <span
            className={cx(
              "pulse-dot",
              scanning && "scanning",
              (starting || disconnecting) && "connecting",
              connected && !disconnecting && "online",
            )}
          />
          <strong>{statusTitle}</strong>
          <span>{statusDetail}</span>
        </div>

        <div className="overview-toolbar-actions">
          <div className="connection-mode-control">
            <span>接管</span>
            <div className="segmented compact-mode" aria-label="接管方式">
              <button
                type="button"
                className={cx(snapshot.connectionMode === "systemProxy" && "active")}
                disabled={
                  starting ||
                  disconnecting ||
                  busy !== null ||
                  scanning
                }
                onClick={() => onSetConnectionMode("systemProxy")}
                title="只设置当前系统代理，不创建虚拟网卡"
              >
                系统代理
              </button>
              <button
                type="button"
                className={cx(snapshot.connectionMode === "tun" && "active")}
                disabled={
                  starting ||
                  disconnecting ||
                  busy !== null ||
                  scanning
                }
                onClick={() => onSetConnectionMode("tun")}
                title="创建虚拟网卡，接管全部系统流量"
              >
                TUN
              </button>
            </div>
          </div>
          <div className="connection-mode-control">
            <span>未命中</span>
            <div className="segmented compact-mode" aria-label="未命中规则时的出口">
              <button
                type="button"
                className={cx(snapshot.fallback === "direct" && "active")}
                onClick={() => onSetFallback("direct")}
                disabled={
                  globalProxy ||
                  busy !== null ||
                  starting ||
                  disconnecting ||
                  scanning
                }
                title="未命中任何规则时使用本地网络直连"
              >
                直连
              </button>
              <button
                type="button"
                className={cx(snapshot.fallback === "proxy" && "active")}
                onClick={() => onSetFallback("proxy")}
                disabled={
                  globalProxy ||
                  busy !== null ||
                  starting ||
                  disconnecting ||
                  scanning
                }
                title="未命中任何规则时使用所选地区代理出口"
              >
                代理
              </button>
            </div>
          </div>
          <button
            className={cx("global-proxy-button", globalProxy && "active")}
            type="button"
            disabled={busy !== null || starting || disconnecting || scanning}
            onClick={() => onSetGlobalProxy(!globalProxy)}
            title={
              globalProxy
                ? "关闭全局代理，恢复规则分流"
                : "忽略全部分流规则，所有流量使用所选代理地区"
            }
          >
            <Globe2 size={14} />
            全局
          </button>
        </div>
      </div>

      <section className="exit-stage">
        <div className="exit-identity">
          <div className="exit-kicker">
            <span>{exitModeLabel}</span>
            <span className="kicker-rule" />
            <span>{exitState}</span>
          </div>
          <h1 className={cx(!currentCode && "empty")}>
            <span className="country-code">{currentCode || "—"}</span>
            <span className="country-name">
              {currentName}
              <small>{exitDescription}</small>
            </span>
          </h1>

          <div className="exit-rule-line" />

          <div className="exit-readouts">
            <div className="readout">
              <span>
                {connected
                  ? fallbackDirect
                    ? "规则代理 IP"
                    : "真实出口 IP"
                  : "直连出口 IP"}
              </span>
              <strong className="mono">
                {displayedExitIp || "—"}
                {displayedExitIp && (
                  <button type="button" onClick={copyIp} aria-label="复制出口 IP">
                    <Copy size={13} />
                  </button>
                )}
                {!connected && (
                  <button
                    type="button"
                    onClick={onRefreshDirectExit}
                    disabled={busy === "direct-exit"}
                    aria-label="刷新直连出口"
                  >
                    {busy === "direct-exit" ? <Spinner size={12} /> : <RefreshCw size={12} />}
                  </button>
                )}
              </strong>
              <small>
                {connected
                  ? fallbackDirect
                    ? routeNode?.checkedAt
                      ? `${formatRelative(routeNode.checkedAt)}核验`
                      : "节点最近核验"
                    : snapshot.connection.startedAt
                      ? `${formatRelative(snapshot.connection.startedAt)}核验`
                      : "正在核验"
                  : directExit?.checkedAt
                    ? `${formatRelative(directExit.checkedAt)}更新`
                    : "后台检测中"}
              </small>
            </div>
            {connected && (
              <div className="readout traffic-readout">
                <span>实时流量</span>
                <strong className="traffic-rates">
                  <em>↑ {formatRate(snapshot.connection.uploadBps)}</em>
                  <em>↓ {formatRate(snapshot.connection.downloadBps)}</em>
                </strong>
                <small>内核实时统计</small>
              </div>
            )}
            {connected && fallbackDirect && (
              <div className="readout">
                <span>未命中流量</span>
                <strong className="mono">{directExit?.ip || "—"}</strong>
                <small>
                  {directExit
                    ? `本地直连 · ${countryName(directExit.countryCode)}`
                    : "本地直连 · 后台检测中"}
                </small>
              </div>
            )}
            {!connected && (
              <div className="readout">
                <span>当前连接</span>
                <strong>本地直连</strong>
                <small>未经过代理内核</small>
              </div>
            )}
          </div>
        </div>

      </section>

      <section className="region-rail">
        <div className="rail-heading">
          <div>
            <span>代理地区</span>
            <strong>地区自动选快，也可在节点页锁定线路</strong>
          </div>
          <button className="rail-rules-link" type="button" onClick={() => onNavigate("rules")}>
            {globalProxy
              ? "全局代理 · 规则暂停"
              : fallbackDirect
                ? activeRules
                  ? `${activeRules} 条规则走代理`
                  : "当前全部直连"
              : activeRules
                ? `${activeRules} 条分流规则生效`
                : "所有流量走默认出口"}
            <ArrowRight size={13} />
          </button>
        </div>
        <div className="region-list">
          {[...snapshot.regions]
            .sort(
              (left, right) =>
                (left.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) -
                  (right.bestLatencyMs ?? Number.MAX_SAFE_INTEGER) ||
                countryName(left.code).localeCompare(countryName(right.code), "zh-CN"),
            )
            .map((item) => {
              const selecting = busy === `region:${item.code}`;
              const pinnedRegion = Boolean(item.pinnedNodeId);
              return (
                <button
                  type="button"
                  className={cx("region-ticket", item.selected && "active")}
                  key={item.code}
                  onClick={() => onSelectRegion(item.code)}
                  disabled={selecting}
                >
                  <span className="ticket-flag">{countryMark(item.code)}</span>
                  <span className="ticket-copy">
                    <strong>{countryName(item.code)}</strong>
                    <small>
                      {pinnedRegion
                        ? `固定 ${item.pinnedNodeName || "当前线路"}`
                        : `${item.nodeCount} 节点 · ${latencyLabel(item.bestLatencyMs)}`}
                    </small>
                  </span>
                  <span className="ticket-state">
                    {selecting ? (
                      <Spinner size={14} />
                    ) : item.selected && pinnedRegion ? (
                      <>
                        <Pin size={12} /> 固定
                      </>
                    ) : item.selected ? (
                      <Check size={14} />
                    ) : (
                      "自动"
                    )}
                  </span>
                </button>
              );
            })}
          {snapshot.regions.length === 0 && (
            <button className="region-ticket add-region" type="button" onClick={() => onNavigate("nodes")}>
              <span className="ticket-flag">--</span>
              <span className="ticket-copy">
                <strong>还没有已识别地区</strong>
                <small>检测节点真实出口后自动归类</small>
              </span>
              <ArrowRight size={15} />
            </button>
          )}
        </div>
      </section>

    </div>
  );
}

function FirstFlight({ onNavigate }: { onNavigate: (page: Page) => void }) {
  return (
    <div className="page first-flight">
      <div className="first-number" aria-hidden="true">00</div>
      <div className="first-copy">
        <span className="tiny-index">第一次启动</span>
        <h1>先接入一条线路，<br />再让它自己挑最快。</h1>
        <p>
          导入订阅或添加节点后，PinRoute 会验证每个节点的真实出口。
          你只需要选择国家，最快节点与故障转移交给内核处理。
        </p>
        <div className="first-actions">
          <button className="button primary" type="button" onClick={() => onNavigate("subscriptions")}>
            导入订阅 <ArrowRight size={16} />
          </button>
          <button className="button ghost" type="button" onClick={() => onNavigate("subscriptions")}>
            手动添加节点
          </button>
        </div>
      </div>
      <div className="first-steps">
        <div><span>01</span><strong>接入</strong><small>Clash YAML、分享链接或手动参数</small></div>
        <div><span>02</span><strong>核验</strong><small>逐个节点确认真实 IP 与归属地</small></div>
        <div><span>03</span><strong>出发</strong><small>选地区，自动使用最快线路</small></div>
      </div>
    </div>
  );
}
