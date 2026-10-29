use crate::config::{
    build_probe_config, build_runtime_config, build_runtime_config_with_controller,
    nodes_for_region, validate_for_connect,
};
use crate::core::{ProbeCore, ProbePorts};
use crate::core_manager;
use crate::geo::{check_direct_exit, check_exit_via_proxy, probe_node};
use crate::helper;
use crate::local_core::{self, LocalCore};
use crate::manual::parsed_from_manual;
use crate::mihomo_api::{self, ControllerInfo};
use crate::models::{
    ActionResult, ConnectionMode, ConnectionState, ConnectionsSnapshot, DefaultFallback,
    LiveConnectionView, ManagedNode, ManualNodeInput, RegionPinInput, RouteRule, RoutingPolicy,
    RuleInput, RuleListItem, RulePage, RuleQuery, RuleSourceFilter, ScanState, SelectRegionInput,
    StrategyExitSnapshot, StrategyExitView, SubscriptionInput, SubscriptionSource, TargetKind,
    ThemePreference,
};
use crate::nodes::{apply_geo, build_manual_node, build_subscription_nodes, stable_id};
use crate::state::AppInner;
use crate::subscription::{
    ParsedSubscription, ParsedSubscriptionRule, fetch_subscription, parse_share_links,
    parse_subscription_bundle,
};
use crate::system_proxy;
use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;
use pinroute_ipc::HelperCommand;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

impl AppInner {
    async fn ensure_not_scanning(&self) -> Result<()> {
        if self.scan.lock().await.running {
            bail!("节点检测正在进行，请等待完成后再修改订阅或节点");
        }
        Ok(())
    }

    pub async fn rules(&self, query: RuleQuery) -> RulePage {
        let data = self.data.read().await;
        let source_names = data
            .subscriptions
            .iter()
            .map(|source| (source.id.as_str(), source.name.as_str()))
            .collect::<HashMap<_, _>>();
        let normalized_query = query.query.trim().to_lowercase();
        let total = data.rules.len();
        let enabled_total = data.rules.iter().filter(|rule| rule.enabled).count();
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
        let (connected, controller, node_geos) = {
            let connected = self.connection.lock().await.connected;
            let controller = self.runtime_controller.lock().unwrap().clone();
            let node_geos = self
                .data
                .read()
                .await
                .nodes
                .iter()
                .filter_map(|node| {
                    node.geo.as_ref().map(|geo| {
                        (
                            node.name.clone(),
                            (
                                geo.country_code.to_ascii_uppercase(),
                                geo.ip.clone(),
                                geo.checked_at,
                            ),
                        )
                    })
                })
                .collect::<HashMap<_, _>>();
            (connected, controller, node_geos)
        };
        if !connected {
            return Ok(ConnectionsSnapshot {
                connected: false,
                updated_at: Utc::now(),
                upload_total: 0,
                download_total: 0,
                connections: Vec::new(),
            });
        }
        let controller = controller.ok_or_else(|| anyhow!("内核控制器尚未就绪"))?;
        let client = mihomo_api::client()?;
        let snapshot = mihomo_api::connections(&client, &controller).await?;
        let connections = snapshot
            .connections
            .into_iter()
            .map(|connection| {
                let metadata = connection.metadata;
                let exit_node = connection
                    .chains
                    .iter()
                    .find(|name| node_geos.contains_key(name.as_str()))
                    .cloned();
                let direct = exit_node.is_none()
                    && connection
                        .chains
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case("DIRECT"));
                let reject = exit_node.is_none()
                    && connection
                        .chains
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case("REJECT"));
                let geo = exit_node
                    .as_deref()
                    .and_then(|name| node_geos.get(name))
                    .cloned();
                let host = [
                    metadata.host.as_str(),
                    metadata.sniff_host.as_str(),
                    metadata.destination_ip.as_str(),
                    metadata.remote_destination.as_str(),
                ]
                .into_iter()
                .find(|value| !value.trim().is_empty())
                .unwrap_or_default()
                .to_string();
                LiveConnectionView {
                    id: connection.id,
                    host,
                    destination_ip: metadata.destination_ip,
                    destination_port: metadata.destination_port.clone(),
                    network: metadata.network,
                    inbound: if metadata.inbound_name.is_empty() {
                        metadata.kind
                    } else {
                        metadata.inbound_name
                    },
                    source: join_host_port(&metadata.source_ip, &metadata.source_port),
                    process: process_name(&metadata.process, &metadata.process_path),
                    process_path: (!metadata.process_path.is_empty())
                        .then_some(metadata.process_path),
                    rule: connection.rule,
                    rule_payload: connection.rule_payload,
                    chains: connection.chains,
                    exit_kind: if geo.is_some() {
                        "proxy".into()
                    } else if direct {
                        "direct".into()
                    } else if reject {
                        "reject".into()
                    } else {
                        "unknown".into()
                    },
                    exit_node: exit_node.or_else(|| {
                        direct
                            .then(|| "DIRECT".to_string())
                            .or_else(|| reject.then(|| "REJECT".to_string()))
                    }),
                    country_code: geo.as_ref().map(|item| item.0.clone()),
                    last_verified_ip: geo.as_ref().map(|item| item.1.clone()),
                    last_verified_at: geo.as_ref().map(|item| item.2),
                    started_at: chrono::DateTime::parse_from_rfc3339(&connection.start)
                        .ok()
                        .map(|value| value.with_timezone(&Utc)),
                    upload: connection.upload,
                    download: connection.download,
                }
            })
            .collect();
        Ok(ConnectionsSnapshot {
            connected: true,
            updated_at: Utc::now(),
            upload_total: snapshot.upload_total,
            download_total: snapshot.download_total,
            connections,
        })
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
        let has_default = data.selected_region.is_some();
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
                let group_name = if !rule.enabled {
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
                let error = if !rule.enabled {
                    Some("规则已停用".to_string())
                } else if data.direct_only {
                    Some("全部直连模式下未启用".to_string())
                } else if data.global_proxy {
                    Some("全局代理模式下未启用".to_string())
                } else {
                    None
                };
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
        if still_applies {
            *self.direct_exit.lock().unwrap() = Some(geo);
        }
        Ok(())
    }

    async fn refresh_rule_route_metadata(&self) -> Result<()> {
        let (controller, proxy_port) = {
            let controller = self.runtime_controller.lock().unwrap().clone();
            let proxy_port = self.runtime_proxy_port.load(Ordering::SeqCst);
            (controller, proxy_port)
        };
        let (Some(controller), true) = (controller, proxy_port != 0) else {
            return Ok(());
        };
        let client = mihomo_api::client()?;
        let proxies = mihomo_api::proxies(&client, &controller).await?;
        let Some(exit) = proxies.group_exit("PIN-CURRENT") else {
            return Ok(());
        };
        let geo = {
            let data = self.data.read().await;
            data.nodes
                .iter()
                .find(|node| node.name == exit.node)
                .and_then(|node| node.geo.clone())
        };
        let Some(geo) = geo else {
            return Ok(());
        };
        let data = self.data.read().await;
        let mode_matches =
            !data.direct_only && data.fallback == DefaultFallback::Direct && !data.global_proxy;
        drop(data);
        let controller_matches = self
            .runtime_controller
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|current| current == &controller);
        let still_applies =
            mode_matches && controller_matches && self.connection.lock().await.connected;
        if still_applies {
            let mut connection = self.connection.lock().await;
            connection.exit_ip = Some(geo.ip);
            connection.exit_country = Some(geo.country_code);
        }
        Ok(())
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
        if self.connection.lock().await.connected {
            bail!("请先断开连接再更新内核");
        }
        if self.core_install_running.swap(true, Ordering::SeqCst) {
            bail!("正在准备内核更新，请稍候");
        }
        let result = self.install_core_update_inner().await;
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
        let resolution = core_manager::resolve_core(&self.data_dir, &self.resource_dir);
        self.update_core_resolution(resolution);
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
        if self.core_install_running.load(Ordering::SeqCst) {
            bail!("内核正在更新，请稍候");
        }
        let resolution = core_manager::resolve_core(&self.data_dir, &self.resource_dir);
        let version = resolution.version.clone();
        let has_core = resolution.path.is_some();
        let warning = resolution.warning.clone();
        self.update_core_resolution(resolution);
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
        self.ensure_not_scanning().await?;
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
            build_subscription_nodes(&source_id, &[], &data.nodes, parsed.proxies)
        };
        {
            let mut data = self.data.write().await;
            data.subscriptions.push(source);
            data.nodes.extend(nodes);
            data.rules.extend(imported_rules);
            data.normalize();
        }
        self.persist().await?;
        let _ = self.try_apply_connection_changes().await;
        self.start_scan(None).await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if import_rules && imported_rule_count == 0 {
                format!("订阅已导入 {node_count} 个节点；未发现可导入规则，正在检测真实出口")
            } else if import_rules {
                format!(
                    "订阅已导入 {node_count} 个节点、{imported_rule_count} 条规则，正在检测真实出口"
                )
            } else {
                format!("订阅已导入 {node_count} 个节点，正在检测真实出口")
            }),
        })
    }

    pub async fn refresh_subscription(
        self: &Arc<Self>,
        subscription_id: String,
    ) -> Result<ActionResult> {
        self.ensure_not_scanning().await?;
        let source = {
            let data = self.data.read().await;
            data.subscriptions
                .iter()
                .find(|source| source.id == subscription_id)
                .cloned()
                .ok_or_else(|| anyhow!("订阅不存在"))?
        };
        let (content, usage) = if let Some(content) = source.content.clone() {
            (content, source.usage.clone())
        } else if let Some(url) = source.url.as_deref() {
            let fetched = fetch_subscription(url)
                .await
                .map_err(|error| anyhow!("下载订阅失败：{error}"))?;
            (fetched.content, fetched.usage)
        } else {
            bail!("订阅没有可用的下载地址");
        };
        let parsed = match parse_subscription_bundle(&content) {
            Ok(parsed) => parsed,
            Err(error) => {
                if let Some(item) = self
                    .data
                    .write()
                    .await
                    .subscriptions
                    .iter_mut()
                    .find(|item| item.id == subscription_id)
                {
                    item.last_error = Some(error.to_string());
                }
                self.persist().await?;
                return Err(error);
            }
        };
        {
            let mut data = self.data.write().await;
            let previous_enabled = data
                .rules
                .iter()
                .filter(|rule| rule.subscription_id.as_deref() == Some(subscription_id.as_str()))
                .map(|rule| (rule.id.clone(), rule.enabled))
                .collect::<HashMap<_, _>>();
            let (imported_rules, invalid_rules) = if source.import_rules {
                build_imported_rules(&subscription_id, &parsed.rules, &previous_enabled)
            } else {
                (Vec::new(), 0)
            };
            let rule_import_note = source
                .import_rules
                .then(|| subscription_rule_note(&parsed, imported_rules.len(), invalid_rules))
                .flatten();
            let imported_rule_count = imported_rules.len();
            let previous: Vec<_> = data
                .nodes
                .iter()
                .filter(|node| node.subscription_id.as_deref() == Some(subscription_id.as_str()))
                .cloned()
                .collect();
            let others: Vec<_> = data
                .nodes
                .iter()
                .filter(|node| node.subscription_id.as_deref() != Some(subscription_id.as_str()))
                .cloned()
                .collect();
            let replacement =
                build_subscription_nodes(&subscription_id, &previous, &others, parsed.proxies);
            data.nodes
                .retain(|node| node.subscription_id.as_deref() != Some(subscription_id.as_str()));
            data.nodes.extend(replacement);
            data.rules
                .retain(|rule| rule.subscription_id.as_deref() != Some(subscription_id.as_str()));
            data.rules.extend(imported_rules);
            let node_count = data
                .nodes
                .iter()
                .filter(|node| node.subscription_id.as_deref() == Some(subscription_id.as_str()))
                .count();
            if let Some(item) = data
                .subscriptions
                .iter_mut()
                .find(|item| item.id == subscription_id)
            {
                item.updated_at = Some(Utc::now());
                item.node_count = node_count;
                item.last_error = None;
                item.rule_count = imported_rule_count;
                item.rule_import_note = rule_import_note;
                item.usage = usage;
            }
            data.normalize();
        }
        self.persist().await?;
        let _ = self.try_apply_connection_changes().await;
        self.start_scan(None).await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("订阅已更新，正在重新检测节点".into()),
        })
    }

    pub async fn delete_subscription(
        self: &Arc<Self>,
        subscription_id: String,
    ) -> Result<ActionResult> {
        self.ensure_not_scanning().await?;
        {
            let mut data = self.data.write().await;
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
            data.normalize();
        }
        self.persist().await?;
        self.apply_connection_changes().await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("订阅已删除".into()),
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
            let content = if let Some(content) = source.content.clone() {
                usage = source.usage.clone();
                content
            } else if let Some(url) = source.url.as_deref() {
                let fetched = fetch_subscription(url)
                    .await
                    .map_err(|error| anyhow!("下载订阅失败：{error}"))?;
                usage = fetched.usage;
                fetched.content
            } else {
                bail!("订阅没有可用的下载地址");
            };
            Some(match parse_subscription_bundle(&content) {
                Ok(parsed) => parsed,
                Err(error) => {
                    if let Some(item) = self
                        .data
                        .write()
                        .await
                        .subscriptions
                        .iter_mut()
                        .find(|item| item.id == subscription_id)
                    {
                        item.last_error = Some(error.to_string());
                    }
                    self.persist().await?;
                    return Err(error);
                }
            })
        } else {
            None
        };
        let rule_count = {
            let mut data = self.data.write().await;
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
                item.rule_count = count;
                item.rule_import_note = note.clone();
                item.last_error = None;
                if enabled {
                    item.usage = usage;
                }
            }
            data.normalize();
            count
        };
        self.persist().await?;
        self.apply_connection_changes().await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if enabled {
                format!("已导入 {rule_count} 条订阅规则")
            } else {
                "已停止导入该订阅的规则".into()
            }),
        })
    }

    pub async fn add_manual_node(self: &Arc<Self>, input: ManualNodeInput) -> Result<ActionResult> {
        self.ensure_not_scanning().await?;
        let parsed = parsed_from_manual(input)?;
        let node = {
            let data = self.data.read().await;
            build_manual_node(parsed, &data.nodes, None)
        };
        {
            let mut data = self.data.write().await;
            data.nodes.push(node);
            data.normalize();
        }
        self.persist().await?;
        self.start_scan(None).await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("节点已添加，正在检测真实出口".into()),
        })
    }

    pub async fn add_manual_links(
        self: &Arc<Self>,
        links: String,
        name_override: Option<String>,
    ) -> Result<ActionResult> {
        self.ensure_not_scanning().await?;
        let parsed = parse_share_links(&links)?;
        let mut added = 0;
        {
            let mut data = self.data.write().await;
            for item in parsed {
                let node = build_manual_node(item, &data.nodes, name_override.as_deref());
                data.nodes.push(node);
                added += 1;
            }
            data.normalize();
        }
        if added == 0 {
            bail!("没有添加任何节点");
        }
        self.persist().await?;
        self.start_scan(None).await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(format!("已添加 {added} 个节点，正在检测真实出口")),
        })
    }

    pub async fn delete_manual_node(self: &Arc<Self>, node_id: String) -> Result<ActionResult> {
        self.ensure_not_scanning().await?;
        {
            let mut data = self.data.write().await;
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
            data.normalize();
        }
        self.persist().await?;
        self.apply_connection_changes().await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("节点已删除".into()),
        })
    }

    pub async fn select_region(self: &Arc<Self>, input: SelectRegionInput) -> Result<ActionResult> {
        let code = input.code.trim().to_ascii_uppercase();
        if code.len() != 2 || !code.chars().all(|ch| ch.is_ascii_alphabetic()) {
            bail!("请选择有效的地区");
        }
        {
            let mut data = self.data.write().await;
            if nodes_for_region(&data, &code).is_empty() {
                bail!("{code} 地区还没有可用节点，请先检测节点");
            }
            data.selected_region = Some(code.clone());
        }
        self.persist().await?;
        self.apply_connection_changes().await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(format!("已切换默认出口地区：{code}")),
        })
    }

    pub async fn set_region_pin(self: &Arc<Self>, input: RegionPinInput) -> Result<ActionResult> {
        let code = input.region.trim().to_ascii_uppercase();
        if code.len() != 2 || !code.chars().all(|ch| ch.is_ascii_alphabetic()) {
            bail!("请选择有效的地区");
        }
        let message = {
            let mut data = self.data.write().await;
            match input.node_id {
                Some(node_id) => {
                    let node = data
                        .node(&node_id)
                        .cloned()
                        .ok_or_else(|| anyhow!("节点不存在"))?;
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
            }
        };
        self.persist().await?;
        self.apply_connection_changes().await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

    pub async fn set_routing_policy(
        self: &Arc<Self>,
        policy: RoutingPolicy,
    ) -> Result<ActionResult> {
        {
            let mut data = self.data.write().await;
            match policy {
                RoutingPolicy::Direct => {
                    data.direct_only = true;
                    data.global_proxy = false;
                }
                RoutingPolicy::Split => {
                    data.direct_only = false;
                    data.global_proxy = false;
                }
                RoutingPolicy::Global => {
                    data.direct_only = false;
                    data.global_proxy = true;
                }
            }
        }
        self.persist().await?;
        self.apply_connection_changes().await?;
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
        self.data.write().await.fallback = fallback;
        self.persist().await?;
        self.apply_connection_changes().await?;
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
        self.data.write().await.connection_mode = mode;
        self.persist().await?;
        if connected {
            let _guard = self.config_apply.lock().await;
            if let Err(error) = self.disconnect().await {
                self.data.write().await.connection_mode = previous;
                self.persist().await?;
                let _ = self.connect().await;
                bail!("切换接管方式失败，已尝试恢复原连接：{error}");
            }
            if let Err(error) = self.connect().await {
                self.data.write().await.connection_mode = previous;
                self.persist().await?;
                return match self.connect().await {
                    Ok(_) => Err(anyhow!("切换接管方式失败，已恢复原连接：{error}")),
                    Err(rollback_error) => Err(anyhow!(
                        "切换接管方式失败，恢复原连接也失败：{error}；{rollback_error}"
                    )),
                };
            }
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
        self.data.write().await.allow_lan = allow_lan;
        self.persist().await?;
        self.apply_connection_changes().await?;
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

    pub async fn set_dns_enhanced(self: &Arc<Self>, enabled: bool) -> Result<ActionResult> {
        let connected = {
            let connection = self.connection.lock().await;
            connection.connected
        };
        self.data.write().await.dns_enhanced = enabled;
        self.persist().await?;
        self.apply_connection_changes().await?;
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
        self.data.write().await.ipv6_enabled = enabled;
        self.persist().await?;
        self.apply_connection_changes().await?;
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
        {
            let mut data = self.data.write().await;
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
        }
        self.persist().await?;
        self.apply_connection_changes().await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn delete_rule(self: &Arc<Self>, rule_id: String) -> Result<ActionResult> {
        {
            let mut data = self.data.write().await;
            if data
                .rules
                .iter()
                .find(|rule| rule.id == rule_id)
                .is_some_and(|rule| rule.subscription_id.is_some())
            {
                bail!("订阅规则会随订阅更新，不能单独删除；可以停用或删除订阅");
            }
            data.rules.retain(|rule| rule.id != rule_id);
        }
        self.persist().await?;
        self.apply_connection_changes().await?;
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
        {
            let mut data = self.data.write().await;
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
        }
        self.persist().await?;
        self.apply_connection_changes().await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn start_scan(self: &Arc<Self>, node_ids: Option<Vec<String>>) -> Result<()> {
        if self.core_install_running.load(Ordering::SeqCst) {
            bail!("内核更新中，请完成后再检测节点");
        }
        {
            let scan = self.scan.lock().await;
            if scan.running {
                return Ok(());
            }
        }
        if self.core_path().is_none() {
            let mut scan = self.scan.lock().await;
            scan.message = Some("找不到内置 Mihomo 内核".into());
            return Ok(());
        }
        let target_ids = {
            let data = self.data.read().await;
            match node_ids {
                Some(ids) => {
                    let requested = ids.into_iter().collect::<HashSet<_>>();
                    let existing = data
                        .nodes
                        .iter()
                        .filter(|node| requested.contains(&node.id))
                        .map(|node| node.id.clone())
                        .collect::<Vec<_>>();
                    if existing.is_empty() {
                        bail!("没有找到要核验的节点");
                    }
                    existing
                }
                None => data.nodes.iter().map(|node| node.id.clone()).collect(),
            }
        };
        let total = target_ids.len();
        if total == 0 {
            return Ok(());
        }
        let connected = self.connection.lock().await.connected;
        let resume_connection =
            connected && self.data.read().await.connection_mode == ConnectionMode::Tun;
        self.scan_resume_connection
            .store(resume_connection, Ordering::SeqCst);
        if resume_connection {
            self.disconnect().await?;
            self.connection.lock().await.warning =
                Some("TUN 测速期间连接已自动暂停，完成后会自动恢复".into());
        }
        {
            let mut scan = self.scan.lock().await;
            *scan = ScanState {
                running: true,
                total,
                done: 0,
                failed: 0,
                current: None,
                started_at: Some(Utc::now()),
                finished_at: None,
                message: Some("正在启动探测内核".into()),
            };
        }
        self.scan_cancel.store(false, Ordering::SeqCst);
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            inner.run_scan(target_ids).await;
        });
        Ok(())
    }

    async fn run_scan(self: Arc<Self>, node_ids: Vec<String>) {
        let result = self.run_scan_inner(&node_ids).await;
        let message = match result {
            Ok(message) => message,
            Err(error) if error.to_string() == "已取消" => "检测已取消".into(),
            Err(error) => format!("检测失败：{error}"),
        };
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
                match self.connect().await {
                    Ok(_) => suffix = "；TUN 连接已自动恢复".into(),
                    Err(error) => suffix = format!("；恢复连接失败：{error}"),
                }
            }
        } else {
            let connected = self.connection.lock().await.connected;
            if connected {
                match self.apply_connection_changes().await {
                    Ok(()) => suffix = "；代理配置已自动应用".into(),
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
    }

    async fn run_scan_inner(self: &Arc<Self>, node_ids: &[String]) -> Result<String> {
        let core_path = self
            .core_path()
            .ok_or_else(|| anyhow!("找不到内置 Mihomo 内核"))?;
        let ports = ProbePorts::allocate()?;
        let state = self.data.read().await.clone();
        let config = build_probe_config(
            &state,
            ports.proxy_port,
            ports.controller_port,
            &ports.secret,
        )?;
        let probe = ProbeCore::start(&core_path, &self.runtime_dir, &config, ports)
            .await
            .context("启动节点探测内核失败")?;
        let requested = node_ids.iter().map(String::as_str).collect::<HashSet<_>>();
        let nodes: Vec<(String, String)> = state
            .nodes
            .iter()
            .filter(|node| requested.contains(node.id.as_str()))
            .map(|node| (node.id.clone(), node.name.clone()))
            .collect();
        {
            let mut scan = self.scan.lock().await;
            scan.message = Some("正在逐个验证出口 IP".into());
        }
        let mut failed = 0usize;
        let mut cancelled = false;
        for (index, (node_id, node_name)) in nodes.iter().enumerate() {
            if self.scan_cancel.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            {
                let mut scan = self.scan.lock().await;
                scan.current = Some(node_name.clone());
                scan.done = index;
            }
            let node = {
                let data = self.data.read().await;
                data.node(node_id).cloned()
            };
            let Some(node) = node else {
                failed += 1;
                continue;
            };
            let result = tokio::select! {
                result = probe_node(&probe, &node) => result,
                _ = wait_for_scan_cancel(&self.scan_cancel) => {
                    cancelled = true;
                    break;
                }
            };
            let succeeded = result.geo.is_some();
            {
                let mut data = self.data.write().await;
                if let Some(current) = data.nodes.iter_mut().find(|item| item.id == *node_id) {
                    if let Some(geo) = result.geo {
                        apply_geo(current, Some(geo), result.latency_ms, Utc::now());
                        current.probe_error = None;
                    } else {
                        current.probe_error = result.error;
                        current.geo = None;
                        current.latency_ms = None;
                        current.checked_at = None;
                    }
                }
            }
            if !succeeded {
                failed += 1;
            }
            {
                let mut scan = self.scan.lock().await;
                scan.done = index + 1;
                scan.failed = failed;
            }
            if index % 3 == 0 {
                let _ = self.persist().await;
            }
        }
        probe.stop().await;
        if !cancelled {
            self.data.write().await.normalize();
            self.ensure_default_region().await;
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

    async fn ensure_default_region(&self) {
        let mut data = self.data.write().await;
        if data.selected_region.is_some() {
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
        if let Some((code, _)) =
            fastest
                .into_iter()
                .min_by(|(left_code, left), (right_code, right)| {
                    left.cmp(right).then_with(|| left_code.cmp(right_code))
                })
        {
            data.selected_region = Some(code);
        }
    }

    pub async fn cancel_scan(&self) -> Result<()> {
        self.scan_cancel.store(true, Ordering::SeqCst);
        self.scan.lock().await.message = Some("正在取消检测".into());
        Ok(())
    }

    pub async fn connect(self: &Arc<Self>) -> Result<ActionResult> {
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
                    connection.exit_ip = None;
                    connection.exit_country = None;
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
        let state = self.data.read().await.clone();
        validate_for_connect(&state)?;
        let core_path = self
            .core_path()
            .ok_or_else(|| anyhow!("找不到内置 Mihomo 内核"))?;
        if !core_path.is_file() {
            bail!("Mihomo 内核文件不存在，请重新安装 PinRoute");
        }
        let enable_tun = state.connection_mode == ConnectionMode::Tun;
        let proxy_port = crate::core::runtime_proxy_port(state.allow_lan)?;
        let config = build_runtime_config(&state, proxy_port, enable_tun)?;
        let controller = ControllerInfo {
            port: config.controller_port,
            secret: config.controller_secret.clone(),
        };
        system_proxy::restore(&self.data_dir)?;
        if enable_tun {
            let helper_status =
                helper::ensure_installed(&self.resource_dir, &core_path, &self.helper_token)
                    .await?;
            {
                let mut connection = self.connection.lock().await;
                connection.helper_installed = true;
                connection.helper_outdated = false;
                connection.helper_version = Some(helper_status.version.clone());
            }
            let response = helper::request_async(
                self.helper_token.clone(),
                HelperCommand::Start {
                    config: config.yaml,
                },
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
        } else {
            let core = LocalCore::start(&core_path, &self.runtime_dir, &config.yaml)?;
            let pid = core.pid();
            *self.local_core.lock().unwrap() = Some(core);
            self.connection.lock().await.core_pid = Some(pid);
            tokio::task::spawn_blocking(move || local_core::ensure_port_ready(pid, proxy_port))
                .await
                .map_err(|error| anyhow!("等待本地内核失败：{error}"))??;
        }
        self.runtime_proxy_port.store(proxy_port, Ordering::SeqCst);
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
            connection.warning = None;
        }
        self.start_heartbeat();
        self.start_controller_monitor(controller);
        let fallback_direct = state.fallback == DefaultFallback::Direct && !state.global_proxy;
        if state.direct_only {
            let direct_inner = Arc::clone(self);
            tokio::spawn(async move {
                let _ = direct_inner.refresh_direct_exit().await;
            });
        } else if fallback_direct {
            let direct_inner = Arc::clone(self);
            tokio::spawn(async move {
                let _ = direct_inner.refresh_rule_route_metadata().await;
                let _ = direct_inner.refresh_direct_exit().await;
            });
        } else {
            self.trigger_exit_check();
        }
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
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Ok(status) = helper::status(&self.helper_token).await {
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
                bail!("TUN 内核启动超时，请查看助手日志");
            }
            sleep(Duration::from_millis(180)).await;
        }
    }

    pub async fn disconnect(self: &Arc<Self>) -> Result<ActionResult> {
        self.heartbeat_running.store(false, Ordering::SeqCst);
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
                exit_ip: None,
                exit_country: None,
                upload_bps: None,
                download_bps: None,
                traffic_checked_at: None,
                error: cleanup
                    .as_ref()
                    .err()
                    .map(|error| format!("断开清理未完成：{error}")),
                warning: None,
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
        self.heartbeat_running.store(false, Ordering::SeqCst);
        self.runtime_controller.lock().unwrap().take();
        let proxy_port = self.runtime_proxy_port.swap(0, Ordering::SeqCst);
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

    pub async fn check_helper(&self) -> Result<ActionResult> {
        let response = helper::status(&self.helper_token).await;
        {
            let mut connection = self.connection.lock().await;
            match response {
                Ok(status) => {
                    connection.helper_installed = true;
                    connection.helper_outdated = status.version != pinroute_ipc::HELPER_VERSION;
                    connection.helper_version = Some(status.version);
                }
                Err(_) => {
                    connection.helper_installed = false;
                    connection.helper_outdated = false;
                    connection.helper_version = None;
                }
            }
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn install_helper(self: &Arc<Self>) -> Result<ActionResult> {
        if self.connection.lock().await.connected {
            bail!("请先断开连接再重新安装特权助手");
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
        if self.connection.lock().await.connected {
            bail!("请先断开连接");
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
        if let Ok(content) =
            tokio::fs::read_to_string(self.runtime_dir.join("local-core.log")).await
        {
            let mut local = content
                .lines()
                .rev()
                .take(160)
                .map(str::to_string)
                .collect::<Vec<_>>();
            local.reverse();
            if !local.is_empty() {
                logs.push("— 系统代理内核 —".into());
                logs.extend(local);
            }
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

    async fn reload_runtime_config(&self) -> Result<()> {
        let (state, controller, proxy_port) = {
            let state = self.data.read().await.clone();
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
        let config = build_runtime_config_with_controller(
            &state,
            proxy_port,
            enable_tun,
            controller.port,
            &controller.secret,
        )?;
        let client = mihomo_api::client()?;
        mihomo_api::reload_config(&client, &controller, &config.yaml).await
    }

    async fn apply_connection_changes(self: &Arc<Self>) -> Result<()> {
        let connected = {
            let connection = self.connection.lock().await;
            connection.connected
        };
        if !connected {
            return Ok(());
        }
        let _guard = self.config_apply.lock().await;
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
                let _ = self.disconnect().await;
                self.connect().await.map_err(|reconnect_error| {
                    anyhow!("配置热更新失败（{hot_error}），自动重连也失败：{reconnect_error}")
                })?;
                let mut connection = self.connection.lock().await;
                connection.warning = Some(format!("配置热更新失败，已自动重建连接：{hot_error}"));
                Ok(())
            }
        }
    }

    async fn try_apply_connection_changes(self: &Arc<Self>) -> Result<()> {
        let connected = self.connection.lock().await.connected;
        if !connected {
            return Ok(());
        }
        let _guard = self.config_apply.lock().await;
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
            Err(error) => {
                self.connection.lock().await.warning =
                    Some(format!("节点已更新，但代理配置暂未热更新：{error}"));
                Err(error)
            }
        }
    }

    fn trigger_exit_check(self: &Arc<Self>) {
        if self.exit_check_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let checker = Arc::clone(self);
        tokio::spawn(async move {
            let (direct_only, fallback_direct) = {
                let data = checker.data.read().await;
                (
                    data.direct_only,
                    data.fallback == DefaultFallback::Direct && !data.global_proxy,
                )
            };
            if direct_only {
                let _ = checker.refresh_direct_exit().await;
                checker.exit_check_running.store(false, Ordering::SeqCst);
                return;
            }
            if fallback_direct {
                let _ = checker.refresh_rule_route_metadata().await;
                let _ = checker.refresh_direct_exit().await;
                checker.exit_check_running.store(false, Ordering::SeqCst);
                return;
            }
            let proxy_port = checker.runtime_proxy_port.load(Ordering::SeqCst);
            if proxy_port != 0 {
                let proxy_url = format!("http://127.0.0.1:{proxy_port}");
                match check_exit_via_proxy(&proxy_url).await {
                    Ok(actual) => {
                        if checker.runtime_proxy_port.load(Ordering::SeqCst) != proxy_port {
                            checker.exit_check_running.store(false, Ordering::SeqCst);
                            return;
                        }
                        let expected = {
                            let data = checker.data.read().await;
                            data.selected_region.clone()
                        };
                        if expected
                            .as_deref()
                            .is_some_and(|code| !code.eq_ignore_ascii_case(&actual.country_code))
                        {
                            checker
                                .handle_connection_lost(&format!(
                                    "当前出口已变为 {}（{}），与所选地区 {} 不符，已自动断开",
                                    actual.country_code,
                                    actual.ip,
                                    expected.unwrap_or_default()
                                ))
                                .await;
                            checker.exit_check_running.store(false, Ordering::SeqCst);
                            return;
                        }
                        let mut connection = checker.connection.lock().await;
                        if connection.connected {
                            connection.exit_ip = Some(actual.ip);
                            connection.exit_country = Some(actual.country_code);
                            if connection
                                .warning
                                .as_deref()
                                .is_some_and(|warning| warning.starts_with("出口信息暂未更新"))
                            {
                                connection.warning = None;
                            }
                        }
                    }
                    Err(error) => {
                        let mut connection = checker.connection.lock().await;
                        if connection.connected {
                            connection.warning = Some(format!("出口信息暂未更新：{error}"));
                        }
                    }
                }
            }
            checker.exit_check_running.store(false, Ordering::SeqCst);
        });
    }

    fn start_heartbeat(self: &Arc<Self>) {
        if self.heartbeat_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            let mut tick = 0u32;
            let mut closed_checks = 0u8;
            while inner.heartbeat_running.load(Ordering::SeqCst) {
                let _ = helper::request_async(
                    inner.helper_token.clone(),
                    HelperCommand::Heartbeat,
                    Duration::from_secs(4),
                )
                .await;
                if tick % 30 == 0 {
                    inner.trigger_exit_check();
                }
                let (direct_only, fallback_direct) = {
                    let data = inner.data.read().await;
                    (
                        data.direct_only,
                        data.fallback == DefaultFallback::Direct && !data.global_proxy,
                    )
                };
                if fallback_direct && !direct_only {
                    let _ = inner.refresh_rule_route_metadata().await;
                }
                tick = tick.wrapping_add(1);
                sleep(Duration::from_secs(10)).await;
                if !inner.connection.lock().await.connected {
                    break;
                }
                let proxy_port = inner.runtime_proxy_port.load(Ordering::SeqCst);
                if proxy_port != 0 && local_core::port_is_closed(proxy_port) {
                    closed_checks += 1;
                    if closed_checks >= 2 {
                        inner
                            .handle_connection_lost("代理内核已退出，连接已自动断开")
                            .await;
                        break;
                    }
                } else {
                    closed_checks = 0;
                }
            }
            inner.heartbeat_running.store(false, Ordering::SeqCst);
        });
    }

    fn start_controller_monitor(self: &Arc<Self>, controller: ControllerInfo) {
        let traffic_inner = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                if !traffic_inner.controller_is_current(&controller) {
                    break;
                }
                let (sender, mut receiver) = tokio::sync::mpsc::channel(8);
                let stream_controller = controller.clone();
                let producer = tokio::spawn(async move {
                    let _ = mihomo_api::stream_traffic(stream_controller, sender).await;
                });
                while let Some(sample) = receiver.recv().await {
                    if !traffic_inner.controller_is_current(&controller) {
                        break;
                    }
                    let mut connection = traffic_inner.connection.lock().await;
                    if !connection.connected {
                        break;
                    }
                    connection.upload_bps = Some(sample.up);
                    connection.download_bps = Some(sample.down);
                    connection.traffic_checked_at = Some(Utc::now());
                }
                producer.abort();
                if !traffic_inner.controller_is_current(&controller)
                    || !traffic_inner.connection.lock().await.connected
                {
                    break;
                }
                sleep(Duration::from_secs(1)).await;
            }
        });
    }

    fn controller_is_current(&self, controller: &ControllerInfo) -> bool {
        self.runtime_controller
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|current| current == controller)
    }

    async fn handle_connection_lost(&self, reason: &str) {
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
            exit_ip: None,
            exit_country: None,
            upload_bps: None,
            download_bps: None,
            traffic_checked_at: None,
            error: Some(match cleanup_error {
                Some(cleanup) => format!("{reason}；清理未完成：{cleanup}"),
                None => reason.to_string(),
            }),
            warning: None,
        };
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
    view.last_verified_at = Some(geo.checked_at);
}

fn build_imported_rules(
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
            parsed_rule.value.to_ascii_lowercase(),
            parsed_rule.target.kind,
            target_key
        );
        let id = stable_id("subrule", &stable_source);
        let rule = RouteRule {
            enabled: previous_enabled.get(&id).copied().unwrap_or(true),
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

fn subscription_rule_note(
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

fn process_name(process: &str, path: &str) -> Option<String> {
    let process = process.trim();
    if !process.is_empty() {
        return Some(process.to_string());
    }
    path.rsplit('/')
        .find(|part| !part.is_empty())
        .map(str::to_string)
}

fn join_host_port(host: &str, port: &str) -> String {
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
    use super::build_imported_rules;
    use crate::models::{MatchType, RuleTarget, TargetKind};
    use crate::subscription::ParsedSubscriptionRule;
    use std::collections::HashMap;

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
