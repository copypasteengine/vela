use crate::config::build_probe_config_with_interface;
use crate::core::{ProbeCore, ProbePorts, ProbeRoute};
use crate::mihomo_api;
use crate::models::{ManagedNode, StoredState};
use crate::state::AppInner;
use crate::sync_util::MutexExt;
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub const SPEED_TEST_MAX_BYTES: u64 = 10 * 1024 * 1024;
pub const SPEED_TEST_TIMEOUT_SECS: u64 = 8;
const SPEED_TEST_URL: &str = "https://speed.cloudflare.com/__down?bytes=10000000";
const DEFAULT_DELAY_URL: &str = "https://www.gstatic.com/generate_204";
const UNLOCK_PROBE_TIMEOUT_SECS: u64 = 6;
const CHAIN_CANDIDATE_MAX: usize = 12;
const TARGET_REGIONS_PER_COUNTRY_MAX: usize = 2;
const TARGET_REGIONS_TOTAL_MAX: usize = 24;
const TARGET_NODES_TOTAL_MAX: usize = 16;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ServiceUnlockStatus {
    Unlocked,
    OriginalsOnly,
    Blocked,
    Unknown,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveExitDelayResult {
    pub active_node: Option<String>,
    pub country_code: Option<String>,
    pub delay_ms: Option<u32>,
    pub checked_at: DateTime<Utc>,
    pub error: Option<String>,
    #[serde(default)]
    pub consecutive_failures: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainProbeRequest {
    pub entry_id: String,
    pub exit_id: String,
    #[serde(default)]
    pub target_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainProbeResult {
    pub entry_id: String,
    pub exit_id: String,
    pub entry_ms: Option<u32>,
    pub hop_tcp_ms: Option<u32>,
    pub hop_tcp_note: Option<String>,
    pub chain_ms: Option<u32>,
    pub target_url: String,
    pub tested_at: DateTime<Utc>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChainFixedSlot {
    Entry,
    Exit,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainCandidatesProbeRequest {
    pub fixed_slot: ChainFixedSlot,
    pub fixed_node_id: String,
    pub candidate_ids: Vec<String>,
    #[serde(default)]
    pub target_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainCandidateLatency {
    pub node_id: String,
    pub chain_ms: Option<u32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainCandidatesProbeResult {
    pub fixed_slot: ChainFixedSlot,
    pub fixed_node_id: String,
    pub target_url: String,
    pub tested_at: DateTime<Utc>,
    pub results: Vec<ChainCandidateLatency>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TargetProbeScope {
    Regions,
    Nodes,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetRouteProbeRequest {
    pub target_url: String,
    pub scope: TargetProbeScope,
    #[serde(default)]
    pub region_code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetRegionLatency {
    pub region_code: String,
    pub best_ms: Option<u32>,
    pub best_node_id: Option<String>,
    pub best_node_name: Option<String>,
    pub tested_count: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetNodeLatency {
    pub node_id: String,
    pub node_name: String,
    pub region_code: Option<String>,
    pub delay_ms: Option<u32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetRouteProbeResult {
    pub target_url: String,
    pub tested_at: DateTime<Utc>,
    pub direct_ms: Option<u32>,
    pub direct_error: Option<String>,
    pub regions: Vec<TargetRegionLatency>,
    pub nodes: Vec<TargetNodeLatency>,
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

async fn wait_cancelled(flag: &AtomicBool, notify: &tokio::sync::Notify) {
    loop {
        let notified = notify.notified();
        if flag.load(Ordering::SeqCst) {
            return;
        }
        notified.await;
    }
}

async fn probe_direct_url_delay(
    target_url: &str,
    cancel: &AtomicBool,
    notify: &tokio::sync::Notify,
) -> Result<u32> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Vela-TargetProbe/0.1")
        .build()?;
    let started = Instant::now();
    tokio::select! {
        biased;
        _ = wait_cancelled(cancel, notify) => bail!("已取消目标测速"),
        res = client.get(target_url).header("Cache-Control", "no-store").send() => {
            res.context("直连目标失败")?;
            Ok(started.elapsed().as_millis().clamp(1, u32::MAX as u128) as u32)
        }
    }
}

impl AppInner {
    pub fn cancel_node_probe(&self) {
        self.node_probe_cancel.store(true, Ordering::SeqCst);
        self.node_probe_cancel_notify.notify_waiters();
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
            !node.is_direct(),
            "直连网卡节点不支持下载带宽测速与解锁探测"
        );
        anyhow::ensure!(
            state_snapshot.node_available(&node),
            "该节点所属订阅已停用，请先启用订阅后再探测"
        );
        let scan_running = self.scan.lock().await.running;
        let live_route = if !scan_running
            && !state_snapshot.direct_only
            && self.connection.lock().await.connected
        {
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
        let locked_physical = if network.external_tun {
            self.locked_physical_outbound_interface().await
        } else {
            None
        };
        network.ensure_probe_safe_for(locked_physical.as_deref())?;
        let ports = ProbePorts::allocate()?;
        let mut probe_state = state_snapshot;
        let requested = HashSet::from([node.id.as_str()]);
        probe_state.nodes = crate::nodes::probe_nodes(&probe_state, &requested)?;
        let probe_iface = locked_physical
            .clone()
            .or_else(|| probe_state.default_outbound_interface.clone())
            .or_else(|| network.outbound_interface.clone());
        let yaml = build_probe_config_with_interface(
            &probe_state,
            ports.proxy_port,
            ports.controller_port,
            &ports.secret,
            &self.runtime_dir,
            probe_iface.as_deref(),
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
            let _lane = tokio::select! {
                biased;
                _ = wait_cancelled(&self.node_probe_cancel, &self.node_probe_cancel_notify) => {
                    bail!("已取消测速");
                }
                guard = route.lock_lane() => guard,
            };
            route.select_global(&node_name).await?;
            let client = build_speed_client(&route)?;
            run_speed_download_with_notify(
                &client,
                SPEED_TEST_URL,
                &node_id,
                &node_name,
                SPEED_TEST_MAX_BYTES,
                Duration::from_secs(SPEED_TEST_TIMEOUT_SECS),
                &self.node_probe_cancel,
                Some(&self.node_probe_cancel_notify),
            )
            .await
        }
        .await;
        session.finish().await;
        if let Ok(ref res) = outcome {
            if !res.cancelled {
                self.telemetry_store.record_speed(res);
                self.telemetry_store.record_sample(
                    &res.node_id,
                    crate::telemetry_store::SampleKind::Speed,
                    res.error.is_none() && res.download_mbps.is_some(),
                    None,
                    res.error.as_deref(),
                );
                self.invalidate_catalogue();
            }
        }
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
            let _lane = tokio::select! {
                biased;
                _ = wait_cancelled(&self.node_probe_cancel, &self.node_probe_cancel_notify) => {
                    bail!("已取消解锁探测");
                }
                guard = route.lock_lane() => guard,
            };
            route.select_global(&node_name).await?;
            if self.node_probe_cancel.load(Ordering::SeqCst) {
                bail!("已取消解锁探测");
            }
            let client = build_unlock_client(&route)?;
            let services = tokio::select! {
                biased;
                _ = wait_cancelled(&self.node_probe_cancel, &self.node_probe_cancel_notify) => {
                    bail!("已取消解锁探测");
                }
                (chatgpt, claude, gemini, netflix, youtube) = async {
                    tokio::join!(
                        probe_chatgpt(&client),
                        probe_claude(&client),
                        probe_gemini(&client),
                        probe_netflix(&client),
                        probe_youtube(&client),
                    )
                } => vec![chatgpt, claude, gemini, netflix, youtube],
            };
            if self.node_probe_cancel.load(Ordering::SeqCst) {
                bail!("已取消解锁探测");
            }
            Ok(NodeUnlockResult {
                node_id: node_id.clone(),
                node_name: node_name.clone(),
                checked_at: Utc::now(),
                services,
            })
        }
        .await;
        session.finish().await;
        if let Ok(ref res) = outcome {
            self.telemetry_store.record_unlock(res);
            self.invalidate_catalogue();
        }
        outcome
    }

    pub async fn probe_chain_latency(
        self: &Arc<Self>,
        request: ChainProbeRequest,
    ) -> Result<ChainProbeResult> {
        let _lock = self
            .node_probe_lock
            .try_lock()
            .map_err(|_| anyhow!("已有测速或解锁检测正在运行，请等待完成或先取消"))?;
        self.node_probe_cancel.store(false, Ordering::SeqCst);

        let state_snapshot = self.data.read().await.clone();
        let fallback_url = state_snapshot
            .routing_strategy
            .clone()
            .normalized()
            .unwrap_or_default()
            .health_check_url;
        let target_url = normalize_probe_url(request.target_url.as_deref(), &fallback_url)?;
        let entry = state_snapshot
            .node(&request.entry_id)
            .ok_or_else(|| anyhow!("入口节点不存在"))?
            .clone();
        let exit = state_snapshot
            .node(&request.exit_id)
            .ok_or_else(|| anyhow!("落地节点不存在"))?
            .clone();
        anyhow::ensure!(
            !exit.is_direct(),
            "直连网卡节点不能作为链式代理的落地节点"
        );
        anyhow::ensure!(
            state_snapshot.node_available(&entry),
            "入口节点所属订阅已停用"
        );
        anyhow::ensure!(
            state_snapshot.node_available(&exit),
            "落地节点所属订阅已停用"
        );
        anyhow::ensure!(entry.id != exit.id, "入口不能与落地节点相同");
        anyhow::ensure!(
            !would_create_chain_cycle(&state_snapshot.nodes, &entry, &exit),
            "所选入口与落地节点会形成循环链路"
        );

        let synth_name = format!("__vela_chain_probe_{}", uuid::Uuid::new_v4().simple());
        let probe_state = build_chain_probe_state(
            &state_snapshot,
            &[(entry.clone(), exit.clone(), synth_name.clone())],
        )?;
        let (core, route) = self.start_ephemeral_probe_core(&probe_state).await?;
        let controller = route.controller_info();
        let client = mihomo_api::client()?;

        let outcome = async {
            if self.node_probe_cancel.load(Ordering::SeqCst) {
                bail!("已取消链路测速");
            }
            let entry_fut = mihomo_api::proxy_delay_with_url(
                &client,
                &controller,
                &entry.name,
                &target_url,
                5000,
            );
            let chain_fut = mihomo_api::proxy_delay_with_url(
                &client,
                &controller,
                &synth_name,
                &target_url,
                6000,
            );
            let (entry_res, chain_res) = tokio::select! {
                biased;
                _ = wait_cancelled(&self.node_probe_cancel, &self.node_probe_cancel_notify) => {
                    bail!("已取消链路测速");
                }
                pair = async { tokio::join!(entry_fut, chain_fut) } => pair,
            };
            if self.node_probe_cancel.load(Ordering::SeqCst) {
                bail!("已取消链路测速");
            }

            let (hop_tcp_ms, hop_tcp_note) = if is_udp_only_protocol(&exit.protocol) {
                (None, Some("UDP 协议，以全链路实测为准".to_string()))
            } else if entry_res.is_ok() {
                match route.select_global(&entry.name).await {
                    Ok(()) => {
                        let hop_res = tokio::select! {
                            biased;
                            _ = wait_cancelled(&self.node_probe_cancel, &self.node_probe_cancel_notify) => {
                                bail!("已取消链路测速");
                            }
                            res = measure_hop_tcp_via_proxy(
                                route.proxy_port(),
                                &exit.server,
                                exit.port,
                            ) => res,
                        };
                        match hop_res {
                            Ok(ms) => (Some(ms), None),
                            Err(err) => (None, Some(format!("TCP 握手探测失败：{err}"))),
                        }
                    }
                    Err(err) => (None, Some(format!("切换入口探测失败：{err}"))),
                }
            } else {
                (None, Some("入口节点未连通，已跳过跳点握手".to_string()))
            };

            let error = match (&entry_res, &chain_res) {
                (_, Ok(_)) => None,
                (Err(e), Err(_)) => Some(format!("入口节点不可达：{e}")),
                (Ok(_), Err(e)) => Some(format!("经入口连接落地失败：{e}")),
            };

            Ok(ChainProbeResult {
                entry_id: request.entry_id,
                exit_id: request.exit_id,
                entry_ms: entry_res.ok(),
                hop_tcp_ms,
                hop_tcp_note,
                chain_ms: chain_res.ok(),
                target_url,
                tested_at: Utc::now(),
                error,
            })
        }
        .await;

        core.stop().await;
        outcome
    }

    pub async fn probe_chain_candidates(
        self: &Arc<Self>,
        request: ChainCandidatesProbeRequest,
    ) -> Result<ChainCandidatesProbeResult> {
        let _lock = self
            .node_probe_lock
            .try_lock()
            .map_err(|_| anyhow!("已有测速或解锁检测正在运行，请等待完成或先取消"))?;
        self.node_probe_cancel.store(false, Ordering::SeqCst);

        let state_snapshot = self.data.read().await.clone();
        let fallback_url = state_snapshot
            .routing_strategy
            .clone()
            .normalized()
            .unwrap_or_default()
            .health_check_url;
        let target_url = normalize_probe_url(request.target_url.as_deref(), &fallback_url)?;
        let fixed = state_snapshot
            .node(&request.fixed_node_id)
            .ok_or_else(|| anyhow!("已选固定跳点不存在"))?
            .clone();
        anyhow::ensure!(
            !(request.fixed_slot == ChainFixedSlot::Exit && fixed.is_direct()),
            "直连网卡节点不能作为链式代理的落地节点"
        );
        anyhow::ensure!(
            state_snapshot.node_available(&fixed),
            "已选节点所属订阅已停用"
        );

        let mut seen = HashSet::new();
        let mut pairs: Vec<(ManagedNode, ManagedNode, String, String)> = Vec::new();
        for cand_id in request.candidate_ids {
            if pairs.len() >= CHAIN_CANDIDATE_MAX {
                break;
            }
            if !seen.insert(cand_id.clone()) || cand_id == fixed.id {
                continue;
            }
            let Some(cand) = state_snapshot.node(&cand_id).cloned() else {
                continue;
            };
            if !state_snapshot.node_available(&cand) {
                continue;
            }
            let (entry, exit) = match request.fixed_slot {
                ChainFixedSlot::Exit => (cand.clone(), fixed.clone()),
                ChainFixedSlot::Entry => (fixed.clone(), cand.clone()),
            };
            if exit.is_direct() || would_create_chain_cycle(&state_snapshot.nodes, &entry, &exit) {
                continue;
            }
            let synth = format!("__vela_chain_cand_{}", pairs.len());
            pairs.push((entry, exit, synth, cand_id));
        }

        if pairs.is_empty() {
            return Ok(ChainCandidatesProbeResult {
                fixed_slot: request.fixed_slot,
                fixed_node_id: request.fixed_node_id,
                target_url,
                tested_at: Utc::now(),
                results: Vec::new(),
            });
        }

        let config_pairs: Vec<(ManagedNode, ManagedNode, String)> = pairs
            .iter()
            .map(|(en, ex, synth, _)| (en.clone(), ex.clone(), synth.clone()))
            .collect();
        let probe_state = build_chain_probe_state(&state_snapshot, &config_pairs)?;
        let (core, route) = self.start_ephemeral_probe_core(&probe_state).await?;
        let controller = route.controller_info();
        let client = mihomo_api::client()?;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_source = &self.node_probe_cancel;

        let jobs = pairs
            .into_iter()
            .map(|(_, _, synth, cand_id)| {
                let client = client.clone();
                let controller = controller.clone();
                let target_url = target_url.clone();
                let cancel = Arc::clone(&cancel);
                async move {
                    if cancel.load(Ordering::SeqCst) || cancel_source.load(Ordering::SeqCst) {
                        cancel.store(true, Ordering::SeqCst);
                        return ChainCandidateLatency {
                            node_id: cand_id,
                            chain_ms: None,
                            error: Some("已取消".into()),
                        };
                    }
                    match mihomo_api::proxy_delay_with_url(
                        &client,
                        &controller,
                        &synth,
                        &target_url,
                        6000,
                    )
                    .await
                    {
                        Ok(ms) => ChainCandidateLatency {
                            node_id: cand_id,
                            chain_ms: Some(ms),
                            error: None,
                        },
                        Err(err) => ChainCandidateLatency {
                            node_id: cand_id,
                            chain_ms: None,
                            error: Some(format!("{err:#}")),
                        },
                    }
                }
            });

        let stream_outcome: Option<Vec<ChainCandidateLatency>> = tokio::select! {
            biased;
            _ = wait_cancelled(&self.node_probe_cancel, &self.node_probe_cancel_notify) => None,
            list = futures_util::stream::iter(jobs).buffer_unordered(6).collect::<Vec<_>>() => Some(list),
        };
        core.stop().await;

        let Some(mut results) = stream_outcome else {
            bail!("已取消候选链路测速");
        };
        if self.node_probe_cancel.load(Ordering::SeqCst) {
            bail!("已取消候选链路测速");
        }
        results.sort_by_key(|item| item.chain_ms.unwrap_or(u32::MAX));
        Ok(ChainCandidatesProbeResult {
            fixed_slot: request.fixed_slot,
            fixed_node_id: request.fixed_node_id,
            target_url,
            tested_at: Utc::now(),
            results,
        })
    }

    pub async fn probe_target_routes(
        self: &Arc<Self>,
        request: TargetRouteProbeRequest,
    ) -> Result<TargetRouteProbeResult> {
        let _lock = self
            .node_probe_lock
            .try_lock()
            .map_err(|_| anyhow!("已有测速或解锁检测正在运行，请等待完成或先取消"))?;
        self.node_probe_cancel.store(false, Ordering::SeqCst);

        let state_snapshot = self.data.read().await.clone();
        let target_url = normalize_probe_url(Some(&request.target_url), DEFAULT_DELAY_URL)?;
        let selected_nodes = select_target_probe_nodes(
            &state_snapshot,
            request.scope,
            request.region_code.as_deref(),
        );

        let live_controller =
            if !state_snapshot.direct_only && self.connection.lock().await.connected {
                self.runtime_controller.lock_recover().clone()
            } else {
                None
            };

        if live_controller.is_none() && selected_nodes.is_empty() {
            if self.node_probe_cancel.load(Ordering::SeqCst) {
                bail!("已取消目标测速");
            }
            let direct_res = probe_direct_url_delay(
                &target_url,
                &self.node_probe_cancel,
                &self.node_probe_cancel_notify,
            )
            .await;
            if self.node_probe_cancel.load(Ordering::SeqCst) {
                bail!("已取消目标测速");
            }
            return Ok(TargetRouteProbeResult {
                target_url,
                tested_at: Utc::now(),
                direct_ms: direct_res.as_ref().ok().copied(),
                direct_error: direct_res.err().map(|e| format!("{e:#}")),
                regions: Vec::new(),
                nodes: Vec::new(),
            });
        }

        let (ephemeral_core, controller) = if let Some(ctrl) = live_controller {
            (None, ctrl)
        } else {
            let mut probe_state = state_snapshot.clone();
            let requested: HashSet<&str> = selected_nodes.iter().map(|n| n.id.as_str()).collect();
            probe_state.nodes = crate::nodes::probe_nodes(&probe_state, &requested)?;
            let (core, route) = self.start_ephemeral_probe_core(&probe_state).await?;
            let ctrl = route.controller_info();
            (Some(core), ctrl)
        };

        let client = mihomo_api::client()?;
        let cancel_source = &self.node_probe_cancel;
        let cancel_notify = &self.node_probe_cancel_notify;

        let outcome = async {
            if cancel_source.load(Ordering::SeqCst) {
                bail!("已取消目标测速");
            }
            let direct_fut = mihomo_api::proxy_delay_with_url(
                &client,
                &controller,
                "DIRECT",
                &target_url,
                5000,
            );
            let node_jobs = selected_nodes.iter().cloned().map(|node| {
                let client = client.clone();
                let controller = controller.clone();
                let target_url = target_url.clone();
                async move {
                    let region_code = node
                        .geo
                        .as_ref()
                        .map(|g| g.country_code.to_ascii_uppercase());
                    if cancel_source.load(Ordering::SeqCst) {
                        return TargetNodeLatency {
                            node_id: node.id,
                            node_name: node.name,
                            region_code,
                            delay_ms: None,
                            error: Some("已取消".into()),
                        };
                    }
                    match mihomo_api::proxy_delay_with_url(
                        &client,
                        &controller,
                        &node.name,
                        &target_url,
                        5000,
                    )
                    .await
                    {
                        Ok(ms) => TargetNodeLatency {
                            node_id: node.id,
                            node_name: node.name,
                            region_code,
                            delay_ms: Some(ms),
                            error: None,
                        },
                        Err(err) => TargetNodeLatency {
                            node_id: node.id,
                            node_name: node.name,
                            region_code,
                            delay_ms: None,
                            error: Some(format!("{err:#}")),
                        },
                    }
                }
            });

            let (direct_res, mut node_results) = tokio::select! {
                biased;
                _ = wait_cancelled(cancel_source, cancel_notify) => {
                    bail!("已取消目标测速");
                }
                pair = async {
                    tokio::join!(
                        direct_fut,
                        futures_util::stream::iter(node_jobs)
                            .buffer_unordered(8)
                            .collect::<Vec<_>>()
                    )
                } => pair,
            };

            if cancel_source.load(Ordering::SeqCst) {
                bail!("已取消目标测速");
            }

            node_results.sort_by_key(|item| item.delay_ms.unwrap_or(u32::MAX));
            let regions = aggregate_target_regions(&node_results);

            Ok(TargetRouteProbeResult {
                target_url,
                tested_at: Utc::now(),
                direct_ms: direct_res.as_ref().ok().copied(),
                direct_error: direct_res.err().map(|e| format!("{e:#}")),
                regions,
                nodes: node_results,
            })
        }
        .await;

        if let Some(core) = ephemeral_core {
            core.stop().await;
        }
        outcome
    }

    async fn start_ephemeral_probe_core(
        self: &Arc<Self>,
        probe_state: &StoredState,
    ) -> Result<(ProbeCore, ProbeRoute)> {
        let core_path = self
            .core_path()
            .ok_or_else(|| anyhow!("找不到内置 Mihomo 内核"))?;
        let network = self.network_diagnostics().await?;
        let locked_physical = if network.external_tun {
            self.locked_physical_outbound_interface().await
        } else {
            None
        };
        network.ensure_probe_safe_for(locked_physical.as_deref())?;
        let ports = ProbePorts::allocate()?;
        let probe_iface = locked_physical
            .clone()
            .or_else(|| probe_state.default_outbound_interface.clone())
            .or_else(|| network.outbound_interface.clone());
        let yaml = build_probe_config_with_interface(
            probe_state,
            ports.proxy_port,
            ports.controller_port,
            &ports.secret,
            &self.runtime_dir,
            probe_iface.as_deref(),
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
        Ok((core, route))
    }
}

pub(crate) fn normalize_probe_url(raw: Option<&str>, fallback: &str) -> Result<String> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty());
    let candidate = match trimmed {
        Some(value) if value.contains("://") => value.to_string(),
        Some(value) => format!("https://{value}"),
        None => fallback.trim().to_string(),
    };
    anyhow::ensure!(candidate.len() <= 512, "测速目标 URL 过长");
    let parsed = url::Url::parse(&candidate).context("请输入有效的 http:// 或 https:// 测速目标")?;
    anyhow::ensure!(
        matches!(parsed.scheme(), "http" | "https"),
        "仅支持 http:// 或 https:// 测速目标"
    );
    anyhow::ensure!(parsed.host_str().is_some(), "测速目标缺少有效域名或主机");
    Ok(parsed.to_string())
}

fn is_udp_only_protocol(protocol: &str) -> bool {
    matches!(
        protocol.trim().to_ascii_lowercase().as_str(),
        "hysteria" | "hysteria2" | "hy2" | "tuic" | "wireguard" | "wg" | "masque"
    )
}

fn would_create_chain_cycle(nodes: &[ManagedNode], entry: &ManagedNode, exit: &ManagedNode) -> bool {
    let by_name: HashMap<&str, &ManagedNode> =
        nodes.iter().map(|n| (n.name.as_str(), n)).collect();
    let mut visited = HashSet::new();
    let mut current: Option<&ManagedNode> = Some(entry);
    while let Some(node) = current {
        if node.name == exit.name {
            return true;
        }
        if !visited.insert(node.name.as_str()) {
            return true;
        }
        current = node
            .proxy
            .get("dialer-proxy")
            .and_then(|v| v.as_str())
            .and_then(|dep| by_name.get(dep).copied());
    }
    false
}

pub(crate) fn build_chain_probe_state(
    state: &StoredState,
    pairs: &[(ManagedNode, ManagedNode, String)],
) -> Result<StoredState> {
    let mut base_ids: HashSet<&str> = HashSet::new();
    for (entry, _, _) in pairs {
        base_ids.insert(entry.id.as_str());
    }
    let mut nodes = if base_ids.is_empty() {
        Vec::new()
    } else {
        crate::nodes::probe_nodes(state, &base_ids)?
    };
    for (entry, exit, synth_name) in pairs {
        let mut cloned = exit.clone();
        cloned.id = format!("probe-{}", synth_name);
        cloned.name = synth_name.clone();
        if let Some(map) = cloned.proxy.as_mapping_mut() {
            map.insert(
                serde_yaml::Value::String("name".into()),
                serde_yaml::Value::String(synth_name.clone()),
            );
            map.insert(
                serde_yaml::Value::String("dialer-proxy".into()),
                serde_yaml::Value::String(entry.name.clone()),
            );
            map.remove(serde_yaml::Value::String("interface-name".into()));
        }
        nodes.push(cloned);
    }
    let mut probe_state = state.clone();
    probe_state.nodes = nodes;
    Ok(probe_state)
}

async fn measure_hop_tcp_via_proxy(proxy_port: u16, host: &str, port: u16) -> Result<u32> {
    let host_trimmed = host.trim();
    anyhow::ensure!(!host_trimmed.is_empty() && port > 0, "落地地址无效");
    let authority = if host_trimmed.contains(':') && !host_trimmed.starts_with('[') {
        format!("[{host_trimmed}]:{port}")
    } else {
        format!("{host_trimmed}:{port}")
    };
    let req = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: close\r\n\r\n"
    );
    let started = Instant::now();
    let result = tokio::time::timeout(Duration::from_secs(5), async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", proxy_port))
            .await
            .context("连接本地探测代理失败")?;
        stream
            .write_all(req.as_bytes())
            .await
            .context("发送 CONNECT 请求失败")?;
        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        reader
            .read_line(&mut status_line)
            .await
            .context("读取代理 CONNECT 响应失败")?;
        let ok = status_line
            .split_whitespace()
            .nth(1)
            .is_some_and(|code| code == "200");
        anyhow::ensure!(ok, "入口连接落地返回：{}", status_line.trim());
        Ok::<u32, anyhow::Error>(started.elapsed().as_millis().max(1) as u32)
    })
    .await
    .context("连接超时（5s）")??;
    Ok(result)
}

pub(crate) fn select_target_probe_nodes(
    state: &StoredState,
    scope: TargetProbeScope,
    region_code: Option<&str>,
) -> Vec<ManagedNode> {
    let mut available: Vec<ManagedNode> = state
        .nodes
        .iter()
        .filter(|n| state.node_available(n) && n.probe_error.is_none())
        .cloned()
        .collect();
    if available.is_empty() {
        available = state
            .nodes
            .iter()
            .filter(|n| state.node_available(n))
            .cloned()
            .collect();
    }
    available.sort_by(|a, b| {
        a.latency_ms
            .unwrap_or(u32::MAX)
            .cmp(&b.latency_ms.unwrap_or(u32::MAX))
            .then_with(|| a.name.cmp(&b.name))
    });

    match scope {
        TargetProbeScope::Regions => {
            let mut per_region: HashMap<String, usize> = HashMap::new();
            let mut picked = Vec::new();
            for node in available.into_iter().filter(|n| !n.is_direct()) {
                let Some(code) = node
                    .geo
                    .as_ref()
                    .map(|g| g.country_code.to_ascii_uppercase())
                else {
                    continue;
                };
                let count = per_region.entry(code).or_insert(0);
                if *count >= TARGET_REGIONS_PER_COUNTRY_MAX {
                    continue;
                }
                *count += 1;
                picked.push(node);
                if picked.len() >= TARGET_REGIONS_TOTAL_MAX {
                    break;
                }
            }
            picked
        }
        TargetProbeScope::Nodes => {
            let filter_upper = region_code
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_uppercase);
            available
                .into_iter()
                .filter(|n| {
                    if let Some(ref want) = filter_upper {
                        !n.is_direct()
                            && n.geo
                                .as_ref()
                                .is_some_and(|g| g.country_code.eq_ignore_ascii_case(want))
                    } else {
                        true
                    }
                })
                .take(TARGET_NODES_TOTAL_MAX)
                .collect()
        }
    }
}

pub(crate) fn aggregate_target_regions(nodes: &[TargetNodeLatency]) -> Vec<TargetRegionLatency> {
    let mut by_region: HashMap<String, TargetRegionLatency> = HashMap::new();
    for item in nodes {
        let Some(ref code) = item.region_code else {
            continue;
        };
        let entry = by_region
            .entry(code.clone())
            .or_insert_with(|| TargetRegionLatency {
                region_code: code.clone(),
                best_ms: None,
                best_node_id: None,
                best_node_name: None,
                tested_count: 0,
                error: None,
            });
        entry.tested_count += 1;
        if let Some(ms) = item.delay_ms {
            if entry.best_ms.is_none_or(|cur| ms < cur) {
                entry.best_ms = Some(ms);
                entry.best_node_id = Some(item.node_id.clone());
                entry.best_node_name = Some(item.node_name.clone());
                entry.error = None;
            }
        } else if entry.best_ms.is_none() && entry.error.is_none() {
            entry.error = item.error.clone();
        }
    }
    let mut out: Vec<TargetRegionLatency> = by_region.into_values().collect();
    out.sort_by(|a, b| {
        a.best_ms
            .unwrap_or(u32::MAX)
            .cmp(&b.best_ms.unwrap_or(u32::MAX))
            .then_with(|| a.region_code.cmp(&b.region_code))
    });
    out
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

#[cfg(test)]
pub(crate) async fn run_speed_download(
    client: &reqwest::Client,
    url: &str,
    node_id: &str,
    node_name: &str,
    max_bytes: u64,
    max_duration: Duration,
    cancel: &AtomicBool,
) -> Result<NodeSpeedResult> {
    run_speed_download_with_notify(
        client,
        url,
        node_id,
        node_name,
        max_bytes,
        max_duration,
        cancel,
        None,
    )
    .await
}

async fn run_speed_download_with_notify(
    client: &reqwest::Client,
    url: &str,
    node_id: &str,
    node_name: &str,
    max_bytes: u64,
    max_duration: Duration,
    cancel: &AtomicBool,
    cancel_notify: Option<&tokio::sync::Notify>,
) -> Result<NodeSpeedResult> {
    let started = Instant::now();
    let deadline = started + max_duration;
    let send_fut = tokio::time::timeout(
        max_duration,
        client.get(url).header("Cache-Control", "no-store").send(),
    );
    let send_result = if let Some(notify) = cancel_notify {
        tokio::select! {
            biased;
            _ = wait_cancelled(cancel, notify) => None,
            res = send_fut => Some(res),
        }
    } else {
        Some(send_fut.await)
    };
    let response = match send_result {
        None => {
            return Ok(NodeSpeedResult {
                node_id: node_id.into(),
                node_name: node_name.into(),
                download_mbps: None,
                bytes_read: 0,
                elapsed_ms: started.elapsed().as_millis() as u64,
                tested_at: Utc::now(),
                source: "Cloudflare 10 MB".into(),
                cancelled: true,
                error: Some("已取消测速".into()),
            });
        }
        Some(Ok(Ok(resp))) => resp,
        Some(Ok(Err(err))) => {
            let was_cancelled = cancel.load(Ordering::SeqCst);
            return Ok(NodeSpeedResult {
                node_id: node_id.into(),
                node_name: node_name.into(),
                download_mbps: None,
                bytes_read: 0,
                elapsed_ms: started.elapsed().as_millis() as u64,
                tested_at: Utc::now(),
                source: "Cloudflare 10 MB".into(),
                cancelled: was_cancelled,
                error: Some(if was_cancelled {
                    "已取消测速".into()
                } else {
                    format!("连接测速目标失败：{err}")
                }),
            });
        }
        Some(Err(_)) => {
            let was_cancelled = cancel.load(Ordering::SeqCst);
            return Ok(NodeSpeedResult {
                node_id: node_id.into(),
                node_name: node_name.into(),
                download_mbps: None,
                bytes_read: 0,
                elapsed_ms: started.elapsed().as_millis() as u64,
                tested_at: Utc::now(),
                source: "Cloudflare 10 MB".into(),
                cancelled: was_cancelled,
                error: Some(if was_cancelled {
                    "已取消测速".into()
                } else {
                    "测速连接超时".into()
                }),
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
        let chunk_outcome = if let Some(notify) = cancel_notify {
            tokio::select! {
                biased;
                _ = wait_cancelled(cancel, notify) => None,
                next = tokio::time::timeout(remaining, stream.next()) => Some(next),
            }
        } else {
            Some(tokio::time::timeout(remaining, stream.next()).await)
        };
        match chunk_outcome {
            None => {
                cancelled = true;
                break;
            }
            Some(Ok(Some(Ok(chunk)))) => {
                let take = (chunk.len() as u64).min(max_bytes - bytes_read);
                bytes_read = bytes_read.saturating_add(take);
            }
            Some(Ok(Some(Err(err)))) => {
                if cancel.load(Ordering::SeqCst) {
                    cancelled = true;
                } else {
                    stream_error = Some(format!("读取测速流中断：{err}"));
                }
                break;
            }
            Some(Ok(None)) => break,
            Some(Err(_)) => {
                if cancel.load(Ordering::SeqCst) {
                    cancelled = true;
                }
                break;
            }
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

    #[test]
    fn probe_url_normalization_and_chain_clone_logic_enforce_safety() {
        assert_eq!(
            normalize_probe_url(Some("openai.com"), DEFAULT_DELAY_URL).unwrap(),
            "https://openai.com/"
        );
        assert_eq!(
            normalize_probe_url(Some("https://api.github.com/zen"), DEFAULT_DELAY_URL).unwrap(),
            "https://api.github.com/zen"
        );
        assert_eq!(
            normalize_probe_url(None, DEFAULT_DELAY_URL).unwrap(),
            DEFAULT_DELAY_URL
        );
        assert!(normalize_probe_url(Some("ftp://example.com"), DEFAULT_DELAY_URL).is_err());

        assert!(is_udp_only_protocol("hysteria2"));
        assert!(is_udp_only_protocol("TUIC"));
        assert!(is_udp_only_protocol("wireguard"));
        assert!(!is_udp_only_protocol("vless"));
        assert!(!is_udp_only_protocol("ss"));

        let mut state = StoredState::default();
        let make_node = |id: &str, name: &str, cc: &str, latency: u32, dialer: Option<&str>| {
            let mut proxy = serde_yaml::Mapping::new();
            proxy.insert("name".into(), name.into());
            proxy.insert("type".into(), "ss".into());
            proxy.insert("server".into(), "1.2.3.4".into());
            proxy.insert("port".into(), 443.into());
            proxy.insert("cipher".into(), "aes-128-gcm".into());
            proxy.insert("password".into(), "secret".into());
            proxy.insert("interface-name".into(), "en0".into());
            if let Some(d) = dialer {
                proxy.insert("dialer-proxy".into(), d.into());
            }
            ManagedNode {
                id: id.into(),
                name: name.into(),
                protocol: "ss".into(),
                server: "1.2.3.4".into(),
                port: 443,
                subscription_id: None,
                manual: true,
                proxy: serde_yaml::Value::Mapping(proxy),
                geo: Some(crate::models::GeoInfo {
                    ip: "203.0.113.1".into(),
                    country_code: cc.into(),
                    country: cc.into(),
                    region: None,
                    city: None,
                    asn: None,
                    organization: None,
                    source: "test".into(),
                    checked_at: Utc::now(),
                }),
                latency_ms: Some(latency),
                checked_at: Some(Utc::now()),
                probe_error: None,
            }
        };
        let n_hk = make_node("hk1", "HK-1", "HK", 30, None);
        let n_jp1 = make_node("jp1", "JP-1", "JP", 55, None);
        let n_jp2 = make_node("jp2", "JP-2", "JP", 70, None);
        let n_jp3 = make_node("jp3", "JP-3", "JP", 90, None);
        let n_us = make_node("us1", "US-1", "US", 150, Some("HK-1"));
        state.nodes = vec![n_hk.clone(), n_jp1.clone(), n_jp2.clone(), n_jp3.clone(), n_us.clone()];

        // Cycle check: using US-1 (which depends on HK-1) as entry into HK-1 would cycle.
        assert!(would_create_chain_cycle(&state.nodes, &n_us, &n_hk));
        assert!(!would_create_chain_cycle(&state.nodes, &n_hk, &n_jp1));

        // Cloned chain probe node injects dialer-proxy & strips interface-name.
        let built = build_chain_probe_state(
            &state,
            &[(n_hk.clone(), n_jp1.clone(), "__vela_chain_probe_0".into())],
        )
        .unwrap();
        let synth = built
            .nodes
            .iter()
            .find(|n| n.name == "__vela_chain_probe_0")
            .unwrap();
        assert_eq!(synth.proxy["dialer-proxy"].as_str(), Some("HK-1"));
        assert!(synth.proxy.get("interface-name").is_none());

        // Target probe selects at most 2 fastest nodes per region.
        let picked = select_target_probe_nodes(&state, TargetProbeScope::Regions, None);
        let jp_picked = picked
            .iter()
            .filter(|n| n.geo.as_ref().is_some_and(|g| g.country_code == "JP"))
            .count();
        assert_eq!(jp_picked, 2);

        // Region aggregation picks fastest node per region & sorts regions ascending.
        let agg = aggregate_target_regions(&[
            TargetNodeLatency {
                node_id: "us1".into(),
                node_name: "US-1".into(),
                region_code: Some("US".into()),
                delay_ms: Some(180),
                error: None,
            },
            TargetNodeLatency {
                node_id: "jp2".into(),
                node_name: "JP-2".into(),
                region_code: Some("JP".into()),
                delay_ms: Some(95),
                error: None,
            },
            TargetNodeLatency {
                node_id: "jp1".into(),
                node_name: "JP-1".into(),
                region_code: Some("JP".into()),
                delay_ms: Some(62),
                error: None,
            },
        ]);
        assert_eq!(agg[0].region_code, "JP");
        assert_eq!(agg[0].best_ms, Some(62));
        assert_eq!(agg[0].best_node_id.as_deref(), Some("jp1"));
        assert_eq!(agg[1].region_code, "US");
    }
}
