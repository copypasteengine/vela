use anyhow::{Context, Result, anyhow, bail};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

const PID_FILE: &str = "local-core.pid";
const CONFIG_FILE: &str = "local-core.yaml";
const LOG_FILE: &str = "local-core.log";

pub struct LocalCore {
    pub readiness: crate::core_readiness::CoreReadiness,
    child: Child,
    pid: u32,
    pid_path: PathBuf,
    log_pumps: Option<vela_runtime::logs::LogPumps>,
}

impl LocalCore {
    pub fn start(core_path: &Path, runtime_dir: &Path, yaml: &str) -> Result<Self> {
        let (readiness, yaml) = crate::core_readiness::CoreReadiness::attach(yaml)?;
        std::fs::create_dir_all(runtime_dir)?;
        let config_path = runtime_dir.join(CONFIG_FILE);
        crate::storage::write_private_sync(&config_path, yaml.as_bytes())?;
        let log = vela_runtime::logs::RotatingLog::open(
            &runtime_dir.join(LOG_FILE),
            vela_runtime::logs::DEFAULT_POLICY,
        )?;
        let mut child = vela_runtime::background_command(core_path)
            .arg("-d")
            .arg(runtime_dir)
            .arg("-f")
            .arg(&config_path)
            .current_dir(runtime_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("无法启动内置 Mihomo：{}", core_path.display()))?;
        let log_pumps = vela_runtime::logs::capture_child(&mut child, log);
        let pid = child.id();
        let pid_path = runtime_dir.join(PID_FILE);
        if let Err(error) = crate::storage::write_private_sync(&pid_path, pid.to_string().as_bytes()) {
            let _ = child.kill();
            let _ = child.wait();
            log_pumps.finish();
            let _ = std::fs::remove_file(&pid_path);
            return Err(error).context("无法保存内核运行信息");
        }
        Ok(Self {
            readiness,
            child,
            pid,
            pid_path,
            log_pumps: Some(log_pumps),
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Wait for the listener while reaping the child, so a crash is reported
    /// immediately instead of being masked by the zombie's live PID.
    #[cfg(test)]
    pub fn wait_until_ready(&mut self, port: u16) -> Result<()> {
        self.wait_until_ready_cancellable(port, || false)
    }

    pub fn wait_until_ready_cancellable(
        &mut self,
        port: u16,
        cancelled: impl Fn() -> bool,
    ) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            if cancelled() {
                bail!("连接已取消");
            }
            if let Some(status) = self.child.try_wait()? {
                bail!("Mihomo 启动后立即退出（{status}），请查看运行日志");
            }
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(anyhow!("Mihomo 启动超时"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn remove_pid_if_owned(&self) {
        if let Ok(text) = std::fs::read_to_string(&self.pid_path) {
            if text.trim().parse::<u32>() == Ok(self.pid) {
                let _ = std::fs::remove_file(&self.pid_path);
            }
        }
    }

    pub fn stop(mut self) -> Result<()> {
        terminate(&mut self.child, self.pid)?;
        if let Some(pumps) = self.log_pumps.take() {
            pumps.finish();
        }
        self.remove_pid_if_owned();
        Ok(())
    }
}

impl Drop for LocalCore {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(pumps) = self.log_pumps.take() {
            pumps.finish();
        }
        self.remove_pid_if_owned();
    }
}

pub fn cleanup_stale(runtime_dir: &Path) {
    let pid_path = runtime_dir.join(PID_FILE);
    let Ok(text) = std::fs::read_to_string(&pid_path) else {
        return;
    };
    let Ok(pid) = text.trim().parse::<u32>() else {
        let _ = std::fs::remove_file(pid_path);
        return;
    };
    if process_matches(pid, &runtime_dir.join(CONFIG_FILE)) {
        #[cfg(unix)]
        if let Some(raw_pid) = libc::pid_t::try_from(pid).ok().filter(|&p| p > 0) {
            unsafe {
                libc::kill(raw_pid, libc::SIGTERM);
            }
        }
        #[cfg(windows)]
        {
            let _ = vela_runtime::background_command("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .status();
        }
    }
    let _ = std::fs::remove_file(pid_path);
}

fn terminate(child: &mut Child, pid: u32) -> Result<()> {
    #[cfg(unix)]
    if let Some(raw_pid) = libc::pid_t::try_from(pid).ok().filter(|&p| p > 0) {
        unsafe {
            libc::kill(raw_pid, libc::SIGTERM);
        }
    }
    #[cfg(windows)]
    {
        let _ = vela_runtime::background_command("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .status();
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

fn process_matches(pid: u32, config_path: &Path) -> bool {
    #[cfg(unix)]
    {
        vela_runtime::background_command("ps")
            .args(["-p", &pid.to_string(), "-o", "command="])
            .output()
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .contains(config_path.to_string_lossy().as_ref())
            })
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        let expected = config_path
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_ascii_lowercase();
        let script = format!(
            "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={pid}'; if ($p) {{ [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new(); [Console]::Write($p.CommandLine) }}"
        );
        vela_runtime::background_command("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map(|out| {
                out.status.success()
                    && String::from_utf8_lossy(&out.stdout)
                        .to_ascii_lowercase()
                        .contains(&expected)
            })
            .unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (pid, config_path);
        false
    }
}

pub fn port_is_closed(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}").parse().unwrap_or_else(|_| {
            "127.0.0.1:1"
                .parse()
                .expect("valid fallback socket address")
        }),
        Duration::from_millis(250),
    )
    .is_err()
}
