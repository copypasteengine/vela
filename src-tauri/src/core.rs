use anyhow::{Context, Result, anyhow, bail};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep};

pub struct ProbeCore {
    child: Child,
    pub proxy_port: u16,
    controller_port: u16,
    secret: String,
    log_path: PathBuf,
    config_path: PathBuf,
    api: reqwest::Client,
}

struct ProbeFilesGuard {
    config_path: PathBuf,
    log_path: PathBuf,
    keep: bool,
}

impl Drop for ProbeFilesGuard {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.config_path);
            let _ = std::fs::remove_file(&self.log_path);
        }
    }
}

pub struct ProbePorts {
    pub proxy_port: u16,
    pub controller_port: u16,
    pub secret: String,
}

impl ProbePorts {
    pub fn allocate() -> Result<Self> {
        let proxy_port = free_port()?;
        let controller_port = free_port_excluding(proxy_port)?;
        Ok(Self {
            proxy_port,
            controller_port,
            secret: uuid::Uuid::new_v4().simple().to_string(),
        })
    }
}

impl ProbeCore {
    pub async fn start(
        core_path: &Path,
        runtime_dir: &Path,
        yaml: &str,
        ports: ProbePorts,
    ) -> Result<Self> {
        tokio::fs::create_dir_all(runtime_dir).await?;
        let ProbePorts {
            proxy_port,
            controller_port,
            secret,
        } = ports;
        let config_path = runtime_dir.join(format!("probe-{}.yaml", uuid::Uuid::new_v4()));
        let log_path = runtime_dir.join(format!("probe-{}.log", uuid::Uuid::new_v4()));
        let mut files = ProbeFilesGuard {
            config_path: config_path.clone(),
            log_path: log_path.clone(),
            keep: false,
        };
        tokio::fs::write(&config_path, yaml).await?;
        let log = std::fs::File::create(&log_path)?;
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
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("无法启动 Mihomo 内核：{}", core_path.display()))?;

        let api = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(6))
            .build()?;
        let probe = Self {
            child,
            proxy_port,
            controller_port,
            secret,
            log_path,
            config_path,
            api,
        };
        match probe.wait_ready().await {
            Ok(()) => {
                files.keep = true;
                Ok(probe)
            }
            Err(error) => {
                let logs = tokio::fs::read_to_string(&probe.log_path)
                    .await
                    .unwrap_or_default();
                let detail = logs
                    .lines()
                    .rev()
                    .take(8)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                Err(anyhow!(
                    "{error}{}",
                    if detail.is_empty() {
                        String::new()
                    } else {
                        format!("\n{detail}")
                    }
                ))
            }
        }
    }

    async fn wait_ready(&self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if Instant::now() > deadline {
                bail!("Mihomo 探测内核启动超时");
            }
            let response = self
                .api
                .get(format!("http://127.0.0.1:{}/version", self.controller_port))
                .bearer_auth(&self.secret)
                .send()
                .await;
            if response
                .as_ref()
                .is_ok_and(|response| response.status().is_success())
            {
                return Ok(());
            }
            sleep(Duration::from_millis(120)).await;
        }
    }

    pub fn proxy_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.proxy_port)
    }

    pub fn proxied_client(&self) -> Result<reqwest::Client> {
        let proxy = reqwest::Proxy::all(self.proxy_url())?;
        Ok(reqwest::Client::builder()
            .proxy(proxy)
            .timeout(Duration::from_secs(18))
            .user_agent("SwanRoute/0.1")
            .build()?)
    }

    pub async fn select_global(&self, node_name: &str) -> Result<()> {
        let response = self
            .api
            .put(format!(
                "http://127.0.0.1:{}/proxies/GLOBAL",
                self.controller_port
            ))
            .bearer_auth(&self.secret)
            .json(&json!({ "name": node_name }))
            .send()
            .await
            .context("切换探测节点失败")?;
        if !response.status().is_success() {
            bail!(
                "切换探测节点失败：HTTP {} {}",
                response.status(),
                response.text().await.unwrap_or_default()
            );
        }
        Ok(())
    }

    pub async fn delay(&self, node_name: &str) -> Result<u32> {
        let encoded = utf8_percent_encode(node_name, NON_ALPHANUMERIC).to_string();
        let url = format!(
            "http://127.0.0.1:{}/proxies/{encoded}/delay?timeout=6000&url={}",
            self.controller_port,
            utf8_percent_encode("https://www.gstatic.com/generate_204", NON_ALPHANUMERIC)
        );
        let response = self
            .api
            .get(url)
            .bearer_auth(&self.secret)
            .send()
            .await
            .context("延迟检测请求失败")?;
        if !response.status().is_success() {
            bail!("延迟检测失败：HTTP {}", response.status());
        }
        let value: serde_json::Value = response.json().await?;
        value
            .get("delay")
            .and_then(serde_json::Value::as_u64)
            .map(|value| value as u32)
            .ok_or_else(|| anyhow!("节点没有返回延迟数据"))
    }

    pub async fn stop(mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        let _ = tokio::fs::remove_file(&self.config_path).await;
        let _ = tokio::fs::remove_file(&self.log_path).await;
    }
}

impl Drop for ProbeCore {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

fn free_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

pub fn runtime_proxy_port(allow_lan: bool) -> Result<u16> {
    if allow_lan {
        if let Ok(listener) = std::net::TcpListener::bind(("0.0.0.0", 17890)) {
            let port = listener.local_addr()?.port();
            drop(listener);
            return Ok(port);
        }
    }
    free_port()
}

pub fn allocate_local_port(excluded: u16) -> Result<u16> {
    free_port_excluding(excluded)
}

pub fn lan_ipv4() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:80").ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then(|| address.to_string())
}

fn free_port_excluding(excluded: u16) -> Result<u16> {
    for _ in 0..10 {
        let port = free_port()?;
        if port != excluded {
            return Ok(port);
        }
    }
    bail!("无法分配空闲端口")
}

pub fn find_core_path(resource_dir: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "mihomo.exe"
    } else {
        "mihomo"
    };
    let candidates = [
        resource_dir.join("bin").join(name),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("bin")
            .join(name),
    ];
    candidates.into_iter().find(|path| path.is_file())
}
