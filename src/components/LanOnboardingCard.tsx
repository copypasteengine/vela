import { useCallback, useEffect, useMemo, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Check, Copy, QrCode, RefreshCw, Smartphone } from "lucide-react";
import { api } from "../api";
import type { LanAddress } from "../types";
import { cx } from "../utils";
import QrCodeSvg from "./QrCodeSvg";
import { GlidingGroup } from "./ui";

export default function LanOnboardingCard({
  port,
  fallbackEndpoint,
  listenInterfaces = [],
  onSelectEndpoint,
  onToast,
  refreshKey,
}: {
  port: number;
  fallbackEndpoint?: string | null;
  listenInterfaces?: string[];
  onSelectEndpoint?: (endpoint: string | null) => void;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
  refreshKey?: string;
}) {
  const [addresses, setAddresses] = useState<LanAddress[]>([]);
  const [selectedIp, setSelectedIp] = useState<string>("");
  const [showVirtual, setShowVirtual] = useState(false);
  const [scheme, setScheme] = useState<"http" | "socks5">("http");
  const [showQr, setShowQr] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);

  const listeningOnly = listenInterfaces.length > 0;

  const refreshAddresses = useCallback(
    async (manual = false) => {
      if (manual) setRefreshing(true);
      try {
        const list = await api.lanAddresses();
        setAddresses(list);
        const candidates = list.filter((a) => !listeningOnly || a.listening !== false);
        setSelectedIp((prev) => {
          if (prev && candidates.some((a) => a.ip === prev)) return prev;
          return (
            candidates.find((a) => a.preferred)?.ip ??
            candidates.find((a) => !a.isVirtual)?.ip ??
            candidates[0]?.ip ??
            ""
          );
        });
        if (manual) {
          onToast(
            candidates.length > 0
              ? `已刷新 ${candidates.length} 个可用监听地址`
              : "未检测到在线的局域网监听网卡",
            candidates.length > 0 ? "success" : "neutral",
          );
        }
      } catch {
        if (manual) onToast("刷新局域网网卡失败", "error");
      } finally {
        if (manual) setRefreshing(false);
      }
    },
    [listeningOnly, onToast],
  );

  useEffect(() => {
    void refreshAddresses(false);
  }, [refreshAddresses, refreshKey]);

  useEffect(() => {
    if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) {
      return;
    }
    let active = true;
    const stop = listen("vela://network-changed", () => {
      if (active) void refreshAddresses(false);
    });
    return () => {
      active = false;
      void stop.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, [refreshAddresses]);

  const listeningAddresses = useMemo(
    () => addresses.filter((a) => !listeningOnly || a.listening !== false),
    [addresses, listeningOnly],
  );

  const hasVirtualListening = useMemo(
    () => listeningAddresses.some((a) => a.isVirtual),
    [listeningAddresses],
  );

  const visibleAddresses = useMemo(
    () =>
      listeningAddresses.filter(
        (a) => showVirtual || !a.isVirtual || a.ip === selectedIp || listeningOnly,
      ),
    [listeningAddresses, showVirtual, selectedIp, listeningOnly],
  );

  const activeIp = useMemo(() => {
    if (selectedIp && listeningAddresses.some((a) => a.ip === selectedIp)) {
      return selectedIp;
    }
    if (listeningOnly) {
      return listeningAddresses[0]?.ip ?? "";
    }
    if (selectedIp) return selectedIp;
    if (fallbackEndpoint) {
      const idx = fallbackEndpoint.lastIndexOf(":");
      if (idx > 0) return fallbackEndpoint.slice(0, idx);
    }
    return "";
  }, [fallbackEndpoint, listeningAddresses, listeningOnly, selectedIp]);

  const endpoint = activeIp ? `${activeIp}:${port}` : null;
  const qrPayload = activeIp ? `${scheme}://${activeIp}:${port}` : "";

  useEffect(() => {
    onSelectEndpoint?.(endpoint);
  }, [endpoint, onSelectEndpoint]);

  const copyValue = async (key: string, value: string, label: string) => {
    try {
      await navigator.clipboard.writeText(value);
      setCopied(key);
      onToast(`${label}已复制`, "success");
      window.setTimeout(() => setCopied((cur) => (cur === key ? null : cur)), 1500);
    } catch {
      onToast("复制失败", "error");
    }
  };

  if (!activeIp && !listeningOnly && !fallbackEndpoint) {
    return null;
  }

  return (
    <div className="lan-onboarding-card">
      <div className="lan-onboarding-head">
        <div className="lan-onboarding-title">
          <Smartphone size={14} aria-hidden="true" />
          <strong>手机与同网设备接入指引</strong>
        </div>
        <div className="lan-onboarding-tools">
          {hasVirtualListening && !listeningOnly && (
            <button
              type="button"
              className="text-button small"
              onClick={() => setShowVirtual((v) => !v)}
            >
              {showVirtual ? "隐藏虚拟网卡" : "显示虚拟网卡"}
            </button>
          )}
          <button
            type="button"
            className="text-button small"
            disabled={refreshing}
            onClick={() => void refreshAddresses(true)}
            title="刷新本机局域网网卡地址"
          >
            <RefreshCw size={12} className={cx(refreshing && "spin")} aria-hidden="true" />
            {refreshing ? "刷新中…" : "刷新网卡"}
          </button>
          {activeIp && (
            <button
              type="button"
              className={cx("button subtle tiny", showQr && "active")}
              aria-expanded={showQr}
              onClick={() => setShowQr((v) => !v)}
            >
              <QrCode size={12.5} aria-hidden="true" />
              {showQr ? "收起二维码" : "扫码配置"}
            </button>
          )}
        </div>
      </div>

      {!activeIp ? (
        <p className="lan-guide-note" role="status">
          已选监听网卡当前均未在线，接入网络后将自动恢复监听；本机 <code>127.0.0.1:{port}</code> 代理仍可用。
        </p>
      ) : (
        <>
          {visibleAddresses.length > 1 && (
            <div className="lan-nic-selector" role="group" aria-label="选择局域网网卡地址">
              {visibleAddresses.map((addr) => (
                <button
                  key={`${addr.interface}-${addr.ip}`}
                  type="button"
                  className={cx("lan-nic-chip", activeIp === addr.ip && "active")}
                  aria-pressed={activeIp === addr.ip}
                  onClick={() => setSelectedIp(addr.ip)}
                  title={addr.displayName ? `${addr.interface} · ${addr.displayName}` : addr.interface}
                >
                  <span>{addr.displayName ? `${addr.interface} · ${addr.displayName}` : addr.interface}</span>
                  <code>{addr.ip}</code>
                  {addr.isVirtual && <em className="virtual-tag">虚拟</em>}
                  {addr.preferred && <em>推荐</em>}
                </button>
              ))}
            </div>
          )}

          <div className="lan-params-grid">
            <div className="lan-param-box">
              <span>服务器 / 主机</span>
              <div className="lan-param-value">
                <code>{activeIp}</code>
                <button
                  type="button"
                  className="icon-button tiny"
                  aria-label="复制局域网主机 IP"
                  onClick={() => void copyValue("ip", activeIp, "服务器 IP")}
                >
                  {copied === "ip" ? <Check size={11.5} /> : <Copy size={11.5} />}
                </button>
              </div>
            </div>
            <div className="lan-param-box">
              <span>HTTP / SOCKS5 混合端口</span>
              <div className="lan-param-value">
                <code>{port}</code>
                <button
                  type="button"
                  className="icon-button tiny"
                  aria-label="复制代理端口"
                  onClick={() => void copyValue("port", String(port), "代理端口")}
                >
                  {copied === "port" ? <Check size={11.5} /> : <Copy size={11.5} />}
                </button>
              </div>
            </div>
          </div>

          <p className="lan-guide-note">
            在手机或同网设备的 Wi-Fi 代理设置中填入上方主机与端口即可共享本机代理。
          </p>

          {showQr && qrPayload && (
            <div className="lan-qr-panel">
              <QrCodeSvg value={qrPayload} size={148} label="局域网代理配置二维码" />
              <div className="lan-qr-meta">
                <GlidingGroup
                  activeKey={scheme}
                  className="segmented compact-mode"
                  role="group"
                  ariaLabel="局域网代理协议"
                >
                  <button
                    type="button"
                    className={cx(scheme === "http" && "active")}
                    onClick={() => setScheme("http")}
                  >
                    HTTP 代理
                  </button>
                  <button
                    type="button"
                    className={cx(scheme === "socks5" && "active")}
                    onClick={() => setScheme("socks5")}
                  >
                    SOCKS5
                  </button>
                </GlidingGroup>
                <code className="lan-qr-uri">{qrPayload}</code>
                <button
                  type="button"
                  className="button subtle tiny"
                  onClick={() => void copyValue("uri", qrPayload, "代理 URI")}
                >
                  {copied === "uri" ? <Check size={12} /> : <Copy size={12} />}
                  {copied === "uri" ? "已复制" : "复制代理 URI"}
                </button>
              </div>
            </div>
          )}
        </>
      )}
    </div>
  );
}
