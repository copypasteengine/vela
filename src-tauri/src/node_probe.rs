use crate::config::build_probe_config_with_interface;
use crate::core::{ProbeCore, ProbePorts, ProbeRoute};
use crate::state::AppInner;
use crate::sync_util::MutexExt;
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use serde::Serialize;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const SPEED_TEST_MAX_BYTES: u64 = 10 * 1024 * 1024;
pub const SPEED_TEST_TIMEOUT_SECS: u64 = 8;
const SPEED_TEST_URL: &str = "https://speed.cloudflare.com/__down?bytes=10000000";
const UNLOCK_PROBE_TIMEOUT_SECS: u64 = 6;

const OPENAI_BLOCKED_COUNTRIES: &[&str] = &["CN", "HK", "MO", "RU", "BY", "IR", "KP", "SY", "CU"];
const CLAUDE_BLOCKED_COUNTRIES: &[&str] = &["CN", "HK", "MO", "RU", "BY", "IR", "KP", "SY", "CU"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeSpeedResult {
    pub node_id: String,
    pub node_name: String,
    pub download_mbps: Option<f64>,
    pub bytes_read: u64,
    pub elapsed_ms: u64,
    pub tested_at: DateTime<Utc>,
    pub source: String,
    pub cancelled: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ServiceUnlockStatus {
    Unlocked,
    OriginalsOnly,
    Blocked,
    Unknown,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceUnlockItem {
    pub service: String,
    pub label: String,
    pub status: ServiceUnlockStatus,
    pub region: Option<String>,
    pub detail: String,
    pub latency_ms: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeUnlockResult {
    pub node_id: String,
    pub node_name: String,
    pub checked_at: DateTime<Utc>,
    pub services: Vec<ServiceUnlockItem>,
}

enum ProbeSession {
    Live(ProbeRoute),
    Ephemeral { core: ProbeCore, route: ProbeRoute },
}

impl ProbeSession {
    fn route(&self) -> &ProbeRoute {
        match self {
            Self::Live(route) => route,
            Self::Ephemeral { route, .. } => route,
        }
    }

    async fn finish(self) {
        if let Self::Ephemeral { core, .. } = self {
            core.stop().await;
        }
    }
}

impl AppInner {
    pub fn cancel_node_probe(&self) {
        self.node_probe_cancel.store(true, Ordering::SeqCst);
    }

    async fn acquire_probe_session(
        self: &Arc<Self>,
        node_id: &str,
    ) -> Result<(String, ProbeSession)> {
        let state_snapshot = self.data.read().await.clone();
        let node = state_snapshot
            .node(node_id)
            .ok_or_else(|| anyhow!("节点不存在"))?
            .clone();
        anyhow::ensure!(
            state_snapshot.node_available(&node),
            "该节点所属订阅已停用，请先启用订阅后再探测"
        );
        let live_route = if !state_snapshot.direct_only && self.connection.lock().await.connected {
            self.runtime_probe_routes.lock_recover().last().cloned()
        } else {
            None
        };
        if let Some(route) = live_route {
            return Ok((node.name, ProbeSession::Live(route)));
        }
        let core_path = self
            .core_path()
            .ok_or_else(|| anyhow!("找不到内置 Mihomo 内核"))?;
        let network = self.network_diagnostics().await?;
        network.ensure_probe_safe()?;
        let ports = ProbePorts::allocate()?;
        let mut probe_state = state_snapshot;
        let requested = HashSet::from([node.id.as_str()]);
        probe_state.nodes = crate::nodes::probe_nodes(&probe_state, &requested)?;
        let yaml = build_probe_config_with_interface(
            &probe_state,
            ports.proxy_port,
            ports.controller_port,
            &ports.secret,
            &self.runtime_dir,
            network.outbound_interface.as_deref(),
        )?;
        let (core, mut routes) = ProbeCore::start_parallel_cancellable(
            &core_path,
            &self.runtime_dir,
            &yaml,
            ports,
            1,
            Some(&self.node_probe_cancel),
        )
        .await
        .context("启动按需探测内核失败")?;
        let route = routes
            .pop()
            .ok_or_else(|| anyhow!("按需探测通道初始化失败"))?;
        Ok((node.name, ProbeSession::Ephemeral { core, route }))
    }

    pub async fn test_node_speed(self: &Arc<Self>, node_id: String) -> Result<NodeSpeedResult> {
        let _lock = self
            .node_probe_lock
            .try_lock()
            .map_err(|_| anyhow!("已有节点测速或解锁检测正在运行，请等待完成或先取消"))?;
        self.node_probe_cancel.store(false, Ordering::SeqCst);
        let (node_name, session) = self.acquire_probe_session(&node_id).await?;
        let route = session.route().clone();
        let outcome = async {
            let _selection = route.lock_selection().await;
            route.select_global(&node_name).await?;
            let client = build_speed_client(&route)?;
            run_speed_download(
                &client,
                SPEED_TEST_URL,
                &node_id,
                &node_name,
                SPEED_TEST_MAX_BYTES,
                Duration::from_secs(SPEED_TEST_TIMEOUT_SECS),
                &self.node_probe_cancel,
            )
            .await
        }
        .await;
        session.finish().await;
        outcome
    }

    pub async fn test_node_unlock(self: &Arc<Self>, node_id: String) -> Result<NodeUnlockResult> {
        let _lock = self
            .node_probe_lock
            .try_lock()
            .map_err(|_| anyhow!("已有节点测速或解锁检测正在运行，请等待完成或先取消"))?;
        self.node_probe_cancel.store(false, Ordering::SeqCst);
        let (node_name, session) = self.acquire_probe_session(&node_id).await?;
        let route = session.route().clone();
        let outcome = async {
            let _selection = route.lock_selection().await;
            route.select_global(&node_name).await?;
            if self.node_probe_cancel.load(Ordering::SeqCst) {
                bail!("已取消解锁探测");
            }
            let client = build_unlock_client(&route)?;
            let (chatgpt, claude, gemini, netflix, youtube) = tokio::join!(
                probe_chatgpt(&client),
                probe_claude(&client),
                probe_gemini(&client),
                probe_netflix(&client),
                probe_youtube(&client),
            );
            if self.node_probe_cancel.load(Ordering::SeqCst) {
                bail!("已取消解锁探测");
            }
            Ok(NodeUnlockResult {
                node_id: node_id.clone(),
                node_name: node_name.clone(),
                checked_at: Utc::now(),
                services: vec![chatgpt, claude, gemini, netflix, youtube],
            })
        }
        .await;
        session.finish().await;
        outcome
    }
}

fn build_speed_client(route: &ProbeRoute) -> Result<reqwest::Client> {
    let proxy = reqwest::Proxy::all(route.proxy_url())?;
    Ok(reqwest::Client::builder()
        .no_proxy()
        .proxy(proxy)
        .pool_max_idle_per_host(0)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(SPEED_TEST_TIMEOUT_SECS + 4))
        .user_agent("Vela-SpeedProbe/0.1")
        .build()?)
}

fn build_unlock_client(route: &ProbeRoute) -> Result<reqwest::Client> {
    let proxy = reqwest::Proxy::all(route.proxy_url())?;
    Ok(reqwest::Client::builder()
        .no_proxy()
        .proxy(proxy)
        .pool_max_idle_per_host(0)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(UNLOCK_PROBE_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36")
        .build()?)
}

pub(crate) async fn run_speed_download(
    client: &reqwest::Client,
    url: &str,
    node_id: &str,
    node_name: &str,
    max_bytes: u64,
    max_duration: Duration,
    cancel: &AtomicBool,
) -> Result<NodeSpeedResult> {
    let started = Instant::now();
    let deadline = started + max_duration;
    let response = match tokio::time::timeout(
        max_duration,
        client.get(url).header("Cache-Control", "no-store").send(),
    )
    .await
    {
        Ok(Ok(resp)) => resp,
        Ok(Err(err)) => {
            return Ok(NodeSpeedResult {
                node_id: node_id.into(),
                node_name: node_name.into(),
                download_mbps: None,
                bytes_read: 0,
                elapsed_ms: started.elapsed().as_millis() as u64,
                tested_at: Utc::now(),
                source: "Cloudflare 10 MB".into(),
                cancelled: cancel.load(Ordering::SeqCst),
                error: Some(format!("连接测速目标失败：{err}")),
            });
        }
        Err(_) => {
            return Ok(NodeSpeedResult {
                node_id: node_id.into(),
                node_name: node_name.into(),
                download_mbps: None,
                bytes_read: 0,
                elapsed_ms: started.elapsed().as_millis() as u64,
                tested_at: Utc::now(),
                source: "Cloudflare 10 MB".into(),
                cancelled: false,
                error: Some("测速连接超时".into()),
            });
        }
    };

    if !response.status().is_success() {
        return Ok(NodeSpeedResult {
            node_id: node_id.into(),
            node_name: node_name.into(),
            download_mbps: None,
            bytes_read: 0,
            elapsed_ms: started.elapsed().as_millis() as u64,
            tested_at: Utc::now(),
            source: "Cloudflare 10 MB".into(),
            cancelled: false,
            error: Some(format!("测速服务器返回 HTTP {}", response.status().as_u16())),
        });
    }

    let transfer_started = Instant::now();
    let mut stream = response.bytes_stream();
    let mut bytes_read = 0u64;
    let mut cancelled = false;
    let mut stream_error: Option<String> = None;

    while bytes_read < max_bytes {
        if cancel.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, stream.next()).await {
            Ok(Some(Ok(chunk))) => {
                let take = (chunk.len() as u64).min(max_bytes - bytes_read);
                bytes_read = bytes_read.saturating_add(take);
            }
            Ok(Some(Err(err))) => {
                stream_error = Some(format!("读取测速流中断：{err}"));
                break;
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }

    let elapsed = transfer_started.elapsed();
    let elapsed_ms = elapsed.as_millis().max(1) as u64;
    let download_mbps = if bytes_read > 0 && !cancelled {
        let secs = (elapsed_ms as f64) / 1000.0;
        let mbps = (bytes_read as f64 * 8.0) / (secs * 1_000_000.0);
        Some((mbps * 100.0).round() / 100.0)
    } else {
        None
    };

    Ok(NodeSpeedResult {
        node_id: node_id.into(),
        node_name: node_name.into(),
        download_mbps,
        bytes_read,
        elapsed_ms,
        tested_at: Utc::now(),
        source: "Cloudflare 10 MB".into(),
        cancelled,
        error: if cancelled {
            Some("已取消测速".into())
        } else if bytes_read == 0 {
            stream_error.or_else(|| Some("未能下载有效测试数据".into()))
        } else {
            None
        },
    })
}

fn parse_cf_trace_loc(body: &str) -> Option<String> {
    body.lines().find_map(|line| {
        let val = line.strip_prefix("loc=")?.trim();
        (val.len() == 2 && val.bytes().all(|b| b.is_ascii_alphabetic()))
            .then(|| val.to_ascii_uppercase())
    })
}

fn classify_trace_service(
    service: &str,
    label: &str,
    blocked_regions: &[&str],
    trace_loc: Option<String>,
    page_status: Option<u16>,
    final_url: Option<&str>,
    latency_ms: u32,
) -> ServiceUnlockItem {
    if let Some(code) = trace_loc.as_deref() {
        if blocked_regions.iter().any(|c| c.eq_ignore_ascii_case(code)) {
            let detail = format!("出口区域 {code} 不在支持列表内");
            return ServiceUnlockItem {
                service: service.into(),
                label: label.into(),
                status: ServiceUnlockStatus::Blocked,
                region: trace_loc,
                detail,
                latency_ms: Some(latency_ms),
            };
        }
    }
    if let Some(url) = final_url {
        let lower = url.to_ascii_lowercase();
        if lower.contains("unavailable") || lower.contains("unsupported") {
            return ServiceUnlockItem {
                service: service.into(),
                label: label.into(),
                status: ServiceUnlockStatus::Blocked,
                region: trace_loc,
                detail: "服务端重定向至地区不可用页面".into(),
                latency_ms: Some(latency_ms),
            };
        }
    }
    match page_status {
        Some(200..=399) => ServiceUnlockItem {
            service: service.into(),
            label: label.into(),
            status: ServiceUnlockStatus::Unlocked,
            region: trace_loc.clone(),
            detail: match trace_loc {
                Some(code) => format!("可访问（区域 {code}）"),
                None => "服务响应正常".into(),
            },
            latency_ms: Some(latency_ms),
        },
        Some(403) => ServiceUnlockItem {
            service: service.into(),
            label: label.into(),
            status: ServiceUnlockStatus::Blocked,
            region: trace_loc,
            detail: "HTTP 403（可能触发风控或 Cloudflare 拦截）".into(),
            latency_ms: Some(latency_ms),
        },
        Some(451) => ServiceUnlockItem {
            service: service.into(),
            label: label.into(),
            status: ServiceUnlockStatus::Blocked,
            region: trace_loc,
            detail: "HTTP 451（该地区受限）".into(),
            latency_ms: Some(latency_ms),
        },
        Some(code) => ServiceUnlockItem {
            service: service.into(),
            label: label.into(),
            status: ServiceUnlockStatus::Unknown,
            region: trace_loc,
            detail: format!("HTTP {code}"),
            latency_ms: Some(latency_ms),
        },
        None => ServiceUnlockItem {
            service: service.into(),
            label: label.into(),
            status: ServiceUnlockStatus::Error,
            region: trace_loc,
            detail: "请求超时或连接失败".into(),
            latency_ms: Some(latency_ms),
        },
    }
}

async fn probe_chatgpt(client: &reqwest::Client) -> ServiceUnlockItem {
    let started = Instant::now();
    let trace_loc = match client.get("https://chatgpt.com/cdn-cgi/trace").send().await {
        Ok(resp) if resp.status().is_success() => {
            resp.text().await.ok().and_then(|body| parse_cf_trace_loc(&body))
        }
        _ => None,
    };
    let page = client.get("https://chatgpt.com/").send().await.ok();
    let status = page.as_ref().map(|r| r.status().as_u16());
    let final_url = page.as_ref().map(|r| r.url().as_str().to_string());
    classify_trace_service(
        "chatgpt",
        "ChatGPT",
        OPENAI_BLOCKED_COUNTRIES,
        trace_loc,
        status,
        final_url.as_deref(),
        started.elapsed().as_millis() as u32,
    )
}

async fn probe_claude(client: &reqwest::Client) -> ServiceUnlockItem {
    let started = Instant::now();
    let trace_loc = match client.get("https://claude.ai/cdn-cgi/trace").send().await {
        Ok(resp) if resp.status().is_success() => {
            resp.text().await.ok().and_then(|body| parse_cf_trace_loc(&body))
        }
        _ => None,
    };
    let page = client.get("https://claude.ai/login").send().await.ok();
    let status = page.as_ref().map(|r| r.status().as_u16());
    let final_url = page.as_ref().map(|r| r.url().as_str().to_string());
    classify_trace_service(
        "claude",
        "Claude",
        CLAUDE_BLOCKED_COUNTRIES,
        trace_loc,
        status,
        final_url.as_deref(),
        started.elapsed().as_millis() as u32,
    )
}

async fn probe_gemini(client: &reqwest::Client) -> ServiceUnlockItem {
    let started = Instant::now();
    let resp = match client.get("https://gemini.google.com/").send().await {
        Ok(resp) => resp,
        Err(err) => {
            return ServiceUnlockItem {
                service: "gemini".into(),
                label: "Gemini".into(),
                status: ServiceUnlockStatus::Error,
                region: None,
                detail: format!("连接失败：{err}"),
                latency_ms: Some(started.elapsed().as_millis() as u32),
            };
        }
    };
    let status = resp.status().as_u16();
    let final_url = resp.url().as_str().to_string();
    let body = resp.text().await.unwrap_or_default();
    let latency = started.elapsed().as_millis() as u32;
    let lower_url = final_url.to_ascii_lowercase();
    if status == 403 || status == 451 || lower_url.contains("faq") || lower_url.contains("unsupported") {
        return ServiceUnlockItem {
            service: "gemini".into(),
            label: "Gemini".into(),
            status: ServiceUnlockStatus::Blocked,
            region: None,
            detail: format!("地区受限或被拦截（HTTP {status}）"),
            latency_ms: Some(latency),
        };
    }
    if (200..400).contains(&status) {
        let has_region_block = body.contains("Gemini isn't currently supported in your country")
            || body.contains("not available in your country");
        return ServiceUnlockItem {
            service: "gemini".into(),
            label: "Gemini".into(),
            status: if has_region_block {
                ServiceUnlockStatus::Blocked
            } else {
                ServiceUnlockStatus::Unlocked
            },
            region: None,
            detail: if has_region_block {
                "页面提示当前地区不支持 Gemini".into()
            } else {
                "可访问（HTTP 200）".into()
            },
            latency_ms: Some(latency),
        };
    }
    ServiceUnlockItem {
        service: "gemini".into(),
        label: "Gemini".into(),
        status: ServiceUnlockStatus::Unknown,
        region: None,
        detail: format!("HTTP {status}"),
        latency_ms: Some(latency),
    }
}

fn extract_netflix_region(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let first = parsed.path_segments()?.next()?;
    if first.len() == 2 && first.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Some(first.to_ascii_uppercase());
    }
    if let Some((lang, _)) = first.split_once('-') {
        if lang.len() == 2 && lang.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Some(lang.to_ascii_uppercase());
        }
    }
    None
}

pub(crate) fn classify_netflix(
    non_original_status: Option<u16>,
    original_status: Option<u16>,
    region: Option<String>,
    latency_ms: u32,
) -> ServiceUnlockItem {
    let (status, detail) = match (non_original_status, original_status) {
        (Some(200), _) => (
            ServiceUnlockStatus::Unlocked,
            match region.as_deref() {
                Some(code) => format!("完整解锁（区服 {code}）"),
                None => "完整解锁（含非自制剧）".into(),
            },
        ),
        (Some(404), Some(200)) | (Some(403), Some(200)) => (
            ServiceUnlockStatus::OriginalsOnly,
            "仅解锁 Netflix 自制剧".into(),
        ),
        (Some(403), _) | (Some(404), Some(404)) | (Some(404), Some(403)) => (
            ServiceUnlockStatus::Blocked,
            "不可用（检测到代理或地区受限）".into(),
        ),
        (None, None) => (ServiceUnlockStatus::Error, "连接超时或失败".into()),
        (a, b) => (
            ServiceUnlockStatus::Unknown,
            format!("HTTP {:?} / {:?}", a, b),
        ),
    };
    ServiceUnlockItem {
        service: "netflix".into(),
        label: "Netflix".into(),
        status,
        region,
        detail,
        latency_ms: Some(latency_ms),
    }
}

async fn probe_netflix(client: &reqwest::Client) -> ServiceUnlockItem {
    let started = Instant::now();
    let (non_orig, orig) = tokio::join!(
        client.get("https://www.netflix.com/title/70143836").send(),
        client.get("https://www.netflix.com/title/81280792").send(),
    );
    let non_orig_resp = non_orig.ok();
    let orig_resp = orig.ok();
    let region = non_orig_resp
        .as_ref()
        .or(orig_resp.as_ref())
        .and_then(|r| {
            r.headers()
                .get("x-originating-url")
                .and_then(|v| v.to_str().ok())
                .and_then(extract_netflix_region)
                .or_else(|| extract_netflix_region(r.url().as_str()))
        });
    classify_netflix(
        non_orig_resp.as_ref().map(|r| r.status().as_u16()),
        orig_resp.as_ref().map(|r| r.status().as_u16()),
        region,
        started.elapsed().as_millis() as u32,
    )
}

pub(crate) fn extract_youtube_gl(body: &str) -> Option<String> {
    for marker in ["\"INNERTUBE_CONTEXT_GL\":\"", "\"countryCode\":\""] {
        if let Some(pos) = body.find(marker) {
            let tail = &body[pos + marker.len()..];
            if let Some(end) = tail.find('"') {
                let code = &tail[..end];
                if code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()) {
                    return Some(code.to_ascii_uppercase());
                }
            }
        }
    }
    None
}

async fn probe_youtube(client: &reqwest::Client) -> ServiceUnlockItem {
    let started = Instant::now();
    let resp = match client.get("https://www.youtube.com/premium").send().await {
        Ok(resp) => resp,
        Err(err) => {
            return ServiceUnlockItem {
                service: "youtube".into(),
                label: "YouTube".into(),
                status: ServiceUnlockStatus::Error,
                region: None,
                detail: format!("连接失败：{err}"),
                latency_ms: Some(started.elapsed().as_millis() as u32),
            };
        }
    };
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    let latency = started.elapsed().as_millis() as u32;
    let region = extract_youtube_gl(&body);
    if status == 403 || status == 451 {
        return ServiceUnlockItem {
            service: "youtube".into(),
            label: "YouTube".into(),
            status: ServiceUnlockStatus::Blocked,
            region,
            detail: format!("HTTP {status}"),
            latency_ms: Some(latency),
        };
    }
    if (200..400).contains(&status) {
        let premium_blocked = body.contains("YouTube Premium is not available in your country");
        return ServiceUnlockItem {
            service: "youtube".into(),
            label: "YouTube".into(),
            status: if premium_blocked {
                ServiceUnlockStatus::OriginalsOnly
            } else {
                ServiceUnlockStatus::Unlocked
            },
            region: region.clone(),
            detail: match (premium_blocked, region) {
                (true, Some(code)) => format!("基础可访问，但 Premium 在 {code} 不可用"),
                (true, None) => "基础可访问，但 Premium 在当前地区不可用".into(),
                (false, Some(code)) => format!("完整可用（区域 {code}）"),
                (false, None) => "服务响应正常".into(),
            },
            latency_ms: Some(latency),
        };
    }
    ServiceUnlockItem {
        service: "youtube".into(),
        label: "YouTube".into(),
        status: ServiceUnlockStatus::Unknown,
        region,
        detail: format!("HTTP {status}"),
        latency_ms: Some(latency),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{HttpFixture, http_response};

    #[tokio::test]
    async fn speed_download_caps_bytes_and_honors_cancellation() {
        let payload = vec![b'x'; 256 * 1024];
        let payload_copy = payload.clone();
        let server =
            HttpFixture::new(move |_| http_response("200 OK", "", &payload_copy)).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let cancel = AtomicBool::new(false);
        let result = run_speed_download(
            &client,
            &server.url(),
            "n1",
            "Test Node",
            64 * 1024,
            Duration::from_secs(5),
            &cancel,
        )
        .await
        .unwrap();
        assert!(!result.cancelled);
        assert_eq!(result.bytes_read, 64 * 1024);
        assert!(result.download_mbps.is_some_and(|mbps| mbps > 0.0));
        assert!(result.error.is_none());

        cancel.store(true, Ordering::SeqCst);
        let cancelled = run_speed_download(
            &client,
            &server.url(),
            "n1",
            "Test Node",
            64 * 1024,
            Duration::from_secs(5),
            &cancel,
        )
        .await
        .unwrap();
        assert!(cancelled.cancelled);
        assert!(cancelled.download_mbps.is_none());
        server.stop().await;
    }

    #[test]
    fn unlock_classifiers_handle_regions_originals_and_blocks_honestly() {
        assert_eq!(parse_cf_trace_loc("fl=1\nloc=JP\ntls=TLSv1.3\n").as_deref(), Some("JP"));
        let blocked = classify_trace_service(
            "chatgpt",
            "ChatGPT",
            OPENAI_BLOCKED_COUNTRIES,
            Some("HK".into()),
            Some(200),
            None,
            120,
        );
        assert_eq!(blocked.status, ServiceUnlockStatus::Blocked);
        let ok = classify_trace_service(
            "chatgpt",
            "ChatGPT",
            OPENAI_BLOCKED_COUNTRIES,
            Some("US".into()),
            Some(200),
            None,
            85,
        );
        assert_eq!(ok.status, ServiceUnlockStatus::Unlocked);

        let nf_full = classify_netflix(Some(200), Some(200), Some("JP".into()), 90);
        assert_eq!(nf_full.status, ServiceUnlockStatus::Unlocked);
        let nf_orig = classify_netflix(Some(404), Some(200), Some("SG".into()), 90);
        assert_eq!(nf_orig.status, ServiceUnlockStatus::OriginalsOnly);
        let nf_block = classify_netflix(Some(403), Some(403), None, 90);
        assert_eq!(nf_block.status, ServiceUnlockStatus::Blocked);

        assert_eq!(
            extract_youtube_gl(r#"{"INNERTUBE_CONTEXT_GL":"US"}"#).as_deref(),
            Some("US")
        );
        assert_eq!(
            extract_netflix_region("https://www.netflix.com/jp/title/70143836").as_deref(),
            Some("JP")
        );
    }
}
