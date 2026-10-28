use anyhow::{Context, Result, anyhow, bail};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const PID_FILE: &str = "local-core.pid";
const CONFIG_FILE: &str = "local-core.yaml";
const LOG_FILE: &str = "local-core.log";

pub struct LocalCore {
    child: Child,
    pid: u32,
    pid_path: PathBuf,
}

impl LocalCore {
    pub fn start(core_path: &Path, runtime_dir: &Path, yaml: &str) -> Result<Self> {
        std::fs::create_dir_all(runtime_dir)?;
        let config_path = runtime_dir.join(CONFIG_FILE);
        std::fs::write(&config_path, yaml)?;
        crate::storage::restrict_file(&config_path)?;
        let log = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(runtime_dir.join(LOG_FILE))?;
        let stderr = log.try_clone()?;
        let child = Command::new(core_path)
            .arg("-d")
            .arg(runtime_dir)
            .arg("-f")
            .arg(&config_path)
            .current_dir(runtime_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(stderr))
            .spawn()
            .with_context(|| format!("无法启动内置 Mihomo：{}", core_path.display()))?;
        let pid = child.id();
        let pid_path = runtime_dir.join(PID_FILE);
        std::fs::write(&pid_path, pid.to_string())?;
        crate::storage::restrict_file(&pid_path)?;
        Ok(Self {
            child,
            pid,
            pid_path,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn stop(mut self) -> Result<()> {
        terminate(&mut self.child, self.pid)?;
        let _ = std::fs::remove_file(&self.pid_path);
        Ok(())
    }
}

impl Drop for LocalCore {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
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
            let _ = Command::new("kill")
                .arg("-TERM")
                .arg(pid.to_string())
                .status();
        }
        #[cfg(windows)]
        {
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .status();
        }
    }
    let _ = std::fs::remove_file(pid_path);
}

fn terminate(child: &mut Child, pid: u32) -> Result<()> {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .status();
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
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
        Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "command="])
            .output()
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .contains(config_path.to_string_lossy().as_ref())
            })
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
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
        Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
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
