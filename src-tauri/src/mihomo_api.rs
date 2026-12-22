use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use serde::{Deserialize, de::DeserializeOwned};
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
    #[serde(default, rename = "upTotal")]
    pub upload_total: Option<u64>,
    #[serde(default, rename = "downTotal")]
    pub download_total: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MemorySample {
    pub inuse: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LogSample {
    #[serde(rename = "type", default)]
    pub level: String,
    #[serde(default)]
    pub payload: String,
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

pub enum ControllerEvent {
    Traffic(TrafficSample),
    Memory(MemorySample),
    Connections(ConnectionsResponse),
    Log(LogSample),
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
    #[serde(rename = "inboundIP", default)]
    pub inbound_ip: String,
    #[serde(rename = "inboundPort", default)]
    pub inbound_port: String,
    #[serde(rename = "inboundUser", default)]
    pub inbound_user: String,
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
        .user_agent("Vela/0.1")
        .build()?;
    let _ = CONTROLLER_CLIENT.set(client.clone());
    Ok(CONTROLLER_CLIENT.get().cloned().unwrap_or(client))
}

#[cfg(test)]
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
    response.json().await.context("内核代理状态返回无效 JSON")
}

/// Read only the requested groups and their selected paths. Fetching /proxies
/// serializes every node, history and private probe group inside Mihomo.
pub async fn proxy_paths(
    client: &reqwest::Client,
    controller: &ControllerInfo,
    groups: impl IntoIterator<Item = String>,
) -> Result<ProxiesResponse> {
    tokio::time::timeout(Duration::from_secs(4), async {
        let mut result = ProxiesResponse::default();
        for group in groups {
            let mut name = group;
            for depth in 0..=16 {
                if result.proxies.contains_key(&name) {
                    break;
                }
                anyhow::ensure!(depth < 16, "内核出口选择层级过深");
                let encoded = percent_encoding::utf8_percent_encode(&name, percent_encoding::NON_ALPHANUMERIC);
                let response = client
                    .get(format!("http://127.0.0.1:{}/proxies/{encoded}", controller.port))
                    .bearer_auth(&controller.secret)
                    .send().await.context("内核出口状态请求失败")?;
                anyhow::ensure!(response.status().is_success(), "内核出口状态返回 HTTP {}", response.status());
                let proxy: ProxyInfo = response.json().await.context("内核出口状态返回无效 JSON")?;
                let next = proxy.now.clone();
                result.proxies.insert(name, proxy);
                match next {
                    Some(next) => name = next,
                    None => break,
                }
            }
        }
        Ok(result)
    }).await.context("读取内核出口状态超时")?
}

#[derive(Debug, Deserialize)]
struct DelayResponse {
    delay: u32,
}

pub async fn proxy_delay_with_url(
    client: &reqwest::Client,
    controller: &ControllerInfo,
    node_name: &str,
    url: &str,
    timeout_ms: u32,
) -> Result<u32> {
    let encoded =
        percent_encoding::utf8_percent_encode(node_name, percent_encoding::NON_ALPHANUMERIC);
    let target = percent_encoding::utf8_percent_encode(url, percent_encoding::NON_ALPHANUMERIC);
    let response = client
        .get(format!(
            "http://127.0.0.1:{}/proxies/{encoded}/delay?timeout={timeout_ms}&url={target}",
            controller.port
        ))
        .bearer_auth(&controller.secret)
        .timeout(Duration::from_millis(u64::from(timeout_ms) + 2000))
        .send()
        .await
        .context("节点测速请求失败")?;
    if !response.status().is_success() {
        let status = response.status();
        let message = response.text().await.unwrap_or_default();
        bail!("节点测速返回 HTTP {status}：{message}");
    }
    let payload: DelayResponse = response.json().await.context("节点测速响应无效")?;
    anyhow::ensure!(payload.delay > 0, "节点测速返回无效延迟");
    Ok(payload.delay)
}

pub async fn connections(client: &reqwest::Client, controller: &ControllerInfo) -> Result<ConnectionsResponse> {
    client.get(format!("http://127.0.0.1:{}/connections", controller.port))
        .bearer_auth(&controller.secret).send().await.context("读取活动连接失败")?
        .error_for_status().context("内核拒绝读取活动连接")?.json().await.context("活动连接响应无效")
}

pub async fn close_connection(
    client: &reqwest::Client,
    controller: &ControllerInfo,
    id: &str,
) -> Result<()> {
    anyhow::ensure!(uuid::Uuid::parse_str(id).is_ok(), "连接标识无效");
    let response = client
        .delete(format!(
            "http://127.0.0.1:{}/connections/{id}",
            controller.port
        ))
        .bearer_auth(&controller.secret)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .context("结束连接请求失败")?;
    anyhow::ensure!(
        response.status().is_success() || response.status() == reqwest::StatusCode::NOT_FOUND,
        "结束连接失败：HTTP {}",
        response.status()
    );
    Ok(())
}

pub async fn close_all_connections(
    client: &reqwest::Client,
    controller: &ControllerInfo,
) -> Result<()> {
    let response = client
        .delete(format!("http://127.0.0.1:{}/connections", controller.port))
        .timeout(Duration::from_secs(5))
        .bearer_auth(&controller.secret)
        .send()
        .await
        .context("结束全部连接请求失败")?;
    anyhow::ensure!(
        response.status().is_success() || response.status() == reqwest::StatusCode::NOT_FOUND,
        "结束全部连接失败：HTTP {}",
        response.status()
    );
    Ok(())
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

pub async fn flush_fakeip_cache(
    client: &reqwest::Client,
    controller: &ControllerInfo,
) -> Result<()> {
    let response = client
        .post(format!(
            "http://127.0.0.1:{}/cache/fakeip/flush",
            controller.port
        ))
        .timeout(Duration::from_secs(5))
        .bearer_auth(&controller.secret)
        .send()
        .await
        .context("清理 Fake-IP 缓存失败")?;
    if !response.status().is_success() {
        let status = response.status();
        let message = response.text().await.unwrap_or_default();
        bail!("清理 Fake-IP 缓存失败（HTTP {status}）：{message}");
    }
    Ok(())
}

pub async fn stream_traffic(
    controller: ControllerInfo,
    sender: Sender<ControllerEvent>,
) -> Result<()> {
    stream_stats(
        controller,
        sender,
        "traffic",
        "流量",
        ControllerEvent::Traffic,
    )
    .await
}

pub async fn stream_memory(
    controller: ControllerInfo,
    sender: Sender<ControllerEvent>,
) -> Result<()> {
    stream_stats(
        controller,
        sender,
        "memory",
        "内存",
        ControllerEvent::Memory,
    )
    .await
}

async fn stream_stats<T: DeserializeOwned>(
    controller: ControllerInfo,
    sender: Sender<ControllerEvent>,
    endpoint: &str,
    label: &str,
    event: impl Fn(T) -> ControllerEvent,
) -> Result<()> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(2))
        .user_agent("Vela/0.1")
        .build()?;
    let response = tokio::time::timeout(
        Duration::from_secs(3),
        client
            .get(format!("http://127.0.0.1:{}/{endpoint}", controller.port))
            .bearer_auth(&controller.secret)
            .send(),
    )
    .await
    .with_context(|| format!("连接内核{label}接口超时"))?
    .with_context(|| format!("无法连接内核{label}接口"))?;
    if !response.status().is_success() {
        bail!("内核{label}接口返回 HTTP {}", response.status());
    }
    let mut stream = response.bytes_stream();
    let mut buffer = Vec::new();
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(4), stream.next())
        .await
        .with_context(|| format!("内核{label}推送超时"))?
    {
        let chunk = chunk.with_context(|| format!("读取内核{label}失败"))?;
        buffer.extend_from_slice(&chunk);
        while let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
            let line = buffer.drain(..=index).collect::<Vec<_>>();
            let line = line.strip_suffix(b"\n").unwrap_or(&line);
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let sample: T = serde_json::from_slice(line)
                .map_err(|error| anyhow!("解析内核{label}数据失败：{error}"))?;
            if sender.send(event(sample)).await.is_err() {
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
pub async fn stream_connections(
    controller: ControllerInfo,
    sender: Sender<ControllerEvent>,
) -> Result<()> {
    stream_connections_interval(controller, sender, 1000).await
}

async fn connect_ws(
    url: String,
    secret: &str,
    label: &str,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::{HeaderValue, header::AUTHORIZATION};

    let mut request = url.into_client_request()?;
    request.headers_mut().insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {secret}"))?,
    );
    let (socket, _) = tokio::time::timeout(
        Duration::from_secs(3),
        tokio_tungstenite::connect_async(request),
    )
    .await
    .with_context(|| format!("连接内核{label}超时"))?
    .with_context(|| format!("无法连接内核{label}"))?;
    Ok(socket)
}

pub async fn stream_logs(
    controller: ControllerInfo,
    level: &str,
    sender: Sender<ControllerEvent>,
) -> Result<()> {
    let encoded_level =
        percent_encoding::utf8_percent_encode(level, percent_encoding::NON_ALPHANUMERIC);
    let url = format!(
        "ws://127.0.0.1:{}/logs?level={encoded_level}",
        controller.port
    );
    let mut socket = connect_ws(url, &controller.secret, "日志推送").await?;
    while let Some(message) = socket.next().await {
        let message = message.context("读取内核日志推送失败")?;
        if message.is_close() {
            break;
        }
        if !message.is_text() && !message.is_binary() {
            continue;
        }
        let sample: LogSample =
            serde_json::from_slice(&message.into_data()).context("解析内核日志推送失败")?;
        if sender.send(ControllerEvent::Log(sample)).await.is_err() {
            break;
        }
    }
    Ok(())
}

pub async fn stream_connections_interval(controller: ControllerInfo, sender: Sender<ControllerEvent>, interval_ms: u16) -> Result<()> {
    let url = format!(
        "ws://127.0.0.1:{}/connections?interval={interval_ms}",
        controller.port
    );
    let mut socket = connect_ws(url, &controller.secret, "连接推送").await?;
    let read_timeout = Duration::from_millis((u64::from(interval_ms) * 2).max(5000) + 2000);
    while let Some(message) = tokio::time::timeout(read_timeout, socket.next())
        .await
        .context("内核连接推送超时")?
    {
        let message = message.context("读取内核连接推送失败")?;
        if message.is_close() {
            break;
        }
        if !message.is_text() && !message.is_binary() {
            continue;
        }
        let snapshot =
            serde_json::from_slice(&message.into_data()).context("解析内核连接推送失败")?;
        if sender
            .send(ControllerEvent::Connections(snapshot))
            .await
            .is_err()
        {
            break;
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

    #[tokio::test]
    async fn selected_paths_skip_unrelated_nodes_and_reuse_shared_exits() {
        use crate::test_support::{HttpFixture, http_response};
        use std::sync::{Arc, Mutex};
        let requested = Arc::new(Mutex::new(Vec::new()));
        let seen = requested.clone();
        let fixture = HttpFixture::new(move |request| {
            assert!(request.to_ascii_lowercase().contains("authorization: bearer fixture"));
            let path = request.split_whitespace().nth(1).unwrap();
            let name = path.strip_prefix("/proxies/").expect("must not request the full node catalogue");
            let name = percent_encoding::percent_decode_str(name).decode_utf8().unwrap().into_owned();
            seen.lock().unwrap().push(name.clone());
            let body = match name.as_str() {
                "PIN-CURRENT" => serde_json::json!({"now":"nested", "all":["nested", "unrelated"]}),
                "nested" | "REGION-US" => serde_json::json!({"now":"出口 / A#1", "all":["出口 / A#1", "unrelated"]}),
                "出口 / A#1" => serde_json::json!({"history":[{"delay":12},{"delay":0}]}),
                _ => panic!("unexpected query: {name}"),
            };
            http_response("200 OK", "", &serde_json::to_vec(&body).unwrap())
        }).await;
        let controller = super::ControllerInfo { port: fixture.port, secret: "fixture".into() };
        let status = super::proxy_paths(&super::client().unwrap(), &controller,
            ["PIN-CURRENT".into(), "REGION-US".into(), "PIN-CURRENT".into()]).await.unwrap();
        assert_eq!(requested.lock().unwrap().as_slice(), ["PIN-CURRENT", "nested", "出口 / A#1", "REGION-US"]);
        for group in ["PIN-CURRENT", "REGION-US"] {
            let exit = status.group_exit(group).unwrap();
            assert_eq!(exit.node, "出口 / A#1");
            assert_eq!(exit.delay_ms, Some(12));
        }
        let empty = super::proxy_paths(&super::client().unwrap(), &controller, []).await.unwrap();
        assert!(empty.proxies.is_empty());
        assert_eq!(requested.lock().unwrap().len(), 4, "no request for suspended or direct-only routes");
    }

    #[tokio::test]
    async fn selected_paths_do_not_loop_or_fall_back_to_full_catalogue_on_failure() {
        use crate::test_support::{HttpFixture, http_response};
        let fixture = HttpFixture::new(|request| {
            if request.starts_with("GET /proxies/cycle ") {
                http_response("200 OK", "", br#"{"now":"cycle","all":["cycle"]}"#)
            } else {
                assert!(request.starts_with("GET /proxies/missing "));
                http_response("404 Not Found", "", br#"{"message":"not found"}"#)
            }
        }).await;
        let controller = super::ControllerInfo { port: fixture.port, secret: "fixture".into() };
        let client = super::client().unwrap();
        let cycle = super::proxy_paths(&client, &controller, ["cycle".into()]).await.unwrap();
        assert!(cycle.group_exit("cycle").is_none());
        let error = super::proxy_paths(&client, &controller, ["missing".into()]).await.unwrap_err();
        assert!(error.to_string().contains("404"));
    }

    #[tokio::test]
    #[ignore = "requires a prepared Mihomo binary; run npm run prepare:sidecars first"]
    async fn bundled_core_pushes_traffic_connections_and_memory() {
        use super::{
            ControllerEvent, ControllerInfo, stream_connections, stream_memory, stream_traffic,
        };
        use crate::local_core::LocalCore;
        use std::path::PathBuf;
        use std::time::Duration;

        let binary = std::env::var_os("VELA_TEST_CORE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/bin/mihomo")
            });
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let directory =
            std::env::temp_dir().join(format!("vela-stream-test-{}", uuid::Uuid::new_v4()));
        let config = format!(
            "mixed-port: 0\nexternal-controller: 127.0.0.1:{port}\nsecret: test-stream-auth\nmode: rule\nlog-level: silent\ndns:\n  enable: false\nrules:\n  - MATCH,DIRECT\n"
        );
        let mut core = LocalCore::start(&binary, &directory, &config).unwrap();
        core.wait_until_ready(port).unwrap();
        let controller = ControllerInfo {
            port,
            secret: "test-stream-auth".into(),
        };
        let (sender, mut receiver) = tokio::sync::mpsc::channel(8);
        let traffic = stream_traffic(controller.clone(), sender.clone());
        let memory = stream_memory(controller.clone(), sender.clone());
        let connections = stream_connections(controller, sender);
        tokio::pin!(traffic, memory, connections);
        tokio::time::timeout(Duration::from_secs(8), async {
            let (mut traffic_count, mut memory_count, mut connection_count) = (0, 0, 0);
            loop {
                tokio::select! {
                    result = &mut traffic => panic!("traffic stream ended early: {result:?}"),
                    result = &mut memory => panic!("memory stream ended early: {result:?}"),
                    result = &mut connections => panic!("connections stream ended early: {result:?}"),
                    event = receiver.recv() => match event.unwrap() {
                        ControllerEvent::Traffic(sample) => {
                            assert!(sample.upload_total.is_some() && sample.download_total.is_some(),
                                "bundled core should provide totals without the detailed connection stream");
                            traffic_count += 1;
                        }
                        ControllerEvent::Memory(sample) => {
                            if sample.inuse > 0 { memory_count += 1; }
                        }
                        ControllerEvent::Connections(snapshot) => {
                            assert!(snapshot.connections.is_empty());
                            connection_count += 1;
                        }
                        ControllerEvent::Log(_) => {}
                    },
                }
                if traffic_count >= 2 && memory_count >= 2 && connection_count >= 2 { break; }
            }
        }).await.expect("continuous pushes should arrive without repeated requests");
        core.stop().unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }
}
