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
    log_pumps: Option<pinroute_runtime::logs::LogPumps>,
}

impl LocalCore {
    pub fn start(core_path: &Path, runtime_dir: &Path, yaml: &str) -> Result<Self> {
        let (readiness, yaml) = crate::core_readiness::CoreReadiness::attach(yaml)?;
        std::fs::create_dir_all(runtime_dir)?;
        let config_path = runtime_dir.join(CONFIG_FILE);
        std::fs::write(&config_path, yaml)?;
        crate::storage::restrict_file(&config_path)?;
        let log = pinroute_runtime::logs::RotatingLog::open(
            &runtime_dir.join(LOG_FILE),
            pinroute_runtime::logs::DEFAULT_POLICY,
        )?;
        let mut child = pinroute_runtime::background_command(core_path)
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
        let log_pumps = pinroute_runtime::logs::capture_child(&mut child, log);
        let pid = child.id();
        let pid_path = runtime_dir.join(PID_FILE);
        if let Err(error) = std::fs::write(&pid_path, pid.to_string())
            .map_err(anyhow::Error::from)
            .and_then(|_| crate::storage::restrict_file(&pid_path))
        {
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

    pub fn stop(mut self) -> Result<()> {
        terminate(&mut self.child, self.pid)?;
        if let Some(pumps) = self.log_pumps.take() {
            pumps.finish();
        }
        let _ = std::fs::remove_file(&self.pid_path);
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
        let _ = std::fs::remove_file(&self.pid_path);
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
        {
            let _ = pinroute_runtime::background_command("kill")
                .arg("-TERM")
                .arg(pid.to_string())
                .status();
        }
        #[cfg(windows)]
        {
            let _ = pinroute_runtime::background_command("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .status();
        }
    }
    let _ = std::fs::remove_file(pid_path);
}

fn terminate(child: &mut Child, pid: u32) -> Result<()> {
    #[cfg(unix)]
    {
        let _ = pinroute_runtime::background_command("kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .status();
    }
    #[cfg(windows)]
    {
        let _ = pinroute_runtime::background_command("taskkill")
            .args(["/PID", &pid.to_string(), "/T"])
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
        pinroute_runtime::background_command("ps")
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
        let script = format!(
            "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={pid}'; if ($p) {{ [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new(); [Console]::Write($p.CommandLine) }}"
        );
        pinroute_runtime::background_command("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map(|out| {
                out.status.success()
                    && String::from_utf8_lossy(&out.stdout)
                        .contains(config_path.to_string_lossy().as_ref())
            })
            .unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (pid, config_path);
        false
    }
}

pub fn ensure_port_ready(pid: u32, port: u16) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if !process_exists(pid) {
            bail!("Mihomo 启动后立即退出，请查看运行日志");
        }
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(anyhow!("Mihomo 启动超时"));
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

fn process_exists(pid: u32) -> bool {
    #[cfg(unix)]
    {
        pinroute_runtime::background_command("kill")
            .arg("-0")
            .arg(pid.to_string())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        pinroute_runtime::process_exists(pid)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        true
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
