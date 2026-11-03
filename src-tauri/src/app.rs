use crate::config::{
    build_probe_config, build_probe_config_with_interface, build_runtime_config,
    build_runtime_config_with_controller, nodes_for_region, validate_for_connect,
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
    DefaultFallback, ManagedNode, ManualNodeInput, MatchType, RegionPinInput, RouteRule,
    RoutingPolicy, RuleInput, RuleListItem, RulePage, RuleQuery, RuleSourceFilter, ScanState,
    SelectRegionInput, StoredState, StrategyExitSnapshot, StrategyExitView, SubscriptionInput,
    SubscriptionSource, TargetKind, ThemePreference,
};
use crate::nodes::{
    apply_geo, build_manual_node, build_manual_nodes, build_subscription_nodes, stable_id,
};
use crate::state::AppInner;
use crate::subscription::{
    ParsedSubscription, ParsedSubscriptionRule, fetch_subscription, parse_share_links,
    parse_subscription_bundle, read_subscription_bundle,
};
use crate::system_proxy;
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use pinroute_ipc::HelperCommand;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

struct ExitCheckContext {
    revision: u64,
    session_id: Option<DateTime<Utc>>,
    proxy_port: u16,
    probe_port: u16,
    expected_country: Option<String>,
}

fn prepare_routing_change(
    current: &StoredState,
    connected: bool,
    change: impl FnOnce(&mut StoredState) -> Result<()>,
) -> Result<StoredState> {
    let mut next = current.clone();
    change(&mut next)?;
    crate::nodes::invalidate_changed_verification(&current.nodes, &mut next.nodes);
    next.normalize();
    crate::nodes::validate_dependencies(&next.nodes)?;
    if connected {
        validate_for_connect(&next).map_err(|error| {
            anyhow!("无法应用此更改：{error}；请先调整规则或默认地区，或断开连接后再试")
        })?;
    }
    Ok(next)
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
    pub async fn network_diagnostics(
        &self,
    ) -> Result<crate::network_diagnostics::NetworkDiagnostics> {
        let (pid, connected) = {
            let connection = self.connection.lock().await;
            (connection.core_pid, connection.connected)
        };
        let data = self.data.read().await;
        let tun = connected && data.connection_mode == ConnectionMode::Tun;
        let port = data.proxy_port;
        let allow_lan = data.allow_lan;
        drop(data);
        crate::network_diagnostics::inspect(pid, tun, port, allow_lan).await
    }

    // Publish a settings change only after the running core accepts the complete candidate.
    pub(crate) async fn transact_routing_data(
        self: &Arc<Self>,
        change: impl FnOnce(&mut StoredState) -> Result<()>,
    ) -> Result<()> {
        let _guard = self.lock_config_after_background_scan().await?;
        self.transact_routing_data_locked(change).await
    }

    // A user choosing a verified region or connecting must not be held hostage
    // by a continuously draining background queue. Release the config lock while
    // the scan finalizes, then reacquire it before changing the running session.
    pub(crate) async fn lock_config_after_background_scan(
        &self,
    ) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        self.lock_config_after_scan(false).await
    }

    async fn lock_config_after_scan(
        &self,
        cancel_foreground: bool,
    ) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        loop {
            let guard = self.config_apply.lock().await;
            if cancel_foreground {
                self.scan_resume_connection.store(false, Ordering::SeqCst);
            }
            let scan = self.scan.lock().await;
            if !scan.running || (!scan.background && !cancel_foreground) {
                return Ok(guard);
            }
            self.scan_cancel.store(true, Ordering::SeqCst);
            drop(scan);
            drop(guard);
            tokio::time::timeout(Duration::from_secs(20), async {
                while self.scan.lock().await.running {
                    sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .context("后台核验尚未停止，请稍后重试")?;
        }
    }

    pub(crate) async fn transact_routing_data_locked(
        self: &Arc<Self>,
        change: impl FnOnce(&mut StoredState) -> Result<()>,
    ) -> Result<()> {
        self.ensure_not_scanning().await?;
        let connected = {
            let connection = self.connection.lock().await;
            if connection.starting {
                bail!("正在连接，请稍候");
            }
            connection.connected
        };
        let mut previous = self.effective_routing_state(&*self.data.read().await);
        previous.block_unavailable_regions = connected;
        let next = prepare_routing_change(&previous, false, change)?;
        let mut next = self.effective_routing_state(&next);
        next.block_unavailable_regions = connected;
        if connected {
            validate_for_connect(&next).context("无法应用更改，请先调整默认地区或断开连接")?;
        }
        self.require_geo_ready(&next).await?;
        // Metadata and fresh verification timestamps do not require a core reload.
        if crate::backup::full_config_hash(&previous) == crate::backup::full_config_hash(&next)
            && crate::nodes::verification_signatures(&previous.nodes)
                == crate::nodes::verification_signatures(&next.nodes)
        {
            *self.data.write().await = next;
            if let Err(error) = self.persist().await {
                *self.data.write().await = previous;
                return Err(error);
            }
            return Ok(());
        }
        let mut old_runtime = None;
        if connected {
            let controller = self
                .runtime_controller
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| anyhow!("内核控制器未就绪"))?;
            let port = self.runtime_proxy_port.load(Ordering::SeqCst);
            if !previous.allow_lan && next.allow_lan {
                crate::core::check_lan_expansion(port)?;
            }
            let tun = next.connection_mode == ConnectionMode::Tun;
            self.prepare_geo_runtime(&next, tun).await?;
            let mut candidate = build_runtime_config_with_controller(
                &next,
                port,
                tun,
                controller.port,
                &controller.secret,
                self.runtime_exit_probe_port.load(Ordering::SeqCst),
                &self.runtime_dir,
            )?;
            let mut old = build_runtime_config_with_controller(
                &previous,
                port,
                tun,
                controller.port,
                &controller.secret,
                self.runtime_exit_probe_port.load(Ordering::SeqCst),
                &self.runtime_dir,
            )?;
            let routes = self.runtime_probe_routes.lock().unwrap().clone();
            candidate.yaml = crate::core::ProbeRoute::attach(&candidate.yaml, &routes)?;
            old.yaml = crate::core::ProbeRoute::attach(&old.yaml, &routes)?;
            let core = self.core_path().ok_or_else(|| anyhow!("内核未就绪"))?;
            crate::core::validate_config(&core, &self.runtime_dir, &candidate.yaml).await?;
            let client = mihomo_api::client()?;
            let apply = async {
                mihomo_api::reload_config(&client, &controller, &candidate.yaml).await?;
                if previous.allow_lan != next.allow_lan {
                    crate::core::verify_proxy_listener(port, next.allow_lan).await?;
                }
                Ok::<(), anyhow::Error>(())
            }
            .await;
            if let Err(error) = apply {
                return match mihomo_api::reload_config(&client, &controller, &old.yaml).await {
                    Ok(()) => Err(error.context("应用失败，已恢复原内核配置")),
                    Err(rollback) => {
                        self.connection.lock().await.warning =
                            Some(format!("配置应用与恢复均未确认，请检查连接：{rollback}"));
                        Err(error.context("应用失败，原配置保持不变；内核恢复未确认"))
                    }
                };
            }
            old_runtime = Some((client, controller, old.yaml));
        }
        *self.data.write().await = next;
        if let Err(error) = self.persist().await {
            *self.data.write().await = previous;
            if let Some((client, controller, old)) = old_runtime {
                let _ = mihomo_api::reload_config(&client, &controller, &old).await;
            }
            return Err(error);
        }
        if connected {
            self.invalidate_exit_check().await;
            self.clear_route_apply_warning().await;
            self.refresh_routing_warning().await;
            self.trigger_exit_check();
        }
        Ok(())
    }

    pub(crate) async fn validate_imported_nodes(&self, nodes: &[ManagedNode]) -> Result<()> {
        let current = self.data.read().await;
        let mut combined = current
            .nodes
            .iter()
            .filter(|node| {
                !nodes.iter().any(|n| {
                    n.id == node.id
                        || n.name == node.name
                        || (n.subscription_id.is_some()
                            && n.subscription_id == node.subscription_id)
                })
            })
            .cloned()
            .collect::<Vec<_>>();
        combined.extend_from_slice(nodes);
        drop(current);
        self.validate_complete_nodes(&combined).await
    }

    pub(crate) async fn validate_complete_nodes(&self, nodes: &[ManagedNode]) -> Result<()> {
        let core = self
            .core_path()
            .ok_or_else(|| anyhow!("内核尚未就绪，无法校验节点配置"))?;
        crate::nodes::validate_dependencies(nodes)?;
        let state = StoredState {
            nodes: nodes.to_vec(),
            ..StoredState::default()
        };
        let ports = ProbePorts::allocate()?;
        let yaml = build_probe_config(
            &state,
            ports.proxy_port,
            ports.controller_port,
            &ports.secret,
            &self.runtime_dir,
        )?;
        crate::core::validate_config(&core, &self.runtime_dir, &yaml).await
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
        state
    }

    pub(crate) fn runtime_rule_pause_reasons(&self, data: &StoredState) -> HashMap<String, String> {
        data.rule_pause_reasons_with_geo(!crate::geodata::path(&self.data_dir).is_file())
    }
    pub async fn rules(&self, query: RuleQuery) -> RulePage {
        let data = self.data.read().await;
        let paused = self.runtime_rule_pause_reasons(&data);
        let source_names = data
            .subscriptions
            .iter()
            .map(|source| (source.id.as_str(), source.name.as_str()))
            .collect::<HashMap<_, _>>();
        let normalized_query = query.query.trim().to_lowercase();
        let total = data.rules.len();
        let enabled_total = data
            .rules
            .iter()
            .filter(|rule| !paused.contains_key(&rule.id))
            .count();
        let subscription_total = data
            .rules
            .iter()
            .filter(|rule| rule.subscription_id.is_some())
            .count();
        let local_total = total.saturating_sub(subscription_total);
        let local_positions = data
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.subscription_id.is_none())
            .enumerate()
            .map(|(local_index, (index, _))| (index, local_index))
            .collect::<HashMap<_, _>>();
        let filtered = data
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| match query.source {
                RuleSourceFilter::All => true,
                RuleSourceFilter::Local => rule.subscription_id.is_none(),
                RuleSourceFilter::Subscription => rule.subscription_id.is_some(),
            })
            .filter(|(_, rule)| query.enabled.is_none_or(|enabled| rule.enabled == enabled))
            .filter(|(_, rule)| {
                query
                    .match_type
                    .is_none_or(|match_type| rule.match_type == match_type)
            })
            .filter(|(_, rule)| {
                if normalized_query.is_empty() {
                    return true;
                }
                let source_name = rule
                    .subscription_id
                    .as_deref()
                    .and_then(|id| source_names.get(id))
                    .copied()
                    .unwrap_or_default();
                [
                    rule.value.as_str(),
                    rule.match_type.clash_name(),
                    rule.target.value.as_deref().unwrap_or_default(),
                    source_name,
                ]
                .join(" ")
                .to_lowercase()
                .contains(&normalized_query)
            })
            .map(|(priority, rule)| RuleListItem {
                rule: rule.clone(),
                effective: !paused.contains_key(&rule.id),
                pause_reason: paused.get(&rule.id).cloned(),
                priority: priority + 1,
                source_name: rule
                    .subscription_id
                    .as_deref()
                    .and_then(|id| source_names.get(id))
                    .map(|name| (*name).to_string()),
                can_move_up: local_positions
                    .get(&priority)
                    .is_some_and(|local_index| *local_index > 0),
                can_move_down: local_positions
                    .get(&priority)
                    .is_some_and(|local_index| *local_index + 1 < local_total),
            })
            .collect::<Vec<_>>();
        let filtered_total = filtered.len();
        let offset = query.offset.min(filtered_total);
        let limit = query.limit.clamp(1, 200);
        RulePage {
            items: filtered.into_iter().skip(offset).take(limit).collect(),
            total,
            filtered_total,
            enabled_total,
            local_total,
            subscription_total,
            offset,
            limit,
        }
    }

    pub async fn connections(&self) -> Result<ConnectionsSnapshot> {
        let cached = self.kernel_status.lock().unwrap().connections.clone();
        Ok(cached.unwrap_or_else(|| ConnectionsSnapshot {
            connected: false,
            session_id: None,
            updated_at: Utc::now(),
            upload_total: 0,
            download_total: 0,
            memory_bytes: None,
            connections: Vec::new(),
        }))
    }

    pub async fn strategy_exits(
        &self,
        rule_ids: Option<Vec<String>>,
    ) -> Result<StrategyExitSnapshot> {
        let (data, connected, controller) = {
            let data = self.data.read().await.clone();
            let connected = self.connection.lock().await.connected;
            let controller = self.runtime_controller.lock().unwrap().clone();
            (data, connected, controller)
        };
        let has_default =
            data.default_exit_mode == DefaultExitMode::Auto || data.selected_region.is_some();
        let paused = self.runtime_rule_pause_reasons(&data);
        let routing_suspended = data.global_proxy || data.direct_only;
        let selected_ids = rule_ids.map(|ids| ids.into_iter().collect::<HashSet<_>>());
        let mut default_exit = StrategyExitView {
            rule_id: None,
            group_name: (has_default && !routing_suspended).then(|| "PIN-CURRENT".to_string()),
            active_node: None,
            country_code: None,
            last_verified_ip: None,
            last_verified_at: None,
            delay_ms: None,
            error: if data.direct_only {
                Some("全部直连模式下未启用".into())
            } else if data.global_proxy {
                Some("全局代理模式下未启用规则默认出口".into())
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
                let group_name = if paused.contains_key(&rule.id) {
                    None
                } else if routing_suspended {
                    None
                } else {
                    match rule.target.kind {
                        TargetKind::Region => rule
                            .target
                            .value
                            .as_deref()
                            .map(|code| format!("REGION-{}", code.to_ascii_uppercase())),
                        TargetKind::Node => Some(format!("NODE-{}", rule.id)),
                        TargetKind::Default => Some("PIN-CURRENT".to_string()),
                        TargetKind::Direct | TargetKind::Reject => None,
                    }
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
        let proxies = mihomo_api::proxies(&client, &controller).await?;
        if has_default {
            fill_strategy_exit(&mut default_exit, &proxies, &data.nodes);
        }
        for rule in &mut rules {
            fill_strategy_exit(rule, &proxies, &data.nodes);
        }
        Ok(StrategyExitSnapshot {
            connected,
            default_exit,
            rules,
        })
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
            *self.direct_exit.lock().unwrap() = Some(geo);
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
        let controller = self.runtime_controller.lock().unwrap().clone()?;
        crate::mihomo_api::proxies(&crate::mihomo_api::client().ok()?, &controller)
            .await
            .ok()?
            .group_exit("PIN-CURRENT")
            .map(|exit| exit.node)
    }

    pub async fn refresh_network_exit(&self) -> Result<()> {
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
            if before_node == after_node || attempts == 1 {
                break;
            }
            before_node = after_node;
            attempts += 1;
        }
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
                Some("核验期间线路发生切换，出口结果暂未确认，请稍后刷新".into());
            bail!("核验结果无法归属到稳定线路，未暂停任何节点");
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
                        let ids = {
                            let data = self.data.read().await;
                            let ids = data
                                .nodes
                                .iter()
                                .filter(|n| attributed == Some(n.name.as_str()))
                                .map(|n| n.id.clone())
                                .collect::<Vec<_>>();
                            ids
                        };
                        self.quarantine_nodes_locked(&ids, &reason).await;
                        let mut queue = self.verification_queue.lock().await;
                        for id in ids {
                            if !queue.contains(&id) {
                                queue.push_front(id);
                            }
                        }
                        bail!("{reason}");
                    }
                }
                connection.exit_geo = Some(actual);
                connection.exit_error = None;
                if connection
                    .warning
                    .as_deref()
                    .is_some_and(|warning| warning.starts_with("出口信息暂未更新"))
                {
                    connection.warning = None;
                }
                Ok(())
            }
            Err(error) => {
                connection.exit_geo = None;
                connection.exit_error = Some(error.to_string());
                connection.warning = Some(format!("出口信息暂未更新：{error}"));
                Err(error)
            }
        };
        let verified_node = result
            .is_ok()
            .then(|| connection.exit_geo.clone())
            .flatten();
        drop(connection);
        if let (Some(geo), Some(name)) = (verified_node, attributed) {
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
                self.quarantine_nodes_locked(&[id.clone()], "出口地区已变化")
                    .await;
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
                if let Err(error) = self.reload_runtime_config().await {
                    self.connection.lock().await.warning =
                        Some(format!("节点已更新，但代理配置未应用：{error}"));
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

    pub async fn check_core_update(self: &Arc<Self>) -> Result<ActionResult> {
        if self.core_check_running.swap(true, Ordering::SeqCst) {
            bail!("正在检查内核更新，请稍候");
        }
        let result = core_manager::fetch_latest_release().await;
        self.core_check_running.store(false, Ordering::SeqCst);
        match result {
            Ok(release) => {
                let available = core_manager::is_newer_version(
                    self.core_version().as_deref(),
                    &release.version,
                );
                {
                    let mut core = self.core.write().unwrap();
                    core.latest_version = Some(release.version.clone());
                    core.checked_at = Some(Utc::now());
                    core.error = None;
                }
                Ok(ActionResult {
                    snapshot: self.snapshot().await,
                    message: Some(if available {
                        format!(
                            "发现新内核 {}，当前版本为 {}",
                            release.version,
                            self.core_version().unwrap_or_else(|| "未知".into())
                        )
                    } else {
                        format!("Mihomo 已是最新版本 {}", release.version)
                    }),
                })
            }
            Err(error) => {
                {
                    let mut core = self.core.write().unwrap();
                    core.checked_at = Some(Utc::now());
                    core.error = Some(error.to_string());
                }
                Err(error)
            }
        }
    }

    pub async fn install_core_update(self: &Arc<Self>) -> Result<ActionResult> {
        if self.core_install_running.swap(true, Ordering::SeqCst) {
            bail!("正在准备内核更新，请稍候");
        }
        let result = async {
            let _config = self.config_apply.lock().await;
            self.ensure_not_scanning().await?;
            {
                let connection = self.connection.lock().await;
                if connection.connected || connection.starting {
                    bail!("请先断开连接再更新内核");
                }
            }
            self.install_core_update_inner().await
        }
        .await;
        self.core_install_running.store(false, Ordering::SeqCst);
        match result {
            Ok(message) => Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: Some(message),
            }),
            Err(error) => {
                self.core.write().unwrap().error = Some(error.to_string());
                Err(error)
            }
        }
    }

    async fn install_core_update_inner(&self) -> Result<String> {
        let release = core_manager::fetch_latest_release().await?;
        {
            let mut core = self.core.write().unwrap();
            core.latest_version = Some(release.version.clone());
            core.checked_at = Some(Utc::now());
            core.error = None;
        }
        if self
            .core_version()
            .as_deref()
            .is_some_and(|current| core_manager::is_newer_version(Some(&release.version), current))
        {
            bail!(
                "当前内核比最新发布版本 {} 更新，已取消降级",
                release.version
            );
        }
        if self.connection.lock().await.connected {
            bail!("更新期间连接被建立，已取消替换内核");
        }
        core_manager::install_release(&self.data_dir, &release).await?;
        let resolution =
            core_manager::resolve_core_async(&self.data_dir, &self.resource_dir).await?;
        self.update_core_resolution(resolution);
        self.refresh_helper_status().await;
        {
            let mut core = self.core.write().unwrap();
            core.latest_version = Some(release.version.clone());
            core.checked_at = Some(Utc::now());
        }
        Ok(format!(
            "Mihomo 已更新到 {}，下次连接使用新内核",
            release.version
        ))
    }

    pub async fn recheck_core(self: &Arc<Self>) -> Result<ActionResult> {
        let _config = self.config_apply.lock().await;
        if self.core_install_running.load(Ordering::SeqCst) {
            bail!("内核正在更新，请稍候");
        }
        let resolution =
            core_manager::resolve_core_async(&self.data_dir, &self.resource_dir).await?;
        let version = resolution.version.clone();
        let has_core = resolution.path.is_some();
        let warning = resolution.warning.clone();
        self.update_core_resolution(resolution);
        self.refresh_helper_status().await;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if has_core {
                match warning {
                    Some(warning) => warning,
                    None => format!(
                        "内核已重新检测：{}",
                        version.unwrap_or_else(|| "版本未知".into())
                    ),
                }
            } else {
                "仍未找到可运行的内核".into()
            }),
        })
    }

    pub async fn set_core_update_preferences(
        &self,
        auto_check: bool,
        auto_update: bool,
    ) -> Result<ActionResult> {
        let _config = self.config_apply.lock().await;
        {
            let mut data = self.data.write().await;
            data.core_auto_check = auto_check || auto_update;
            data.core_auto_update = auto_update;
        }
        self.persist().await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(match (auto_check || auto_update, auto_update) {
                (true, true) => "已开启内核自动检查与自动安装；仅未连接时安装".into(),
                (true, false) => "已开启内核自动检查，更新前会先提示".into(),
                (false, false) => "已关闭内核自动检查".into(),
                _ => unreachable!(),
            }),
        })
    }

    pub fn open_core_dir(&self) -> Result<()> {
        core_manager::open_core_dir(&self.data_dir)
    }

    pub fn open_core_releases(&self) -> Result<()> {
        core_manager::open_releases_page()
    }

    pub fn start_core_update_monitor(self: &Arc<Self>) {
        let inner = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            sleep(Duration::from_secs(8)).await;
            loop {
                let (auto_check, auto_update, last_checked) = {
                    let data = inner.data.read().await;
                    let core = inner.core.read().unwrap();
                    (data.core_auto_check, data.core_auto_update, core.checked_at)
                };
                let connected = inner.connection.lock().await.connected;
                let check_due = last_checked.is_none_or(|checked| {
                    Utc::now().signed_duration_since(checked).num_hours() >= 6
                });
                if auto_check && check_due && !inner.core_check_running.load(Ordering::SeqCst) {
                    let _ = inner.check_core_update().await;
                }
                if auto_update && !connected && !inner.core_install_running.load(Ordering::SeqCst) {
                    let has_update = {
                        let core = inner.core.read().unwrap();
                        core.latest_version.as_deref().is_some_and(|latest| {
                            core_manager::is_newer_version(core.version.as_deref(), latest)
                        })
                    };
                    if has_update {
                        let _ = inner.install_core_update().await;
                    }
                }
                sleep(Duration::from_secs(30 * 60)).await;
            }
        });
    }

    pub async fn add_subscription(
        self: &Arc<Self>,
        input: SubscriptionInput,
    ) -> Result<ActionResult> {
        self.prepare_user_edit().await?;
        let import_rules = input.import_rules.unwrap_or(true);
        let inline = input
            .content
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let is_inline = inline.is_some();
        let url = input
            .url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if inline.is_none() && url.is_none() {
            bail!("请填写订阅链接或粘贴订阅内容");
        }
        let mut suggested_name = input.name.filter(|value| !value.trim().is_empty());
        let (content, usage) = if let Some(content) = inline.clone() {
            (content, None)
        } else {
            let url = url.as_deref().expect("url exists");
            let fetched = fetch_subscription(url)
                .await
                .map_err(|error| anyhow!("下载订阅失败：{error}"))?;
            if suggested_name.is_none() {
                suggested_name = Some(fetched.host);
            }
            (fetched.content, fetched.usage)
        };
        let parsed = parse_subscription_bundle(&content)?;
        if parsed.proxies.len() > 2000 {
            bail!("订阅包含超过 2000 个节点，已拒绝导入");
        }
        let source_id = format!("sub-{}", Uuid::new_v4().simple());
        let (imported_rules, invalid_rules) = if import_rules {
            build_imported_rules(&source_id, &parsed.rules, &HashMap::new())
        } else {
            (Vec::new(), 0)
        };
        let imported_rule_count = imported_rules.len();
        let node_count = parsed.proxies.len();
        let rule_import_note = import_rules
            .then(|| subscription_rule_note(&parsed, imported_rules.len(), invalid_rules))
            .flatten();
        let source = SubscriptionSource {
            id: source_id.clone(),
            enabled: true,
            name: suggested_name.unwrap_or_else(|| "订阅".into()),
            url: if is_inline { None } else { url },
            content: if is_inline { Some(content) } else { None },
            created_at: Utc::now(),
            updated_at: Some(Utc::now()),
            node_count,
            last_error: None,
            import_rules,
            rule_count: imported_rule_count,
            rule_import_note,
            usage,
            refresh: crate::maintenance::RefreshMetadata {
                checked_at: Some(Utc::now()),
                ..Default::default()
            },
        };
        let nodes = {
            let data = self.data.read().await;
            if source.url.as_deref().is_some_and(|url| {
                data.subscriptions
                    .iter()
                    .any(|item| item.url.as_deref() == Some(url))
            }) {
                bail!("这个订阅链接已经添加过了");
            }
            build_subscription_nodes(&source_id, &[], &data.nodes, parsed.proxies)?
        };
        self.validate_imported_nodes(&nodes).await?;
        let node_ids = nodes.iter().map(|node| node.id.clone()).collect::<Vec<_>>();
        self.transact_routing_data(|data| {
            data.subscriptions.push(source);
            data.nodes.extend(nodes);
            data.rules.extend(imported_rules);
            data.normalize();
            Ok(())
        })
        .await?;
        self.verification_queue.lock().await.extend(node_ids);
        let _ = self.start_queued_verification().await;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if import_rules && imported_rule_count == 0 {
                format!("订阅已导入 {node_count} 个节点；未发现可导入规则，正在分批检测真实出口")
            } else if import_rules {
                format!(
                    "订阅已导入 {node_count} 个节点、{imported_rule_count} 条规则，正在分批检测真实出口"
                )
            } else {
                format!("订阅已导入 {node_count} 个节点，正在分批检测真实出口")
            }),
        })
    }

    pub async fn delete_subscription(
        self: &Arc<Self>,
        subscription_id: String,
    ) -> Result<ActionResult> {
        self.prepare_user_edit().await?;
        self.transact_routing_data(|data| {
            if !data
                .subscriptions
                .iter()
                .any(|source| source.id == subscription_id)
            {
                bail!("订阅不存在");
            }
            data.subscriptions
                .retain(|source| source.id != subscription_id);
            let removed_ids: Vec<String> = data
                .nodes
                .iter()
                .filter(|node| node.subscription_id.as_deref() == Some(subscription_id.as_str()))
                .map(|node| node.id.clone())
                .collect();
            data.nodes
                .retain(|node| node.subscription_id.as_deref() != Some(subscription_id.as_str()));
            data.rules.retain(|rule| {
                if rule.subscription_id.as_deref() == Some(subscription_id.as_str()) {
                    return false;
                }
                if rule.target.kind != TargetKind::Node {
                    return true;
                }
                let Some(node_id) = rule.target.value.as_deref() else {
                    return false;
                };
                !removed_ids.iter().any(|id| id == node_id)
            });
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("订阅已删除".into()),
        })
    }

    pub async fn set_subscription_enabled(
        self: &Arc<Self>,
        id: String,
        enabled: bool,
        pause_proxy: bool,
    ) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            data.subscriptions.iter_mut().find(|s| s.id == id).ok_or_else(|| anyhow!("订阅不存在"))?.enabled = enabled;
            if !enabled && pause_proxy { data.direct_only = true; data.global_proxy = false; }
            if !enabled && !data.direct_only {
                for (code, node_id) in &data.region_pins {
                    if data.node(node_id).is_some_and(|n| !data.node_available(n)) { bail!("{code} 的固定线路来自此订阅；请解除固定、更换线路，或选择切换直连后停用"); }
                }
            }
            Ok(())
        }).await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                if enabled {
                    "来源已参与地区出口"
                } else if pause_proxy {
                    "已切换直连并停用来源，代理与相关规则已暂停"
                } else {
                    "来源已停用，节点和来源规则已暂停"
                }
                .into(),
            ),
        })
    }

    pub async fn set_subscription_rule_import(
        self: &Arc<Self>,
        subscription_id: String,
        enabled: bool,
    ) -> Result<ActionResult> {
        let source = {
            let data = self.data.read().await;
            data.subscriptions
                .iter()
                .find(|source| source.id == subscription_id)
                .cloned()
                .ok_or_else(|| anyhow!("订阅不存在"))?
        };
        if source.import_rules == enabled {
            return Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: None,
            });
        }
        let mut usage = None;
        let parsed = if enabled {
            let (parsed, fetched_usage) = read_subscription_bundle(&source)
                .await
                .map_err(|error| anyhow!("启用订阅规则失败：{error}；订阅规则仍保持关闭"))?;
            usage = fetched_usage;
            Some(parsed)
        } else {
            None
        };
        let mut rule_count = 0;
        self.transact_routing_data(|data| {
            let previous_enabled = data
                .rules
                .iter()
                .filter(|rule| rule.subscription_id.as_deref() == Some(subscription_id.as_str()))
                .map(|rule| (rule.id.clone(), rule.enabled))
                .collect::<HashMap<_, _>>();
            data.rules
                .retain(|rule| rule.subscription_id.as_deref() != Some(subscription_id.as_str()));
            let (imported, note) = if let Some(parsed) = parsed.as_ref() {
                let (imported, invalid) =
                    build_imported_rules(&subscription_id, &parsed.rules, &previous_enabled);
                let note = subscription_rule_note(parsed, imported.len(), invalid);
                (imported, note)
            } else {
                (Vec::new(), None)
            };
            let count = imported.len();
            data.rules.extend(imported);
            if let Some(item) = data
                .subscriptions
                .iter_mut()
                .find(|item| item.id == subscription_id)
            {
                item.import_rules = enabled;
                item.refresh = Default::default();
                item.rule_count = count;
                item.rule_import_note = note.clone();
                if enabled {
                    item.usage = usage;
                }
            }
            data.normalize();
            rule_count = count;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if enabled {
                format!("已导入 {rule_count} 条订阅规则")
            } else {
                "已停止导入该订阅的规则".into()
            }),
        })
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
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| anyhow!("内核控制器未就绪"))?;
        mihomo_api::close_connection(&mihomo_api::client()?, &controller, &id).await
    }

    pub async fn get_node_config(&self, id: String) -> Result<serde_yaml::Value> {
        self.data
            .read()
            .await
            .node(&id)
            .map(|n| n.proxy.clone())
            .ok_or_else(|| anyhow!("节点不存在"))
    }
    pub async fn save_node_config(
        self: &Arc<Self>,
        id: Option<String>,
        value: serde_yaml::Value,
    ) -> Result<ActionResult> {
        self.prepare_user_edit().await?;
        let parsed = crate::manual::parsed_from_config(value)?;
        if id.is_none() {
            return self.import_manual_nodes(vec![parsed], None).await;
        }
        let mut node = {
            let data = self.data.read().await;
            let others = data
                .nodes
                .iter()
                .filter(|n| id.as_deref() != Some(n.id.as_str()))
                .cloned()
                .collect::<Vec<_>>();
            build_manual_node(parsed, &others, None)
        };
        if let Some(id) = id.as_ref() {
            node.id = id.clone();
        }
        self.validate_imported_nodes(std::slice::from_ref(&node))
            .await?;
        let editing = id.is_some();
        let connected = self.connection.lock().await.connected;
        self.transact_routing_data(|data| {
            if let Some(id) = id {
                let paused = data.rule_pause_reasons();
                let old = data.node(&id).ok_or_else(|| anyhow!("节点不存在"))?;
                if !old.manual {
                    bail!("订阅节点请复制为手动节点后编辑");
                }
                let same = crate::nodes::connection_signature(&old.proxy)
                    == crate::nodes::connection_signature(&node.proxy);
                if same {
                    node.geo = old.geo.clone();
                    node.latency_ms = old.latency_ms;
                    node.checked_at = old.checked_at;
                    node.probe_error = old.probe_error.clone();
                } else if connected
                    && (data.region_pins.values().any(|v| v == &id)
                        || data.rules.iter().any(|r| {
                            !paused.contains_key(&r.id)
                                && r.target.kind == TargetKind::Node
                                && r.target.value.as_deref() == Some(&id)
                        }))
                {
                    bail!("此节点正在被固定出口或规则使用，请先断开连接再修改连接参数");
                }
                node.id = id.clone();
                *data.nodes.iter_mut().find(|n| n.id == id).unwrap() = node.clone();
            } else {
                data.nodes.push(node.clone());
            }
            Ok(())
        })
        .await?;
        self.start_scan(Some(vec![node.id])).await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                if editing {
                    "节点已保存，正在重新核验"
                } else {
                    "节点已添加，正在核验真实出口"
                }
                .into(),
            ),
        })
    }

    pub async fn add_manual_node(self: &Arc<Self>, input: ManualNodeInput) -> Result<ActionResult> {
        self.import_manual_nodes(vec![parsed_from_manual(input)?], None)
            .await
    }

    pub async fn add_manual_links(
        self: &Arc<Self>,
        links: String,
        name_override: Option<String>,
    ) -> Result<ActionResult> {
        self.import_manual_nodes(parse_share_links(&links)?, name_override)
            .await
    }

    async fn import_manual_nodes(
        self: &Arc<Self>,
        parsed: Vec<crate::subscription::ParsedProxy>,
        name_override: Option<String>,
    ) -> Result<ActionResult> {
        self.prepare_user_edit().await?;
        let nodes = {
            let data = self.data.read().await;
            build_manual_nodes(parsed, &data.nodes, name_override.as_deref())?
        };
        let added = nodes.len();
        if added == 0 {
            bail!("没有添加任何节点");
        }
        self.validate_imported_nodes(&nodes).await?;
        let node_ids = nodes.iter().map(|node| node.id.clone()).collect();
        self.transact_routing_data(|data| {
            data.nodes.extend(nodes);
            data.normalize();
            Ok(())
        })
        .await?;
        self.start_scan(Some(node_ids)).await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(format!("已添加 {added} 个节点，正在检测真实出口")),
        })
    }

    pub async fn delete_manual_node(self: &Arc<Self>, node_id: String) -> Result<ActionResult> {
        self.prepare_user_edit().await?;
        self.transact_routing_data(|data| {
            let node = data
                .node(&node_id)
                .cloned()
                .ok_or_else(|| anyhow!("节点不存在"))?;
            if !node.manual {
                bail!("订阅节点请在订阅管理中删除或刷新");
            }
            data.nodes.retain(|node| node.id != node_id);
            data.rules.retain(|rule| {
                rule.target.kind != TargetKind::Node
                    || rule.target.value.as_deref() != Some(node_id.as_str())
            });
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("节点已删除".into()),
        })
    }

    pub async fn select_region(self: &Arc<Self>, input: SelectRegionInput) -> Result<ActionResult> {
        let code = input.code.trim().to_ascii_uppercase();
        if code.len() != 2 || !code.bytes().all(|ch| ch.is_ascii_alphabetic()) {
            bail!("请选择有效的地区");
        }
        self.transact_routing_data(|data| {
            if nodes_for_region(data, &code).is_empty() {
                bail!("{code} 地区还没有可用节点，请先检测节点");
            }
            data.selected_region = Some(code.clone());
            data.default_exit_mode = DefaultExitMode::Region;
            Ok(())
        })
        .await?;
        let connected = self.connection.lock().await.connected;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if connected {
                format!("已切换默认出口地区：{code}；新连接使用新线路，已有连接可在连接页结束")
            } else {
                format!("已预设默认出口地区：{code}")
            }),
        })
    }

    pub async fn set_default_exit_mode(
        self: &Arc<Self>,
        mode: DefaultExitMode,
    ) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            data.default_exit_mode = mode;
            crate::config::selected_exit(data)?;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                match mode {
                    DefaultExitMode::Auto => "默认出口已设为所有节点自动选择，出口地区可能变化",
                    DefaultExitMode::Region => "默认出口已恢复所选地区",
                }
                .into(),
            ),
        })
    }

    pub async fn set_region_pin(self: &Arc<Self>, input: RegionPinInput) -> Result<ActionResult> {
        let code = input.region.trim().to_ascii_uppercase();
        if code.len() != 2 || !code.chars().all(|ch| ch.is_ascii_alphabetic()) {
            bail!("请选择有效的地区");
        }
        let mut message = String::new();
        self.transact_routing_data(|data| {
            message = match input.node_id {
                Some(node_id) => {
                    let node = data
                        .node(&node_id)
                        .cloned()
                        .ok_or_else(|| anyhow!("节点不存在"))?;
                    if !data.node_available(&node) {
                        bail!("此节点的来源已停用");
                    }
                    if node.probe_error.is_some() {
                        bail!("此节点最近一次核验失败，请重新核验后再固定");
                    }
                    let node_code = node
                        .geo
                        .as_ref()
                        .map(|geo| geo.country_code.to_ascii_uppercase())
                        .ok_or_else(|| anyhow!("该节点还没有检测出真实归属地"))?;
                    if node_code != code {
                        bail!("该节点的真实归属地不是 {code}");
                    }
                    data.region_pins.insert(code.clone(), node_id);
                    format!(
                        "已将 {} 地区固定到「{}」，规则中的该地区也会跟随固定",
                        code, node.name
                    )
                }
                None => {
                    if data.region_pins.remove(&code).is_some() {
                        format!("{code} 地区已恢复自动选择，不再锁定单条线路")
                    } else {
                        format!("{code} 地区当前没有固定节点")
                    }
                }
            };
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

    pub async fn set_routing_policy(
        self: &Arc<Self>,
        policy: RoutingPolicy,
    ) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            data.direct_only = policy == RoutingPolicy::Direct;
            data.global_proxy = policy == RoutingPolicy::Global;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                match policy {
                    RoutingPolicy::Direct => "全部流量直接连接，规则与代理已暂停",
                    RoutingPolicy::Split => "已恢复按规则分流",
                    RoutingPolicy::Global => "全局代理已开启，规则暂时停用",
                }
                .into(),
            ),
        })
    }

    pub async fn set_fallback(self: &Arc<Self>, fallback: DefaultFallback) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            data.fallback = fallback;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                match fallback {
                    DefaultFallback::Direct => "未命中规则时使用本地直连",
                    DefaultFallback::Proxy => "未命中规则时使用默认代理出口",
                }
                .into(),
            ),
        })
    }

    pub async fn set_connection_mode(
        self: &Arc<Self>,
        mode: ConnectionMode,
    ) -> Result<ActionResult> {
        let _guard = self.lock_config_after_background_scan().await?;
        self.ensure_not_scanning().await?;
        let (connected, starting) = {
            let connection = self.connection.lock().await;
            (connection.connected, connection.starting)
        };
        let previous = self.data.read().await.connection_mode;
        if starting {
            bail!("正在建立连接，请稍候");
        }
        if previous == mode {
            return Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: None,
            });
        }
        if connected {
            if let Err(error) = self.disconnect_locked().await {
                self.data.write().await.connection_mode = previous;
                self.persist().await?;
                let _ = self.connect_locked().await;
                bail!("切换接管方式失败，已尝试恢复原连接：{error}");
            }
            // Publish the new mode only after the old connection has stopped.
            self.data.write().await.connection_mode = mode;
            self.persist().await?;
            if let Err(error) = self.connect_locked().await {
                self.data.write().await.connection_mode = previous;
                self.persist().await?;
                return match self.connect_locked().await {
                    Ok(_) => Err(anyhow!("切换接管方式失败，已恢复原连接：{error}")),
                    Err(rollback_error) => Err(anyhow!(
                        "切换接管方式失败，恢复原连接也失败：{error}；{rollback_error}"
                    )),
                };
            }
        } else {
            self.data.write().await.connection_mode = mode;
            self.persist().await?;
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(match mode {
                ConnectionMode::SystemProxy => {
                    if connected {
                        "已切换为系统代理，连接已自动恢复".into()
                    } else {
                        "已切换为系统代理模式".into()
                    }
                }
                ConnectionMode::Tun => {
                    if connected {
                        "已切换为 TUN，连接已自动恢复".into()
                    } else {
                        "已切换为 TUN 模式".into()
                    }
                }
            }),
        })
    }

    pub async fn set_allow_lan(self: &Arc<Self>, allow_lan: bool) -> Result<ActionResult> {
        let connected = {
            let connection = self.connection.lock().await;
            connection.connected
        };
        self.transact_routing_data(|data| {
            data.allow_lan = allow_lan;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if allow_lan {
                if connected {
                    "局域网共享已开启，并已应用到当前连接".into()
                } else {
                    "局域网共享已开启，连接后显示代理地址".into()
                }
            } else {
                if connected {
                    "局域网共享已关闭，仅本机可连接".into()
                } else {
                    "局域网共享已关闭".into()
                }
            }),
        })
    }

    pub async fn set_proxy_port(self: &Arc<Self>, port: u16) -> Result<ActionResult> {
        anyhow::ensure!(port != 0, "代理端口需为 1–65535 的整数");
        let _guard = self.lock_config_after_background_scan().await?;
        self.ensure_not_scanning().await?;
        let connection = self.connection.lock().await.clone();
        anyhow::ensure!(!connection.starting, "正在连接，请稍候");
        let current = self.data.read().await.clone();
        if !connection.connected || connection.proxy_port != Some(port) {
            crate::core::runtime_proxy_port(current.allow_lan, port)?;
        }
        self.data.write().await.proxy_port = port;
        if let Err(error) = self.persist().await {
            self.data.write().await.proxy_port = current.proxy_port;
            return Err(error);
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                if connection.connected && connection.proxy_port != Some(port) {
                    "代理端口已保存，重新连接后生效".into()
                } else {
                    "代理端口已保存".into()
                },
            ),
        })
    }

    pub async fn set_dns_enhanced(self: &Arc<Self>, enabled: bool) -> Result<ActionResult> {
        let connected = {
            let connection = self.connection.lock().await;
            connection.connected
        };
        self.transact_routing_data(|data| {
            data.dns_enhanced = enabled;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if enabled && connected {
                "已开启智能 DNS，当前连接已热更新".into()
            } else if enabled {
                "已开启智能 DNS：内核接管解析与 TUN DNS".into()
            } else if connected {
                "已关闭智能 DNS，当前连接已使用系统 DNS".into()
            } else {
                "已关闭智能 DNS，将使用系统 DNS".into()
            }),
        })
    }

    pub async fn set_ipv6_enabled(self: &Arc<Self>, enabled: bool) -> Result<ActionResult> {
        let connected = {
            let connection = self.connection.lock().await;
            connection.connected
        };
        self.transact_routing_data(|data| {
            data.ipv6_enabled = enabled;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if enabled && connected {
                "已启用 IPv6，当前连接已热更新".into()
            } else if enabled {
                "已启用 IPv6；请确认节点网络支持 IPv6".into()
            } else if connected {
                "已禁用 IPv6，当前连接已热更新".into()
            } else {
                "已禁用 IPv6，避免绕过代理".into()
            }),
        })
    }

    pub async fn set_theme(&self, theme: ThemePreference) -> Result<ActionResult> {
        let _config = self.config_apply.lock().await;
        self.data.write().await.theme = theme;
        self.persist().await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                match theme {
                    ThemePreference::System => "外观已跟随系统",
                    ThemePreference::Dark => "外观已切换为深色",
                    ThemePreference::Light => "外观已切换为浅色",
                }
                .into(),
            ),
        })
    }

    pub async fn save_rule(
        self: &Arc<Self>,
        rule_id: Option<String>,
        input: RuleInput,
    ) -> Result<ActionResult> {
        let id = rule_id.unwrap_or_else(|| format!("rule-{}", Uuid::new_v4().simple()));
        let mut rule = RouteRule {
            id: id.clone(),
            match_type: input.match_type,
            value: normalize_rule_value(input.match_type, &input.value),
            target: input.target,
            enabled: input.enabled.unwrap_or(true),
            subscription_id: None,
        };
        if rule.target.kind == TargetKind::Region {
            rule.target.value = Some(
                rule.target
                    .value
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_uppercase(),
            );
        }
        rule.validate().map_err(|error| anyhow!(error))?;
        self.transact_routing_data(|data| {
            if rule.target.kind == TargetKind::Node {
                let node_id = rule.target.value.as_deref().unwrap_or_default();
                data.node(node_id)
                    .ok_or_else(|| anyhow!("规则指向的节点不存在"))?;
            }
            if let Some(existing) = data.rules.iter_mut().find(|existing| existing.id == id) {
                if existing.subscription_id.is_some() {
                    let unchanged = existing.match_type == rule.match_type
                        && existing.value == rule.value
                        && existing.target.kind == rule.target.kind
                        && existing.target.value == rule.target.value;
                    if !unchanged {
                        bail!("订阅规则为只读，只能启用或停用");
                    }
                    existing.enabled = input.enabled.unwrap_or(existing.enabled);
                } else {
                    *existing = rule;
                }
            } else {
                let insert_at = data
                    .rules
                    .iter()
                    .position(|rule| rule.subscription_id.is_some())
                    .unwrap_or(data.rules.len());
                data.rules.insert(insert_at, rule);
            }
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn delete_rule(self: &Arc<Self>, rule_id: String) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            if data
                .rules
                .iter()
                .find(|rule| rule.id == rule_id)
                .is_some_and(|rule| rule.subscription_id.is_some())
            {
                bail!("订阅规则会随订阅更新，不能单独删除；可以停用或删除订阅");
            }
            data.rules.retain(|rule| rule.id != rule_id);
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn reorder_rule(
        self: &Arc<Self>,
        rule_id: String,
        direction: i32,
    ) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            let Some(index) = data.rules.iter().position(|rule| rule.id == rule_id) else {
                bail!("规则不存在");
            };
            if data.rules[index].subscription_id.is_some() {
                bail!("订阅规则保持订阅顺序，不能单独移动");
            }
            let local_indices = data
                .rules
                .iter()
                .enumerate()
                .filter(|(_, rule)| rule.subscription_id.is_none())
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let Some(local_position) = local_indices.iter().position(|item| *item == index) else {
                bail!("规则不存在");
            };
            let target_position = if direction < 0 {
                local_position.saturating_sub(1)
            } else {
                (local_position + 1).min(local_indices.len().saturating_sub(1))
            };
            let target_index = local_indices[target_position];
            if target_index != index {
                data.rules.swap(index, target_index);
            }
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn start_scan(self: &Arc<Self>, node_ids: Option<Vec<String>>) -> Result<()> {
        self.start_scan_mode(node_ids, false).await.map(|_| ())
    }

    pub(crate) async fn start_scan_mode(
        self: &Arc<Self>,
        node_ids: Option<Vec<String>>,
        background: bool,
    ) -> Result<bool> {
        let _config = if background {
            self.config_apply.lock().await
        } else {
            self.lock_config_after_background_scan().await?
        };
        anyhow::ensure!(!self.shutting_down.load(Ordering::SeqCst), "应用正在退出");
        if self.core_install_running.load(Ordering::SeqCst) {
            bail!("内核更新中，请完成后再检测节点");
        }
        {
            let scan = self.scan.lock().await;
            if scan.running {
                return Ok(false);
            }
        }
        self.scan_cancel.store(false, Ordering::SeqCst);
        if !background {
            *self.verification_retry_after.lock().await = None;
        }
        anyhow::ensure!(!self.shutting_down.load(Ordering::SeqCst), "应用正在退出");
        if self.core_path().is_none() {
            let mut scan = self.scan.lock().await;
            scan.message = Some("找不到内置 Mihomo 内核".into());
            return Ok(false);
        }
        let target_ids = {
            let data = self.data.read().await;
            match node_ids {
                Some(ids) => {
                    let requested = ids.into_iter().collect::<HashSet<_>>();
                    let existing = data
                        .nodes
                        .iter()
                        .filter(|node| requested.contains(&node.id) && data.node_available(node))
                        .map(|node| node.id.clone())
                        .collect::<Vec<_>>();
                    if existing.is_empty() {
                        bail!("没有找到要核验的节点");
                    }
                    existing
                }
                None => data
                    .nodes
                    .iter()
                    .filter(|node| data.node_available(node))
                    .map(|node| node.id.clone())
                    .collect(),
            }
        };
        let total = target_ids.len();
        if total == 0 {
            return Ok(false);
        }
        let connected = {
            let connection = self.connection.lock().await;
            if connection.starting {
                bail!("正在建立连接，请稍后再检测节点");
            }
            connection.connected
        };
        let resume_connection = connected
            && self.data.read().await.connection_mode == ConnectionMode::Tun
            && self.runtime_probe_routes.lock().unwrap().is_empty();
        // Scheduled and incremental checks must never interrupt a live TUN session.
        if background && resume_connection {
            return Ok(false);
        }
        let network = self.network_diagnostics().await?;
        network.ensure_probe_safe()?;
        {
            let mut scan = self.scan.lock().await;
            if scan.running {
                return Ok(false);
            }
            if self.core_install_running.load(Ordering::SeqCst) {
                bail!("内核更新中，请完成后再检测节点");
            }
            *scan = ScanState {
                running: true,
                background,
                total,
                done: 0,
                failed: 0,
                current: None,
                started_at: Some(Utc::now()),
                finished_at: None,
                message: Some("正在启动探测内核".into()),
            };
            self.scan_resume_connection
                .store(resume_connection, Ordering::SeqCst);
        }
        if resume_connection {
            if let Err(error) = self.disconnect_locked().await {
                self.scan_resume_connection.store(false, Ordering::SeqCst);
                let mut scan = self.scan.lock().await;
                scan.running = false;
                scan.finished_at = Some(Utc::now());
                scan.message = Some(format!("暂停 TUN 连接失败：{error}"));
                return Err(error);
            }
            self.connection.lock().await.warning =
                Some("TUN 测速期间连接已自动暂停，完成后会自动恢复".into());
        }
        // Consume queued work before spawning: a fast setup failure may requeue
        // it immediately, so a caller must never remove it after startup.
        self.verification_queue
            .lock()
            .await
            .retain(|id| !target_ids.contains(id));
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            inner.run_scan(target_ids, background).await;
        });
        Ok(true)
    }

    async fn run_scan(self: Arc<Self>, node_ids: Vec<String>, background: bool) {
        let routing_before = crate::maintenance::verification_routing_key(&*self.data.read().await);
        let result = self.run_scan_inner(&node_ids, background).await;
        let cancelled = self.scan_cancel.load(Ordering::SeqCst)
            || result
                .as_ref()
                .is_err_and(|error| error.to_string() == "已取消");
        if cancelled && background {
            let started_at = self.scan.lock().await.started_at;
            let data = self.data.read().await;
            let mut queue = self.verification_queue.lock().await;
            for id in &node_ids {
                if data
                    .node(id)
                    .is_some_and(|node| data.node_available(node) && node.checked_at < started_at)
                    && !queue.contains(id)
                {
                    queue.push_front(id.clone());
                }
            }
        }
        if let Err(error) = &result {
            if !cancelled {
                // A failed probe setup is not evidence that every node failed.
                // Retain the queue and previous verification; back off instead
                // of quarantining healthy routes or immediately retrying a batch.
                *self.verification_retry_after.lock().await =
                    Some(Instant::now() + Duration::from_secs(15 * 60));
                let mut queue = self.verification_queue.lock().await;
                for id in &node_ids {
                    if !queue.contains(id) {
                        queue.push_back(id.clone());
                    }
                }
                self.record_network_event(&format!("后台核验暂缓：{error}"));
            }
        }
        let routing_changed = routing_before
            != crate::maintenance::verification_routing_key(&*self.data.read().await);
        let message = if cancelled {
            "检测已取消".into()
        } else {
            match result {
                Ok(message) => message,
                Err(error) => format!("检测失败：{error}"),
            }
        };
        // Keep finalization and optional resumption in the same operation as
        // releasing scan.running. A new scan/disconnect must not interleave.
        let _config = self.config_apply.lock().await;
        let resume_connection = self.scan_resume_connection.swap(false, Ordering::SeqCst);
        {
            let mut scan = self.scan.lock().await;
            scan.running = false;
            scan.current = None;
            scan.finished_at = Some(Utc::now());
            scan.message = Some(message.clone());
        }
        let mut suffix = String::new();
        if resume_connection {
            let connected = self.connection.lock().await.connected;
            if !connected {
                match self.connect_locked().await {
                    Ok(_) => suffix = "；TUN 连接已自动恢复".into(),
                    Err(error) => suffix = format!("；恢复连接失败：{error}"),
                }
            }
        } else {
            let connected = self.connection.lock().await.connected;
            if connected && (!background || routing_changed) {
                let applied = if background {
                    self.reload_runtime_config().await
                } else {
                    self.apply_connection_changes_locked().await
                };
                match applied {
                    Ok(()) => {
                        self.clear_route_apply_warning().await;
                        self.refresh_routing_warning().await;
                        if background {
                            self.trigger_exit_check();
                        }
                        suffix = "；代理配置已自动应用".into();
                    }
                    Err(error) => {
                        self.connection.lock().await.warning =
                            Some(format!("节点已更新，但代理配置未应用：{error}"));
                        suffix = "；代理配置应用失败".into();
                    }
                }
            }
        }
        if !suffix.is_empty() {
            let mut scan = self.scan.lock().await;
            scan.message = Some(format!("{message}{suffix}"));
        }
        drop(_config);
        if !cancelled {
            self.maintenance_notify.notify_one();
        }
    }

    async fn run_scan_inner(
        self: &Arc<Self>,
        node_ids: &[String],
        background: bool,
    ) -> Result<String> {
        let core_path = self
            .core_path()
            .ok_or_else(|| anyhow!("找不到内置 Mihomo 内核"))?;
        let ports = ProbePorts::allocate()?;
        let mut state = self.data.read().await.clone();
        let requested = node_ids.iter().map(String::as_str).collect::<HashSet<_>>();
        state.nodes = crate::nodes::probe_nodes(&state, &requested)?;
        let network = tokio::select! {
            biased;
            _ = wait_for_scan_cancel(&self.scan_cancel) => bail!("已取消"),
            network = self.network_diagnostics() => network?,
        };
        network.ensure_probe_safe()?;
        let config = build_probe_config_with_interface(
            &state,
            ports.proxy_port,
            ports.controller_port,
            &ports.secret,
            &self.runtime_dir,
            network.outbound_interface.as_deref(),
        )?;
        let live_routes = if self.connection.lock().await.connected {
            self.runtime_probe_routes.lock().unwrap().clone()
        } else {
            Vec::new()
        };
        let (probe, routes) = if live_routes.is_empty() {
            let (core, routes) = ProbeCore::start_parallel_cancellable(
                &core_path,
                &self.runtime_dir,
                &config,
                ports,
                node_ids.len().min(4),
                Some(&self.scan_cancel),
            )
            .await
            .context("启动节点探测内核失败")?;
            (Some(core), routes)
        } else {
            (None, live_routes)
        };
        let nodes = state
            .nodes
            .iter()
            .filter(|node| requested.contains(node.id.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        let concurrency = routes.len();
        self.scan.lock().await.message =
            Some(format!("正在通过内核并行核验出口（{concurrency} 路）"));
        let tasks = routes.into_iter().enumerate().map(|(lane, route)| {
            let nodes = &nodes;
            async move {
                let mut cancelled = false;
                for node in nodes.iter().skip(lane).step_by(concurrency) {
                    if self.scan_cancel.load(Ordering::SeqCst) { cancelled = true; break; }
                    self.scan.lock().await.current = Some(node.name.clone());
                    let result = tokio::select! {
                        result = async { if background { crate::geo::probe_node_incremental(&route, node).await } else { probe_node(&route, node).await } } => result,
                        _ = wait_for_scan_cancel(&self.scan_cancel) => { cancelled = true; break; }
                    };
                    let succeeded = result.geo.is_some();
                    self.apply_probe_result(node, result, background).await;
                    let done = {
                        let mut scan = self.scan.lock().await;
                        scan.done += 1;
                        if !succeeded { scan.failed += 1; }
                        scan.done
                    };
                    if done % 32 == 0 { let _ = self.persist().await; }
                }
                cancelled
            }
        });
        let cancelled = futures_util::future::join_all(tasks)
            .await
            .into_iter()
            .any(|value| value);
        let failed = self.scan.lock().await.failed;
        if let Some(probe) = probe {
            probe.stop().await;
        }
        {
            let mut data = self.data.write().await;
            reconcile_scan_results(&mut data);
        }
        let _ = self.persist().await;
        if cancelled {
            bail!("已取消");
        }
        let total = nodes.len();
        Ok(format!(
            "检测完成：成功 {} 个，失败 {} 个",
            total.saturating_sub(failed),
            failed
        ))
    }

    pub(crate) async fn apply_probe_result(
        &self,
        node: &ManagedNode,
        result: crate::geo::ProbeResult,
        background: bool,
    ) {
        // Confirm location before treating a rotating IP as a routing fault.
        if node.geo.as_ref().is_some_and(|old| {
            result
                .geo
                .as_ref()
                .is_none_or(|new| !old.country_code.eq_ignore_ascii_case(&new.country_code))
        }) {
            self.quarantine_node(
                &node.id,
                if result.geo.is_some() {
                    "出口地区已变化"
                } else {
                    "出口核验未通过"
                },
            )
            .await;
        }
        let mut data = self.data.write().await;
        if let Some(current) = data.nodes.iter_mut().find(|n| n.id == node.id) {
            if let Some(geo) = result.geo {
                apply_geo(current, Some(geo), result.latency_ms, Utc::now());
                current.probe_error = None;
            } else {
                current.probe_error = result.error;
                if !background {
                    current.geo = None;
                    current.latency_ms = None;
                }
                current.checked_at = Some(Utc::now());
            }
        }
    }

    pub async fn cancel_scan(&self) -> Result<()> {
        *self.verification_retry_after.lock().await =
            Some(Instant::now() + Duration::from_secs(15 * 60));
        self.scan_cancel.store(true, Ordering::SeqCst);
        self.scan.lock().await.message = Some("正在取消检测".into());
        Ok(())
    }

    pub(crate) async fn quarantine_node(&self, id: &str, reason: &str) {
        let _guard = self.config_apply.lock().await;
        self.quarantine_nodes_locked(&[id.to_owned()], reason).await;
    }

    async fn quarantine_nodes_locked(&self, ids: &[String], reason: &str) {
        let (names, mode) = {
            let mut data = self.data.write().await;
            let names = data
                .nodes
                .iter_mut()
                .filter(|n| ids.contains(&n.id) && n.probe_error.is_none())
                .map(|node| {
                    node.probe_error = Some(reason.into());
                    node.name.clone()
                })
                .collect::<Vec<_>>();
            (names, data.default_exit_mode)
        };
        if names.is_empty() {
            return;
        }
        self.record_network_event(&format!("暂停线路 {}：{reason}", names.join("、")));
        if self.connection.lock().await.connected {
            let protected = async {
                self.reload_runtime_config().await?;
                let controller = self
                    .runtime_controller
                    .lock()
                    .unwrap()
                    .clone()
                    .context("内核控制器未就绪")?;
                let client = mihomo_api::client()?;
                let response: mihomo_api::ConnectionsResponse = client
                    .get(format!("http://127.0.0.1:{}/connections", controller.port))
                    .bearer_auth(&controller.secret)
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                for connection in response
                    .connections
                    .iter()
                    .filter(|c| c.chains.iter().any(|name| names.contains(name)))
                    .filter(|c| restricted_connection(&c.chains, mode))
                {
                    mihomo_api::close_connection(&client, &controller, &connection.id).await?;
                }
                Ok::<_, anyhow::Error>(())
            }
            .await;
            if let Err(error) = protected {
                self.handle_connection_lost(&format!(
                    "无法隔离出口发生变化的节点，已断开以防跨地区：{error}"
                ))
                .await;
            } else {
                self.refresh_routing_warning().await;
            }
        }
        let _ = self.persist().await;
    }

    async fn clear_route_apply_warning(&self) {
        let mut connection = self.connection.lock().await;
        if connection.warning.as_deref().is_some_and(|warning| {
            warning.starts_with("节点已更新，但代理配置")
                || warning.starts_with("配置应用与恢复均未确认")
        }) {
            connection.warning = None;
        }
    }

    pub(crate) async fn refresh_routing_warning(&self) {
        let data = self.effective_routing_state(&*self.data.read().await);
        let region_blocked = |code: &str| {
            if data.region_pins.contains_key(&code.to_ascii_uppercase()) {
                crate::config::pinned_node_for_region(&data, code).is_none()
            } else {
                nodes_for_region(&data, code).is_empty()
            }
        };
        let paused = data.rule_pause_reasons();
        let mut connection = self.connection.lock().await;
        connection.routing_warning = if !connection.connected || data.direct_only {
            None
        } else if data.default_exit_mode == DefaultExitMode::Auto
            && crate::config::nodes_for_auto(&data).is_empty()
        {
            Some("默认出口暂无启用的节点，相关请求已阻断。请导入或启用订阅。".into())
        } else if let Some(code) = data
            .selected_region
            .as_deref()
            .filter(|_| data.default_exit_mode == DefaultExitMode::Region)
            .filter(|code| region_blocked(code))
        {
            Some(
                if data.region_pins.contains_key(&code.to_ascii_uppercase()) {
                    format!(
                        "{code} 的固定线路暂不可用，相关请求已阻断。可在节点页核验或改为自动选择。"
                    )
                } else {
                    format!("{code} 暂无已核验线路，相关代理请求已阻断。可在节点页核验或更换地区。")
                },
            )
        } else {
            let blocked = data
                .rules
                .iter()
                .filter(|rule| {
                    !paused.contains_key(&rule.id)
                        && !data.global_proxy
                        && match rule.target.kind {
                            TargetKind::Region => {
                                rule.target.value.as_deref().is_some_and(&region_blocked)
                            }
                            TargetKind::Node => rule.target.value.as_deref().is_some_and(|id| {
                                data.node(id).is_none_or(|n| {
                                    !data.node_available(n)
                                        || n.probe_error.is_some()
                                        || n.geo.is_none()
                                })
                            }),
                            _ => false,
                        }
                })
                .count();
            (blocked > 0)
                .then(|| format!("{blocked} 条规则暂无可用线路，相关请求已阻断。可在规则页查看。"))
        };
    }

    pub async fn connect(self: &Arc<Self>) -> Result<ActionResult> {
        let _config = self.lock_config_after_background_scan().await?;
        self.connect_locked().await
    }

    async fn connect_locked(self: &Arc<Self>) -> Result<ActionResult> {
        anyhow::ensure!(!self.shutting_down.load(Ordering::SeqCst), "应用正在退出");
        let already_connected = {
            let mut connection = self.connection.lock().await;
            if connection.starting {
                bail!("正在连接，请稍候");
            }
            let already = connection.connected;
            if !already {
                connection.starting = true;
                connection.error = None;
                connection.warning = None;
            }
            already
        };
        if already_connected {
            return Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: Some("已连接".into()),
            });
        }
        self.invalidate_exit_check().await;
        let result = self.connect_inner().await;
        match result {
            Ok(message) => Ok(ActionResult {
                snapshot: self.snapshot().await,
                message,
            }),
            Err(error) => {
                let cleanup_error = self.cleanup_runtime().await.err();
                {
                    let mut connection = self.connection.lock().await;
                    connection.starting = false;
                    connection.connected = false;
                    connection.started_at = None;
                    connection.proxy_port = None;
                    connection.core_pid = None;
                    connection.upload_bps = None;
                    connection.download_bps = None;
                    connection.traffic_checked_at = None;
                    connection.error = Some(error.to_string());
                    connection.warning =
                        cleanup_error.map(|cleanup| format!("连接失败后清理未完成：{cleanup}"));
                }
                Err(error)
            }
        }
    }

    async fn connect_inner(self: &Arc<Self>) -> Result<Option<String>> {
        if self.scan.lock().await.running {
            bail!("节点检测进行中，请等待检测完成后再连接");
        }
        if self.core_install_running.load(Ordering::SeqCst) {
            bail!("内核更新中，请等待更新完成后再连接");
        }
        let stale_core = self.local_core.lock().unwrap().take();
        if let Some(core) = stale_core {
            tokio::task::spawn_blocking(move || core.stop())
                .await
                .map_err(|error| anyhow!("停止旧内核失败：{error}"))??;
        }
        let state = self.effective_routing_state(&*self.data.read().await);
        validate_for_connect(&state)?;
        self.require_geo_ready(&state).await?;
        let core_path = self
            .core_path()
            .ok_or_else(|| anyhow!("找不到内置 Mihomo 内核"))?;
        if !core_path.is_file() {
            bail!("Mihomo 内核文件不存在，请重新安装 PinRoute");
        }
        let enable_tun = state.connection_mode == ConnectionMode::Tun;
        let network = self.network_diagnostics().await?;
        network.ensure_connect_safe()?;
        let proxy_port = crate::core::runtime_proxy_port(state.allow_lan, state.proxy_port)?;
        if !enable_tun {
            self.prepare_geo_runtime(&state, false).await?;
        }
        let mut config = build_runtime_config(&state, proxy_port, enable_tun, &self.runtime_dir)?;
        let controller = ControllerInfo {
            port: config.controller_port,
            secret: config.controller_secret.clone(),
        };
        let probe_routes = crate::core::ProbeRoute::allocate(
            &controller,
            &[proxy_port, controller.port, config.exit_probe_port],
            4,
        )?;
        config.yaml = crate::core::ProbeRoute::attach(&config.yaml, &probe_routes)?;
        *self.runtime_probe_routes.lock().unwrap() = probe_routes;
        system_proxy::restore(&self.data_dir)?;
        if enable_tun {
            let (readiness, yaml) = crate::core_readiness::CoreReadiness::attach(&config.yaml)?;
            let helper_status =
                helper::ensure_installed(&self.resource_dir, &core_path, &self.helper_token)
                    .await?;
            {
                let mut connection = self.connection.lock().await;
                connection.helper_installed = true;
                connection.helper_outdated = false;
                connection.helper_version = Some(helper_status.version.clone());
            }
            self.prepare_geo_runtime(&state, true).await?;
            let response = helper::request_async(
                self.helper_token.clone(),
                HelperCommand::Start { config: yaml },
                Duration::from_secs(20),
            )
            .await?;
            let status = response
                .status
                .ok_or_else(|| anyhow!("特权助手没有返回启动状态"))?;
            {
                let mut connection = self.connection.lock().await;
                connection.core_pid = status.pid;
            }
            self.wait_for_core(proxy_port).await?;
            readiness.wait().await?;
        } else {
            let core = LocalCore::start(&core_path, &self.runtime_dir, &config.yaml)?;
            let readiness = core.readiness.clone();
            let pid = core.pid();
            *self.local_core.lock().unwrap() = Some(core);
            self.connection.lock().await.core_pid = Some(pid);
            tokio::task::spawn_blocking(move || local_core::ensure_port_ready(pid, proxy_port))
                .await
                .map_err(|error| anyhow!("等待本地内核失败：{error}"))??;
            readiness.wait().await?;
        }
        self.runtime_proxy_port.store(proxy_port, Ordering::SeqCst);
        self.runtime_exit_probe_port
            .store(config.exit_probe_port, Ordering::SeqCst);
        *self.runtime_controller.lock().unwrap() = Some(controller.clone());
        let proxy_services = if enable_tun {
            0
        } else {
            system_proxy::apply(proxy_port, &self.data_dir)?
        };
        {
            let mut connection = self.connection.lock().await;
            connection.starting = false;
            connection.connected = true;
            connection.started_at = Some(Utc::now());
            connection.proxy_port = Some(proxy_port);
            connection.upload_bps = None;
            connection.download_bps = None;
            connection.traffic_checked_at = None;
            connection.error = None;
            connection.warning = network.warning();
        }
        self.start_heartbeat();
        let session_id = self
            .connection
            .lock()
            .await
            .started_at
            .unwrap_or_else(Utc::now);
        self.start_controller_monitor(controller, session_id);
        let fallback_direct = state.fallback == DefaultFallback::Direct && !state.global_proxy;
        self.trigger_exit_check();
        Ok(Some(if state.direct_only {
            if enable_tun {
                "已连接，TUN 已接管；全部流量直连，规则未启用".into()
            } else {
                format!(
                    "已连接，系统代理已接管（{proxy_services} 个网络服务）；全部流量直连，规则未启用"
                )
            }
        } else if fallback_direct {
            if enable_tun {
                "已连接，TUN 已接管；仅命中规则的流量走代理，其余直连".into()
            } else {
                format!(
                    "已连接，系统代理已接管（{proxy_services} 个网络服务）；仅命中规则的流量走代理，其余直连"
                )
            }
        } else if enable_tun {
            "已连接，TUN 已接管系统流量".into()
        } else {
            format!("已连接，系统代理已接管（{proxy_services} 个网络服务）")
        }))
    }

    async fn wait_for_core(&self, proxy_port: u16) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            // Database downloads can outlast the helper's watchdog timeout.
            // Keep the startup alive until the connected-session heartbeat takes over.
            if let Some(status) = helper::request_async(
                self.helper_token.clone(),
                HelperCommand::Heartbeat,
                Duration::from_millis(1200),
            )
            .await
            .ok()
            .and_then(|response| response.status)
            {
                if let Some(pid) = status.pid {
                    self.connection.lock().await.core_pid = Some(pid);
                }
                if !status.running {
                    let logs = helper::request_async(
                        self.helper_token.clone(),
                        HelperCommand::Logs { tail: Some(40) },
                        Duration::from_secs(3),
                    )
                    .await
                    .ok()
                    .and_then(|response| response.logs)
                    .unwrap_or_default()
                    .join("\n");
                    bail!(
                        "Mihomo 内核启动后退出：{}{}",
                        status.last_error.unwrap_or_default(),
                        if logs.is_empty() {
                            String::new()
                        } else {
                            format!("\n{logs}")
                        }
                    );
                }
            }
            if std::net::TcpStream::connect(("127.0.0.1", proxy_port)).is_ok() {
                return Ok(());
            }
            if Instant::now() > deadline {
                let logs = helper::request_async(
                    self.helper_token.clone(),
                    HelperCommand::Logs { tail: Some(15) },
                    Duration::from_secs(3),
                )
                .await
                .ok()
                .and_then(|response| response.logs)
                .unwrap_or_default()
                .join("\n");
                if logs.contains("Can't find MMDB") && logs.contains("download") {
                    bail!(
                        "IP 归属地数据库下载尚未完成，请检查网络后重试，或暂时停用 IP 归属国规则"
                    );
                }
                bail!("TUN 内核启动超时，请查看助手日志：{logs}");
            }
            sleep(Duration::from_millis(180)).await;
        }
    }

    pub async fn disconnect(self: &Arc<Self>) -> Result<ActionResult> {
        // Stop live probe lanes before shutting down their serving core. A user
        // disconnect must not turn cancelled probes into node failures.
        let _config = self.lock_config_after_scan(true).await?;
        self.scan_resume_connection.store(false, Ordering::SeqCst);
        self.disconnect_locked().await
    }

    // Caller holds config_apply so scan pauses, route changes and stale checks
    // cannot tear down a replacement session halfway through startup.
    pub(crate) async fn disconnect_locked(self: &Arc<Self>) -> Result<ActionResult> {
        let cleanup = self.cleanup_runtime().await;
        {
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
                error: cleanup
                    .as_ref()
                    .err()
                    .map(|error| format!("断开清理未完成：{error}")),
                warning: None,
                routing_warning: None,
            };
        }
        if let Err(error) = cleanup {
            return Err(anyhow!("断开未完全完成：{error}"));
        }
        let direct_inner = Arc::clone(self);
        tokio::spawn(async move {
            let _ = direct_inner.refresh_direct_exit().await;
        });
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("已断开，内核已退出，系统代理已恢复".into()),
        })
    }

    async fn cleanup_runtime(&self) -> Result<()> {
        self.invalidate_exit_check().await;
        self.heartbeat_revision.fetch_add(1, Ordering::SeqCst);
        self.runtime_controller.lock().unwrap().take();
        self.runtime_probe_routes.lock().unwrap().clear();
        if let Some(monitor) = self.controller_monitor.lock().unwrap().take() {
            monitor.abort();
        }
        *self.kernel_status.lock().unwrap() = crate::models::KernelStatus::default();
        let proxy_port = self.runtime_proxy_port.swap(0, Ordering::SeqCst);
        self.runtime_exit_probe_port.store(0, Ordering::SeqCst);
        let mut errors = Vec::new();
        if let Err(error) = system_proxy::restore(&self.data_dir) {
            errors.push(format!("恢复系统代理失败：{error}"));
        }
        let local_core = self.local_core.lock().unwrap().take();
        if let Some(core) = local_core {
            match tokio::task::spawn_blocking(move || core.stop()).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => errors.push(format!("停止本地内核失败：{error}")),
                Err(error) => errors.push(format!("停止本地内核任务失败：{error}")),
            }
        }
        match helper::status(&self.helper_token).await {
            Ok(status) if status.running => {
                match helper::request_async(
                    self.helper_token.clone(),
                    HelperCommand::Stop,
                    Duration::from_secs(8),
                )
                .await
                {
                    Ok(response) => {
                        if response.status.is_some_and(|status| status.running) {
                            errors.push("特权助手没有停止 TUN 内核".into());
                        }
                    }
                    Err(error) => errors.push(format!("停止 TUN 内核失败：{error}")),
                }
            }
            Ok(_) => {}
            Err(_) => {}
        }
        if proxy_port != 0 {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !local_core::port_is_closed(proxy_port) && Instant::now() < deadline {
                sleep(Duration::from_millis(80)).await;
            }
            if !local_core::port_is_closed(proxy_port) {
                errors.push(format!("本地代理端口 {} 仍在监听", proxy_port));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            bail!("{}", errors.join("；"))
        }
    }

    async fn refresh_helper_status(&self) {
        let response = helper::status(&self.helper_token).await;
        let expected_core = self.core_version();
        {
            let mut connection = self.connection.lock().await;
            match response {
                Ok(status) => {
                    connection.helper_installed = true;
                    connection.helper_outdated =
                        helper::needs_update(&status, expected_core.as_deref());
                    connection.helper_version = Some(status.version);
                }
                Err(_) => {
                    connection.helper_installed = false;
                    connection.helper_outdated = false;
                    connection.helper_version = None;
                }
            }
        }
    }

    pub async fn check_helper(&self) -> Result<ActionResult> {
        self.refresh_helper_status().await;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn install_helper(self: &Arc<Self>) -> Result<ActionResult> {
        let _config = self.config_apply.lock().await;
        self.ensure_not_scanning().await?;
        {
            let connection = self.connection.lock().await;
            if connection.connected || connection.starting {
                bail!("请先断开连接再重新安装特权助手");
            }
        }
        let core_path = self
            .core_path()
            .ok_or_else(|| anyhow!("找不到可用的 Mihomo 内核"))?;
        let status = helper::reinstall(&self.resource_dir, &core_path, &self.helper_token).await?;
        {
            let mut connection = self.connection.lock().await;
            connection.helper_installed = true;
            connection.helper_outdated = false;
            connection.helper_version = Some(status.version);
            connection.error = None;
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("TUN 特权助手已安装".into()),
        })
    }

    pub async fn uninstall_helper(self: &Arc<Self>) -> Result<ActionResult> {
        let _config = self.config_apply.lock().await;
        self.ensure_not_scanning().await?;
        {
            let connection = self.connection.lock().await;
            if connection.connected || connection.starting {
                bail!("请先断开连接");
            }
        }
        helper::uninstall(&self.resource_dir).await?;
        {
            let mut connection = self.connection.lock().await;
            connection.helper_installed = false;
            connection.helper_outdated = false;
            connection.helper_version = None;
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("TUN 特权助手已卸载".into()),
        })
    }

    pub async fn helper_logs(&self) -> Result<Vec<String>> {
        let mut logs = Vec::new();
        let path = self.runtime_dir.join("network-events.log");
        let events =
            tokio::task::spawn_blocking(move || pinroute_runtime::logs::tail(&path, 80)).await?;
        if !events.is_empty() {
            logs.push("— 连接与网络事件 —".into());
            logs.extend(events);
        }
        let path = self.runtime_dir.join("local-core.log");
        let local =
            tokio::task::spawn_blocking(move || pinroute_runtime::logs::tail(&path, 160)).await?;
        if !local.is_empty() {
            logs.push("— 系统代理内核 —".into());
            logs.extend(local);
        }
        let response = helper::request_async(
            self.helper_token.clone(),
            HelperCommand::Logs { tail: Some(160) },
            Duration::from_secs(3),
        )
        .await;
        match response {
            Ok(response) => {
                let helper_logs = response.logs.unwrap_or_default();
                if !helper_logs.is_empty() {
                    logs.push("— TUN 助手 —".into());
                    logs.extend(helper_logs);
                }
            }
            Err(error) if logs.is_empty() => return Err(error),
            Err(_) => {}
        }
        Ok(logs)
    }

    pub(crate) async fn reload_runtime_config(&self) -> Result<()> {
        let routes = self.runtime_probe_routes.lock().unwrap().clone();
        // Selection and reload share a gate. Preserve each private probe lane's
        // selected node even though the production core disables store-selected.
        let _selection = match routes.first() {
            Some(route) => Some(route.lock_selection().await),
            None => None,
        };
        let (state, controller, proxy_port) = {
            let mut state = self.effective_routing_state(&*self.data.read().await);
            state.block_unavailable_regions = true;
            let controller = self
                .runtime_controller
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| anyhow!("内核控制器尚未就绪"))?;
            let proxy_port = self.runtime_proxy_port.load(Ordering::SeqCst);
            if proxy_port == 0 {
                bail!("代理端口尚未就绪");
            }
            (state, controller, proxy_port)
        };
        let enable_tun = state.connection_mode == ConnectionMode::Tun;
        let mut config = build_runtime_config_with_controller(
            &state,
            proxy_port,
            enable_tun,
            controller.port,
            &controller.secret,
            self.runtime_exit_probe_port.load(Ordering::SeqCst),
            &self.runtime_dir,
        )?;
        config.yaml = crate::core::ProbeRoute::attach(&config.yaml, &routes)?;
        self.prepare_geo_runtime(&state, enable_tun).await?;
        let client = mihomo_api::client()?;
        self.invalidate_exit_check().await;
        let result = mihomo_api::reload_config(&client, &controller, &config.yaml).await;
        if let Err(error) = result.as_ref() {
            self.connection.lock().await.exit_error = Some(format!("路由更新失败：{error}"));
        }
        result
    }

    async fn apply_connection_changes_locked(self: &Arc<Self>) -> Result<()> {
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
                self.connect_locked().await.map_err(|reconnect_error| {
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
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            let mut tick = 1u32;
            let mut closed_checks = 0u8;
            let mut active_node = None;
            let mut sampled = false;
            let mut pending_exit_check = false;
            let mut last_exit_check = Instant::now();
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
                let controller = inner.runtime_controller.lock().unwrap().clone();
                let proxies =
                    if let (Some(controller), Ok(client)) = (controller, mihomo_api::client()) {
                        mihomo_api::proxies(&client, &controller).await.ok()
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
                    match inner.network_diagnostics().await {
                        Ok(network) if network.external_tun => {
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
                        Err(error)
                            if inner.heartbeat_revision.load(Ordering::SeqCst) == revision =>
                        {
                            inner.connection.lock().await.warning =
                                Some(format!("网络冲突检查未完成：{error}"));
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
                sleep(Duration::from_secs(10)).await;
                if inner.heartbeat_revision.load(Ordering::SeqCst) != revision {
                    break;
                }
                if !inner.connection.lock().await.connected {
                    break;
                }
                let proxy_port = inner.runtime_proxy_port.load(Ordering::SeqCst);
                let system_mode =
                    inner.data.read().await.connection_mode == ConnectionMode::SystemProxy;
                if proxy_port != 0 && system_mode {
                    let ownership = tokio::task::spawn_blocking(move || {
                        system_proxy::verify_active(proxy_port)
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
                                        "{change}；PinRoute 已停止接管，保留当前系统代理设置"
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
        if let Ok(mut log) = pinroute_runtime::logs::RotatingLog::open(
            &self.runtime_dir.join("network-events.log"),
            pinroute_runtime::logs::DEFAULT_POLICY,
        ) {
            let _ = log.append(format!("[{}] {reason}\n", Utc::now().to_rfc3339()).as_bytes());
        }
    }

    async fn handle_connection_lost(&self, reason: &str) {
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

fn reconcile_scan_results(data: &mut StoredState) {
    data.normalize();
    if data.default_exit_mode == DefaultExitMode::Auto || data.selected_region.is_some() {
        return;
    }
    let mut fastest: BTreeMap<String, u32> = BTreeMap::new();
    for node in &data.nodes {
        let Some(geo) = node.geo.as_ref() else {
            continue;
        };
        let latency = node.latency_ms.unwrap_or(u32::MAX);
        let code = geo.country_code.to_ascii_uppercase();
        fastest
            .entry(code)
            .and_modify(|current| *current = (*current).min(latency))
            .or_insert(latency);
    }
    if let Some((code, _)) = fastest
        .into_iter()
        .min_by(|(left_code, left), (right_code, right)| {
            left.cmp(right).then_with(|| left_code.cmp(right_code))
        })
    {
        data.selected_region = Some(code);
    }
}

async fn wait_for_scan_cancel(flag: &std::sync::atomic::AtomicBool) {
    while !flag.load(Ordering::SeqCst) {
        sleep(Duration::from_millis(100)).await;
    }
}

fn fill_strategy_exit(
    view: &mut StrategyExitView,
    proxies: &mihomo_api::ProxiesResponse,
    nodes: &[ManagedNode],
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
    let Some(node) = nodes.iter().find(|node| node.name == exit.node) else {
        view.error = Some("内核节点不在当前配置中".into());
        return;
    };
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
}

pub(crate) fn build_imported_rules(
    subscription_id: &str,
    parsed: &[ParsedSubscriptionRule],
    previous_enabled: &HashMap<String, bool>,
) -> (Vec<RouteRule>, usize) {
    let mut rules = Vec::new();
    let mut invalid = 0;
    for parsed_rule in parsed {
        let target_key = parsed_rule.target.value.as_deref().unwrap_or_default();
        let stable_source = format!(
            "{}|{}|{}|{:?}|{}",
            subscription_id,
            parsed_rule.match_type.clash_name(),
            if parsed_rule.match_type == MatchType::DomainRegex {
                parsed_rule.value.clone()
            } else {
                parsed_rule.value.to_ascii_lowercase()
            },
            parsed_rule.target.kind,
            target_key
        );
        let id = stable_id("subrule", &stable_source);
        let legacy_id = stable_id(
            "subrule",
            &format!(
                "{}|{}|{}|{:?}|{}",
                subscription_id,
                parsed_rule.match_type.clash_name(),
                parsed_rule.value.to_ascii_lowercase(),
                parsed_rule.target.kind,
                target_key
            ),
        );
        let rule = RouteRule {
            enabled: previous_enabled
                .get(&id)
                .or_else(|| previous_enabled.get(&legacy_id))
                .copied()
                .unwrap_or(true),
            id,
            match_type: parsed_rule.match_type,
            value: parsed_rule.value.clone(),
            target: parsed_rule.target.clone(),
            subscription_id: Some(subscription_id.to_string()),
        };
        if rule.validate().is_ok() {
            rules.push(rule);
        } else {
            invalid += 1;
        }
    }
    (rules, invalid)
}

pub(crate) fn subscription_rule_note(
    parsed: &ParsedSubscription,
    imported: usize,
    invalid: usize,
) -> Option<String> {
    let mut notes = Vec::new();
    if parsed.skipped_catch_all > 0 {
        notes.push(format!("跳过 {} 条订阅兜底规则", parsed.skipped_catch_all));
    }
    if parsed.skipped_unsupported + invalid > 0 {
        notes.push(format!(
            "跳过 {} 条不支持规则",
            parsed.skipped_unsupported + invalid
        ));
    }
    if parsed.duplicate_rules > 0 {
        notes.push(format!("合并 {} 条重复规则", parsed.duplicate_rules));
    }
    if notes.is_empty() {
        Some(if imported > 0 {
            format!("已导入 {imported} 条订阅规则")
        } else {
            "订阅未包含可导入规则".into()
        })
    } else {
        Some(format!("导入 {imported} 条；{}", notes.join("；")))
    }
}

pub(crate) fn process_name(process: &str, path: &str) -> Option<String> {
    let process = process.trim();
    if !process.is_empty() {
        return Some(process.to_string());
    }
    path.rsplit('/')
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

fn normalize_rule_value(match_type: crate::models::MatchType, value: &str) -> String {
    let trimmed = value.trim();
    match match_type {
        crate::models::MatchType::Domain | crate::models::MatchType::DomainSuffix => trimmed
            .trim_start_matches("+.")
            .trim_start_matches("*.")
            .trim_end_matches('.')
            .to_ascii_lowercase(),
        crate::models::MatchType::DomainKeyword => trimmed.to_ascii_lowercase(),
        crate::models::MatchType::DomainRegex
        | crate::models::MatchType::IpCidr
        | crate::models::MatchType::IpCidr6 => trimmed.to_string(),
        crate::models::MatchType::GeoIp => trimmed.to_ascii_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::{ExitCheckContext, build_imported_rules};
    use crate::models::{
        ConnectionState, MatchType, RouteRule, RuleTarget, StoredState, TargetKind,
    };
    use crate::subscription::ParsedSubscriptionRule;
    use std::collections::HashMap;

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
                id: "local".into(),
                match_type: MatchType::Domain,
                value: "example.com".into(),
                target: RuleTarget::region("CN"),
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
                id: "local".into(),
                match_type: MatchType::Domain,
                value: "example.com".into(),
                target: RuleTarget {
                    kind: TargetKind::Node,
                    value: Some("cn".into()),
                },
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
                match_type: MatchType::DomainSuffix,
                value: "old.example.com".into(),
                target: RuleTarget {
                    kind: TargetKind::Default,
                    value: None,
                },
            },
            ParsedSubscriptionRule {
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
}
