use anyhow::{Context, Result, anyhow, ensure};
use serde_json::json;
use std::{net::SocketAddr, time::Duration};

/// An authenticated round trip through the kernel's forwarding path proves
/// that it has finished loading. /version alone is served before ApplyConfig.
/// This loopback tunnel can reach only the existing authenticated controller.
#[derive(Clone)]
pub struct CoreReadiness {
    port: u16,
    controller: SocketAddr,
    secret: String,
    listener_ports: Vec<u16>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{HttpFixture, http_response};

    #[tokio::test]
    async fn controller_response_cannot_mask_a_missing_forwarder_or_listener() {
        let controller = HttpFixture::new(|request| {
            assert!(
                request
                    .to_ascii_lowercase()
                    .contains("authorization: bearer fixture-secret")
            );
            http_response("200 OK", "", br#"{"hello":"mihomo"}"#)
        })
        .await;
        let port = crate::core::allocate_local_port(controller.port).unwrap();
        let yaml = format!(
            "external-controller: 127.0.0.1:{}\nsecret: fixture-secret\nmixed-port: {port}\n",
            controller.port
        );
        let (readiness, _) = CoreReadiness::attach(&yaml).unwrap();
        let wait = readiness.wait();
        tokio::pin!(wait);
        // The controller already answers, but forwarding has not started.
        assert!(
            tokio::time::timeout(Duration::from_millis(150), &mut wait)
                .await
                .is_err()
        );
        let tunnel = tokio::net::TcpListener::bind(("127.0.0.1", readiness.port))
            .await
            .unwrap();
        let controller_port = controller.port;
        let forwarder = tokio::spawn(async move {
            let mut requests = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    socket = tunnel.accept() => {
                        let (mut incoming, _) = socket.unwrap();
                        requests.spawn(async move {
                            let mut outgoing = tokio::net::TcpStream::connect(("127.0.0.1", controller_port)).await.unwrap();
                            let _ = tokio::io::copy_bidirectional(&mut incoming, &mut outgoing).await;
                        });
                    }
                    _ = requests.join_next(), if !requests.is_empty() => {}
                }
            }
        });
        // The forwarding path works, but the requested proxy port is missing.
        let still_waiting = tokio::time::timeout(Duration::from_millis(250), &mut wait)
            .await
            .is_err();
        let _listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .unwrap();
        let result = tokio::time::timeout(Duration::from_secs(2), &mut wait).await;
        forwarder.abort();
        let _ = forwarder.await;
        assert!(still_waiting);
        result.unwrap().unwrap();
    }
}

impl CoreReadiness {
    pub fn attach_value(config: &mut serde_yaml::Value) -> Result<Self> {
        let controller: SocketAddr = config["external-controller"]
            .as_str()
            .context("内核缺少本地控制器地址")?
            .parse()?;
        ensure!(controller.ip().is_loopback(), "内核控制器必须使用回环地址");
        let secret = config["secret"].as_str().unwrap_or_default().to_string();
        ensure!(!secret.is_empty(), "内核控制器必须启用认证");
        let mut listener_ports = Vec::new();
        for key in ["mixed-port", "port", "socks-port"] {
            if let Some(port) = config[key].as_u64().filter(|port| *port > 0) {
                listener_ports.push(u16::try_from(port)?);
            }
        }
        if let Some(listeners) = config["listeners"].as_sequence() {
            for listener in listeners {
                if let Some(port) = listener["port"].as_u64() {
                    listener_ports.push(u16::try_from(port)?);
                }
            }
        }
        let port = loop {
            let candidate = crate::core::allocate_local_port(controller.port())?;
            if !listener_ports.contains(&candidate) {
                break candidate;
            }
        };
        let readiness = Self {
            port,
            controller,
            secret,
            listener_ports,
        };
        readiness.preserve_value(config)?;
        Ok(readiness)
    }

    pub fn attach(yaml: &str) -> Result<(Self, String)> {
        let mut config: serde_yaml::Value = serde_yaml::from_str(yaml)?;
        let readiness = Self::attach_value(&mut config)?;
        Ok((readiness, serde_yaml::to_string(&config)?))
    }

    /// Include the same private health tunnel in capacity calculations without
    /// touching the network. Five-digit port widths conservatively cover runtime.
    pub(crate) fn capacity_config(yaml: &str) -> Result<String> {
        let config: serde_yaml::Value = serde_yaml::from_str(yaml)?;
        Self {
            port: 65535,
            controller: config["external-controller"].as_str().context("缺少控制器")?.parse()?,
            secret: config["secret"].as_str().context("缺少控制器密钥")?.to_string(),
            listener_ports: Vec::new(),
        }.preserve(yaml)
    }

    /// Keep the private local health path alive across configuration reloads.
    pub fn preserve_value(&self, config: &mut serde_yaml::Value) -> Result<()> {
        ensure!(
            config["external-controller"].as_str() == Some(self.controller.to_string().as_str())
                && config["secret"].as_str() == Some(self.secret.as_str()),
            "内核健康检查会话已变化"
        );
        let mut tunnels = config["tunnels"].as_sequence().cloned().unwrap_or_default();
        let address = format!("127.0.0.1:{}", self.port);
        tunnels.retain(|tunnel| tunnel["address"].as_str() != Some(address.as_str()));
        tunnels.push(serde_yaml::to_value(json!({
            "network": ["tcp"], "address": address,
            "target": self.controller.to_string(), "proxy": "DIRECT",
        }))?);
        config["tunnels"] = serde_yaml::Value::Sequence(tunnels);
        Ok(())
    }

    pub fn preserve(&self, yaml: &str) -> Result<String> {
        let mut config: serde_yaml::Value = serde_yaml::from_str(yaml)?;
        self.preserve_value(&mut config)?;
        Ok(serde_yaml::to_string(&config)?)
    }

    pub async fn wait(&self) -> Result<()> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(750))
            .build()?;
        tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                let response = client
                    .get(format!("http://127.0.0.1:{}/", self.port))
                    .bearer_auth(&self.secret)
                    .send()
                    .await;
                if let Ok(response) = response {
                    if response.status().is_success()
                        && response
                            .json::<serde_json::Value>()
                            .await
                            .is_ok_and(|body| body["hello"] == "mihomo")
                    {
                        let mut listening = true;
                        for port in &self.listener_ports {
                            if !matches!(
                                tokio::time::timeout(
                                    Duration::from_millis(200),
                                    tokio::net::TcpStream::connect(("127.0.0.1", *port))
                                )
                                .await,
                                Ok(Ok(_))
                            ) {
                                listening = false;
                                break;
                            }
                        }
                        if listening {
                            return;
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .map_err(|_| anyhow!("Mihomo 启动超时：转发通道或监听器尚未就绪"))
    }
}
