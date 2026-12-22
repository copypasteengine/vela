mod connection;
mod core_lifecycle;
mod network;
#[cfg(test)]
mod review_tests;
mod routing;
mod rules;
mod scan;
mod subscriptions;
#[cfg(test)]
use scan::reconcile_scan_results;
pub(crate) use subscriptions::{
    build_imported_rules, merge_refreshed_subscription_rules, subscription_rule_note,
};
#[cfg(test)]
use routing::prepare_routing_change;

use crate::config::{
    build_probe_config, build_probe_config_with_interface, nodes_for_region, validate_for_connect,
};
use crate::core::{ProbeCore, ProbePorts};
use crate::core_manager;
use crate::geo::{check_direct_exit, check_exit_via_proxy, probe_node};
use crate::helper;
use crate::local_core::{self, LocalCore};
use crate::manual::parsed_from_manual;
use crate::mihomo_api::{self, ControllerInfo};
use crate::models::{
    ActionResult, ConnectionMode, ConnectionState, ConnectionsSnapshot, DefaultExitMode,
    DefaultFallback, GeoInfo, ManagedNode, ManualNodeInput, RegionPinInput, RouteRule,
    RoutingPolicy, RuleInput, RuleListItem, RulePage, RuleQuery, RuleSourceFilter, ScanState,
    SelectRegionInput, StoredState, StrategyExitSnapshot, StrategyExitView, SubscriptionInput,
    SubscriptionSource, TargetKind, ThemePreference,
};
use crate::nodes::{
    apply_geo, build_manual_node, build_manual_nodes, build_subscription_nodes, stable_id,
};
use crate::state::AppInner;
use crate::sync_util::{MutexExt, RwLockExt};
use crate::subscription::{
    ParsedSubscription, ParsedSubscriptionRule, parse_share_links, read_subscription_bundle,
};
use crate::system_proxy;
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::{Instant, sleep};
use uuid::Uuid;
use vela_ipc::HelperCommand;

struct ExitCheckContext {
    revision: u64,
    session_id: Option<DateTime<Utc>>,
    proxy_port: u16,
    probe_port: u16,
    expected_country: Option<String>,
}

impl ExitCheckContext {
    fn is_current(&self, revision: u64, connection: &ConnectionState) -> bool {
        self.revision == revision
            && connection.connected
            && connection.started_at == self.session_id
            && connection.proxy_port == Some(self.proxy_port)
    }
}

fn attributed_exit_node<'a>(before: Option<&'a str>, after: Option<&str>) -> Option<&'a str> {
    before.filter(|name| Some(*name) == after)
}

fn restricted_connection(chains: &[String], mode: DefaultExitMode) -> bool {
    mode == DefaultExitMode::Region
        || chains
            .iter()
            .any(|name| name.starts_with("REGION-") || name.starts_with("NODE-"))
}

impl AppInner {
    pub(crate) async fn subscription_proxy_port(&self) -> Option<u16> {
        let connection = self.connection.lock().await;
        connection
            .connected
            .then_some(connection.proxy_port)
            .flatten()
    }

    pub async fn network_diagnostics(
        &self,
    ) -> Result<crate::network_diagnostics::NetworkDiagnostics> {
        #[cfg(test)]
        if let Some(report) = &self.network_fixture {
            self.set_cached_os_outbound_interface(report.outbound_interface.clone());
            return Ok(report.clone());
        }
        let (pid, tun, interfaces, port, allow_lan) = self.network_diagnostic_target().await;
        let report =
            crate::network_diagnostics::inspect(pid, tun, &interfaces, port, allow_lan).await?;
        self.set_cached_os_outbound_interface(report.outbound_interface.clone());
        self.connection.lock().await.clear_network_check_warning();
        Ok(report)
    }

    pub(crate) async fn own_tun_interface_names(&self) -> Vec<String> {
        let (tun, pid) = {
            let data = self.data.read().await;
            let connection = self.connection.lock().await;
            (
                connection.connected && data.connection_mode == ConnectionMode::Tun,
                connection.core_pid,
            )
        };
        if tun && pid.is_some() {
            crate::helper::ping(&self.helper_token)
                .await
                .map(|status| status.tun_interfaces)
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    }

    pub async fn list_network_interfaces(
        &self,
        refresh: bool,
    ) -> Result<Vec<crate::network_interfaces::NetworkInterfaceView>> {
        const TTL: Duration = Duration::from_secs(4);
        if !refresh {
            if let Some((captured_at, list)) = self.network_interfaces_cache.lock_recover().as_ref()
            {
                if captured_at.elapsed() < TTL {
                    return Ok(list.clone());
                }
            }
        }
        let own_tun = self.own_tun_interface_names().await;
        let fake_ip_net = self.data.read().await.dns.effective_fake_ip_net();
        let list =
            crate::network_interfaces::list_network_interfaces(&own_tun, Some(fake_ip_net)).await?;
        if let Some(default_iface) = list.iter().find(|item| item.is_default).map(|item| item.name.clone()) {
            self.set_cached_os_outbound_interface(Some(default_iface));
        }
        *self.network_interfaces_cache.lock_recover() =
            Some((std::time::Instant::now(), list.clone()));
        Ok(list)
    }

    pub(crate) async fn locked_physical_outbound_interface(&self) -> Option<String> {
        let configured = self.data.read().await.default_outbound_interface.clone()?;
        let own_tun = self.own_tun_interface_names().await;
        let interfaces = self.list_network_interfaces(true).await.ok()?;
        crate::network_interfaces::resolve_locked_physical_interface(
            Some(&configured),
            &interfaces,
            &own_tun,
        )
    }

    async fn network_diagnostic_target(&self) -> (Option<u32>, bool, Vec<String>, u16, bool) {
        let (pid, tun, port, allow_lan) = {
            let data = self.data.read().await;
            let connection = self.connection.lock().await;
            let port = if connection.connected {
                connection.proxy_port.unwrap_or(data.proxy_port)
            } else {
                data.proxy_port
            };
            (
                connection.core_pid,
                connection.connected && data.connection_mode == ConnectionMode::Tun,
                port,
                data.allow_lan,
            )
        };
        let interfaces = if tun && pid.is_some() {
            crate::helper::ping(&self.helper_token)
                .await
                .map(|status| status.tun_interfaces)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        (pid, tun, interfaces, port, allow_lan)
    }

    pub(crate) async fn ensure_not_scanning(&self) -> Result<()> {
        if self.scan.lock().await.running {
            bail!("节点检测正在进行，请等待完成或取消后再修改设置");
        }
        Ok(())
    }

    pub(crate) async fn prepare_user_edit(&self) -> Result<()> {
        let _guard = self.lock_config_after_background_scan().await?;
        self.ensure_not_scanning().await
    }

    pub(crate) fn effective_routing_state(&self, data: &StoredState) -> StoredState {
        let mut state = data.clone();
        state.geoip_unavailable = !crate::geodata::path(&self.data_dir).is_file();
        state.block_unavailable_regions = false;
        state.node_stability_scores = self
            .telemetry_store
            .stability_map()
            .into_iter()
            .filter_map(|(id, summary)| summary.score.map(|score| (id, score)))
            .collect();
        state
    }

    pub async fn connections(&self) -> Result<ConnectionsSnapshot> {
        let cached = self.kernel_status.lock_recover().connections.clone();
        Ok(cached.unwrap_or_else(|| ConnectionsSnapshot {
            connected: false,
            session_id: None,
            updated_at: Utc::now(),
            upload_total: 0,
            download_total: 0,
            memory_bytes: None,
            active_count: 0,
            lead_connection: None,
            connections: Vec::new(),
            recent_closed: Vec::new(),
            process_stats: Vec::new(),
            host_stats: Vec::new(),
            interface_stats: Vec::new(),
        }))
    }

    pub async fn strategy_exits(
        &self,
        rule_ids: Option<Vec<String>>,
    ) -> Result<StrategyExitSnapshot> {
        let (data, connected, controller) = {
            let data = self.data.read().await.clone();
            let connected = self.connection.lock().await.connected;
            let controller = self.runtime_controller.lock_recover().clone();
            (data, connected, controller)
        };
        let has_default =
            data.default_exit_mode == DefaultExitMode::Auto || data.selected_region.is_some();
        let paused = self.runtime_rule_pause_reasons(&data);
        let routing_suspended = data.global_proxy || data.direct_only;
        let selected_ids = rule_ids.map(|ids| ids.into_iter().collect::<HashSet<_>>());
        let mut default_exit = StrategyExitView {
            rule_id: None,
            group_name: (has_default && !data.direct_only).then(|| "PIN-CURRENT".to_string()),
            active_node: None,
            country_code: None,
            last_verified_ip: None,
            last_verified_at: None,
            delay_ms: None,
            error: if data.direct_only {
                Some("全部直连模式下未启用".into())
            } else {
                (!has_default).then(|| "尚未选择默认出口".to_string())
            },
        };
        let mut rules = data
            .rules
            .iter()
            .filter(|rule| {
                selected_ids
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&rule.id))
            })
            .map(|rule| {
                let group_name = if paused.contains_key(&rule.id) || routing_suspended {
                    None
                } else {
                    crate::config::rule_runtime_group_name(&data, rule)
                };
                let error = paused.get(&rule.id).cloned();
                StrategyExitView {
                    rule_id: Some(rule.id.clone()),
                    group_name,
                    active_node: None,
                    country_code: None,
                    last_verified_ip: None,
                    last_verified_at: None,
                    delay_ms: None,
                    error,
                }
            })
            .collect::<Vec<_>>();

        if !connected {
            if has_default {
                default_exit.error = Some("内核未连接".into());
            }
            for rule in &mut rules {
                if rule.group_name.is_some() && rule.error.is_none() {
                    rule.error = Some("内核未连接".into());
                }
            }
            return Ok(StrategyExitSnapshot {
                connected,
                default_exit,
                rules,
            });
        }

        let controller = controller.ok_or_else(|| anyhow!("内核控制器尚未就绪"))?;
        let client = mihomo_api::client()?;
        let groups = default_exit
            .group_name
            .iter()
            .chain(rules.iter().filter_map(|rule| rule.group_name.as_ref()))
            .cloned()
            .collect::<Vec<_>>();
        let proxies = mihomo_api::proxy_paths(&client, &controller, groups).await?;
        let fake_ip_net = data.dns.effective_fake_ip_net();
        let needs_iface_check = data.nodes.iter().any(|node| node.is_direct())
            || data
                .rules
                .iter()
                .any(|rule| data.effective_rule_interface(rule).is_some());
        let active_interfaces = if needs_iface_check {
            let own_tun = self.own_tun_interface_names().await;
            tokio::task::spawn_blocking(move || {
                crate::network_interfaces::active_interface_names(&own_tun, Some(fake_ip_net))
            })
            .await
            .unwrap_or_default()
        } else {
            HashSet::new()
        };
        let rule_nic_index = crate::config::RuleNicIndex::new(&data);
        if has_default {
            fill_strategy_exit(
                &mut default_exit,
                &proxies,
                &data,
                &active_interfaces,
                &rule_nic_index,
            );
        }
        for rule in &mut rules {
            fill_strategy_exit(rule, &proxies, &data, &active_interfaces, &rule_nic_index);
        }
        let rules_with_nic: HashSet<&str> = data
            .rules
            .iter()
            .filter(|rule| data.effective_rule_interface(rule).is_some())
            .map(|rule| rule.id.as_str())
            .collect();
        let runtime_delays = default_exit
            .active_node
            .as_deref()
            .zip(default_exit.delay_ms)
            .into_iter()
            .chain(rules.iter().filter_map(|rule| {
                if rule
                    .rule_id
                    .as_deref()
                    .is_some_and(|id| rules_with_nic.contains(id))
                {
                    return None;
                }
                rule.active_node.as_deref().zip(rule.delay_ms)
            }))
            .collect::<Vec<_>>();
        if !runtime_delays.is_empty() {
            self.sync_runtime_node_latencies(&runtime_delays).await;
        }
        Ok(StrategyExitSnapshot {
            connected,
            default_exit,
            rules,
        })
    }

    pub(crate) async fn sync_runtime_node_latencies(&self, updates: &[(&str, u32)]) -> bool {
        if updates.is_empty() {
            return false;
        }
        // Keep in-memory node latency fresh without breaking pending preview/restore baselines or scan state.
        // Drop each guard sequentially before acquiring data.write() to preserve lock ordering with snapshot().
        if self.pending_subscription.lock().await.is_some()
            || self.pending_restore.lock().await.is_some()
            || self.scan.lock().await.running
        {
            return false;
        }
        let updated = {
            let mut data_guard = self.data.write().await;
            let data = &mut *data_guard;
            let enabled_subs = data
                .subscriptions
                .iter()
                .filter(|s| s.enabled)
                .map(|s| s.id.as_str())
                .collect::<HashSet<_>>();
            let mut updated = false;
            for &(node_name, delay_ms) in updates {
                if delay_ms == 0
                    || node_name.eq_ignore_ascii_case("DIRECT")
                    || node_name.eq_ignore_ascii_case("REJECT")
                {
                    continue;
                }
                if let Some(node) = data.nodes.iter_mut().find(|n| {
                    n.name == node_name
                        && !n.is_direct()
                        && n.probe_error.is_none()
                        && n.subscription_id
                            .as_deref()
                            .is_none_or(|id| enabled_subs.contains(id))
                }) {
                    if node.latency_ms != Some(delay_ms) {
                        node.latency_ms = Some(delay_ms);
                        updated = true;
                    }
                }
            }
            updated
        };
        if updated {
            self.invalidate_catalogue();
        }
        updated
    }

    pub async fn probe_active_exit_delay(&self) -> Result<crate::node_probe::ActiveExitDelayResult> {
        let (connected, direct_only, controller, check_url, nodes_snapshot) = {
            let data = self.data.read().await;
            let connected = self.connection.lock().await.connected;
            let controller = self.runtime_controller.lock_recover().clone();
            let check_url = data
                .routing_strategy
                .clone()
                .normalized()
                .unwrap_or_default()
                .health_check_url;
            (
                connected,
                data.direct_only,
                controller,
                check_url,
                data.nodes.clone(),
            )
        };
        if !connected || direct_only {
            return Ok(crate::node_probe::ActiveExitDelayResult {
                active_node: None,
                country_code: None,
                delay_ms: None,
                checked_at: Utc::now(),
                error: Some(if !connected {
                    "内核未连接".into()
                } else {
                    "当前为全部直连模式".into()
                }),
                consecutive_failures: 0,
            });
        }
        let controller = controller.ok_or_else(|| anyhow!("内核控制器尚未就绪"))?;
        let client = mihomo_api::client()?;
        let proxies =
            mihomo_api::proxy_paths(&client, &controller, vec!["PIN-CURRENT".to_string()]).await?;
        let Some(exit) = proxies.group_exit("PIN-CURRENT") else {
            return Ok(crate::node_probe::ActiveExitDelayResult {
                active_node: None,
                country_code: None,
                delay_ms: None,
                checked_at: Utc::now(),
                error: Some("尚未解析到当前默认出口节点".into()),
                consecutive_failures: 0,
            });
        };
        let node_name = exit.node;
        if node_name.eq_ignore_ascii_case("REJECT") {
            return Ok(crate::node_probe::ActiveExitDelayResult {
                active_node: Some(node_name),
                country_code: None,
                delay_ms: None,
                checked_at: Utc::now(),
                error: Some("当前出口处于拦截状态".into()),
                consecutive_failures: 0,
            });
        }
        let matched_node = nodes_snapshot.iter().find(|n| n.name == node_name);
        let node_id = matched_node.map(|n| n.id.clone());
        let country_code = matched_node
            .and_then(|n| n.geo.as_ref().map(|g| g.country_code.to_ascii_uppercase()));
        let checked_at = Utc::now();
        match mihomo_api::proxy_delay_with_url(&client, &controller, &node_name, &check_url, 4000)
            .await
        {
            Ok(delay_ms) => {
                if let Some(id) = node_id.as_deref() {
                    self.telemetry_store.record_sample(
                        id,
                        crate::telemetry_store::SampleKind::ExitProbe,
                        true,
                        Some(delay_ms),
                        None,
                    );
                }
                self.sync_runtime_node_latencies(&[(&node_name, delay_ms)]).await;
                Ok(crate::node_probe::ActiveExitDelayResult {
                    active_node: Some(node_name),
                    country_code,
                    delay_ms: Some(delay_ms),
                    checked_at,
                    error: None,
                    consecutive_failures: 0,
                })
            }
            Err(error) => {
                let err_msg = format!("{error:#}");
                let consecutive_failures = if let Some(id) = node_id.as_deref() {
                    self.telemetry_store.record_sample(
                        id,
                        crate::telemetry_store::SampleKind::ExitProbe,
                        false,
                        None,
                        Some(&err_msg),
                    );
                    self.telemetry_store
                        .stability_for(id)
                        .map(|s| s.consecutive_failures)
                        .unwrap_or(0)
                } else {
                    0
                };
                Ok(crate::node_probe::ActiveExitDelayResult {
                    active_node: Some(node_name),
                    country_code,
                    delay_ms: exit.delay_ms,
                    checked_at,
                    error: Some(err_msg),
                    consecutive_failures,
                })
            }
        }
    }

    pub async fn refresh_direct_exit(&self) -> Result<()> {
        let revision = self.exit_check_revision.load(Ordering::SeqCst);
        let should_refresh = {
            let connected = self.connection.lock().await.connected;
            let data = self.data.read().await;
            !connected
                || data.direct_only
                || (data.fallback == DefaultFallback::Direct && !data.global_proxy)
        };
        if !should_refresh {
            return Ok(());
        }
        let geo = check_direct_exit().await?;
        let still_applies = {
            let connected = self.connection.lock().await.connected;
            let data = self.data.read().await;
            !connected
                || data.direct_only
                || (data.fallback == DefaultFallback::Direct && !data.global_proxy)
        };
        if still_applies && self.exit_check_revision.load(Ordering::SeqCst) == revision {
            *self.direct_exit.lock_recover() = Some(geo);
        }
        Ok(())
    }

    async fn invalidate_exit_check(&self) {
        self.exit_check_revision.fetch_add(1, Ordering::SeqCst);
        let mut connection = self.connection.lock().await;
        connection.exit_geo = None;
        connection.exit_checking = false;
        connection.exit_error = None;
    }

    async fn active_default_node(&self) -> Option<String> {
        let controller = self.runtime_controller.lock_recover().clone()?;
        crate::mihomo_api::proxy_paths(
            &crate::mihomo_api::client().ok()?,
            &controller,
            ["PIN-CURRENT".into()],
        )
        .await
        .ok()?
        .group_exit("PIN-CURRENT")
        .map(|exit| exit.node)
    }

    pub async fn refresh_network_exit(self: &Arc<Self>) -> Result<()> {
        // Serialize probes, but let configuration changes invalidate an in-flight result.
        let _check = self.exit_check_lock.lock().await;
        let context = {
            let _config = self.config_apply.lock().await;
            let data = self.data.read().await;
            let mut connection = self.connection.lock().await;
            if connection.starting {
                bail!("正在连接，连接后将自动核验出口");
            }
            if connection.connected {
                let proxy_port = connection
                    .proxy_port
                    .ok_or_else(|| anyhow!("本地代理端口尚未就绪"))?;
                connection.exit_checking = true;
                connection.exit_error = None;
                let probe_port = self.runtime_exit_probe_port.load(Ordering::SeqCst);
                anyhow::ensure!(probe_port != 0, "出口核验通道尚未就绪");
                Some(ExitCheckContext {
                    revision: self.exit_check_revision.load(Ordering::SeqCst),
                    session_id: connection.started_at,
                    proxy_port,
                    probe_port,
                    expected_country: (!data.direct_only
                        && data.default_exit_mode == DefaultExitMode::Region)
                        .then(|| data.selected_region.clone())
                        .flatten(),
                })
            } else {
                None
            }
        };
        let Some(context) = context else {
            return self.refresh_direct_exit().await;
        };
        let mut before_node = self.active_default_node().await;
        let mut after_node;
        let mut result;
        // Retry once when the core changes the selected route during the lookup.
        // Never attribute an ambiguous response to both nodes (or a whole region).
        let mut attempts = 0;
        loop {
            let source = self
                .data
                .read()
                .await
                .nodes
                .iter()
                .find(|node| Some(&node.name) == before_node.as_ref())
                .and_then(|node| node.geo.as_ref().map(|geo| geo.source.clone()));
            result = check_exit_via_proxy(
                &format!("http://127.0.0.1:{}", context.probe_port),
                source.as_deref(),
            )
            .await;
            after_node = self.active_default_node().await;
            if (before_node == after_node
                && (after_node.is_some() || context.expected_country.is_none()))
                || attempts == 1
            {
                break;
            }
            before_node = after_node;
            attempts += 1;
        }
        self.apply_network_exit_outcome(&context, before_node, after_node, result)
            .await
    }

    async fn apply_network_exit_outcome(
        self: &Arc<Self>,
        context: &ExitCheckContext,
        before_node: Option<String>,
        after_node: Option<String>,
        result: Result<GeoInfo>,
    ) -> Result<()> {
        let attributed = attributed_exit_node(before_node.as_deref(), after_node.as_deref());
        let config_guard = self.config_apply.lock().await;
        let mut connection = self.connection.lock().await;
        if !context.is_current(self.exit_check_revision.load(Ordering::SeqCst), &connection) {
            bail!("连接或路由已变更，正在重新核验出口");
        }
        connection.exit_checking = false;
        if (context.expected_country.is_some() || before_node != after_node) && attributed.is_none()
        {
            connection.exit_geo = None;
            connection.exit_error =
                Some("核验期间出口发生切换，出口结果暂未确认，请稍后刷新".into());
            bail!("核验结果无法归属到稳定节点，未暂停任何节点");
        }
        let result = match result {
            Ok(actual) => {
                if let Some(expected) = context.expected_country.as_deref() {
                    if !expected.eq_ignore_ascii_case(&actual.country_code) {
                        let reason = format!(
                            "当前出口已变为 {}（{}），与所选地区 {} 不符，已暂停相关节点并安排复核；无同地区候选时阻断",
                            actual.country_code, actual.ip, expected,
                        );
                        drop(connection);
                        let (ids, has_fallback) = {
                            let data = self.data.read().await;
                            let ids = data
                                .nodes
                                .iter()
                                .filter(|n| attributed == Some(n.name.as_str()))
                                .map(|n| n.id.clone())
                                .collect::<Vec<_>>();
                            let has_fallback = !data.direct_only
                                && crate::config::nodes_for_region(&data, expected)
                                    .iter()
                                    .any(|n| !ids.contains(&n.id))
                                && data
                                    .region_pins
                                    .get(&expected.to_ascii_uppercase())
                                    .is_none_or(|pinned_id| !ids.contains(pinned_id));
                            (ids, has_fallback)
                        };
                        self.quarantine_nodes_locked(&ids, &reason).await;
                        let mut queue = self.verification_queue.lock().await;
                        for id in ids {
                            if !queue.contains(&id) {
                                queue.push_front(id);
                            }
                        }
                        drop(queue);
                        self.maintenance_notify.notify_one();
                        let mut connection = self.connection.lock().await;
                        if connection.connected && connection.started_at == context.session_id {
                            connection.exit_geo = None;
                            connection.exit_error = Some(reason.clone());
                        }
                        drop(connection);
                        if has_fallback {
                            // Re-check the fallback route instead of leaving the
                            // overview stuck on the previous exit result.
                            self.trigger_exit_check();
                        }
                        bail!("{reason}");
                    }
                }
                connection.exit_geo = Some(actual);
                connection.exit_error = None;
                if connection.warning.as_deref().is_some_and(|warning| {
                    warning.starts_with("出口信息暂未更新")
                        || warning.starts_with("网络变化后")
                        || warning.starts_with("网络变化：")
                        || warning.starts_with("网络恢复：")
                }) {
                    connection.warning = None;
                }
                Ok(())
            }
            Err(error) => {
                connection.exit_geo = None;
                let detail = error.to_string();
                let summary = detail
                    .strip_prefix("无法验证当前出口归属地：")
                    .or_else(|| detail.strip_prefix("无法验证当前出口归属地"))
                    .unwrap_or(&detail)
                    .trim_start_matches(['：', ' ']);
                connection.warning = Some(if summary.starts_with('（') {
                    format!("出口信息暂未更新{summary}")
                } else {
                    format!("出口信息暂未更新：{summary}")
                });
                connection.exit_error = Some(detail);
                Err(error)
            }
        };
        let verified_node = result
            .is_ok()
            .then(|| connection.exit_geo.clone())
            .flatten();
        drop(connection);
        if let (Some(geo), Some(name)) = (verified_node, attributed) {
            let confirmed = geo.clone();
            // Auto permits country changes for the default exit, but old
            // region-constrained streams/groups must be retired first.
            let changed_id = self
                .data
                .read()
                .await
                .nodes
                .iter()
                .find(|node| node.name == name)
                .filter(|node| {
                    node.geo.as_ref().is_some_and(|old| {
                        !old.country_code.eq_ignore_ascii_case(&geo.country_code)
                    })
                })
                .map(|node| node.id.clone());
            if let Some(id) = &changed_id {
                if !self
                    .quarantine_nodes_locked(&[id.clone()], "出口地区已变化")
                    .await
                {
                    return result;
                }
            }
            let mut data = self.data.write().await;
            if let Some(node) = data.nodes.iter_mut().find(|node| node.name == name) {
                let latency = node.latency_ms;
                apply_geo(node, Some(geo), latency, Utc::now());
                node.probe_error = None;
            }
            drop(data);
            let _ = self.persist().await;
            if changed_id.is_some() {
                match self.reload_runtime_config().await {
                    Err(error) => {
                        self.connection.lock().await.warning =
                            Some(format!("节点已更新，但代理配置未应用：{error}"));
                    }
                    Ok(()) => {
                        // reload_runtime_config invalidates pending exit data.
                        // Restore the result just confirmed and refresh it in
                        // the background so the overview does not regress to
                        // "waiting for verification".
                        let mut connection = self.connection.lock().await;
                        connection.exit_geo = Some(confirmed);
                        connection.exit_error = None;
                        connection.exit_checking = false;
                        drop(connection);
                        self.trigger_exit_check();
                    }
                }
            }
        }
        self.refresh_routing_warning().await;
        drop(config_guard);
        result
    }

    pub fn start_direct_exit_monitor(self: &Arc<Self>) {
        let inner = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            loop {
                let should_refresh = {
                    let connected = inner.connection.lock().await.connected;
                    let data = inner.data.read().await;
                    !connected
                        || data.direct_only
                        || (data.fallback == DefaultFallback::Direct && !data.global_proxy)
                };
                if should_refresh {
                    let _ = inner.refresh_direct_exit().await;
                }
                sleep(Duration::from_secs(300)).await;
            }
        });
    }

    pub async fn close_connection(&self, id: String, session: DateTime<Utc>) -> Result<()> {
        let _guard = self.config_apply.lock().await;
        let connection = self.connection.lock().await;
        if !connection.connected || connection.started_at != Some(session) {
            bail!("连接会话已变化，请查看当前连接后再试");
        }
        drop(connection);
        let controller = self
            .runtime_controller
            .lock_recover()
            .clone()
            .ok_or_else(|| anyhow!("内核控制器未就绪"))?;
        mihomo_api::close_connection(&mihomo_api::client()?, &controller, &id).await
    }

    async fn apply_connection_changes_locked(self: &Arc<Self>) -> Result<()> {
        let connect_revision = self.connect_revision.load(Ordering::SeqCst);
        let connected = {
            let connection = self.connection.lock().await;
            connection.connected
        };
        if !connected {
            return Ok(());
        }
        match self.reload_runtime_config().await {
            Ok(()) => {
                {
                    let mut connection = self.connection.lock().await;
                    if connection.warning.as_deref().is_some_and(|warning| {
                        warning.starts_with("配置热更新失败")
                            || warning.starts_with("节点已更新，但代理配置")
                    }) {
                        connection.warning = None;
                    }
                }
                self.trigger_exit_check();
                Ok(())
            }
            Err(hot_error) => {
                let _ = self.disconnect_locked().await;
                self.connect_locked_at(connect_revision)
                    .await
                    .map_err(|reconnect_error| {
                        anyhow!("配置热更新失败（{hot_error}），自动重连也失败：{reconnect_error}")
                    })?;
                let mut connection = self.connection.lock().await;
                connection.warning = Some(format!("配置热更新失败，已自动重建连接：{hot_error}"));
                Ok(())
            }
        }
    }

    fn trigger_exit_check(self: &Arc<Self>) {
        let checker = Arc::clone(self);
        tokio::spawn(async move {
            let _ = checker.refresh_network_exit().await;
            let (connected, direct_only, fallback_direct) = {
                let data = checker.data.read().await;
                let connected = checker.connection.lock().await.connected;
                (
                    connected,
                    data.direct_only,
                    data.fallback == DefaultFallback::Direct && !data.global_proxy,
                )
            };
            if connected && (direct_only || fallback_direct) {
                let _ = checker.refresh_direct_exit().await;
            }
        });
    }

    fn start_heartbeat(self: &Arc<Self>) {
        // An old sleeping task must never become active again after a reconnect.
        let revision = self.heartbeat_revision.fetch_add(1, Ordering::SeqCst) + 1;
        let connection_revision = self.connect_revision.load(Ordering::SeqCst);
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            let mut tick = 1u32;
            let mut closed_checks = 0u8;
            let mut active_node = None;
            let mut sampled = false;
            let mut pending_exit_check = false;
            let mut last_exit_check = Instant::now();
            inner.network_events.take();
            let mut fingerprint = network::fingerprint().await.ok();
            let mut network =
                network::NetworkWatch::new(std::time::SystemTime::now(), fingerprint.clone());
            let mut pending_network = None;
            while inner.heartbeat_revision.load(Ordering::SeqCst) == revision {
                let _ = helper::request_async(
                    inner.helper_token.clone(),
                    HelperCommand::Heartbeat,
                    Duration::from_secs(4),
                )
                .await;
                if inner.heartbeat_revision.load(Ordering::SeqCst) != revision {
                    break;
                }
                // Detect automatic url-test changes promptly; a healthy node
                // may have changed country since its last full verification.
                let controller = inner.runtime_controller.lock_recover().clone();
                let proxies =
                    if let (Some(controller), Ok(client)) = (controller, mihomo_api::client()) {
                        if inner.data.read().await.direct_only {
                            None
                        } else {
                            mihomo_api::proxy_paths(&client, &controller, ["PIN-CURRENT".into()])
                                .await
                                .ok()
                        }
                    } else {
                        None
                    };
                let current_node = proxies
                    .as_ref()
                    .and_then(|p| p.group_exit("PIN-CURRENT"))
                    .map(|exit| exit.node);
                if inner.heartbeat_revision.load(Ordering::SeqCst) != revision {
                    break;
                }
                #[cfg(target_os = "windows")]
                if tick % 6 == 0 {
                    let own_tun = {
                        let data = inner.data.read().await;
                        let connection = inner.connection.lock().await;
                        connection.connected && data.connection_mode == ConnectionMode::Tun
                    };
                    match crate::network_diagnostics::inspect_windows_routes(own_tun).await {
                        Ok(network) if network.external_tun => {
                            let mode = inner.data.read().await.connection_mode;
                            let locked_physical = inner.locked_physical_outbound_interface().await;
                            match network.ensure_connect_safe_for(mode, locked_physical.as_deref()) {
                                Ok(coexist_note) => {
                                    if inner.heartbeat_revision.load(Ordering::SeqCst) == revision {
                                        inner.connection.lock().await.warning = coexist_note;
                                    }
                                }
                                Err(_) => {
                                    let _config = inner.config_apply.lock().await;
                                    if inner.heartbeat_revision.load(Ordering::SeqCst) == revision {
                                        inner
                                            .handle_connection_lost(&format!(
                                                "检测到其他 TUN / VPN 接管，已断开以避免出口被转发：{}",
                                                network.warning().unwrap_or_default()
                                            ))
                                            .await;
                                    }
                                    break;
                                }
                            }
                        }
                        Err(error)
                            if inner.heartbeat_revision.load(Ordering::SeqCst) == revision =>
                        {
                            inner.record_network_event(&format!(
                                "Windows 后台路由检查失败：{error:#}"
                            ));
                            inner.connection.lock().await.warning =
                                Some(format!("网络冲突检查未完成：{error:#}"));
                        }
                        Ok(_) if inner.heartbeat_revision.load(Ordering::SeqCst) == revision => {
                            inner.connection.lock().await.clear_network_check_warning();
                        }
                        _ => {}
                    }
                }
                pending_exit_check |=
                    sampled && current_node.is_some() && current_node != active_node;
                // A reload can invalidate the measured exit without changing
                // the selected node. Recover it on the same bounded schedule,
                // rather than displaying "waiting" until the next hourly check.
                {
                    let connection = inner.connection.lock().await;
                    pending_exit_check |= connection.connected
                        && !connection.exit_checking
                        && connection.exit_geo.is_none()
                        && connection.exit_error.is_none();
                }
                sampled = true;
                let periodic = {
                    let data = inner.data.read().await;
                    data.maintenance.verification_enabled
                        && last_exit_check.elapsed()
                            >= Duration::from_secs(
                                u64::from(data.maintenance.verification_minutes) * 60,
                            )
                };
                if periodic
                    || (pending_exit_check && last_exit_check.elapsed() >= Duration::from_secs(30))
                {
                    inner.trigger_exit_check();
                    last_exit_check = Instant::now();
                    pending_exit_check = false;
                }
                if let Some(proxies) = &proxies {
                    inner.schedule_active_verification(proxies).await;
                }
                active_node = current_node;
                tick = tick.wrapping_add(1);
                tokio::select! {
                    _ = sleep(Duration::from_secs(10)) => {},
                    _ = inner.network_events.changed.notified() => { sleep(Duration::from_millis(750)).await; }
                }
                if inner.heartbeat_revision.load(Ordering::SeqCst) != revision {
                    break;
                }
                if !inner.connection.lock().await.connected {
                    break;
                }
                let signals = inner.network_events.take();
                if signals != 0 || tick % 6 == 0 || network.settling() {
                    fingerprint = network::fingerprint().await.ok();
                }
                if signals & crate::network_events::WAKE != 0 {
                    pending_network = Some("系统已从睡眠恢复，正在检查连接");
                }
                pending_network = network
                    .observe(std::time::SystemTime::now(), fingerprint.clone())
                    .or(pending_network);
                if let Some(reason) = pending_network {
                    match inner
                        .recover_network_change(connection_revision, revision, reason)
                        .await
                    {
                        Ok(network::Recovery::Refreshed) => {
                            // Reloading TUN/DNS can generate our own route events.
                            // Establish the post-recovery baseline before observing again.
                            fingerprint = network::fingerprint().await.ok();
                            network = network::NetworkWatch::new(
                                std::time::SystemTime::now(),
                                fingerprint.clone(),
                            );
                            pending_network = None;
                            closed_checks = 0;
                        }
                        Ok(network::Recovery::Deferred) => continue,
                        Ok(network::Recovery::Restarted | network::Recovery::Cancelled) => break,
                        Err(error) => {
                            let _config = inner.config_apply.lock().await;
                            if inner.ensure_connect_current(connection_revision).is_ok()
                                && inner.heartbeat_revision.load(Ordering::SeqCst) == revision
                            {
                                inner
                                    .handle_connection_lost(&format!(
                                        "网络恢复未完成：{error}；请检查网络后手动连接"
                                    ))
                                    .await;
                            }
                            break;
                        }
                    }
                }
                if network.settling() {
                    continue;
                }
                let proxy_port = inner.runtime_proxy_port.load(Ordering::SeqCst);
                let system_mode =
                    inner.data.read().await.connection_mode == ConnectionMode::SystemProxy;
                if proxy_port != 0 && system_mode {
                    let data_dir = inner.data_dir.clone();
                    let ownership = tokio::task::spawn_blocking(move || {
                        system_proxy::verify_active(proxy_port, &data_dir)
                    })
                    .await;
                    if inner.heartbeat_revision.load(Ordering::SeqCst) != revision {
                        break;
                    }
                    match ownership {
                        Ok(Ok(Some(change))) => {
                            let _config = inner.config_apply.lock().await;
                            if inner.heartbeat_revision.load(Ordering::SeqCst) == revision {
                                inner
                                    .handle_connection_lost(&format!(
                                        "{change}；Vela 已停止接管，保留当前系统代理设置"
                                    ))
                                    .await;
                            }
                            break;
                        }
                        Ok(Ok(None)) => {
                            let mut connection = inner.connection.lock().await;
                            if inner.heartbeat_revision.load(Ordering::SeqCst) != revision {
                                break;
                            }
                            if connection
                                .warning
                                .as_deref()
                                .is_some_and(|warning| warning.starts_with("系统代理检查未完成"))
                            {
                                connection.warning = None;
                            }
                        }
                        failure => {
                            let detail = match failure {
                                Ok(Err(error)) => error.to_string(),
                                Err(error) => error.to_string(),
                                _ => unreachable!(),
                            };
                            let mut connection = inner.connection.lock().await;
                            if inner.heartbeat_revision.load(Ordering::SeqCst) != revision {
                                break;
                            }
                            connection.warning =
                                Some(format!("系统代理检查未完成：{detail}；将自动重试"));
                        }
                    }
                }
                if proxy_port != 0 && local_core::port_is_closed(proxy_port) {
                    closed_checks += 1;
                    if closed_checks >= 2 {
                        let _config = inner.config_apply.lock().await;
                        if inner.heartbeat_revision.load(Ordering::SeqCst) == revision {
                            inner
                                .handle_connection_lost("代理内核已退出，连接已自动断开")
                                .await;
                        }
                        break;
                    }
                } else {
                    closed_checks = 0;
                }
            }
        });
    }

    fn record_network_event(&self, reason: &str) {
        if let Ok(mut log) = vela_runtime::logs::RotatingLog::open(
            &self.runtime_dir.join("network-events.log"),
            vela_runtime::logs::DEFAULT_POLICY,
        ) {
            let _ = log.append(format!("[{}] {reason}\n", Utc::now().to_rfc3339()).as_bytes());
        }
    }

    pub(crate) async fn handle_connection_lost(&self, reason: &str) {
        self.record_network_event(reason);
        let cleanup_error = self.cleanup_runtime().await.err();
        let mut connection = self.connection.lock().await;
        let installed = connection.helper_installed;
        let outdated = connection.helper_outdated;
        let version = connection.helper_version.clone();
        *connection = ConnectionState {
            connected: false,
            starting: false,
            helper_installed: installed,
            helper_outdated: outdated,
            helper_version: version,
            core_pid: None,
            proxy_port: None,
            started_at: None,
            exit_geo: None,
            exit_checking: false,
            exit_error: None,
            upload_bps: None,
            download_bps: None,
            traffic_checked_at: None,
            error: Some(match cleanup_error {
                Some(cleanup) => format!("{reason}；清理未完成：{cleanup}"),
                None => reason.to_string(),
            }),
            warning: None,
            routing_warning: None,
        };
    }
}


fn fill_strategy_exit(
    view: &mut StrategyExitView,
    proxies: &mihomo_api::ProxiesResponse,
    data: &StoredState,
    active_interfaces: &HashSet<String>,
    rule_nic_index: &crate::config::RuleNicIndex<'_>,
) {
    let Some(group_name) = view.group_name.as_deref() else {
        return;
    };
    let Some(exit) = proxies.group_exit(group_name) else {
        view.error = Some("内核尚未选出可用节点".into());
        return;
    };
    view.active_node = Some(exit.node.clone());
    view.delay_ms = exit.delay_ms;
    if exit.node == "REJECT" {
        view.error = Some("当前策略没有可用的已核验节点，流量已阻断".into());
        return;
    }
    let (node, rule_iface) = match rule_nic_index.resolve(&exit.node, data) {
        Some(crate::config::ResolvedRuntimeProxy::RuleDirect { iface }) => {
            view.active_node = None;
            view.delay_ms = None;
            if let Some(iface) = iface {
                if !active_interfaces.is_empty() && !active_interfaces.contains(iface) {
                    view.error = Some(format!("规则指定网卡「{iface}」当前未检测到在线状态"));
                }
            }
            return;
        }
        Some(crate::config::ResolvedRuntimeProxy::RuleClonedNode { node, iface }) => {
            let Some(node) = node else {
                view.error = Some("内核节点不在当前配置中".into());
                return;
            };
            view.active_node = Some(node.name.clone());
            (node, iface)
        }
        None => {
            let Some(node) = data.nodes.iter().find(|node| node.name == exit.node) else {
                view.error = Some("内核节点不在当前配置中".into());
                return;
            };
            (node, None)
        }
    };
    if node.is_direct() {
        let effective_iface = rule_iface.or_else(|| data.effective_node_interface(node));
        if let Some(iface) = effective_iface {
            if !active_interfaces.is_empty() && !active_interfaces.contains(iface) {
                view.error = Some(format!("绑定网卡「{iface}」当前未检测到在线状态"));
            }
        }
        return;
    }
    let Some(geo) = node.geo.as_ref() else {
        view.error = Some("当前节点缺少核验记录".into());
        return;
    };
    view.country_code = Some(geo.country_code.to_ascii_uppercase());
    view.last_verified_ip = Some(geo.ip.clone());
    view.error = node.probe_error.clone();
    view.last_verified_at = Some(if node.probe_error.is_none() {
        node.checked_at.unwrap_or(geo.checked_at)
    } else {
        geo.checked_at
    });
    if view.error.is_none() {
        let (entry, _) = crate::network_interfaces::resolve_entry_hop(node, data);
        if let Some(iface) = rule_iface.or_else(|| data.effective_node_interface(entry)) {
            if !active_interfaces.is_empty() && !active_interfaces.contains(iface) {
                view.error = Some(format!("绑定网卡「{iface}」当前未检测到在线状态"));
            }
        }
    }
}

pub(crate) fn process_name(process: &str, path: &str) -> Option<String> {
    let process = process.trim();
    if !process.is_empty() {
        return Some(process.to_string());
    }
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .map(str::to_string)
}

pub(crate) fn join_host_port(host: &str, port: &str) -> String {
    if host.is_empty() {
        return port.to_string();
    }
    if port.is_empty() {
        return host.to_string();
    }
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(test)]
mod tests {
    use super::{ExitCheckContext, build_imported_rules};

    #[test]
    fn process_names_support_windows_paths_without_changing_explicit_names() {
        assert_eq!(
            super::process_name("", r"C:\Program Files\Browser\browser.exe").as_deref(),
            Some("browser.exe")
        );
        assert_eq!(
            super::process_name("", "/usr/bin/curl").as_deref(),
            Some("curl")
        );
        assert_eq!(
            super::process_name("Browser", "/ignored/path").as_deref(),
            Some("Browser")
        );
    }
    use crate::models::{
        ConnectionState, MatchType, RouteRule, RuleTarget, StoredState, TargetKind,
    };
    use crate::subscription::ParsedSubscriptionRule;
    use std::collections::HashMap;

    #[test]
    fn successful_network_check_clears_only_its_own_warning() {
        let mut connection = ConnectionState::default();
        connection.warning = Some("网络冲突检查未完成：Windows 网络冲突检查超时".into());
        connection.clear_network_check_warning();
        assert!(connection.warning.is_none());
        connection.warning = Some("配置热更新失败，已自动重建连接".into());
        connection.clear_network_check_warning();
        assert_eq!(
            connection.warning.as_deref(),
            Some("配置热更新失败，已自动重建连接")
        );
    }

    #[test]
    fn switching_or_unknown_routes_cannot_quarantine_multiple_nodes() {
        assert_eq!(super::attributed_exit_node(Some("a"), Some("a")), Some("a"));
        for (before, after) in [
            (Some("a"), Some("b")),
            (None, Some("b")),
            (Some("a"), None),
            (None, None),
        ] {
            assert_eq!(super::attributed_exit_node(before, after), None);
        }
    }

    #[test]
    fn exit_check_rejects_previous_route_even_when_proxy_port_is_unchanged() {
        let connection = ConnectionState {
            connected: true,
            started_at: Some(chrono::Utc::now()),
            proxy_port: Some(17890),
            ..ConnectionState::default()
        };
        let check = ExitCheckContext {
            revision: 3,
            session_id: connection.started_at,
            proxy_port: 17890,
            expected_country: Some("US".into()),
            probe_port: 17891,
        };
        assert!(check.is_current(3, &connection));
        // A region/pin/routing change reloads the same core on the same local port.
        assert!(!check.is_current(4, &connection));
    }

    #[test]
    fn exit_check_cannot_update_or_disconnect_a_new_session_on_the_same_port() {
        let mut connection = ConnectionState {
            connected: true,
            started_at: Some(chrono::Utc::now()),
            proxy_port: Some(17890),
            ..ConnectionState::default()
        };
        let check = ExitCheckContext {
            revision: 1,
            session_id: connection.started_at,
            proxy_port: 17890,
            expected_country: Some("US".into()),
            probe_port: 17891,
        };
        connection.connected = false;
        assert!(!check.is_current(1, &connection));
        connection.connected = true;
        connection.started_at = connection
            .started_at
            .map(|at| at + chrono::Duration::seconds(1));
        assert!(!check.is_current(1, &connection));
    }

    fn scanned_node(id: &str, country: &str, latency: u32) -> crate::models::ManagedNode {
        let mut node = crate::nodes::build_manual_node(
            crate::subscription::ParsedProxy {
                name: id.into(),
                protocol: "ss".into(),
                server: "example.com".into(),
                port: 443,
                proxy: serde_yaml::Value::Mapping(serde_yaml::Mapping::new()),
            },
            &[],
            None,
        );
        node.id = id.into();
        crate::nodes::apply_geo(
            &mut node,
            Some(crate::models::GeoInfo {
                ip: "203.0.113.1".into(),
                country_code: country.into(),
                country: country.into(),
                city: None,
                region: None,
                asn: None,
                organization: None,
                source: "test".into(),
                checked_at: chrono::Utc::now(),
            }),
            Some(latency),
            chrono::Utc::now(),
        );
        node
    }

    #[test]
    fn routing_change_rejects_deleting_a_used_region_before_modifying_data() {
        let state = StoredState {
            nodes: vec![scanned_node("us", "US", 10), scanned_node("cn", "CN", 20)],
            selected_region: Some("US".into()),
            rules: vec![RouteRule {
                no_resolve: None,
                id: "local".into(),
                match_type: MatchType::Domain,
                value: "example.com".into(),
                target: RuleTarget::region("CN"),
                outbound_interface: None,
                enabled: true,
                subscription_id: None,
            }],
            ..StoredState::default()
        };
        let result = super::prepare_routing_change(&state, true, |next| {
            next.nodes.retain(|node| node.id != "cn");
            Ok(())
        });
        assert!(result.unwrap_err().to_string().contains("CN"));
        assert_eq!(state.nodes.len(), 2);
        let offline = super::prepare_routing_change(&state, false, |next| {
            next.nodes.retain(|node| node.id != "cn");
            Ok(())
        })
        .unwrap();
        assert_eq!(offline.nodes.len(), 1);
        assert_eq!(offline.rules.len(), 1);
    }

    #[test]
    fn removing_a_dialer_is_rejected_even_while_disconnected() {
        let dialer = scanned_node("us", "US", 10);
        let mut dependent = scanned_node("cn", "CN", 20);
        dependent.proxy["dialer-proxy"] = dialer.name.clone().into();
        let state = StoredState {
            nodes: vec![dialer, dependent],
            ..StoredState::default()
        };
        let error = super::prepare_routing_change(&state, false, |next| {
            next.nodes.retain(|node| node.id != "us");
            Ok(())
        })
        .unwrap_err();
        assert!(error.to_string().contains("前置代理"));
        assert_eq!(state.nodes.len(), 2);
    }

    #[test]
    fn routing_change_cleans_node_references_but_protects_the_active_default() {
        let state = StoredState {
            nodes: vec![scanned_node("us", "US", 10), scanned_node("cn", "CN", 20)],
            selected_region: Some("US".into()),
            region_pins: std::collections::BTreeMap::from([("CN".into(), "cn".into())]),
            rules: vec![RouteRule {
                no_resolve: None,
                id: "local".into(),
                match_type: MatchType::Domain,
                value: "example.com".into(),
                target: RuleTarget {
                    kind: TargetKind::Node,
                    value: Some("cn".into()),
                },
                outbound_interface: None,
                enabled: true,
                subscription_id: None,
            }],
            ..StoredState::default()
        };
        let next = super::prepare_routing_change(&state, true, |next| {
            next.nodes.retain(|node| node.id != "cn");
            Ok(())
        })
        .unwrap();
        assert!(next.rules.is_empty());
        assert!(next.region_pins.is_empty());
        assert!(
            super::prepare_routing_change(&state, true, |next| {
                next.nodes.retain(|node| node.id != "us");
                Ok(())
            })
            .is_err()
        );
    }

    #[test]
    fn failed_scan_preserves_region_and_pin_intent_without_switching_country() {
        let mut failed = scanned_node("us", "US", 20);
        failed.geo = None;
        failed.latency_ms = None;
        let mut data = crate::models::StoredState {
            nodes: vec![failed, scanned_node("de", "DE", 60)],
            selected_region: Some("US".into()),
            region_pins: std::collections::BTreeMap::from([("US".into(), "us".into())]),
            ..crate::models::StoredState::default()
        };
        super::reconcile_scan_results(&mut data);
        assert_eq!(data.selected_region.as_deref(), Some("US"));
        assert_eq!(data.region_pins.get("US").map(String::as_str), Some("us"));
        assert!(crate::config::validate_for_connect(&data).is_err());
    }

    #[test]
    fn scan_results_keep_valid_default_and_fixed_exit() {
        let mut data = crate::models::StoredState {
            nodes: vec![scanned_node("us", "US", 90), scanned_node("de", "DE", 20)],
            selected_region: Some("US".into()),
            region_pins: std::collections::BTreeMap::from([("US".into(), "us".into())]),
            ..crate::models::StoredState::default()
        };
        super::reconcile_scan_results(&mut data);
        assert_eq!(data.selected_region.as_deref(), Some("US"));
        assert_eq!(data.region_pins.get("US").map(String::as_str), Some("us"));
    }

    #[test]
    fn imported_rule_ids_are_stable_and_keep_disabled_state() {
        let parsed = vec![ParsedSubscriptionRule {
            no_resolve: false,
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget {
                kind: TargetKind::Default,
                value: None,
            },
        }];
        let (initial, invalid) = build_imported_rules("sub-1", &parsed, &HashMap::new());
        assert_eq!(invalid, 0);
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].subscription_id.as_deref(), Some("sub-1"));
        let previous = HashMap::from([(initial[0].id.clone(), false)]);
        let (refreshed, _) = build_imported_rules("sub-1", &parsed, &previous);
        assert_eq!(refreshed[0].id, initial[0].id);
        assert!(!refreshed[0].enabled);
    }

    #[test]
    fn imported_regex_rules_keep_distinct_ids_and_independent_enabled_state() {
        let parsed = ["^API\\.example\\.com$", "^api\\.example\\.com$"].map(|value| {
            ParsedSubscriptionRule {
                no_resolve: false,
                match_type: MatchType::DomainRegex,
                value: value.into(),
                target: RuleTarget {
                    kind: TargetKind::Direct,
                    value: None,
                },
            }
        });
        let (rules, invalid) = build_imported_rules("sub-regex", &parsed, &HashMap::new());
        assert_eq!(invalid, 0);
        assert_ne!(rules[0].id, rules[1].id);
        let previous = HashMap::from([(rules[0].id.clone(), false), (rules[1].id.clone(), true)]);
        let (refreshed, _) = build_imported_rules("sub-regex", &parsed, &previous);
        assert!(!refreshed[0].enabled);
        assert!(refreshed[1].enabled);
        let legacy = HashMap::from([(rules[1].id.clone(), false)]);
        let (migrated, _) = build_imported_rules("sub-regex", &parsed, &legacy);
        assert!(!migrated[0].enabled);
    }

    #[test]
    fn refreshed_subscription_rules_replace_changed_values() {
        let initial = vec![
            ParsedSubscriptionRule {
                no_resolve: false,
                match_type: MatchType::DomainSuffix,
                value: "old.example.com".into(),
                target: RuleTarget {
                    kind: TargetKind::Default,
                    value: None,
                },
            },
            ParsedSubscriptionRule {
                no_resolve: false,
                match_type: MatchType::DomainSuffix,
                value: "keep.example.com".into(),
                target: RuleTarget {
                    kind: TargetKind::Direct,
                    value: None,
                },
            },
        ];
        let (first, _) = build_imported_rules("sub-2", &initial, &HashMap::new());
        let keep_id = first
            .iter()
            .find(|rule| rule.value == "keep.example.com")
            .unwrap()
            .id
            .clone();
        let previous = HashMap::from([(keep_id.clone(), false)]);
        let refreshed = vec![
            ParsedSubscriptionRule {
                no_resolve: false,
                match_type: MatchType::DomainSuffix,
                value: "new.example.com".into(),
                target: RuleTarget {
                    kind: TargetKind::Reject,
                    value: None,
                },
            },
            initial[1].clone(),
        ];
        let (next, _) = build_imported_rules("sub-2", &refreshed, &previous);
        assert!(next.iter().all(|rule| rule.value != "old.example.com"));
        assert!(next.iter().any(|rule| rule.value == "new.example.com"));
        let kept = next
            .iter()
            .find(|rule| rule.id == keep_id)
            .expect("stable rule should remain");
        assert!(!kept.enabled);
    }

    #[tokio::test]
    async fn pinned_region_mismatch_preserves_exit_error_and_queues_reverification() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = crate::test_support::TestDir::new();
        let app = crate::test_support::app(dir.path(), crate::test_support::config());
        let started_at = chrono::Utc::now();
        let (us_id, us_name) = {
            let mut data = app.data.write().await;
            let us_node = &mut data.nodes[0];
            us_node.geo = Some(crate::models::GeoInfo {
                ip: "198.51.100.10".into(),
                country_code: "US".into(),
                country: "United States".into(),
                city: None,
                region: None,
                asn: None,
                organization: None,
                source: "fixture".into(),
                checked_at: chrono::Utc::now(),
            });
            us_node.probe_error = None;
            let us_id = us_node.id.clone();
            let us_name = us_node.name.clone();
            data.direct_only = false;
            data.connection_mode = crate::models::ConnectionMode::SystemProxy;
            data.default_exit_mode = crate::models::DefaultExitMode::Region;
            data.selected_region = Some("US".into());
            data.region_pins.insert("US".into(), us_id.clone());
            (us_id, us_name)
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ctrl_port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let header_end = loop {
                        let n = socket.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break None;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break Some(pos + 4);
                        }
                    };
                    if let Some(end) = header_end {
                        let headers = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
                        let content_len = headers
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        while buf.len() < end + content_len {
                            let n = socket.read(&mut chunk).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            buf.extend_from_slice(&chunk[..n]);
                        }
                    }
                    let req = String::from_utf8_lossy(&buf);
                    let first_line = req.lines().next().unwrap_or_default();
                    let response = if first_line.starts_with("PUT /configs") {
                        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 18\r\nConnection: close\r\n\r\n{\"connections\":[]}"
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        {
            let mut connection = app.connection.lock().await;
            connection.connected = true;
            connection.started_at = Some(started_at);
            connection.proxy_port = Some(17890);
            connection.exit_checking = true;
        }
        app.runtime_proxy_port.store(17890, std::sync::atomic::Ordering::SeqCst);
        app.runtime_exit_probe_port.store(17891, std::sync::atomic::Ordering::SeqCst);
        *app.runtime_controller.lock().unwrap() = Some(crate::mihomo_api::ControllerInfo {
            port: ctrl_port,
            secret: "fixture".into(),
        });
        let context = ExitCheckContext {
            revision: 0,
            session_id: Some(started_at),
            proxy_port: 17890,
            expected_country: Some("US".into()),
            probe_port: 17891,
        };
        let mismatched = crate::models::GeoInfo {
            ip: "203.0.113.8".into(),
            country_code: "HK".into(),
            country: "Hong Kong".into(),
            city: None,
            region: None,
            asn: None,
            organization: None,
            source: "fixture".into(),
            checked_at: chrono::Utc::now(),
        };
        let err = app
            .apply_network_exit_outcome(
                &context,
                Some(us_name.clone()),
                Some(us_name.clone()),
                Ok(mismatched),
            )
            .await
            .expect_err("country mismatch on pinned region should error");
        server.abort();
        let message = err.to_string();
        assert!(message.contains("HK") && message.contains("US"));
        let connection = app.connection.lock().await;
        assert!(connection.connected, "error={:?}", connection.error);
        assert!(connection.exit_geo.is_none());
        assert_eq!(connection.exit_error.as_deref(), Some(message.as_str()));
        drop(connection);
        let data = app.data.read().await;
        let pinned_node = data.node(&us_id).expect("us node exists");
        assert_eq!(pinned_node.probe_error.as_deref(), Some(message.as_str()));
        drop(data);
        let queue = app.verification_queue.lock().await;
        assert!(queue.contains(&us_id));
    }

    #[tokio::test]
    async fn strategy_exits_does_not_overwrite_primary_latency_with_rule_nic_delay() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let dir = crate::test_support::TestDir::new();
        let app = crate::test_support::app(dir.path(), crate::test_support::config());
        let (node_id, node_name, nic_tag) = {
            let mut data = app.data.write().await;
            let node = &mut data.nodes[0];
            node.geo = Some(crate::models::GeoInfo {
                ip: "198.51.100.10".into(),
                country_code: "US".into(),
                country: "United States".into(),
                city: None,
                region: None,
                asn: None,
                organization: None,
                source: "fixture".into(),
                checked_at: chrono::Utc::now(),
            });
            node.probe_error = None;
            node.latency_ms = Some(50);
            let node_id = node.id.clone();
            let node_name = node.name.clone();
            data.direct_only = false;
            data.global_proxy = false;
            data.default_exit_mode = crate::models::DefaultExitMode::Region;
            data.selected_region = Some("US".into());
            data.region_pins.insert("US".into(), node_id.clone());
            data.rules = vec![crate::models::RouteRule {
                id: "r-us-en5".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "alt-nic.example".into(),
                target: crate::models::RuleTarget::region("US"),
                outbound_interface: Some("en5".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            }];
            (node_id, node_name, crate::config::nic_tag("en5"))
        };
        let cloned_name = crate::config::nic_cloned_proxy_name(&node_id, "en5");
        let region_nic_group = format!("REGION-US-NIC-{nic_tag}");
        let proxies_map = serde_json::json!({
            "PIN-CURRENT": {
                "type": "Selector",
                "now": node_name,
                "all": [node_name],
                "history": []
            },
            region_nic_group: {
                "type": "Selector",
                "now": cloned_name,
                "all": [cloned_name],
                "history": []
            },
            node_name: {
                "type": "Shadowsocks",
                "history": [{ "delay": 42 }]
            },
            cloned_name: {
                "type": "Shadowsocks",
                "history": [{ "delay": 987 }]
            }
        });

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ctrl_port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let proxies_map = proxies_map.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let key = path.strip_prefix("/proxies/").unwrap_or("");
                    let decoded = percent_encoding::percent_decode_str(key)
                        .decode_utf8_lossy()
                        .into_owned();
                    let (status, body) = if let Some(info) = proxies_map.get(&decoded) {
                        ("200 OK", info.to_string())
                    } else {
                        ("404 Not Found", "{\"message\":\"not found\"}".to_string())
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        {
            let mut connection = app.connection.lock().await;
            connection.connected = true;
            connection.started_at = Some(chrono::Utc::now());
        }
        *app.runtime_controller.lock().unwrap() = Some(crate::mihomo_api::ControllerInfo {
            port: ctrl_port,
            secret: "fixture".into(),
        });

        let snapshot = app.strategy_exits(None).await.unwrap();
        server.abort();
        assert_eq!(snapshot.default_exit.delay_ms, Some(42));
        assert_eq!(snapshot.rules[0].delay_ms, Some(987));
        let data = app.data.read().await;
        assert_eq!(
            data.node(&node_id).unwrap().latency_ms,
            Some(42),
            "secondary NIC rule delay must not overwrite primary node latency"
        );
    }
}
