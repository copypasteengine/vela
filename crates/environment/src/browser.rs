//! Chromium adapter. CDP observes new execution targets before they run.
use crate::{model::EnvironmentProfile, storage};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Child,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
pub struct Browser {
    pub debug_port: u16,
    pub child: Child,
    stop: Arc<AtomicBool>,
    pub healthy: Arc<AtomicBool>,
}
impl Drop for Browser {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for _ in 0..30 {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub fn discover() -> Vec<PathBuf> {
    let mut candidates = vec![];
    #[cfg(target_os = "macos")]
    {
        candidates.extend(
            [
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            ]
            .map(PathBuf::from),
        );
    }
    #[cfg(target_os = "windows")]
    {
        for base in ["LOCALAPPDATA", "PROGRAMFILES", "PROGRAMFILES(X86)"] {
            if let Some(root) = std::env::var_os(base) {
                for relative in [
                    "Google/Chrome/Application/chrome.exe",
                    "Microsoft/Edge/Application/msedge.exe",
                ] {
                    candidates.push(PathBuf::from(&root).join(relative));
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        candidates.extend(
            [
                "/usr/bin/google-chrome",
                "/usr/bin/chromium",
                "/usr/bin/chromium-browser",
                "/usr/bin/microsoft-edge",
            ]
            .map(PathBuf::from),
        );
    }
    candidates.into_iter().filter(|p| p.is_file()).collect()
}
pub fn launch(p: &EnvironmentProfile, dir: &Path, proxy_port: u16) -> Result<Browser> {
    let exe = if p.browser_path.is_empty() {
        discover()
            .into_iter()
            .next()
            .context("未找到 Chrome / Edge，请指定浏览器可执行文件")?
    } else {
        PathBuf::from(&p.browser_path)
    };
    ensure!(exe.is_absolute() && exe.is_file(), "浏览器路径无效");
    let profile = dir.join("browser");
    storage::private_dir(&profile)?;
    let prefs = profile.join("Default/Preferences");
    let mut value: Value = if prefs.exists() {
        serde_json::from_slice(&std::fs::read(&prefs)?)?
    } else {
        json!({})
    };
    if !value["intl"].is_object() {
        value["intl"] = json!({});
    }
    value["intl"]["accept_languages"] = p.language.clone().into();
    storage::atomic_write(&prefs, &serde_json::to_vec(&value)?)?;
    let port = crate::runtime::free_port()?;
    let mut command = vela_runtime::background_command(exe);
    command.args([
        format!("--user-data-dir={}", profile.display()),
        format!("--proxy-server=http://127.0.0.1:{proxy_port}"),
        format!("--remote-debugging-port={port}"),
        "--remote-debugging-address=127.0.0.1".into(),
        format!("--lang={}", p.language),
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into(),
        "--disable-quic".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-background-mode".into(),
        "--disable-background-networking".into(),
        "--no-startup-window".into(),
    ]);
    command
        .env("TZ", &p.timezone)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let child = command.spawn().context("无法启动浏览器")?;
    let stop = Arc::new(AtomicBool::new(false));
    let healthy = Arc::new(AtomicBool::new(true));
    let mut browser = Browser {
        debug_port: port,
        child,
        stop: stop.clone(),
        healthy: healthy.clone(),
    };
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(600))
        .build()?;
    let mut ws_url = None;
    for _ in 0..40 {
        if browser.child.try_wait()?.is_some() {
            bail!("浏览器启动后退出");
        }
        if let Ok(response) = client
            .get(format!("http://127.0.0.1:{port}/json/version"))
            .send()
        {
            if let Ok(v) = response.json::<Value>() {
                ws_url = v["webSocketDebuggerUrl"].as_str().map(str::to_owned);
                if ws_url.is_some() {
                    break;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let url = ws_url.context("浏览器控制连接启动超时")?;
    let (mut socket, _) = tungstenite::connect(url)?;
    if let tungstenite::stream::MaybeTlsStream::Plain(stream) = socket.get_mut() {
        stream.set_read_timeout(Some(Duration::from_millis(250)))?;
    }
    let mut sequence = 1u64;
    fn send(
        socket: &mut tungstenite::WebSocket<
            tungstenite::stream::MaybeTlsStream<std::net::TcpStream>,
        >,
        seq: &mut u64,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Result<()> {
        let mut v = json!({"id":*seq,"method":method,"params":params});
        *seq += 1;
        if let Some(session) = session {
            v["sessionId"] = session.into();
        }
        socket.send(tungstenite::Message::Text(v.to_string().into()))?;
        Ok(())
    }
    send(
        &mut socket,
        &mut sequence,
        "Target.setAutoAttach",
        json!({"autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true}),
        None,
    )?;
    send(
        &mut socket,
        &mut sequence,
        "Target.createTarget",
        json!({"url":"about:blank"}),
        None,
    )?;
    let timezone = p.timezone.clone();
    let locale = p.language.replace('-', "_");
    std::thread::spawn(move || {
        let result = (|| -> Result<()> {
            while !stop.load(Ordering::Relaxed) {
                let message = match socket.read() {
                    Ok(m) => m,
                    Err(tungstenite::Error::Io(e))
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                if !message.is_text() {
                    continue;
                }
                let v: Value = serde_json::from_str(message.to_text()?)?;
                // A target that does not implement an emulation method is a capability failure,
                // never silently reported as fully configured.
                if v.get("error").is_some() {
                    healthy.store(false, Ordering::Relaxed);
                }
                if v["method"] == "Target.attachedToTarget" {
                    let session = v["params"]["sessionId"]
                        .as_str()
                        .context("浏览器会话缺失")?;
                    send(
                        &mut socket,
                        &mut sequence,
                        "Emulation.setTimezoneOverride",
                        json!({"timezoneId":timezone}),
                        Some(session),
                    )?;
                    send(
                        &mut socket,
                        &mut sequence,
                        "Emulation.setLocaleOverride",
                        json!({"locale":locale}),
                        Some(session),
                    )?;
                    send(
                        &mut socket,
                        &mut sequence,
                        "Target.setAutoAttach",
                        json!({"autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true}),
                        Some(session),
                    )?;
                    send(
                        &mut socket,
                        &mut sequence,
                        "Runtime.runIfWaitingForDebugger",
                        json!({}),
                        Some(session),
                    )?;
                }
            }
            let _ = send(&mut socket, &mut sequence, "Browser.close", json!({}), None);
            let _ = socket.close(None);
            Ok(())
        })();
        if result.is_err() {
            healthy.store(false, Ordering::Relaxed);
        }
    });
    Ok(browser)
}
