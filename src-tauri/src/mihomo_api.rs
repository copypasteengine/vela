use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::mpsc::Sender;

static CONTROLLER_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControllerInfo {
    pub port: u16,
    pub secret: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TrafficSample {
    pub up: u64,
    pub down: u64,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionsResponse {
    #[serde(default)]
    pub download_total: u64,
    #[serde(default)]
    pub upload_total: u64,
    #[serde(default, deserialize_with = "vec_or_null")]
    pub connections: Vec<RawConnection>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RawConnection {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub metadata: ConnectionMetadata,
    #[serde(default)]
    pub upload: u64,
    #[serde(default)]
    pub download: u64,
    #[serde(default)]
    pub start: String,
    #[serde(default, deserialize_with = "vec_or_null")]
    pub chains: Vec<String>,
    #[serde(default)]
    pub rule: String,
    #[serde(default)]
    pub rule_payload: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ConnectionMetadata {
    #[serde(default)]
    pub network: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(rename = "sourceIP", default)]
    pub source_ip: String,
    #[serde(rename = "destinationIP", default)]
    pub destination_ip: String,
    #[serde(rename = "sourcePort", default)]
    pub source_port: String,
    #[serde(rename = "destinationPort", default)]
    pub destination_port: String,
    #[serde(rename = "inboundName", default)]
    pub inbound_name: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub process: String,
    #[serde(rename = "processPath", default)]
    pub process_path: String,
    #[serde(rename = "sniffHost", default)]
    pub sniff_host: String,
    #[serde(rename = "remoteDestination", default)]
    pub remote_destination: String,
}

fn vec_or_null<'de, D, T>(deserializer: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ProxiesResponse {
    #[serde(default)]
    pub proxies: HashMap<String, ProxyInfo>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ProxyInfo {
    #[serde(default)]
    pub now: Option<String>,
    #[serde(default)]
    pub all: Option<Vec<String>>,
    #[serde(default)]
    pub history: Vec<ProxyHistory>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProxyHistory {
    #[serde(default)]
    pub delay: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupExit {
    pub node: String,
    pub delay_ms: Option<u32>,
}

impl ProxiesResponse {
    pub fn group_exit(&self, group_name: &str) -> Option<GroupExit> {
        let mut current = group_name;
        let mut visited = HashSet::new();
        loop {
            if !visited.insert(current) {
                return None;
            }
            let group = self.proxies.get(current)?;
            let Some(next) = group.now.as_deref() else {
                return None;
            };
            let Some(entry) = self.proxies.get(next) else {
                return Some(GroupExit {
                    node: next.to_string(),
                    delay_ms: None,
                });
            };
            if entry.all.is_some() {
                current = next;
                continue;
            }
            let delay_ms = entry
                .history
                .iter()
                .rev()
                .find(|sample| sample.delay > 0)
                .map(|sample| sample.delay);
            return Some(GroupExit {
                node: next.to_string(),
                delay_ms,
            });
        }
    }
}

pub fn client() -> Result<reqwest::Client> {
    if let Some(client) = CONTROLLER_CLIENT.get() {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(4))
        .user_agent("PinRoute/0.1")
        .build()?;
    let _ = CONTROLLER_CLIENT.set(client.clone());
    Ok(CONTROLLER_CLIENT.get().cloned().unwrap_or(client))
}

pub async fn proxies(
    client: &reqwest::Client,
    controller: &ControllerInfo,
) -> Result<ProxiesResponse> {
    let response = client
        .get(format!("http://127.0.0.1:{}/proxies", controller.port))
        .bearer_auth(&controller.secret)
        .send()
        .await
        .context("内核代理状态请求失败")?;
    if !response.status().is_success() {
        bail!("内核代理状态返回 HTTP {}", response.status());
    }
    response
        .json()
        .await
        .context("内核代理状态返回无效 JSON")
}

pub async fn connections(
    client: &reqwest::Client,
    controller: &ControllerInfo,
) -> Result<ConnectionsResponse> {
    let response = client
        .get(format!(
            "http://127.0.0.1:{}/connections",
            controller.port
        ))
        .bearer_auth(&controller.secret)
        .send()
        .await
        .context("内核连接表请求失败")?;
    if !response.status().is_success() {
        bail!("内核连接表返回 HTTP {}", response.status());
    }
    response
        .json()
        .await
        .context("内核连接表返回无效 JSON")
}

pub async fn reload_config(
    client: &reqwest::Client,
    controller: &ControllerInfo,
    yaml: &str,
) -> Result<()> {
    let response = client
        .put(format!(
            "http://127.0.0.1:{}/configs?force=true",
            controller.port
        ))
        .timeout(Duration::from_secs(15))
        .bearer_auth(&controller.secret)
        .json(&serde_json::json!({ "payload": yaml }))
        .send()
        .await
        .context("内核配置热更新请求失败")?;
    if !response.status().is_success() {
        let status = response.status();
        let message = response.text().await.unwrap_or_default();
        bail!("内核配置热更新失败（HTTP {status}）：{message}");
    }
    Ok(())
}

pub async fn stream_traffic(controller: ControllerInfo, sender: Sender<TrafficSample>) -> Result<()> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(2))
        .user_agent("PinRoute/0.1")
        .build()?;
    let response = client
        .get(format!(
            "http://127.0.0.1:{}/traffic",
            controller.port
        ))
        .bearer_auth(&controller.secret)
        .send()
        .await
        .context("无法连接内核流量接口")?;
    if !response.status().is_success() {
        bail!("内核流量接口返回 HTTP {}", response.status());
    }
    let mut stream = response.bytes_stream();
    let mut buffer = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("读取内核流量失败")?;
        buffer.extend_from_slice(&chunk);
        while let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
            let line = buffer.drain(..=index).collect::<Vec<_>>();
            let line = line.strip_suffix(b"\n").unwrap_or(&line);
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let sample: TrafficSample = serde_json::from_slice(line)
                .map_err(|error| anyhow!("解析内核流量数据失败：{error}"))?;
            if sender.send(sample).await.is_err() {
                return Ok(());
            }
        }
        if buffer.len() > 1024 * 1024 {
            buffer.clear();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{ConnectionsResponse, ProxiesResponse};

    #[test]
    fn parses_active_connection_metadata() {
        let snapshot: ConnectionsResponse = serde_json::from_str(
            r#"{
              "downloadTotal": 4096,
              "uploadTotal": 1024,
              "connections": [{
                "id": "018f-test",
                "metadata": {
                  "network": "tcp",
                  "type": "HTTP",
                  "sourceIP": "127.0.0.1",
                  "destinationIP": "134.195.101.49",
                  "sourcePort": "58001",
                  "destinationPort": "443",
                  "inboundName": "mixed-in",
                  "host": "example.org",
                  "process": "Safari",
                  "processPath": "/Applications/Safari.app/Contents/MacOS/Safari",
                  "sniffHost": "",
                  "remoteDestination": "134.195.101.49:443"
                },
                "upload": 128,
                "download": 512,
                "start": "2026-10-28T06:00:00Z",
                "chains": ["TLS-L1-1", "PIN-CURRENT", "GLOBAL"],
                "rule": "DomainSuffix",
                "rulePayload": "example.org"
              }]
            }"#,
        )
        .unwrap();
        assert_eq!(snapshot.upload_total, 1024);
        assert_eq!(snapshot.download_total, 4096);
        let connection = &snapshot.connections[0];
        assert_eq!(connection.metadata.host, "example.org");
        assert_eq!(connection.chains[0], "TLS-L1-1");
        assert_eq!(connection.rule, "DomainSuffix");
    }

    #[test]
    fn empty_connection_table_can_be_null() {
        let snapshot: ConnectionsResponse =
            serde_json::from_str(r#"{"downloadTotal":0,"uploadTotal":0,"connections":null}"#)
                .unwrap();
        assert!(snapshot.connections.is_empty());
    }

    #[test]
    fn resolves_group_chain_and_kernel_delay() {
        let snapshot: ProxiesResponse = serde_json::from_str(
            r#"{
              "proxies": {
                "REGION-US": {
                  "type": "URLTest",
                  "now": "US-SELECT",
                  "all": ["US-SELECT"]
                },
                "US-SELECT": {
                  "type": "Selector",
                  "now": "US-Balancer-N1-3",
                  "all": ["US-Balancer-N1-3"]
                },
                "US-Balancer-N1-3": {
                  "type": "Shadowsocks",
                  "history": [
                    {"time": "2026-10-28T00:00:00Z", "delay": 0},
                    {"time": "2026-10-28T00:05:00Z", "delay": 162}
                  ]
                }
              }
            }"#,
        )
        .unwrap();
        let exit = snapshot.group_exit("REGION-US").unwrap();
        assert_eq!(exit.node, "US-Balancer-N1-3");
        assert_eq!(exit.delay_ms, Some(162));
    }

    #[test]
    fn missing_group_selection_has_no_exit() {
        let snapshot: ProxiesResponse = serde_json::from_str(
            r#"{"proxies":{"NODE-rule":{"type":"Selector","all":["Node A"]}}}"#,
        )
        .unwrap();
        assert!(snapshot.group_exit("NODE-rule").is_none());
    }
}

