import React, { useCallback, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import {
  Box,
  Plus,
  Network,
  Settings,
  Play,
  Square,
  Globe,
  Terminal as TerminalIcon,
  ArrowDownToLine,
  ShieldCheck,
  Folder,
  Trash2,
  ChevronRight,
  Activity,
  X,
  Monitor,
} from "lucide-react";
import { empty, Profile, Snapshot, Observation } from "./types";
const TerminalPanel = React.lazy(() =>
  import("./Terminal").then((m) => ({ default: m.TerminalPanel })),
);
import "./style.css";
const rpc = <T,>(action: string, args: unknown = {}) =>
  invoke<T>("execute", { action, args });
const initialProfile = (): Profile => ({
  id: "",
  name: "",
  mode: "native",
  routeId: "",
  timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "Etc/UTC",
  language: navigator.language || "zh-CN",
  browserPath: "",
  workdir: "",
});
function Modal({
  title,
  children,
  onClose,
}: {
  title: string;
  children: React.ReactNode;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    ref.current?.showModal();
  }, []);
  return (
    <dialog ref={ref} onCancel={onClose} aria-labelledby="modal-title">
      <header>
        <h2 id="modal-title">{title}</h2>
        <button className="icon" onClick={onClose} aria-label="关闭">
          <X size={20} />
        </button>
      </header>
      {children}
    </dialog>
  );
}
function App() {
  const [data, setData] = useState<Snapshot>(empty),
    [selected, setSelected] = useState(""),
    [page, setPage] = useState<"environments" | "routes" | "settings">(
      "environments",
    );
  const [error, setError] = useState(""),
    [notice, setNotice] = useState(""),
    [busy, setBusy] = useState(""),
    [modal, setModal] = useState<
      "profile" | "route" | "import" | "delete" | null
    >(null);
  const [draft, setDraft] = useState<Profile>(initialProfile),
    [route, setRoute] = useState({
      name: "",
      endpoint: "",
      username: "",
      password: "",
    }),
    [password, setPassword] = useState("");
  const [preview, setPreview] = useState<{
      token: string;
      choices: { id: string; name: string }[];
    } | null>(null),
    [choice, setChoice] = useState(""),
    [tab, setTab] = useState<"overview" | "terminal">("overview");
  const busyRef = useRef(false);
  const refresh = useCallback(async () => {
    const value = await rpc<Snapshot>("snapshot");
    setData(value);
  }, []);
  useEffect(() => {
    void refresh().catch(() =>
      setError("请在 Vela Environments 桌面应用中使用环境管理功能。"),
    );
    let pending = false;
    const timer = setInterval(() => {
      if (!pending && !busyRef.current && !document.hidden) {
        pending = true;
        void refresh()
          .catch((e) => setError(String(e)))
          .finally(() => {
            pending = false;
          });
      }
    }, 2000);
    return () => clearInterval(timer);
  }, [refresh]);
  const run = async (action: string, args: unknown = {}, success?: string) => {
    setError("");
    setNotice("");
    setBusy(action);
    busyRef.current = true;
    try {
      const result = await rpc<unknown>(action, args);
      await refresh();
      if (success) setNotice(success);
      return result;
    } catch (e) {
      setError(String(e));
      throw e;
    } finally {
      setBusy("");
      busyRef.current = false;
    }
  };
  const act = (action: string, args: unknown = {}, success?: string) => {
    void run(action, args, success).catch(() => {});
  };
  const profile =
    data.environments.find((p) => p.id === selected) || data.environments[0];
  const session = data.sessions.find((s) => s.id === profile?.id),
    active = session?.status === "running";
  const boundRoute = data.routes.find((r) => r.id === profile?.routeId);
  const close = () => {
    setModal(null);
    setPassword("");
    setPreview(null);
    setRoute((r) => ({ ...r, password: "" }));
    void rpc("import_cancel").catch(() => {});
  };
  const newProfile = () => {
    setDraft({ ...initialProfile(), routeId: data.routes[0]?.id || "" });
    setModal("profile");
  };
  const edit = () => {
    if (profile) {
      setDraft({ ...profile });
      setModal("profile");
    }
  };
  return (
    <div className="app">
      <aside>
        <div className="brand">
          <span className="brand-symbol">
            <Box size={24} />
          </span>
          <div>
            <strong>Vela</strong>
            <span>Environments</span>
          </div>
        </div>
        <nav aria-label="主要导航">
          <button
            aria-current={page === "environments" ? "page" : undefined}
            onClick={() => setPage("environments")}
          >
            <Box size={18} />
            环境工作区<span>{data.environments.length}</span>
          </button>
          <button
            aria-current={page === "routes" ? "page" : undefined}
            onClick={() => setPage("routes")}
          >
            <Network size={18} />
            线路
          </button>
          <button
            aria-current={page === "settings" ? "page" : undefined}
            onClick={() => setPage("settings")}
          >
            <Settings size={18} />
            组件与能力
          </button>
        </nav>
        <div className="environment-list">
          <div className="list-heading">
            我的环境
            <button className="icon" aria-label="创建环境" onClick={newProfile}>
              <Plus size={17} />
            </button>
          </div>
          {data.environments.map((p) => (
            <button
              key={p.id}
              className={
                profile?.id === p.id && page === "environments"
                  ? "selected"
                  : ""
              }
              onClick={() => {
                setSelected(p.id);
                setPage("environments");
                setTab("overview");
              }}
            >
              <span
                className={
                  "dot " +
                  (data.sessions.find((s) => s.id === p.id)?.status ===
                  "running"
                    ? "running"
                    : "")
                }
              />
              <span>{p.name}</span>
            </button>
          ))}
          {!data.environments.length && (
            <p className="sidebar-hint">
              创建一个环境，集中管理浏览器、终端和线路。
            </p>
          )}
        </div>
        <footer>
          <ShieldCheck size={16} />
          <span>
            独立运行
            <br />
            <small>不改变 Vela 的代理设置</small>
          </span>
        </footer>
      </aside>
      <main>
        <header className="page-header">
          <div>
            <p className="breadcrumb">
              Vela Environments <ChevronRight size={14} />{" "}
              {page === "environments"
                ? "工作区"
                : page === "routes"
                  ? "网络线路"
                  : "设置"}
            </p>
            <h1>
              {page === "environments"
                ? "环境工作区"
                : page === "routes"
                  ? "网络线路"
                  : "组件与能力"}
            </h1>
          </div>
          <button
            className="primary"
            onClick={page === "routes" ? () => setModal("route") : newProfile}
          >
            <Plus size={17} />
            {page === "routes" ? "添加线路" : "创建环境"}
          </button>
        </header>
        {error && (
          <div role="alert" className="message error">
            {error}
            <button
              className="icon"
              onClick={() => setError("")}
              aria-label="关闭错误"
            >
              <X size={16} />
            </button>
          </div>
        )}
        {notice && (
          <div role="status" className="message">
            {notice}
          </div>
        )}
        {page === "environments" &&
          (!profile ? (
            <section className="empty">
              <div className="empty-symbol">
                <Monitor size={42} />
              </div>
              <h2>把日常工具放进一个工作环境</h2>
              <p>
                专用浏览器保留自己的登录状态，终端使用指定线路。
                <br />
                只在使用时运行，无需启动另一套操作系统。
              </p>
              <div className="actions">
                <button className="primary" onClick={() => setModal("route")}>
                  先添加一条线路
                </button>
                <button onClick={newProfile}>创建环境</button>
              </div>
              <div className="empty-foot">
                <Globe size={17} />
                独立浏览器 <TerminalIcon size={17} />
                受管终端 <Network size={17} />
                固定线路
              </div>
            </section>
          ) : (
            <>
              <section className="workspace-heading">
                <div>
                  <div className="status-line">
                    <span className={"status " + (active ? "online" : "")}>
                      {active
                        ? "运行中"
                        : session?.status === "blocked"
                          ? "已阻断"
                          : "已停止"}
                    </span>
                    <span>
                      {profile.mode === "native"
                        ? "本机轻量环境"
                        : "完整虚拟环境"}
                    </span>
                  </div>
                  <h2>{profile.name}</h2>
                  <p>
                    {active
                      ? session?.detail
                      : "环境已保存。启动后再按需打开浏览器和终端。"}
                  </p>
                </div>
                <div className="actions">
                  <button
                    disabled={!!busy}
                    className={active ? "" : "primary"}
                    onClick={() =>
                      act(active ? "stop" : "start", { id: profile.id })
                    }
                  >
                    {active ? <Square size={16} /> : <Play size={16} />}{" "}
                    {busy === "start"
                      ? "正在启动…"
                      : active
                        ? "停止环境"
                        : "启动环境"}
                  </button>
                  <button disabled={active || !!busy} onClick={edit}>
                    编辑
                  </button>
                </div>
              </section>
              <div className="tabs" role="tablist">
                <button
                  role="tab"
                  aria-selected={tab === "overview"}
                  onClick={() => setTab("overview")}
                >
                  环境概览
                </button>
                <button
                  role="tab"
                  aria-selected={tab === "terminal"}
                  onClick={() => setTab("terminal")}
                >
                  终端{" "}
                  {session?.terminalRunning && <span className="dot running" />}
                </button>
              </div>
              {tab === "overview" ? (
                <>
                  <section className="launchers">
                    <div>
                      <Globe size={26} />
                      <h3>专用浏览器</h3>
                      <p>独立保存登录、历史与网站数据。</p>
                      <button
                        disabled={!active || !!busy || session?.browserRunning}
                        onClick={() => act("browser", { id: profile.id })}
                      >
                        {busy === "browser"
                          ? "正在打开…"
                          : session?.browserRunning
                            ? "浏览器已打开"
                            : "打开浏览器"}
                        <ChevronRight size={16} />
                      </button>
                    </div>
                    <div>
                      <TerminalIcon size={26} />
                      <h3>工作终端</h3>
                      <p>沿用本机工具，为本次会话配置网络。</p>
                      <button
                        disabled={!active || !!busy}
                        onClick={() => {
                          if (session?.terminalRunning) setTab("terminal");
                          else
                            void run("terminal", { id: profile.id })
                              .then(() => setTab("terminal"))
                              .catch(() => {});
                        }}
                      >
                        打开终端
                        <ChevronRight size={16} />
                      </button>
                    </div>
                  </section>
                  <section className="panel">
                    <div className="section-title">
                      <h3>网络路径</h3>
                      <button
                        className="subtle"
                        disabled={!active || !!busy}
                        onClick={() => {
                          void run("probe", { id: profile.id })
                            .then((v) => setNotice((v as Observation).detail))
                            .catch(() => {});
                        }}
                      >
                        <Activity size={16} />
                        {busy === "probe" ? "正在核验…" : "核验出口"}
                      </button>
                    </div>
                    <div className="network-path">
                      <span>
                        <Monitor size={20} />
                        浏览器 / 终端
                      </span>
                      <i />
                      <span>
                        <ShieldCheck size={20} />
                        环境专用网关
                      </span>
                      <i />
                      <span>
                        <Network size={20} />
                        {boundRoute?.name || "线路不可用"}
                      </span>
                    </div>
                    <dl className="facts">
                      <div>
                        <dt>实际出口</dt>
                        <dd>
                          {session?.observation
                            ? `${session.observation.ip}  ${session.observation.country}`
                            : "尚未核验"}
                        </dd>
                      </div>
                      <div>
                        <dt>本地入口</dt>
                        <dd>{session?.endpoint || "启动后分配"}</dd>
                      </div>
                      <div>
                        <dt>切换策略</dt>
                        <dd>指定线路，不自动换节点</dd>
                      </div>
                    </dl>
                    {session?.observation && (
                      <p className="hint">
                        检测时间：
                        {new Date(
                          session.observation.checkedAt,
                        ).toLocaleString()}
                        。{session.observation.detail}
                      </p>
                    )}
                  </section>
                  <section className="panel">
                    <div className="section-title">
                      <h3>使用环境</h3>
                      <span className="tag">配置值，非完整系统隔离</span>
                    </div>
                    <dl className="facts">
                      <div>
                        <dt>时区</dt>
                        <dd>{profile.timezone}</dd>
                      </div>
                      <div>
                        <dt>语言</dt>
                        <dd>{profile.language}</dd>
                      </div>
                      <div>
                        <dt>工作目录</dt>
                        <dd>{profile.workdir || "此环境的专用文件夹"}</dd>
                      </div>
                    </dl>
                    <p className="hint">
                      本机终端沿用你的工具配置与凭据。忽略代理设置的程序不受网关约束；时区与语言是否生效取决于具体工具。
                    </p>
                  </section>
                  <button
                    className="danger subtle"
                    disabled={active || !!busy}
                    onClick={() => setModal("delete")}
                  >
                    <Trash2 size={15} />
                    移除环境
                  </button>
                </>
              ) : (
                <section className="terminal-wrap">
                  {session?.terminalRunning ? (
                    <React.Suspense
                      fallback={<p className="hint">正在加载终端…</p>}
                    >
                      <TerminalPanel
                        key={profile.id}
                        id={profile.id}
                        onError={setError}
                      />
                    </React.Suspense>
                  ) : (
                    <div className="empty compact">
                      <TerminalIcon size={32} />
                      <h3>终端尚未启动</h3>
                      <p>先启动环境，然后打开终端。</p>
                      <button
                        className="primary"
                        disabled={!active || !!busy}
                        onClick={() => act("terminal", { id: profile.id })}
                      >
                        打开终端
                      </button>
                    </div>
                  )}
                </section>
              )}
            </>
          ))}
        {page === "routes" && (
          <>
            <p className="intro">
              线路独立保存在此应用中。导入 Vela 备份后，不会随原配置自动变化。
            </p>
            <div className="actions">
              <button onClick={() => setModal("import")}>
                <ArrowDownToLine size={17} />从 Vela 加密备份导入
              </button>
            </div>
            <section className="route-table">
              {data.routes.length ? (
                data.routes.map((r) => (
                  <article key={r.id}>
                    <Network size={21} />
                    <div>
                      <h3>{r.name}</h3>
                      <p>{r.source}</p>
                    </div>
                    <span>{r.hops} 个节点</span>
                  </article>
                ))
              ) : (
                <div className="empty compact">
                  <Network size={32} />
                  <h3>还没有网络线路</h3>
                  <p>添加 HTTP / SOCKS5 代理，或从 Vela 加密备份选择线路。</p>
                </div>
              )}
            </section>
          </>
        )}
        {page === "settings" && (
          <>
            <section className="panel">
              <div className="section-title">
                <h3>Mihomo 网络组件</h3>
                <button
                  disabled={!!busy}
                  onClick={() => act("pick_core", {}, "组件路径已保存")}
                >
                  <Folder size={17} />
                  选择可执行文件
                </button>
              </div>
              <p className="path">
                {data.corePath ||
                  "尚未选择。使用可信来源的 Mihomo 内核，无需运行 Vela。"}
              </p>
              <p className="hint">
                每个运行环境独立启动网关；停止环境后释放对应进程。更换组件只影响下一次启动。
              </p>
            </section>
            <section className="panel">
              <h3>能力与验证状态</h3>
              {data.capabilities.map((c) => (
                <div className="capability" key={c.name}>
                  <div>
                    <strong>{c.name}</strong>
                    <p>{c.detail}</p>
                  </div>
                  <span className="tag">
                    {c.status === "available"
                      ? "可用"
                      : c.status === "limited"
                        ? "有边界"
                        : "尚未验收"}
                  </span>
                </div>
              ))}
            </section>
            <button
              disabled={!!busy}
              onClick={() => act("export_diagnostic", {}, "诊断报告已导出")}
            >
              <ArrowDownToLine size={17} />
              导出脱敏诊断
            </button>
            <p className="hint">
              报告仅含平台、能力和运行状态，不含节点、出口 IP、凭据或终端内容。
            </p>
          </>
        )}
      </main>
      {modal === "profile" && (
        <Modal title={draft.id ? "编辑环境" : "创建环境"} onClose={close}>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void run("save_profile", draft, "环境已保存")
                .then((result) => {
                  setModal(null);
                  setPage("environments");
                  setSelected(
                    draft.id ||
                      (result as Snapshot).environments.at(-1)?.id ||
                      "",
                  );
                })
                .catch(() => {});
            }}
          >
            <label>
              环境名称
              <input
                required
                maxLength={80}
                autoFocus
                value={draft.name}
                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                placeholder="例如：日常开发"
              />
            </label>
            <label>
              运行方式
              <select
                value={draft.mode}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    mode: e.target.value as Profile["mode"],
                  })
                }
              >
                <option value="native">本机轻量环境</option>
                <option value="virtualMachine" disabled>
                  完整虚拟环境（尚未验收）
                </option>
              </select>
            </label>
            <label>
              网络线路
              <select
                required
                value={draft.routeId}
                onChange={(e) =>
                  setDraft({ ...draft, routeId: e.target.value })
                }
              >
                <option value="">请选择线路</option>
                {data.routes.map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.name}
                  </option>
                ))}
              </select>
            </label>
            {!data.routes.length && (
              <p className="hint">请先关闭此窗口，在“线路”中添加一条代理。</p>
            )}
            <div className="form-pair">
              <label>
                时区
                <input
                  required
                  value={draft.timezone}
                  onChange={(e) =>
                    setDraft({ ...draft, timezone: e.target.value })
                  }
                  list="timezones"
                />
                <datalist id="timezones">
                  {[
                    "Asia/Shanghai",
                    "Asia/Tokyo",
                    "America/New_York",
                    "America/Los_Angeles",
                    "Europe/London",
                    "Etc/UTC",
                  ].map((z) => (
                    <option key={z}>{z}</option>
                  ))}
                </datalist>
              </label>
              <label>
                语言
                <input
                  required
                  value={draft.language}
                  onChange={(e) =>
                    setDraft({ ...draft, language: e.target.value })
                  }
                  placeholder="zh-CN"
                />
              </label>
            </div>
            <label>
              浏览器
              <button
                type="button"
                className="file-picker"
                onClick={() => {
                  void rpc<string | null>("pick_browser")
                    .then((p) => {
                      if (p) setDraft((d) => ({ ...d, browserPath: p }));
                    })
                    .catch((e) => setError(String(e)));
                }}
              >
                {draft.browserPath || "自动查找 Chrome / Edge"}
                <Folder size={16} />
              </button>
            </label>
            <label>
              工作目录
              <button
                type="button"
                className="file-picker"
                onClick={() => {
                  void rpc<string | null>("pick_workdir")
                    .then((p) => {
                      if (p) setDraft((d) => ({ ...d, workdir: p }));
                    })
                    .catch((e) => setError(String(e)));
                }}
              >
                {draft.workdir || "使用此环境的专用文件夹"}
                <Folder size={16} />
              </button>
            </label>
            <p className="hint">
              独立浏览器目录；终端沿用本机工具及登录配置。不会修改操作系统的时区或语言。
            </p>
            {error && (
              <p role="alert" className="form-error">
                {error}
              </p>
            )}
            <footer>
              <button type="button" onClick={close}>
                取消
              </button>
              <button
                className="primary"
                disabled={!!busy || !data.routes.length}
              >
                {busy ? "正在保存…" : "保存环境"}
              </button>
            </footer>
          </form>
        </Modal>
      )}
      {modal === "route" && (
        <Modal title="添加网络线路" onClose={close}>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void run("add_route", route, "线路已添加")
                .then(() => {
                  close();
                  setPage("routes");
                  setRoute({
                    name: "",
                    endpoint: "",
                    username: "",
                    password: "",
                  });
                })
                .catch(() => {});
            }}
          >
            <label>
              线路名称
              <input
                autoFocus
                required
                value={route.name}
                onChange={(e) => setRoute({ ...route, name: e.target.value })}
              />
            </label>
            <label>
              代理地址
              <input
                required
                placeholder="socks5://127.0.0.1:1080"
                value={route.endpoint}
                onChange={(e) =>
                  setRoute({ ...route, endpoint: e.target.value })
                }
              />
            </label>
            <div className="form-pair">
              <label>
                用户名（可选）
                <input
                  autoComplete="off"
                  value={route.username}
                  onChange={(e) =>
                    setRoute({ ...route, username: e.target.value })
                  }
                />
              </label>
              <label>
                密码（可选）
                <input
                  type="password"
                  autoComplete="new-password"
                  value={route.password}
                  onChange={(e) =>
                    setRoute({ ...route, password: e.target.value })
                  }
                />
              </label>
            </div>
            <p className="hint">
              支持 HTTP、HTTPS 和 SOCKS5。此应用不会提供代理服务器。
            </p>
            {error && (
              <p role="alert" className="form-error">
                {error}
              </p>
            )}
            <footer>
              <button type="button" onClick={close}>
                取消
              </button>
              <button className="primary" disabled={!!busy}>
                {busy ? "正在保存…" : "添加线路"}
              </button>
            </footer>
          </form>
        </Modal>
      )}
      {modal === "import" && (
        <Modal title="从 Vela 备份选择线路" onClose={close}>
          {preview ? (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void run(
                  "import_select",
                  { id: choice, token: preview.token },
                  "线路已独立导入",
                )
                  .then(close)
                  .catch(() => {});
              }}
            >
              <label>
                选择落地节点
                <select
                  required
                  value={choice}
                  onChange={(e) => setChoice(e.target.value)}
                >
                  {preview.choices.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                    </option>
                  ))}
                </select>
              </label>
              <p className="hint">
                同时导入完整前置链路及必要附件。不会导入原有规则、系统设置或同步密码。
              </p>
              {error && (
                <p role="alert" className="form-error">
                  {error}
                </p>
              )}
              <footer>
                <button type="button" onClick={close}>
                  取消
                </button>
                <button className="primary" disabled={!!busy || !choice}>
                  导入所选线路
                </button>
              </footer>
            </form>
          ) : (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void run("import_preview", { password })
                  .then((v) => {
                    setPassword("");
                    if (v) {
                      const p = v as {
                        token: string;
                        choices: { id: string; name: string }[];
                      };
                      setPreview(p);
                      setChoice(p.choices[0]?.id || "");
                    }
                  })
                  .catch(() => {});
              }}
            >
              <label>
                备份密码或恢复密钥
                <input
                  type="password"
                  required
                  autoFocus
                  autoComplete="current-password"
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                />
              </label>
              <p className="hint">
                在 Vela
                导出加密备份，包含线路所需附件。解密在本机完成，选择后只保留所需线路。
              </p>
              {error && (
                <p role="alert" className="form-error">
                  {error}
                </p>
              )}
              <footer>
                <button type="button" onClick={close}>
                  取消
                </button>
                <button className="primary" disabled={!!busy}>
                  {busy ? "正在解密…" : "选择备份文件"}
                </button>
              </footer>
            </form>
          )}
        </Modal>
      )}
      {modal === "delete" && profile && (
        <Modal title="移除环境" onClose={close}>
          <p>
            移除“{profile.name}
            ”？浏览器数据与专用工作目录会移到应用的恢复目录；你指定的外部工作目录不会更改。
          </p>
          <footer>
            <button onClick={close}>取消</button>
            <button
              className="danger"
              disabled={!!busy}
              onClick={() => {
                void run(
                  "delete",
                  { id: profile.id },
                  "环境已移除，数据保留在恢复目录",
                )
                  .then(close)
                  .catch(() => {});
              }}
            >
              移除环境
            </button>
          </footer>
        </Modal>
      )}
    </div>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
