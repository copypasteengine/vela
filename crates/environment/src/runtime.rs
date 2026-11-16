use crate::{browser::Browser, model::*, routes, storage};
use anyhow::{Context, Result, ensure};
use portable_pty::{CommandBuilder, MasterPty, PtySize};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    process::{Child, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub fn free_port() -> Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}
#[derive(Default)]
struct TerminalBuffer {
    bytes: Vec<u8>,
    offset: u64,
}
struct Terminal {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    output: Arc<Mutex<TerminalBuffer>>,
}
impl Drop for Terminal {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_some() {
            return;
        }
        #[cfg(unix)]
        if let Some(group) = self.master.process_group_leader().filter(|p| *p > 1) {
            unsafe {
                libc::kill(-group, libc::SIGHUP);
            }
        }
        let _ = self.child.kill();
        for _ in 0..10 {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(pid) = self.child.process_id() {
            #[cfg(unix)]
            unsafe {
                libc::kill(pid as i32, libc::SIGKILL);
            }
            #[cfg(windows)]
            {
                let _ = vela_runtime::background_command("taskkill.exe")
                    .args(["/PID", &pid.to_string(), "/T", "/F"])
                    .status();
            }
            let _ = self.child.wait();
        }
    }
}

struct Running {
    core: Child,
    browser: Option<Browser>,
    terminal: Option<Terminal>,
    port: u16,
    secret: String,
    observation: Option<Observation>,
    started: Instant,
    supervised: bool,
    log_pumps: Option<vela_runtime::logs::LogPumps>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.browser.take();
        self.terminal.take();
        if self.supervised {
            self.core.stdin.take();
            for _ in 0..30 {
                if self.core.try_wait().ok().flatten().is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let _ = self.core.kill();
        let _ = self.core.wait();
        if let Some(p) = self.log_pumps.take() {
            p.finish();
        }
    }
}
pub struct Manager {
    pub supervisor: Option<PathBuf>,
    pub root: PathBuf,
    pub store: Store,
    running: HashMap<String, Running>,
    failures: HashMap<String, String>,
}
impl Manager {
    pub fn new(root: PathBuf) -> Result<Self> {
        let store = storage::load(&root)?;
        Ok(Self {
            supervisor: None,
            root,
            store,
            running: HashMap::new(),
            failures: HashMap::new(),
        })
    }
    pub fn persist(&self) -> Result<()> {
        storage::save(&self.root, &self.store)
    }
    pub fn save_profile(&mut self, p: EnvironmentProfile) -> Result<()> {
        p.validate()?;
        ensure!(!self.running.contains_key(&p.id), "请先停止环境再修改");
        ensure!(
            self.store.routes.iter().any(|r| r.id == p.route_id),
            "请选择线路"
        );
        let before = self.store.clone();
        if let Some(old) = self.store.environments.iter_mut().find(|v| v.id == p.id) {
            *old = p;
        } else {
            self.store.environments.push(p);
        }
        if let Err(e) = self.persist() {
            self.store = before;
            return Err(e);
        }
        Ok(())
    }
    pub fn add_route(&mut self, route: Route) -> Result<()> {
        routes::validate(&route)?;
        self.store.routes.push(route);
        if let Err(e) = self.persist() {
            self.store.routes.pop();
            return Err(e);
        }
        Ok(())
    }
    pub fn delete(&mut self, id: &str) -> Result<()> {
        ensure!(!self.running.contains_key(id), "请先停止环境");
        self.profile(id)?;
        let before = self.store.clone();
        let dir = storage::environment_dir(&self.root, id)?;
        let trash = self
            .root
            .join("trash")
            .join(format!("{id}-{}", uuid::Uuid::new_v4()));
        let moved = dir.exists();
        if moved {
            storage::private_dir(trash.parent().unwrap())?;
            std::fs::rename(&dir, &trash)?;
        }
        self.store.environments.retain(|p| p.id != id);
        if let Err(error) = self.persist() {
            self.store = before;
            if moved {
                std::fs::rename(&trash, &dir).context("保存失败，环境数据保留在恢复目录")?;
            }
            return Err(error);
        }
        Ok(())
    }
    pub fn profile(&self, id: &str) -> Result<EnvironmentProfile> {
        self.store
            .environments
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .context("环境不存在")
    }
    pub fn start(&mut self, id: &str) -> Result<()> {
        ensure!(!self.running.contains_key(id), "环境已启动");
        let p = self.profile(id)?;
        p.validate()?;
        ensure!(
            p.mode == Mode::Native,
            "完整环境尚未通过三平台隔离验收，暂不开放启动"
        );
        let route = self
            .store
            .routes
            .iter()
            .find(|r| r.id == p.route_id)
            .context("线路已删除")?;
        let core = PathBuf::from(&self.store.core_path);
        ensure!(
            core.is_absolute() && core.is_file(),
            "请在组件设置中选择 Mihomo 可执行文件"
        );
        let dir = storage::environment_dir(&self.root, id)?.join("runtime");
        storage::private_dir(&dir)?;
        let port = free_port()?;
        let controller = loop {
            let p = free_port()?;
            if p != port {
                break p;
            }
        };
        let secret = uuid::Uuid::new_v4().to_string();
        let yaml = routes::gateway_config(route, port, controller, &secret)?;
        let config = dir.join("gateway.yaml");
        storage::atomic_write(&config, yaml.as_bytes())?;
        let log = vela_runtime::logs::RotatingLog::open(
            &dir.join("gateway.log"),
            vela_runtime::logs::DEFAULT_POLICY,
        )?;
        let mut command = if let Some(supervisor) = &self.supervisor {
            let mut c = vela_runtime::background_command(supervisor);
            c.arg("--supervise-gateway")
                .arg(&core)
                .arg(&dir)
                .arg(&config);
            c
        } else {
            let mut c = vela_runtime::background_command(core);
            c.arg("-d").arg(&dir).arg("-f").arg(&config);
            c
        };
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("无法启动环境网关")?;
        let pumps = vela_runtime::logs::capture_child(&mut child, log);
        let mut run = Running {
            core: child,
            browser: None,
            terminal: None,
            port,
            secret,
            observation: None,
            started: Instant::now(),
            supervised: self.supervisor.is_some(),
            log_pumps: Some(pumps),
        };
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(500))
            .build()?;
        let mut ready = false;
        for _ in 0..60 {
            ensure!(
                run.core.try_wait()?.is_none(),
                "环境网关启动失败，请检查节点配置与内核版本"
            );
            if client
                .get(format!("http://127.0.0.1:{controller}/configs"))
                .bearer_auth(&run.secret)
                .send()
                .and_then(|r| r.error_for_status())
                .and_then(|r| r.json::<serde_json::Value>())
                .is_ok_and(|v| v["mixed-port"].as_u64() == Some(port as u64))
                && std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
            {
                ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        ensure!(ready, "环境网关启动超时");
        self.running.insert(id.into(), run);
        self.failures.remove(id);
        Ok(())
    }
    pub fn stop(&mut self, id: &str) {
        self.running.remove(id);
        self.failures.remove(id);
    }
    pub fn stop_all(&mut self) {
        self.running.clear();
    }
    pub fn poll(&mut self) -> Vec<EnvironmentSession> {
        let dead: Vec<_> = self
            .running
            .iter_mut()
            .filter_map(|(id, r)| match r.core.try_wait() {
                Ok(None) => None,
                _ => Some(id.clone()),
            })
            .collect();
        for id in dead {
            self.running.remove(&id);
            self.failures
                .insert(id, "网关已退出；环境内的浏览器和终端已停止".into());
        }
        for r in self.running.values_mut() {
            if r.browser
                .as_mut()
                .is_some_and(|b| b.child.try_wait().ok().flatten().is_some())
            {
                r.browser.take();
            }
            if r.terminal
                .as_mut()
                .is_some_and(|t| t.child.try_wait().ok().flatten().is_some())
            {
                r.terminal.take();
            }
        }
        self.store
            .environments
            .iter()
            .map(|p| {
                if let Some(r) = self.running.get(&p.id) {
                    EnvironmentSession {
                        id: p.id.clone(),
                        status: "running".into(),
                        endpoint: Some(format!("127.0.0.1:{}", r.port)),
                        browser_running: r.browser.is_some(),
                        terminal_running: r.terminal.is_some(),
                        detail: if r
                            .browser
                            .as_ref()
                            .is_some_and(|b| !b.healthy.load(std::sync::atomic::Ordering::Relaxed))
                        {
                            "浏览器部分环境设置未生效；请停止浏览器后检查兼容性".into()
                        } else {
                            format!(
                                "已运行 {} 秒；本机模式仅约束遵循代理的程序",
                                r.started.elapsed().as_secs()
                            )
                        },
                        observation: r.observation.clone(),
                    }
                } else {
                    EnvironmentSession {
                        id: p.id.clone(),
                        status: if self.failures.contains_key(&p.id) {
                            "blocked"
                        } else {
                            "stopped"
                        }
                        .into(),
                        endpoint: None,
                        browser_running: false,
                        terminal_running: false,
                        detail: self.failures.get(&p.id).cloned().unwrap_or_default(),
                        observation: None,
                    }
                }
            })
            .collect()
    }
    pub fn browser(&mut self, id: &str) -> Result<()> {
        let p = self.profile(id)?;
        let dir = storage::environment_dir(&self.root, id)?;
        let r = self.running.get_mut(id).context("请先启动环境")?;
        ensure!(r.browser.is_none(), "浏览器已经打开");
        r.browser = Some(crate::browser::launch(&p, &dir, r.port)?);
        Ok(())
    }
    pub fn terminal(&mut self, id: &str) -> Result<()> {
        let p = self.profile(id)?;
        let dir = storage::environment_dir(&self.root, id)?.join("workspace");
        storage::private_dir(&dir)?;
        let r = self.running.get_mut(id).context("请先启动环境")?;
        ensure!(r.terminal.is_none(), "终端已经启动");
        let pair = portable_pty::native_pty_system().openpty(PtySize {
            rows: 24,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        #[cfg(windows)]
        let shell = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into());
        #[cfg(not(windows))]
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let mut cmd = CommandBuilder::new(shell);
        cmd.cwd(if p.workdir.is_empty() {
            dir
        } else {
            let w = PathBuf::from(&p.workdir);
            ensure!(w.is_dir(), "工作目录不存在");
            w
        });
        for key in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY"] {
            cmd.env(key, format!("http://127.0.0.1:{}", r.port));
        }
        for key in ["all_proxy", "ALL_PROXY"] {
            cmd.env(key, format!("socks5h://127.0.0.1:{}", r.port));
        }
        for key in ["no_proxy", "NO_PROXY"] {
            cmd.env(key, "localhost,127.0.0.1,::1");
        }
        cmd.env("TZ", &p.timezone);
        cmd.env("LANG", format!("{}.UTF-8", p.language.replace('-', "_")));
        cmd.env("LC_ALL", format!("{}.UTF-8", p.language.replace('-', "_")));
        cmd.env("TERM", "xterm-256color");
        // Tool settings are inherited in native mode; this is not a credential sandbox.
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let output = Arc::new(Mutex::new(TerminalBuffer::default()));
        let buffer = output.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Ok(mut b) = buffer.lock() {
                    b.bytes.extend_from_slice(&buf[..n]);
                    if b.bytes.len() > 512 * 1024 {
                        let excess = b.bytes.len() - 512 * 1024;
                        b.bytes.drain(..excess);
                        b.offset += excess as u64;
                    }
                } else {
                    break;
                }
            }
        });
        r.terminal = Some(Terminal {
            master: pair.master,
            writer,
            child,
            output,
        });
        Ok(())
    }
    pub fn terminal_input(&mut self, id: &str, data: &str) -> Result<()> {
        ensure!(data.len() <= 65536, "终端输入过长");
        let t = self
            .running
            .get_mut(id)
            .and_then(|r| r.terminal.as_mut())
            .context("终端未运行")?;
        t.writer.write_all(data.as_bytes())?;
        t.writer.flush()?;
        Ok(())
    }
    pub fn terminal_output(&self, id: &str) -> Vec<u8> {
        self.running
            .get(id)
            .and_then(|r| r.terminal.as_ref())
            .and_then(|t| t.output.lock().ok().map(|b| b.bytes.clone()))
            .unwrap_or_default()
    }
    pub fn terminal_chunk(&self, id: &str, cursor: u64) -> serde_json::Value {
        let Some(t) = self.running.get(id).and_then(|r| r.terminal.as_ref()) else {
            return serde_json::json!({"cursor":0,"data":[]});
        };
        let Ok(b) = t.output.lock() else {
            return serde_json::json!({"cursor":cursor,"data":[]});
        };
        let start = cursor.saturating_sub(b.offset).min(b.bytes.len() as u64) as usize;
        serde_json::json!({"cursor":b.offset+b.bytes.len() as u64,"data":&b.bytes[start..]})
    }
    pub fn terminal_resize(&self, id: &str, cols: u16, rows: u16) -> Result<()> {
        ensure!(
            (10..=500).contains(&cols) && (2..=200).contains(&rows),
            "终端尺寸无效"
        );
        self.running
            .get(id)
            .and_then(|r| r.terminal.as_ref())
            .context("终端未运行")?
            .master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })?;
        Ok(())
    }
    pub fn probe(&mut self, id: &str) -> Result<Observation> {
        let run = self.running.get(id).context("请先启动环境")?;
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all(format!(
                "http://127.0.0.1:{}",
                run.port
            ))?)
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let v: serde_json::Value = client
            .get("https://api.ip.sb/geoip")
            .send()
            .context("出口检测失败；未尝试直连")?
            .error_for_status()?
            .json()?;
        let ip = v["ip"].as_str().context("出口服务未返回 IP")?.to_string();
        ip.parse::<std::net::IpAddr>()?;
        let changed = run.observation.as_ref().is_some_and(|o| o.ip != ip);
        let observation = Observation {
            checked_at: chrono::Utc::now().to_rfc3339(),
            ip,
            country: v["country_code"].as_str().unwrap_or("").into(),
            source: "https://api.ip.sb/geoip".into(),
            status: if changed { "changed" } else { "verified" }.into(),
            detail: if changed {
                "出口变化，已停止环境；请重新核验线路"
            } else {
                "网关出口已核验；不代表所有本机程序均使用此出口"
            }
            .into(),
        };
        if changed {
            self.running.remove(id);
            self.failures
                .insert(id.to_owned(), observation.detail.clone());
        } else if let Some(r) = self.running.get_mut(id) {
            r.observation = Some(observation.clone());
        }
        Ok(observation)
    }
    pub fn diagnostic(&mut self) -> serde_json::Value {
        let sessions = self.poll();
        serde_json::json!({"schema":1,"platform":std::env::consts::OS,"architecture":std::env::consts::ARCH,"environments":sessions.iter().map(|s|serde_json::json!({"status":s.status,"browserRunning":s.browser_running,"terminalRunning":s.terminal_running,"exitChecked":s.observation.is_some()})).collect::<Vec<_>>(),"capabilities":capabilities()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("vela-env-test-{}", uuid::Uuid::new_v4())))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    struct Proxy {
        port: u16,
        stop: Arc<AtomicBool>,
        hits: Arc<AtomicUsize>,
    }
    impl Proxy {
        fn new(body: &'static str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let port = listener.local_addr().unwrap().port();
            let stop = Arc::new(AtomicBool::new(false));
            let flag = stop.clone();
            let hits = Arc::new(AtomicUsize::new(0));
            let count = hits.clone();
            std::thread::spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            stream.set_nonblocking(false).unwrap();
                            stream
                                .set_read_timeout(Some(Duration::from_secs(1)))
                                .unwrap();
                            let mut b = [0u8; 4096];
                            let n = stream.read(&mut b).unwrap_or(0);
                            if n > 0 {
                                if b[..n].starts_with(b"CONNECT ") {
                                    let _ = stream
                                        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
                                    if stream.read(&mut b).unwrap_or(0) == 0 {
                                        continue;
                                    }
                                }
                                count.fetch_add(1, Ordering::Relaxed);
                                let _ = write!(
                                    stream,
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                            }
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(10)),
                    }
                }
            });
            Self { port, stop, hits }
        }
    }
    impl Drop for Proxy {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
    fn profile(route: &Route) -> EnvironmentProfile {
        EnvironmentProfile {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Test".into(),
            mode: Mode::Native,
            route_id: route.id.clone(),
            timezone: "Asia/Shanghai".into(),
            language: "zh-CN".into(),
            browser_path: String::new(),
            workdir: String::new(),
        }
    }
    #[test]
    fn independent_storage_and_full_mode_gate() {
        let a = Temp::new();
        let b = Temp::new();
        let mut manager = Manager::new(a.0.clone()).unwrap();
        let route = routes::manual("a", "http://127.0.0.1:12345", "", "").unwrap();
        let mut p = profile(&route);
        p.mode = Mode::VirtualMachine;
        manager.add_route(route).unwrap();
        manager.save_profile(p.clone()).unwrap();
        assert!(
            manager
                .start(&p.id)
                .unwrap_err()
                .to_string()
                .contains("验收")
        );
        assert!(
            Manager::new(b.0.clone())
                .unwrap()
                .store
                .environments
                .is_empty()
        );
        assert_eq!(
            Manager::new(a.0.clone()).unwrap().store.environments.len(),
            1
        );
    }
    #[test]
    fn invalid_timezone_and_traversal_are_rejected() {
        let r = routes::manual("a", "http://127.0.0.1:12345", "", "").unwrap();
        let mut p = profile(&r);
        p.timezone = "not/a/timezone".into();
        assert!(p.validate().is_err());
        assert!(storage::environment_dir(std::path::Path::new("/tmp"), "../../outside").is_err());
    }
    #[test]
    #[ignore = "requires VELA_ENV_TEST_CORE, a real Mihomo binary"]
    fn real_gateways_isolate_routes_and_fail_closed() {
        let core = std::env::var("VELA_ENV_TEST_CORE").expect("set VELA_ENV_TEST_CORE");
        let temp = Temp::new();
        let mut manager = Manager::new(temp.0.clone()).unwrap();
        manager.store.core_path = core;
        let upstream_a = Proxy::new("A");
        let upstream_b = Proxy::new("B");
        let sentinel = Proxy::new("DIRECT");
        let target = format!("http://127.0.0.1:{}/test", sentinel.port);
        let mut ids = vec![];
        for upstream in [&upstream_a, &upstream_b] {
            let route = routes::manual(
                "route",
                &format!("http://127.0.0.1:{}", upstream.port),
                "",
                "",
            )
            .unwrap();
            let p = profile(&route);
            manager.add_route(route).unwrap();
            manager.save_profile(p.clone()).unwrap();
            manager.start(&p.id).unwrap();
            ids.push(p.id);
        }
        let get = |port| {
            reqwest::blocking::Client::builder()
                .no_proxy()
                .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).unwrap())
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap()
                .get(&target)
                .send()
        };
        assert_eq!(
            get(manager.running[&ids[0]].port).unwrap().text().unwrap(),
            "A"
        );
        assert_eq!(
            get(manager.running[&ids[1]].port).unwrap().text().unwrap(),
            "B"
        );
        assert_eq!(sentinel.hits.load(Ordering::Relaxed), 0);
        upstream_a.stop.store(true, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(150));
        let response = get(manager.running[&ids[0]].port);
        assert!(response.is_err() || response.unwrap().status().is_server_error());
        assert_eq!(sentinel.hits.load(Ordering::Relaxed), 0);
        manager
            .running
            .get_mut(&ids[0])
            .unwrap()
            .core
            .kill()
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let states = manager.poll();
        assert_eq!(
            states.iter().find(|s| s.id == ids[0]).unwrap().status,
            "blocked"
        );
        assert_eq!(
            get(manager.running[&ids[1]].port).unwrap().text().unwrap(),
            "B"
        );
        let port = manager.running[&ids[1]].port;
        manager.stop_all();
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
    }
    #[test]
    #[ignore = "requires VELA_ENV_TEST_CORE and installed Chrome/Edge"]
    fn real_browser_and_terminal_share_environment() {
        let core = std::env::var("VELA_ENV_TEST_CORE").unwrap();
        let temp = Temp::new();
        let mut manager = Manager::new(temp.0.clone()).unwrap();
        manager.store.core_path = core;
        let upstream = Proxy::new("<html><body>environment-route</body></html>");
        let route = routes::manual(
            "browser",
            &format!("http://127.0.0.1:{}", upstream.port),
            "",
            "",
        )
        .unwrap();
        let p = profile(&route);
        manager.add_route(route).unwrap();
        manager.save_profile(p.clone()).unwrap();
        manager.start(&p.id).unwrap();
        manager.browser(&p.id).unwrap();
        let port = manager.running[&p.id].browser.as_ref().unwrap().debug_port;
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .build()
            .unwrap();
        let mut page = None;
        for _ in 0..40 {
            let list: serde_json::Value = client
                .get(format!("http://127.0.0.1:{port}/json/list"))
                .send()
                .unwrap()
                .json()
                .unwrap();
            page = list
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["type"] == "page")
                .cloned();
            if page.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let page = page.expect("managed page");
        let (mut ws, _) =
            tungstenite::connect(page["webSocketDebuggerUrl"].as_str().unwrap()).unwrap();
        if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_mut() {
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        }
        fn call(
            ws: &mut tungstenite::WebSocket<
                tungstenite::stream::MaybeTlsStream<std::net::TcpStream>,
            >,
            id: u64,
            method: &str,
            params: serde_json::Value,
        ) -> serde_json::Value {
            ws.send(tungstenite::Message::Text(
                serde_json::json!({"id":id,"method":method,"params":params})
                    .to_string()
                    .into(),
            ))
            .unwrap();
            loop {
                let m = ws.read().unwrap();
                if !m.is_text() {
                    continue;
                }
                let v: serde_json::Value = serde_json::from_str(m.to_text().unwrap()).unwrap();
                if v["id"] == id {
                    return v;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(400));
        let info = call(
            &mut ws,
            1,
            "Runtime.evaluate",
            serde_json::json!({"expression":"JSON.stringify({timezone:Intl.DateTimeFormat().resolvedOptions().timeZone,language:navigator.language})","returnByValue":true}),
        );
        let observed: serde_json::Value =
            serde_json::from_str(info["result"]["result"]["value"].as_str().unwrap()).unwrap();
        assert_eq!(observed["timezone"], "Asia/Shanghai");
        assert_eq!(observed["language"], "zh-CN");
        call(
            &mut ws,
            2,
            "Page.navigate",
            serde_json::json!({"url":"http://environment.invalid/check"}),
        );
        let mut loaded = false;
        for i in 3..40 {
            let v = call(
                &mut ws,
                i,
                "Runtime.evaluate",
                serde_json::json!({"expression":"document.body?.textContent","returnByValue":true}),
            );
            if v["result"]["result"]["value"]
                .as_str()
                .is_some_and(|s| s.contains("environment-route"))
            {
                loaded = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(loaded, "browser did not use environment gateway");
        manager.terminal(&p.id).unwrap();
        #[cfg(not(windows))]
        manager
            .terminal_input(
                &p.id,
                "printf 'ENV_CHECK:%s:%s\\n' \"$TZ\" \"$https_proxy\"\r",
            )
            .unwrap();
        #[cfg(windows)]
        manager
            .terminal_input(&p.id, "echo ENV_CHECK:%TZ%:%https_proxy%\r")
            .unwrap();
        let mut output = String::new();
        for _ in 0..30 {
            output.push_str(&String::from_utf8_lossy(&manager.terminal_output(&p.id)));
            if output.contains("ENV_CHECK:Asia/Shanghai:http://127.0.0.1:") {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(
            output.contains("ENV_CHECK:Asia/Shanghai:http://127.0.0.1:"),
            "terminal variables did not apply: {output}"
        );
        manager.stop_all();
    }
}

/// Run before desktop initialization. EOF on the private parent pipe stops Mihomo even after GUI crash.
pub fn supervise_gateway(
    core: &std::path::Path,
    dir: &std::path::Path,
    config: &std::path::Path,
) -> Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let parent_gone = Arc::new(AtomicBool::new(false));
    let flag = parent_gone.clone();
    std::thread::spawn(move || {
        let mut b = [0u8; 1];
        let _ = std::io::stdin().read(&mut b);
        flag.store(true, Ordering::Relaxed);
    });
    let mut child = vela_runtime::background_command(core)
        .arg("-d")
        .arg(dir)
        .arg("-f")
        .arg(config)
        .stdin(Stdio::null())
        .spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "网关进程异常退出");
            break;
        }
        if parent_gone.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Ok(())
}
