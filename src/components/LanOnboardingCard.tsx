import { useEffect, useMemo, useState } from "react";
import { Check, Copy, QrCode, RefreshCw, Smartphone } from "lucide-react";
import { api } from "../api";
import type { LanAddress } from "../types";
import { cx } from "../utils";
import QrCodeSvg from "./QrCodeSvg";
import { GlidingGroup } from "./ui";

export default function LanOnboardingCard({
  port,
  fallbackEndpoint,
  onToast,
}: {
  port: number;
  fallbackEndpoint?: string | null;
  onToast: (message: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [addresses, setAddresses] = useState<LanAddress[]>([]);
  const [selectedIp, setSelectedIp] = useState<string>("");
  const [scheme, setScheme] = useState<"http" | "socks5">("http");
  const [showQr, setShowQr] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);

  const refreshAddresses = async (manual = false) => {
    if (manual) setRefreshing(true);
    try {
      const list = await api.lanAddresses();
      setAddresses(list);
      setSelectedIp((prev) => {
        if (prev && list.some((a) => a.ip === prev)) return prev;
        return list.find((a) => a.preferred)?.ip ?? list[0]?.ip ?? "";
      });
      if (manual) {
        onToast(
          list.length > 0 ? `已刷新 ${list.length} 个可用局域网地址` : "未检测到可用局域网网卡",
          list.length > 0 ? "success" : "neutral",
        );
      }
    } catch {
      if (manual) onToast("刷新局域网网卡失败", "error");
    } finally {
      if (manual) setRefreshing(false);
    }
  };

  useEffect(() => {
    void refreshAddresses();
  }, []);

  const activeIp = useMemo(() => {
    if (selectedIp) return selectedIp;
    if (fallbackEndpoint) {
      const idx = fallbackEndpoint.lastIndexOf(":");
      if (idx > 0) return fallbackEndpoint.slice(0, idx);
    }
    return "";
  }, [fallbackEndpoint, selectedIp]);

  const endpoint = activeIp ? `${activeIp}:${port}` : fallbackEndpoint || "";
  const qrPayload = activeIp ? `${scheme}://${activeIp}:${port}` : "";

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

  if (!activeIp && !endpoint) {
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
          <button
            type="button"
            className={cx("button subtle tiny", showQr && "active")}
            aria-expanded={showQr}
            onClick={() => setShowQr((v) => !v)}
          >
            <QrCode size={12.5} aria-hidden="true" />
            {showQr ? "收起二维码" : "扫码配置"}
          </button>
        </div>
      </div>

      {addresses.length > 1 && (
        <div className="lan-nic-selector" role="group" aria-label="选择局域网网卡地址">
          {addresses.map((addr) => (
            <button
              key={`${addr.interface}-${addr.ip}`}
              type="button"
              className={cx("lan-nic-chip", activeIp === addr.ip && "active")}
              aria-pressed={activeIp === addr.ip}
              onClick={() => setSelectedIp(addr.ip)}
            >
              <span>{addr.interface}</span>
              <code>{addr.ip}</code>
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
        在 iOS / Android 的 Wi-Fi 详情 → 配置代理（手动）中填入上方主机与端口，认证保持关闭即可共享本机代理。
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
    </div>
  );
}
