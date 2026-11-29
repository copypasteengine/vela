import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Download, FolderOpen, FolderInput, Globe, X } from "lucide-react";
import { api } from "../api";
import type { ActionResult, GeoPreferences, GeoStatus } from "../types";
import { formatBytes, formatRelative } from "../utils";
import { SavedIndicator, useTransientSaved } from "./SettingsFields";
import { Select, Spinner, Switch } from "./ui";

export default function GeoSettings({
  busy,
  onAction,
  onToast,
}: {
  busy: boolean;
  onAction: (label: string, action: () => Promise<ActionResult>) => Promise<boolean>;
  onToast: (text: string, tone?: "success" | "error" | "neutral") => void;
}) {
  const [status, setStatus] = useState<GeoStatus | null>(null);
  const [urlDraft, setUrlDraft] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [localBusy, setLocalBusy] = useState(false);
  const [savedPulse, markSaved] = useTransientSaved();
  const savedUrlRef = useRef("");
  const statusRevisionRef = useRef(-1);
  const urlDraftRef = useRef(urlDraft);
  urlDraftRef.current = urlDraft;
  const skipUrlBlurRef = useRef(false);

  const updateStatus = useCallback((next: GeoStatus) => {
    if (next.revision < statusRevisionRef.current) return;
    statusRevisionRef.current = next.revision;
    setStatus(next);
    const prevSaved = savedUrlRef.current;
    savedUrlRef.current = next.preferences.url;
    const draft = urlDraftRef.current;
    if (
      draft === prevSaved ||
      draft.trim() === next.preferences.url ||
      draft.trim() === ""
    ) {
      setUrlDraft(next.preferences.url);
    }
  }, []);

  useEffect(() => {
    let active = true;
    const unlisten = listen<GeoStatus>("vela://geo", (event) => {
      if (active) updateStatus(event.payload);
    });
    void unlisten
      .then(() => api.geoStatus())
      .then((s) => {
        if (active) updateStatus(s);
      })
      .catch((e) => {
        if (active) setError(String(e));
      });
    return () => {
      active = false;
      void unlisten.then((stop) => stop()).catch(() => {});
    };
  }, [updateStatus]);

  const savePreferences = useCallback(
    async (preferences: GeoPreferences) => {
      const saved = await onAction("geo-settings", () =>
        api.setGeoPreferences(preferences),
      );
      if (saved) {
        setError(null);
        markSaved();
      }
      return saved;
    },
    [markSaved, onAction],
  );

  const operate = async (action: () => Promise<GeoStatus>) => {
    setLocalBusy(true);
    setError(null);
    try {
      updateStatus(await action());
    } catch (e) {
      setError(String(e));
      onToast(String(e), "error");
    } finally {
      setLocalBusy(false);
    }
  };

  const prefs = status?.preferences;
  const blocked = busy || localBusy || Boolean(status?.busy);

  const commitUrl = (rawUrl: string) => {
    if (!prefs || blocked) return;
    const trimmed = rawUrl.trim();
    if (trimmed === savedUrlRef.current) return;
    void savePreferences({ ...prefs, url: trimmed });
  };

  return (
    <section className="setting-section geo-settings">
      <div className="settings-card-head">
        <span className="settings-card-icon" aria-hidden="true">
          <Globe size={15} />
        </span>
        <div>
          <h2>IP 归属地资料</h2>
          <p>供“IP 归属国”规则使用，节点出口核验不依赖此库。</p>
        </div>
        <SavedIndicator saved={savedPulse} />
      </div>
      <p className="settings-explanation">
        缺少数据库时仅暂停“IP 归属国”规则，不影响订阅与节点；下载失败自动保留旧库。
      </p>
      {!prefs ? (
        <p role="status">{error || "正在读取数据库状态…"}</p>
      ) : (
        <>
          <div className="settings-item-row">
            <div>
              <span>使用方式</span>
              <small>有“IP 归属国”规则时自动加载。</small>
            </div>
            <div className="settings-row-select">
              <Select
                ariaLabel="GeoIP 使用方式"
                value={prefs.enabled ? "onDemand" : "off"}
                onChange={(v) =>
                  void savePreferences({
                    ...prefs,
                    url: prefs.url,
                    enabled: v === "onDemand",
                  })
                }
                options={[
                  { value: "onDemand", label: "按需使用 · 推荐" },
                  { value: "off", label: "关闭 · 暂停相关规则" },
                ]}
                disabled={blocked}
              />
            </div>
          </div>

          <div className="settings-item-row">
            <div>
              <span>下载通道</span>
              <small>直连超时时可切为当前 Vela 连接。</small>
            </div>
            <div className="settings-row-select">
              <Select
                ariaLabel="GeoIP 下载通道"
                value={prefs.viaProxy ? "proxy" : "direct"}
                onChange={(v) =>
                  void savePreferences({
                    ...prefs,
                    url: prefs.url,
                    viaProxy: v === "proxy",
                  })
                }
                options={[
                  { value: "direct", label: "直连" },
                  { value: "proxy", label: "当前 Vela 连接" },
                ]}
                disabled={blocked}
              />
            </div>
          </div>

          <div className="settings-item-row">
            <div>
              <span>自动更新</span>
              <small>每 7 天检查一次，失败保留旧库。</small>
            </div>
            <Switch
              checked={prefs.autoUpdate}
              onChange={(v) =>
                void savePreferences({
                  ...prefs,
                  url: prefs.url,
                  autoUpdate: v,
                })
              }
              disabled={blocked}
              label="自动更新 GeoIP"
            />
          </div>

          <label className="field geo-url-field">
            <span>自定义下载来源（可选）</span>
            <input
              value={urlDraft}
              onChange={(e) => setUrlDraft(e.target.value)}
              onBlur={(e) => {
                if (skipUrlBlurRef.current) {
                  skipUrlBlurRef.current = false;
                  return;
                }
                commitUrl(e.currentTarget.value);
              }}
              onKeyDown={(e) => {
                if (e.nativeEvent.isComposing) return;
                if (e.key === "Enter") {
                  e.preventDefault();
                  skipUrlBlurRef.current = true;
                  commitUrl(e.currentTarget.value);
                  e.currentTarget.blur();
                } else if (e.key === "Escape") {
                  e.preventDefault();
                  skipUrlBlurRef.current = true;
                  setUrlDraft(savedUrlRef.current);
                  e.currentTarget.blur();
                }
              }}
              placeholder="留空使用默认来源（支持 MMDB 与兼容 MetaDB）"
              disabled={blocked}
              spellCheck={false}
            />
            <small>留空使用默认来源。</small>
          </label>

          <div className="settings-rows">
            <div>
              <span>来源</span>
              <strong title={status?.source || undefined}>
                {status?.source || (status?.available ? "应用管理的本地文件" : "—")}
              </strong>
            </div>
            <div>
              <span>数据库</span>
              <strong>{status?.available ? status.databaseType : "尚未准备"}</strong>
            </div>
            <div>
              <span>文件大小</span>
              <strong>{status?.available ? formatBytes(status.size) : "—"}</strong>
            </div>
            <div>
              <span>构建时间</span>
              <strong>
                {status?.builtAt ? new Date(status.builtAt).toLocaleDateString() : "—"}
              </strong>
            </div>
            <div>
              <span>本地更新</span>
              <strong>{status?.updatedAt ? formatRelative(status.updatedAt) : "—"}</strong>
            </div>
          </div>

          {status?.busy && (
            <div className="resource-progress" role="status">
              <Spinner />
              <span>
                正在下载 {formatBytes(status.received)}
                {status.total ? ` / ${formatBytes(status.total)}` : ""}
              </span>
              <button className="text-button" onClick={() => void api.cancelGeo()}>
                <X size={13} />
                取消
              </button>
            </div>
          )}
          {status?.pendingApply && (
            <p className="settings-explanation" role="status">
              数据库已保存，等待当前核验完成或路由恢复后自动应用。
            </p>
          )}
          {(error || status?.error) && (
            <div className="form-error" role="alert">
              {error || status?.error}
            </div>
          )}
          <div className="settings-actions">
            <button
              className="button subtle tiny"
              disabled={blocked}
              onClick={() =>
                void operate(async () => {
                  const trimmed = urlDraft.trim();
                  if (trimmed !== prefs.url) {
                    const saved = await savePreferences({ ...prefs, url: trimmed });
                    if (!saved) return await api.geoStatus();
                  }
                  return api.downloadGeo();
                })
              }
            >
              <Download size={14} />
              {status?.available ? "下载更新" : "立即下载"}
            </button>
            <button
              className="button subtle tiny"
              disabled={blocked}
              onClick={() => void operate(api.importGeo)}
            >
              <FolderInput size={14} />
              导入本地数据库
            </button>
            <button
              className="button subtle tiny"
              onClick={() =>
                void api.openGeoDir().catch((e) => onToast(String(e), "error"))
              }
            >
              <FolderOpen size={14} />
              打开目录
            </button>
          </div>
        </>
      )}
    </section>
  );
}
