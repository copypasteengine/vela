import { useEffect, useState } from "react";
import { ChevronRight, Star } from "lucide-react";
import { api } from "../api";
import type { CloudHistoryView, SyncProvider, SyncStatus } from "../types";
import { cx, dateTimeSeconds, formatRelative } from "../utils";
import { Select, SpatialDrillDown, Spinner } from "./ui";

export default function CloudHistory({
  provider,
  onClose,
  onStatus,
  onPreview,
  onUpgrade,
}: {
  provider: SyncProvider;
  onClose: () => void;
  onStatus: (status: SyncStatus) => void;
  onPreview: (status: SyncStatus) => void;
  onUpgrade: () => void;
}) {
  const [view, setView] = useState<CloudHistoryView | null>(null);
  const [keep, setKeep] = useState("50");
  const [customKeep, setCustomKeep] = useState(false);
  const [count, setCount] = useState(20);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const acceptView = (next: CloudHistoryView) => {
    if (next.provider !== provider) {
      throw new Error("云端历史服务不匹配，请重新打开");
    }
    setView(next);
    setKeep(String(next.history?.keep ?? 50));
    setCustomKeep(![20, 50, 100, 200].includes(next.history?.keep ?? 50));
  };

  useEffect(() => {
    let active = true;
    setBusy(true);
    setView(null);
    setError(null);
    setCount(20);
    void api
      .cloudHistory(provider)
      .then((next) => {
        if (active) acceptView(next);
      })
      .catch((e) => {
        if (active) setError(String(e));
      })
      .finally(() => {
        if (active) setBusy(false);
      });
    return () => {
      active = false;
    };
  }, [provider]);

  const run = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const history = view?.history;
  const items = view?.items ?? [];

  return (
    <SpatialDrillDown
      className="cloud-history"
      title="云端历史"
      backLabel="返回数据与同步"
      description={`${provider === "webdav" ? "WebDAV" : "iCloud Drive"} · 需要时可以预览旧配置，再决定是否恢复。恢复会生成新版本。`}
      canClose={!busy}
      onClose={() => {
        if (!busy) onClose();
      }}
    >
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      {view &&
        (history ? (
          <>
            <div className="cloud-history-stats">
              <div>
                <span>可用版本</span>
                <strong>{history.available}</strong>
              </div>
              <div>
                <span>重要版本</span>
                <strong>{history.protected}</strong>
              </div>
              <div>
                <span>自动保留</span>
                <strong>{history.keep} 次</strong>
              </div>
            </div>
            <details className="cloud-history-retention">
              <summary>
                <span>保留设置</span>
                <em>最近 {history.keep} 次</em>
                <ChevronRight size={14} aria-hidden="true" />
              </summary>
              <div className="cloud-history-retention-body">
                <p className="settings-explanation">
                  保留数量在所有设备间共用。有冲突时暂停整理；超出的旧文件至少等待 7 天后清理。
                </p>
                <div className="field">
                  <span>想保留多少次修改记录</span>
                  <Select
                    ariaLabel="云端历史保留方式"
                    value={customKeep ? "custom" : keep}
                    disabled={busy}
                    options={[
                      { value: "20", label: "最近 20 次 · 少占空间" },
                      { value: "50", label: "最近 50 次 · 推荐" },
                      { value: "100", label: "最近 100 次" },
                      { value: "200", label: "最近 200 次" },
                      { value: "custom", label: "自己填写次数…" },
                    ]}
                    onChange={(value) => {
                      setCustomKeep(value === "custom");
                      if (value !== "custom") setKeep(value);
                    }}
                  />
                  <small>
                    每次配置有修改并成功同步，才会增加一份记录；反复点击同步不会重复保存。需要长期留存的配置可标为“重要”。
                  </small>
                </div>
                {customKeep && (
                  <label className="field">
                    <span>保留次数</span>
                    <input
                      type="number"
                      aria-label="云端历史保留份数"
                      value={keep}
                      min={1}
                      max={10000}
                      disabled={busy}
                      onChange={(e) => setKeep(e.target.value)}
                    />
                    <small>
                      填写 1 至 10000；这是配置版本的份数，不是保留天数。
                    </small>
                  </label>
                )}
                <div className="settings-actions">
                  <button
                    className="button primary"
                    disabled={
                      busy ||
                      !/^\d+$/.test(keep) ||
                      Number(keep) < 1 ||
                      Number(keep) > 10000 ||
                      Number(keep) === history.keep
                    }
                    onClick={() =>
                      void run(async () => {
                        onStatus(await api.setHistoryRetention(provider, Number(keep)));
                        acceptView(await api.cloudHistory(provider));
                      })
                    }
                  >
                    保存
                  </button>
                </div>
                {history.pendingCleanup > 0 && (
                  <p className="settings-explanation">
                    有 {history.pendingCleanup} 份旧文件等待清理，不影响当前配置。
                  </p>
                )}
              </div>
            </details>
          </>
        ) : (
          <div className="cloud-history-legacy">
            <p className="settings-explanation">
              这是旧版配置库。开启自动管理后，会把当前配置放入新目录，默认保留最近 50 份；旧目录和全部历史完整保留。其他设备需更新同步目录。
            </p>
            <button
              className="button subtle"
              disabled={busy}
              onClick={onUpgrade}
            >
              开启历史自动管理
            </button>
          </div>
        ))}
      {busy && (
        <p className="cloud-history-status" role="status">
          <Spinner />
          正在处理…
        </p>
      )}
      {!busy && view && !items.length && (
        <p className="settings-explanation">
          暂无云端历史。首次同步后会自动保存。
        </p>
      )}
      {items.length > 0 && (
        <div className="cloud-history-list">
          {items.slice(0, count).map((item) => (
            <div
              className={cx("cloud-version", item.protected && "protected")}
              key={item.version.id}
            >
              <div className="cloud-version-copy">
                <strong title={new Date(item.version.createdAt).toLocaleString()}>
                  {dateTimeSeconds(item.version.createdAt)}
                </strong>
                <small>
                  <span>{formatRelative(item.version.createdAt)}</span>
                  <span className="cloud-version-hash" title={item.version.id}>
                    {item.version.id.slice(0, 8)}
                  </span>
                </small>
              </div>
              {item.protected && (
                <span className="cloud-version-protected">
                  <Star size={11} fill="currentColor" aria-hidden="true" />
                  重要
                </span>
              )}
              <div className="cloud-version-actions">
                {history && (
                  <button
                    className="button subtle tiny"
                    disabled={busy}
                    onClick={() =>
                      void run(async () => {
                        if (item.protected) {
                          await api.unprotectCloudVersion(provider, item.version.id);
                        } else {
                          await api.protectCloudVersion(provider, item.version.id);
                        }
                        acceptView(await api.cloudHistory(provider));
                        onStatus(await api.syncStatus());
                      })
                    }
                  >
                    {item.protected ? "取消重要" : "设为重要"}
                  </button>
                )}
                <button
                  className="button subtle tiny"
                  disabled={busy}
                  onClick={() =>
                    void run(async () =>
                      onPreview(await api.previewCloudVersion(provider, item.version.id)),
                    )
                  }
                >
                  预览
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
      {items.length > count && (
        <button
          className="button subtle cloud-history-more"
          disabled={busy}
          onClick={() => setCount((n) => n + 20)}
        >
          查看更多
        </button>
      )}
    </SpatialDrillDown>
  );
}
