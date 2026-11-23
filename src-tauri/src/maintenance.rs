use crate::{
    app::{build_imported_rules, subscription_rule_note},
    models::{ActionResult, ManagedNode, StoredState, SubscriptionSource},
    nodes,
    state::AppInner,
    subscription::fetch_subscription_progress,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MaintenancePreferences {
    pub subscriptions_enabled: bool,
    pub subscription_hours: u32,
    pub verification_enabled: bool,
    pub verification_minutes: u32,
}
impl Default for MaintenancePreferences {
    fn default() -> Self {
        Self {
            subscriptions_enabled: true,
            subscription_hours: 6,
            verification_enabled: true,
            verification_minutes: 60,
        }
    }
}
impl MaintenancePreferences {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=168).contains(&self.subscription_hours),
            "订阅更新间隔需为 1–168 小时"
        );
        ensure!(
            (15..=10080).contains(&self.verification_minutes),
            "出口复核间隔需为 15–10080 分钟"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RefreshMetadata {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_resources: bool,
    pub checked_at: Option<DateTime<Utc>>,
    pub failures: u32,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_hash: Option<String>,
    pub fetched_at: Option<DateTime<Utc>>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionPreview {
    pub capacity: Option<crate::capacity::Capacity>,
    pub token: String,
    pub source_name: String,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
    pub rules_before: usize,
    pub rules_after: usize,
    pub rule_note: Option<String>,
    pub note: String,
}
pub struct PendingSubscription {
    pub view: SubscriptionPreview,
    pub baseline: Vec<u8>,
    pub next: StoredState,
    pub source: SubscriptionSource,
    pub created: std::time::Instant,
    expiry_task: Option<tokio::task::AbortHandle>,
}
const SUBSCRIPTION_PREVIEW_TTL: Duration = Duration::from_secs(300);

impl PendingSubscription {
    pub(crate) fn new(view: SubscriptionPreview, baseline: Vec<u8>, next: StoredState, source: SubscriptionSource) -> Self {
        Self { view, baseline, next, source, created: std::time::Instant::now(), expiry_task: None }
    }
}

impl Drop for PendingSubscription {
    fn drop(&mut self) {
        if let Some(task) = self.expiry_task.take() {
            task.abort();
        }
    }
}

fn subscription_due(
    source: &SubscriptionSource,
    prefs: &MaintenancePreferences,
    now: DateTime<Utc>,
) -> bool {
    if !prefs.subscriptions_enabled
        || !source.enabled
        || !source.auto_update
        || source.url.is_none()
        || source.content.is_some()
    {
        return false;
    }
    let minutes = if source.refresh.failures > 0 {
        (15_i64 * (1_i64 << source.refresh.failures.saturating_sub(1).min(5))).min(360)
    } else {
        i64::from(prefs.subscription_hours.clamp(1, 168)) * 60
    };
    source
        .refresh
        .checked_at
        .or(source.updated_at)
        .is_none_or(|at| now < at || now.signed_duration_since(at).num_minutes() >= minutes)
}

pub(crate) fn verification_due(node: &ManagedNode, minutes: u32, now: DateTime<Utc>) -> bool {
    let retry = node.probe_error.is_some();
    let minutes = if retry {
        15
    } else {
        i64::from(minutes.clamp(15, 10080))
    };
    let checked = node.checked_at;
    checked.is_none_or(|at| now < at || now.signed_duration_since(at).num_minutes() >= minutes)
}

pub(crate) fn due_nodes(data: &StoredState, limit: usize) -> Vec<String> {
    let now = Utc::now();
    let mut nodes = data
        .nodes
        .iter()
        .filter(|n| {
            data.node_available(n)
                && verification_due(n, data.maintenance.verification_minutes, now)
        })
        .collect::<Vec<_>>();
    // Failed nodes wait before retrying; fresh and never-checked nodes cannot be
    // starved by a broken node at the start of a large subscription.
    nodes.sort_by_key(|n| n.checked_at);
    nodes
        .into_iter()
        .take(limit)
        .map(|n| n.id.clone())
        .collect()
}

pub(crate) fn verification_routing_key(data: &StoredState) -> Vec<u8> {
    let nodes = data
        .nodes
        .iter()
        .map(|n| {
            (
                &n.id,
                n.geo.as_ref().map(|g| &g.country_code),
                n.probe_error.is_some(),
            )
        })
        .collect::<Vec<_>>();
    serde_json::to_vec(&(
        nodes,
        data.default_exit_mode,
        &data.selected_region,
        &data.region_pins,
    ))
    .expect("serializable routing state")
}

fn same_source(a: &SubscriptionSource, b: &SubscriptionSource) -> bool {
    a.url == b.url
        && a.content == b.content
        && a.import_rules == b.import_rules
        && a.enabled == b.enabled
        && a.auto_update == b.auto_update
}

impl AppInner {
    pub async fn set_subscription_auto_update(
        self: &Arc<Self>,
        id: String,
        enabled: bool,
    ) -> Result<ActionResult> {
        let _guard = self.config_apply.lock().await;
        let old = {
            let mut data = self.data.write().await;
            let source = data.subscriptions.iter_mut().find(|s| s.id == id).context("订阅不存在")?;
            ensure!(!enabled || (source.url.is_some() && source.content.is_none()), "粘贴内容的订阅不支持自动更新");
            let old = source.auto_update;
            source.auto_update = enabled;
            old
        };
        if let Err(error) = self.persist().await {
            if let Some(source) = self.data.write().await.subscriptions.iter_mut().find(|s| s.id == id) {
                source.auto_update = old;
            }
            return Err(error);
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if enabled { "此订阅已开启自动更新" } else { "此订阅已关闭自动更新，仍可手动刷新" }.into()),
        })
    }

    pub async fn set_maintenance_preferences(
        self: &Arc<Self>,
        preferences: MaintenancePreferences,
    ) -> Result<ActionResult> {
        preferences.validate()?;
        let _guard = self.config_apply.lock().await;
        let old = self.data.read().await.maintenance.clone();
        self.data.write().await.maintenance = preferences;
        if let Err(e) = self.persist().await {
            self.data.write().await.maintenance = old;
            return Err(e);
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("自动更新设置已保存".into()),
        })
    }

    pub async fn refresh_subscription(self: &Arc<Self>, id: String) -> Result<ActionResult> {
        self.refresh_subscription_impl(id, false).await
    }

    pub async fn preview_subscription(self: &Arc<Self>, id: String) -> Result<SubscriptionPreview> {
        let _refresh = self.subscription_refresh.try_lock().context("已有订阅正在更新，请稍候")?;
        self.prepare_user_edit().await?;
        *self.pending_subscription.lock().await = None;
        let source = self.data.read().await.subscriptions.iter().find(|s| s.id == id).cloned().context("订阅不存在")?;
        self.subscription_job.phase("下载订阅及依赖资源");
        self.prepare_source(&source, false, true).await?;
        Ok(self.pending_subscription.lock().await.as_ref().context("预览已失效")?.view.clone())
    }

    pub async fn discard_subscription_preview(&self, token: String) {
        let mut pending = self.pending_subscription.lock().await;
        if pending.as_ref().is_some_and(|p| p.view.token == token) { *pending = None; }
    }

    pub(crate) async fn store_subscription_preview(self: &Arc<Self>, mut preview: PendingSubscription) {
        let token = preview.view.token.clone();
        let remaining = SUBSCRIPTION_PREVIEW_TTL.saturating_sub(preview.created.elapsed());
        let weak = Arc::downgrade(self);
        let mut pending = self.pending_subscription.lock().await;
        let task = tokio::spawn(async move {
            tokio::time::sleep(remaining).await;
            if let Some(inner) = weak.upgrade() {
                inner.discard_subscription_preview(token).await;
            }
        });
        preview.expiry_task = Some(task.abort_handle());
        *pending = Some(preview);
    }

    pub async fn apply_subscription_preview(self: &Arc<Self>, token: String) -> Result<ActionResult> {
        let _refresh = self.subscription_refresh.try_lock().context("已有订阅正在更新，请稍候")?;
        self.prepare_user_edit().await?;
        let _config = self.lock_config_after_background_scan().await?;
        self.ensure_not_scanning().await?;
        let mut pending = self.pending_subscription.lock().await;
        let preview = pending.as_ref().context("预览已失效，请重新刷新订阅")?;
        ensure!(preview.view.token == token && preview.created.elapsed() < SUBSCRIPTION_PREVIEW_TTL, "预览已过期，请重新刷新订阅");
        // Strict baseline includes verification and subscription metadata so no
        // newer background work is overwritten by this immutable candidate.
        ensure!(serde_json::to_vec(&*self.data.read().await)? == preview.baseline, "配置在预览后已变化，请重新刷新订阅");
        let next = preview.next.clone();
        let source = preview.source.clone();
        let note = preview.view.note.clone();
        self.transact_routing_data_locked(|data| { *data = next; Ok(()) }).await?;
        *pending = None; drop(pending); drop(_config);
        self.finish_subscription_refresh(&source, note).await
    }

    async fn refresh_subscription_impl(
        self: &Arc<Self>,
        id: String,
        background: bool,
    ) -> Result<ActionResult> {
        let _refresh = self
            .subscription_refresh
            .try_lock()
            .context("已有订阅正在更新，请稍候")?;
        if background {
            self.ensure_not_scanning().await?;
        } else {
            self.prepare_user_edit().await?;
        }
        let source = self
            .data
            .read()
            .await
            .subscriptions
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .context("订阅不存在")?;
        if background {
            ensure!(subscription_due(&source, &self.data.read().await.maintenance, Utc::now()), "此订阅无需自动更新");
        }
        let result = self.refresh_source(&source, background).await;
        if let Err(error) = &result {
            let _config = self.config_apply.lock().await;
            let mut data = self.data.write().await;
            if let Some(item) = data
                .subscriptions
                .iter_mut()
                .find(|s| s.id == id && same_source(s, &source))
            {
                item.last_error = Some(error.to_string());
                item.refresh.checked_at = Some(Utc::now());
                item.refresh.failures = item.refresh.failures.saturating_add(1);
            }
            drop(data);
            self.persist().await?;
        }
        let note = result?;
        self.finish_subscription_refresh(&source, note).await
    }

    async fn finish_subscription_refresh(self: &Arc<Self>, source: &SubscriptionSource, note: String) -> Result<ActionResult> {
        {
            let data = self.data.read().await;
            let mut queue = self.verification_queue.lock().await;
            for node in data.nodes.iter().filter(|n| {
                data.node_available(n)
                    && (n.subscription_id.as_deref() == Some(source.id.as_str())
                        || n.checked_at.is_none())
            }) {
                if !queue.contains(&node.id) {
                    queue.push_back(node.id.clone());
                }
            }
        }
        let scan_note = match self.start_queued_verification().await {
            Ok(count) if count > 0 => format!("；正在分批检查真实出口，本批 {count} 个节点"),
            Ok(_) => {
                if source.enabled {
                    "；出口检查已排队，等待当前操作完成".into()
                } else {
                    "；来源已停用，未安排出口检查".into()
                }
            }
            Err(error) => format!("；节点已保存，出口检查等待重试：{error}"),
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(format!("{note}{scan_note}")),
        })
    }

    async fn refresh_source(
        self: &Arc<Self>,
        source: &SubscriptionSource,
        conditional: bool,
    ) -> Result<String> {
        self.prepare_source(source, conditional, false).await
    }

    async fn prepare_source(self: &Arc<Self>, source: &SubscriptionSource, conditional: bool, preview_only: bool) -> Result<String> {
        let port = self.subscription_proxy_port().await;
        let fetched = if let Some(content) = &source.content {
            crate::subscription::FetchedSubscription {
                content: content.clone(),
                host: String::new(),
                usage: source.usage.clone(),
                etag: None,
                last_modified: None,
                not_modified: false,
            }
        } else {
            let can_revalidate = conditional
                && !source.refresh.has_resources
                && source.refresh.content_hash.is_some()
                && source
                    .refresh
                    .fetched_at
                    .is_some_and(|at| (0..24).contains(&(Utc::now() - at).num_hours()));
            fetch_subscription_progress(
                source.url.as_deref().context("订阅没有下载地址")?,
                source.refresh.etag.as_deref().filter(|_| can_revalidate),
                source
                    .refresh
                    .last_modified
                    .as_deref()
                    .filter(|_| can_revalidate),
                port,
                preview_only.then_some(&self.subscription_job),
            )
            .await?
        };
        if preview_only { self.subscription_job.phase("解析订阅并下载规则与节点资源"); }
        let hash = if fetched.not_modified {
            source.refresh.content_hash.clone()
        } else {
            Some(format!("{:x}", Sha256::digest(fetched.content.as_bytes())))
        };
        let has_resources = if fetched.not_modified { source.refresh.has_resources } else { crate::rule_resources::has_dependencies(&fetched.content) };
        let unchanged = !has_resources && (fetched.not_modified || (hash.is_some() && hash == source.refresh.content_hash));
        let parsed = if unchanged {
            None
        } else {
            let parsed = crate::rule_resources::resolve(&fetched.content, &source.id, &self.data_dir, port, source.import_rules).await?;
            Some(parsed)
        };
        let _config = if conditional {
            self.config_apply.lock().await
        } else {
            self.lock_config_after_background_scan().await?
        };
        self.ensure_not_scanning().await?;
        let current = self.data.read().await.clone();
        let latest = current
            .subscriptions
            .iter()
            .find(|s| s.id == source.id)
            .context("订阅已删除，已丢弃下载结果")?;
        ensure!(
            same_source(latest, source),
            "订阅设置已改变，已丢弃过期下载结果，请重试"
        );
        let mut next = current.clone();
        let mut note = "订阅内容未变化".to_string();
        if let Some(parsed) = parsed {
            crate::rule_resources::merge(&mut next, parsed.resources.clone());
            let previous = current
                .nodes
                .iter()
                .filter(|n| n.subscription_id.as_deref() == Some(&source.id))
                .cloned()
                .collect::<Vec<_>>();
            let others = current
                .nodes
                .iter()
                .filter(|n| n.subscription_id.as_deref() != Some(&source.id))
                .cloned()
                .collect::<Vec<_>>();
            let replacement = nodes::build_subscription_nodes(
                &source.id,
                &previous,
                &others,
                parsed.proxies.clone(),
            )?;
            let old_ids = previous
                .iter()
                .map(|n| n.id.clone())
                .collect::<HashSet<_>>();
            let new_ids = replacement
                .iter()
                .map(|n| n.id.clone())
                .collect::<HashSet<_>>();
            let added = new_ids.difference(&old_ids).count();
            let removed = old_ids.difference(&new_ids).count();
            // Retain stable order as well as IDs, so a server-side reorder does not reload routing.
            let mut remaining = replacement
                .iter()
                .cloned()
                .map(|n| (n.id.clone(), n))
                .collect::<HashMap<_, _>>();
            next.nodes = current
                .nodes
                .iter()
                .filter_map(|node| {
                    if node.subscription_id.as_deref() == Some(&source.id) {
                        remaining.remove(&node.id)
                    } else {
                        Some(node.clone())
                    }
                })
                .collect();
            for node in replacement {
                if let Some(node) = remaining.remove(&node.id) {
                    next.nodes.push(node);
                }
            }
            nodes::invalidate_changed_verification(&current.nodes, &mut next.nodes);
            nodes::validate_dependencies(&next.nodes)?;
            let old_signatures = nodes::verification_signatures(&current.nodes);
            let new_signatures = nodes::verification_signatures(&next.nodes);
            let changed = next
                .nodes
                .iter()
                .filter(|n| {
                    old_signatures.contains_key(&n.id)
                        && old_signatures.get(&n.id) != new_signatures.get(&n.id)
                })
                .count();
            if old_signatures != new_signatures {
                if preview_only { self.subscription_job.phase("校验节点与前置代理"); }
                self.validate_complete_nodes(&next.nodes).await?;
            }
            let old_enabled = current
                .rules
                .iter()
                .filter(|r| r.subscription_id.as_deref() == Some(&source.id))
                .map(|r| (r.id.clone(), r.enabled))
                .collect::<HashMap<_, _>>();
            let (rules, invalid) = if source.import_rules {
                build_imported_rules(&source.id, &parsed.rules, &old_enabled)
            } else {
                (Vec::new(), 0)
            };
            let item = next
                .subscriptions
                .iter_mut()
                .find(|s| s.id == source.id)
                .unwrap();
            item.node_count = new_ids.len();
            item.rule_count = rules.len();
            item.rule_import_note = source
                .import_rules
                .then(|| subscription_rule_note(&parsed, rules.len(), invalid))
                .flatten();
            next.rules
                .retain(|r| r.subscription_id.as_deref() != Some(&source.id));
            next.rules.extend(rules);
            next.normalize();
            if crate::backup::full_config_hash(&current) != crate::backup::full_config_hash(&next) {
                next.subscriptions
                    .iter_mut()
                    .find(|s| s.id == source.id)
                    .unwrap()
                    .updated_at = Some(Utc::now());
                note = format!(
                    "订阅已更新：新增 {added}、参数变化 {changed}、移除 {removed} 个节点；规则已同步"
                );
            }
        }
        let item = next
            .subscriptions
            .iter_mut()
            .find(|s| s.id == source.id)
            .unwrap();
        item.last_error = None;
        if fetched.usage.is_some() {
            item.usage = fetched.usage;
        }
        item.refresh = RefreshMetadata {
            has_resources,
            checked_at: Some(Utc::now()),
            failures: 0,
            etag: fetched.etag.or_else(|| {
                fetched
                    .not_modified
                    .then(|| source.refresh.etag.clone())
                    .flatten()
            }),
            last_modified: fetched.last_modified.or_else(|| {
                fetched
                    .not_modified
                    .then(|| source.refresh.last_modified.clone())
                    .flatten()
            }),
            content_hash: hash,
            note: Some(note.clone()),
            fetched_at: if fetched.not_modified {
                source.refresh.fetched_at
            } else {
                Some(Utc::now())
            },
        };
        if preview_only {
            let old_signatures = nodes::verification_signatures(&current.nodes);
            let new_signatures = nodes::verification_signatures(&next.nodes);
            let in_source = |node: &&ManagedNode| node.subscription_id.as_deref() == Some(source.id.as_str());
            let added = next.nodes.iter().filter(in_source).filter(|n| !old_signatures.contains_key(&n.id)).map(|n| n.name.clone()).collect();
            let removed = current.nodes.iter().filter(in_source).filter(|n| !new_signatures.contains_key(&n.id)).map(|n| n.name.clone()).collect();
            let changed = next.nodes.iter().filter(in_source).filter(|n| old_signatures.contains_key(&n.id) && old_signatures.get(&n.id) != new_signatures.get(&n.id)).map(|n| n.name.clone()).collect();
            self.subscription_job.phase("检查完整配置容量");
            let capacity = Some(self.check_capacity(&next).await?);
            let view = SubscriptionPreview { capacity,
                token: uuid::Uuid::new_v4().to_string(), source_name: source.name.clone(), added, removed, changed,
                rules_before: current.rules.iter().filter(|r| r.subscription_id.as_deref() == Some(source.id.as_str())).count(),
                rules_after: next.rules.iter().filter(|r| r.subscription_id.as_deref() == Some(source.id.as_str())).count(),
                rule_note: next.subscriptions.iter().find(|s| s.id == source.id).and_then(|s| s.rule_import_note.clone()), note: note.clone(),
            };
            self.store_subscription_preview(PendingSubscription::new(view, serde_json::to_vec(&current)?, next, source.clone())).await;
            return Ok(note);
        }
        self.transact_routing_data_locked(|data| {
            *data = next;
            Ok(())
        })
        .await?;
        Ok(note)
    }

    pub fn start_maintenance_monitor(self: &Arc<Self>) {
        let inner = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(30)) => {},
                _ = inner.maintenance_notify.notified() => {},
            }
            while !inner.shutting_down.load(Ordering::SeqCst) {
                let _ = inner.maintenance_tick().await;
                // Drain large imports promptly instead of idling a minute
                // between batches. The timer still drives ordinary schedules.
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {},
                    _ = inner.maintenance_notify.notified() => {},
                }
            }
        });
    }

    pub(crate) async fn maintenance_tick(self: &Arc<Self>) -> Result<()> {
        if self.shutting_down.load(Ordering::SeqCst)
            || self.core_install_running.load(Ordering::SeqCst)
            || self.scan.lock().await.running
        {
            return Ok(());
        }
        {
            let connection = self.connection.lock().await;
            if connection.starting {
                return Ok(());
            }
        }
        let due = {
            let data = self.data.read().await;
            data.subscriptions
                .iter()
                .filter(|s| subscription_due(s, &data.maintenance, Utc::now()))
                .min_by_key(|s| s.refresh.checked_at.or(s.updated_at))
                .map(|s| s.id.clone())
        };
        if let Some(id) = due {
            let _ = self.refresh_subscription_impl(id, true).await;
        }
        if self.scan.lock().await.running {
            return Ok(());
        }
        self.start_queued_verification().await?;
        Ok(())
    }

    pub(crate) async fn schedule_active_verification(
        self: &Arc<Self>,
        proxies: &crate::mihomo_api::ProxiesResponse,
    ) {
        // A heartbeat observes routing; it must not enqueue the same in-flight
        // nodes again or turn every configured group into a one-minute scan.
        if self.scan.lock().await.running {
            return;
        }
        let active = {
            use crate::sync_util::MutexExt;
            self.kernel_status
                .lock_recover()
                .connections
                .as_ref()
                .map(|s| {
                    s.connections
                        .iter()
                        .filter_map(|c| c.exit_node.clone())
                        .collect::<HashSet<_>>()
                })
                .unwrap_or_default()
        };
        {
            let data = self.data.read().await;
            if !data.maintenance.verification_enabled {
                return;
            }
            let mut queue = self.verification_queue.lock().await;
            for id in active_verification_targets(&data, proxies, &active, Utc::now()) {
                queue.retain(|queued| queued != &id);
                queue.push_front(id);
            }
        }
        let _ = self.start_queued_verification().await;
    }

    pub(crate) async fn start_queued_verification(self: &Arc<Self>) -> Result<usize> {
        if self
            .verification_retry_after
            .lock()
            .await
            .is_some_and(|at| tokio::time::Instant::now() < at)
        {
            return Ok(0);
        }
        let targets = {
            let data = self.data.read().await;
            let mut queue = self.verification_queue.lock().await;
            queue.retain(|id| data.node(id).is_some_and(|n| data.node_available(n)));
            let mut targets = queue.iter().take(8).cloned().collect::<Vec<_>>();
            if data.maintenance.verification_enabled {
                for id in due_nodes(&data, 8) {
                    if targets.len() == 8 {
                        break;
                    }
                    if !targets.contains(&id) {
                        targets.push(id);
                    }
                }
            }
            targets
        };
        if targets.is_empty() {
            return Ok(0);
        }
        if self.start_scan_mode(Some(targets.clone()), true).await? {
            Ok(targets.len())
        } else {
            Ok(0)
        }
    }
}

fn active_verification_targets(
    data: &StoredState,
    proxies: &crate::mihomo_api::ProxiesResponse,
    active: &HashSet<String>,
    now: DateTime<Utc>,
) -> Vec<String> {
    if !data.maintenance.verification_enabled {
        return Vec::new();
    }
    let default = (!data.direct_only)
        .then(|| proxies.group_exit("PIN-CURRENT"))
        .flatten();
    data.nodes
        .iter()
        .filter(|node| {
            data.node_available(node)
                && (active.contains(&node.name)
                    || default.as_ref().is_some_and(|exit| exit.node == node.name))
                && verification_due(node, data.maintenance.verification_minutes, now)
        })
        .map(|node| node.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{HttpFixture, TestDir, http_response};
    use std::sync::{Mutex, atomic::AtomicUsize};

    fn source(url: String) -> SubscriptionSource {
        serde_json::from_value(serde_json::json!({"id":"source", "name":"fixture", "url":url, "createdAt":Utc::now(), "updatedAt":null, "nodeCount":0, "lastError":null, "importRules":true})).unwrap()
    }
    fn yaml(password: &str, rule: &str) -> String {
        format!(
            "proxies:\n  - {{name: Stable, type: ss, server: stable.vendor.example, port: 443, cipher: aes-128-gcm, password: {password}}}\nrules:\n  - DOMAIN,{rule},DIRECT\n  - GEOIP,CN,DIRECT\n"
        )
    }
    #[tokio::test]
    async fn per_source_auto_update_persists_skips_background_and_keeps_manual_refresh() {
        let hits = Arc::new(AtomicUsize::new(0));
        let calls = hits.clone();
        let server = HttpFixture::new(move |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            http_response("200 OK", "", yaml("secret", "example.test").as_bytes())
        }).await;
        let dir = TestDir::new();
        let mut state = crate::test_support::config();
        let source = source(server.url());
        assert!(source.auto_update, "legacy subscriptions retain scheduled updates");
        assert!(subscription_due(&source, &state.maintenance, Utc::now()));
        state.subscriptions.push(source.clone());
        let app = crate::test_support::app(dir.path(), state);
        let result = app.set_subscription_auto_update(source.id.clone(), false).await.unwrap();
        assert!(!result.snapshot.subscriptions[0].auto_update);
        assert!(app.data.read().await.subscriptions[0].enabled);
        let stored: StoredState = serde_json::from_slice(&std::fs::read(dir.path().join("state.json")).unwrap()).unwrap();
        assert!(!stored.subscriptions[0].auto_update);
        assert!(!subscription_due(&stored.subscriptions[0], &stored.maintenance, Utc::now()));
        assert!(app.refresh_subscription_impl(source.id.clone(), true).await.is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        let preview = app.preview_subscription(source.id.clone()).await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 1, "manual refresh still downloads");
        app.discard_subscription_preview(preview.token).await;
        app.set_subscription_auto_update(source.id.clone(), true).await.unwrap();
        let data = app.data.read().await;
        assert!(subscription_due(&data.subscriptions[0], &data.maintenance, Utc::now()));
        drop(data);
        assert!(app.set_subscription_auto_update("missing".into(), false).await.is_err());
    }

    #[tokio::test]
    async fn inline_subscription_cannot_enable_auto_update() {
        let dir = TestDir::new();
        let mut state = crate::test_support::config();
        let mut source = source("https://example.test".into());
        source.url = None;
        source.content = Some(yaml("secret", "example.test"));
        state.subscriptions.push(source.clone());
        let app = crate::test_support::app(dir.path(), state);
        assert!(app.set_subscription_auto_update(source.id.clone(), true).await.is_err());
        assert!(!subscription_due(&source, &app.data.read().await.maintenance, Utc::now()));
    }
    #[tokio::test]
    async fn http_error_document_preserves_subscription_nodes_pins_and_rules() {
        let server = HttpFixture::new(|_| {
            http_response("200 OK", "Content-Type: application/json\r\n", br#"{"error":"subscription expired"}"#)
        }).await;
        let dir = TestDir::new();
        let mut state = crate::test_support::config();
        state.maintenance.verification_enabled = false;
        let source = source(server.url());
        // Keep an independent manual node: the all-empty core validator must
        // not be the only thing that protects an existing source from errors.
        let mut node = state.nodes[0].clone();
        node.id = "subscribed-node".into();
        node.name = "Feed node".into();
        node.proxy["name"] = node.name.clone().into();
        node.subscription_id = Some(source.id.clone());
        node.manual = false;
        state.nodes.push(node.clone());
        state.subscriptions.push(source.clone());
        state.region_pins.insert("US".into(), node.id.clone());
        state.rules.push(serde_json::from_value(serde_json::json!({
            "id":"local-rule", "matchType":"domain", "value":"local.example", "enabled":true,
            "target":{"kind":"node","value":node.id}
        })).unwrap());
        state.rules.push(serde_json::from_value(serde_json::json!({
            "id":"source-rule", "matchType":"domain", "value":"feed.example", "enabled":true,
            "subscriptionId":source.id, "target":{"kind":"direct"}
        })).unwrap());
        let before = serde_json::to_value(&state).unwrap();
        let app = crate::test_support::app(dir.path(), state);
        let error = app.refresh_source(&source, true).await.unwrap_err();
        assert!(error.to_string().contains("原有订阅已保留"), "{error:#}");
        assert_eq!(serde_json::to_value(&*app.data.read().await).unwrap(), before);
    }

    #[test]
    fn scheduling_bounds_retries_and_distinguishes_ip_checks_from_country_cache() {
        let now = Utc::now();
        let mut s = source("https://example.test".into());
        let prefs = MaintenancePreferences::default();
        assert!(subscription_due(&s, &prefs, now));
        s.refresh.checked_at = Some(now - chrono::Duration::hours(5));
        assert!(!subscription_due(&s, &prefs, now));
        s.refresh.failures = 2;
        s.refresh.checked_at = Some(now - chrono::Duration::minutes(29));
        assert!(!subscription_due(&s, &prefs, now));
        assert!(subscription_due(
            &s,
            &prefs,
            now + chrono::Duration::minutes(2)
        ));
        s.enabled = false;
        assert!(!subscription_due(&s, &prefs, now));
        let mut node = crate::test_support::config().nodes.remove(0);
        node.checked_at = Some(now);
        assert!(!verification_due(&node, 60, now));
        assert!(verification_due(
            &node,
            60,
            now + chrono::Duration::hours(1)
        ));
        node.probe_error = Some("offline".into());
        assert!(!verification_due(
            &node,
            60,
            now + chrono::Duration::minutes(14)
        ));
        assert!(verification_due(
            &node,
            60,
            now + chrono::Duration::minutes(15)
        ));
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core and local HTTP server"]
    async fn real_http_refresh_reuses_304_but_invalidates_same_endpoint_credentials_and_preserves_rules()
     {
        let count = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (calls, headers) = (count.clone(), requests.clone());
        let server = HttpFixture::new(move |request| {
            headers.lock().unwrap().push(request);
            match calls.fetch_add(1, Ordering::SeqCst) {
                0 => http_response(
                    "200 OK",
                    "ETag: \"v1\"\r\n",
                    yaml("old", "old.example").as_bytes(),
                ),
                1 => http_response(
                    "304 Not Modified",
                    "subscription-userinfo: upload=3; download=7; total=100\r\n",
                    b"",
                ),
                _ => http_response(
                    "200 OK",
                    "ETag: \"v2\"\r\n",
                    yaml("new", "old.example").as_bytes(),
                ),
            }
        })
        .await;
        let dir = TestDir::new();
        let mut state = StoredState::default();
        state.subscriptions.push(source(server.url()));
        let app = crate::test_support::app(dir.path(), state);
        let get_source = || async { app.data.read().await.subscriptions[0].clone() };
        app.refresh_source(&get_source().await, true).await.unwrap();
        let node_id = app.data.read().await.nodes[0].id.clone();
        {
            let mut data = app.data.write().await;
            data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.1", "countryCode":"US", "country":"US", "source":"fixture", "checkedAt":Utc::now()})).unwrap());
            data.nodes[0].checked_at = Some(Utc::now());
            data.rules[0].enabled = false;
        }
        let before = app.data.read().await.clone();
        let note = app.refresh_source(&get_source().await, true).await.unwrap();
        assert_eq!(note, "订阅内容未变化");
        let after = app.data.read().await.clone();
        assert_eq!(
            before.nodes[0].geo.as_ref().unwrap().ip,
            after.nodes[0].geo.as_ref().unwrap().ip
        );
        assert_eq!(
            crate::backup::config_hash(&before, dir.path()),
            crate::backup::config_hash(&after, dir.path())
        );
        assert_eq!(
            after.subscriptions[0]
                .usage
                .as_ref()
                .unwrap()
                .download_bytes,
            7
        );
        assert!(
            requests.lock().unwrap()[1]
                .to_ascii_lowercase()
                .contains("if-none-match: \"v1\"")
        );
        app.refresh_source(&get_source().await, true).await.unwrap();
        let after = app.data.read().await;
        assert_eq!(after.nodes[0].id, node_id);
        assert_eq!(after.nodes[0].proxy["password"].as_str(), Some("new"));
        assert!(after.nodes[0].geo.is_none() && after.nodes[0].checked_at.is_none());
        assert!(!after.rules[0].enabled);
        assert_eq!(after.rules.len(), 2);
    }

    #[tokio::test]
    async fn subscription_preview_expiry_releases_state_and_cancels_replaced_timers() {
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), StoredState::default());
        let pending = |token: &str| PendingSubscription::new(
            SubscriptionPreview {
                capacity: None, token: token.into(), source_name: "expiry".into(),
                added: vec![], removed: vec![], changed: vec![], rules_before: 0,
                rules_after: 0, rule_note: None, note: String::new(),
            },
            vec![0; 1024], StoredState::default(), source("https://example.com/".into()),
        );
        let timer = || async {
            app.pending_subscription.lock().await.as_ref().unwrap().expiry_task.as_ref().unwrap().clone()
        };
        app.store_subscription_preview(pending("old")).await;
        let old_timer = timer().await;
        app.store_subscription_preview(pending("new")).await;
        tokio::time::timeout(Duration::from_secs(1), async {
            while !old_timer.is_finished() { tokio::task::yield_now().await; }
        }).await.unwrap();
        app.discard_subscription_preview("old".into()).await;
        assert_eq!(app.pending_subscription.lock().await.as_ref().unwrap().view.token, "new");
        let new_timer = timer().await;
        app.discard_subscription_preview("new".into()).await;
        tokio::time::timeout(Duration::from_secs(1), async {
            while !new_timer.is_finished() { tokio::task::yield_now().await; }
        }).await.unwrap();
        assert!(app.pending_subscription.lock().await.is_none());

        let mut expired = pending("expired");
        expired.created -= SUBSCRIPTION_PREVIEW_TTL;
        app.store_subscription_preview(expired).await;
        tokio::time::timeout(Duration::from_secs(1), async {
            while app.pending_subscription.lock().await.is_some() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.unwrap();

        app.store_subscription_preview(pending("shutdown")).await;
        let last_timer = timer().await;
        let weak = Arc::downgrade(&app);
        drop(app);
        assert!(weak.upgrade().is_none(), "expiry must not retain the application");
        tokio::time::timeout(Duration::from_secs(1), async {
            while !last_timer.is_finished() { tokio::task::yield_now().await; }
        }).await.unwrap();
    }

    #[tokio::test]
    async fn subscription_preview_is_immutable_and_rejects_stale_configuration() {
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let server = HttpFixture::new(move |_| {
            let version = count.fetch_add(1, Ordering::SeqCst);
            http_response("200 OK", "", yaml(&format!("password-{version}"), "preview.example").as_bytes())
        }).await;
        let dir = TestDir::new(); let mut state = StoredState::default(); state.direct_only = true;
        let mut subscription = source(server.url()); subscription.enabled = false;
        state.subscriptions.push(subscription);
        let app = crate::test_support::app(dir.path(), state);
        let preview = app.preview_subscription("source".into()).await.unwrap();
        assert_eq!(preview.added, ["Stable"]); assert_eq!(preview.rules_after, 2);
        assert!(app.data.read().await.nodes.is_empty());
        app.apply_subscription_preview(preview.token.clone()).await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "confirmation must not download a different candidate");
        assert_eq!(app.data.read().await.nodes[0].proxy["password"].as_str(), Some("password-0"));
        assert!(app.apply_subscription_preview(preview.token).await.is_err());
        let preview = app.preview_subscription("source".into()).await.unwrap();
        assert_eq!(preview.changed, ["Stable"]);
        app.data.write().await.rules[0].enabled = false;
        assert!(app.apply_subscription_preview(preview.token.clone()).await.unwrap_err().to_string().contains("配置在预览后已变化"));
        assert_eq!(app.data.read().await.nodes[0].proxy["password"].as_str(), Some("password-0"));
        app.discard_subscription_preview(preview.token).await;
        assert!(app.pending_subscription.lock().await.is_none());
        let preview = app.preview_subscription("source".into()).await.unwrap();
        app.pending_subscription.lock().await.as_mut().unwrap().created -= Duration::from_secs(301);
        assert!(app.apply_subscription_preview(preview.token).await.unwrap_err().to_string().contains("过期"));
    }

    #[tokio::test]
    async fn refresh_does_not_restore_a_source_deleted_during_download() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let url = format!(
            "http://127.0.0.1:{}/sub",
            listener.local_addr().unwrap().port()
        );
        let (received, wait_received) = tokio::sync::oneshot::channel();
        let (release, wait_release) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut header = Vec::new();
            while !header.ends_with(b"\r\n\r\n") {
                header.push(socket.read_u8().await.unwrap());
            }
            received.send(()).unwrap();
            wait_release.await.unwrap();
            socket
                .write_all(&http_response(
                    "200 OK",
                    "",
                    yaml("old", "old.example").as_bytes(),
                ))
                .await
                .unwrap();
        });
        let dir = TestDir::new();
        let mut data = StoredState::default();
        let original = source(url);
        data.subscriptions.push(original.clone());
        let app = crate::test_support::app(dir.path(), data);
        let refreshing = app.clone();
        let task = tokio::spawn(async move { refreshing.refresh_source(&original, false).await });
        tokio::time::timeout(Duration::from_secs(5), wait_received)
            .await
            .unwrap()
            .unwrap();
        app.delete_subscription("source".into()).await.unwrap();
        release.send(()).unwrap();
        assert!(
            task.await
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("订阅已删除")
        );
        server.await.unwrap();
        let data = app.data.read().await;
        assert!(data.subscriptions.is_empty() && data.nodes.is_empty() && data.rules.is_empty());
        assert!(
            crate::storage::load_state(dir.path())
                .await
                .unwrap()
                .subscriptions
                .is_empty()
        );
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core and local probe ports"]
    async fn user_region_selection_preempts_background_scan_and_preserves_unfinished_queue() {
        let dir = TestDir::new();
        let mut data = crate::test_support::config();
        data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.1","countryCode":"US","country":"US","source":"fixture","checkedAt":Utc::now()})).unwrap());
        let id = data.nodes[0].id.clone();
        let app = crate::test_support::app(dir.path(), data);
        assert!(
            app.start_scan_mode(Some(vec![id.clone()]), true)
                .await
                .unwrap()
        );
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            app.select_region(crate::models::SelectRegionInput { code: "US".into() }),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!result.snapshot.scan.running);
        assert_eq!(result.snapshot.selected_region.as_deref(), Some("US"));
        assert!(
            app.verification_queue.lock().await.contains(&id),
            "cancelled background work must resume later"
        );
        assert!(
            app.data.read().await.nodes[0].probe_error.is_none(),
            "user interruption must not mark a node failed"
        );
    }

    #[tokio::test]
    async fn background_scan_defers_live_tun_without_disconnect_and_keeps_queue() {
        let dir = TestDir::new();
        let mut data = crate::test_support::config();
        data.connection_mode = crate::models::ConnectionMode::Tun;
        let id = data.nodes[0].id.clone();
        let app = crate::test_support::app(dir.path(), data);
        app.connection.lock().await.connected = true;
        app.verification_queue.lock().await.push_back(id.clone());
        assert_eq!(app.start_queued_verification().await.unwrap(), 0);
        assert!(app.connection.lock().await.connected);
        assert!(!app.scan.lock().await.running);
        assert_eq!(app.verification_queue.lock().await.front(), Some(&id));
    }

    #[tokio::test]
    async fn active_checks_obey_preferences_and_do_not_requeue_inflight_work() {
        let now = Utc::now();
        let mut data = crate::test_support::config();
        data.nodes[0].name = "Used".into();
        data.nodes[0].checked_at = Some(now - chrono::Duration::minutes(2));
        let mut idle = data.nodes[0].clone();
        idle.id = "idle".into();
        idle.name = "Idle".into();
        idle.checked_at = Some(now - chrono::Duration::hours(2));
        data.nodes.push(idle);
        let proxies = serde_json::from_value(serde_json::json!({"proxies":{
            "PIN-CURRENT":{"now":"Used"}, "REGION-JP":{"now":"Idle"},
            "Used":{"type":"Http"}, "Idle":{"type":"Http"}
        }}))
        .unwrap();
        assert!(active_verification_targets(&data, &proxies, &HashSet::new(), now).is_empty());
        data.nodes[0].checked_at = Some(now - chrono::Duration::hours(2));
        assert_eq!(
            active_verification_targets(&data, &proxies, &HashSet::new(), now),
            vec![data.nodes[0].id.clone()]
        );
        assert_eq!(
            active_verification_targets(&data, &proxies, &HashSet::from(["Idle".into()]), now)
                .len(),
            2
        );
        data.maintenance.verification_enabled = false;
        assert!(
            active_verification_targets(&data, &proxies, &HashSet::from(["Idle".into()]), now)
                .is_empty()
        );
        data.maintenance.verification_enabled = true;
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), data);
        app.scan.lock().await.running = true;
        app.schedule_active_verification(&proxies).await;
        assert!(app.verification_queue.lock().await.is_empty());
        app.scan.lock().await.running = false;
        app.cancel_scan().await.unwrap();
        app.verification_queue.lock().await.push_back("idle".into());
        assert_eq!(app.start_queued_verification().await.unwrap(), 0);
        assert_eq!(app.verification_queue.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn disconnect_cancels_live_scans_without_automatic_reconnect() {
        for background in [false, true] {
            let dir = TestDir::new();
            let app = crate::test_support::app(dir.path(), crate::test_support::config());
            {
                let mut scan = app.scan.lock().await;
                scan.running = true;
                scan.background = background;
            }
            app.scan_resume_connection.store(true, Ordering::SeqCst);
            let worker = app.clone();
            let finish = tokio::spawn(async move {
                while !worker.scan_cancel.load(Ordering::SeqCst) {
                    tokio::task::yield_now().await;
                }
                assert!(!worker.scan_resume_connection.load(Ordering::SeqCst));
                let _config = worker.config_apply.lock().await;
                worker.scan.lock().await.running = false;
            });
            tokio::time::timeout(Duration::from_secs(2), app.disconnect())
                .await
                .unwrap()
                .unwrap();
            finish.await.unwrap();
            assert!(!app.connection.lock().await.connected);
            assert!(app.data.read().await.nodes[0].probe_error.is_none());
        }
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core and local proxy sockets"]
    async fn real_mihomo_quarantine_uses_same_country_then_rejects_instead_of_crossing_regions() {
        use crate::core::{ProbeCore, ProbePorts, ProbeRoute};
        let dir = TestDir::new();
        let mut fixtures = Vec::new();
        let foreign_calls = Arc::new(AtomicUsize::new(0));
        let mut data = StoredState::default();
        for (i, country) in ["US", "US", "JP"].into_iter().enumerate() {
            let count = foreign_calls.clone();
            let fixture = HttpFixture::new(move |request| {
                if i == 0 && request.lines().next().unwrap().contains("/stream") {
                    return b"HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: keep-alive\r\n\r\nstream-start".to_vec();
                }
                if i == 2 {
                    count.fetch_add(1, Ordering::SeqCst);
                }
                http_response("200 OK", "", format!("exit-{country}-{i}").as_bytes())
            })
            .await;
            let proxy = serde_yaml::from_str(&format!(
                "name: Node-{i}\ntype: http\nserver: 127.0.0.1\nport: {}\n",
                fixture.port
            ))
            .unwrap();
            let mut node = nodes::build_manual_node(
                crate::manual::parsed_from_config(proxy).unwrap(),
                &data.nodes,
                None,
            );
            node.geo = Some(serde_json::from_value(serde_json::json!({"ip":format!("203.0.113.{}",i+1),"countryCode":country,"country":country,"source":"fixture","checkedAt":Utc::now()})).unwrap());
            node.checked_at = Some(Utc::now());
            node.latency_ms = Some(if i == 2 { 1 } else { 10 + i as u32 });
            data.nodes.push(node);
            fixtures.push(fixture);
        }
        data.selected_region = Some("US".into());
        data.fallback = crate::models::DefaultFallback::Proxy;
        let app = crate::test_support::app(dir.path(), data.clone());
        let ports = ProbePorts::allocate().unwrap();
        let exit_port = crate::core::allocate_local_port(ports.proxy_port).unwrap();
        let controller = crate::mihomo_api::ControllerInfo {
            port: ports.controller_port,
            secret: ports.secret.clone(),
        };
        let mut config = crate::config::build_runtime_config_with_controller(
            &data,
            ports.proxy_port,
            false,
            controller.port,
            &controller.secret,
            exit_port,
            &app.runtime_dir,
        )
        .unwrap();
        let routes = ProbeRoute::allocate(
            &controller,
            &[ports.proxy_port, controller.port, exit_port],
            4,
        )
        .unwrap();
        config.yaml = ProbeRoute::attach(&config.yaml, &routes).unwrap();
        let core = ProbeCore::start(
            &app.core_path().unwrap(),
            &app.runtime_dir,
            &config.yaml,
            ports,
        )
        .await
        .unwrap();
        app.runtime_proxy_port
            .store(core.proxy_port, Ordering::SeqCst);
        app.runtime_exit_probe_port
            .store(exit_port, Ordering::SeqCst);
        *app.runtime_controller.lock().unwrap() = Some(controller.clone());
        *app.runtime_probe_routes.lock().unwrap() = routes.clone();
        {
            let mut c = app.connection.lock().await;
            c.connected = true;
            c.proxy_port = Some(core.proxy_port);
        }
        let client = core.proxied_client().unwrap();
        assert_eq!(
            client
                .get("http://marker.example/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "exit-US-0"
        );
        let mut stream = client
            .get("http://marker.example/stream")
            .send()
            .await
            .unwrap();
        assert_eq!(
            stream.chunk().await.unwrap().unwrap().as_ref(),
            b"stream-start"
        );
        // An IP rotation within the verified country must not close an active stream.
        let mut rotated = data.nodes[0].geo.clone().unwrap();
        rotated.ip = "198.51.100.42".into();
        app.apply_probe_result(
            &data.nodes[0],
            crate::geo::ProbeResult {
                geo: Some(rotated),
                latency_ms: Some(12),
                error: None,
            },
            true,
        )
        .await;
        assert!(
            tokio::time::timeout(Duration::from_millis(100), stream.chunk())
                .await
                .is_err()
        );
        assert!(app.connection.lock().await.routing_warning.is_none());
        assert_eq!(
            app.data.read().await.nodes[0].geo.as_ref().unwrap().ip,
            "198.51.100.42"
        );
        // Keep distinct private lanes selected across the following quarantine reload.
        for (i, route) in routes.iter().enumerate() {
            route.select_global(&data.nodes[i % 2].name).await.unwrap();
        }
        app.quarantine_node(&data.nodes[0].id, "fixture changed exit")
            .await;
        let ended = tokio::time::timeout(Duration::from_secs(2), stream.chunk())
            .await
            .expect("quarantine must close the already-established stream");
        assert!(ended.is_err() || ended.unwrap().is_none());
        let connection = app.connection.lock().await.clone();
        assert!(connection.connected, "{:?}", connection.error);
        assert_eq!(
            client
                .get("http://marker.example/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "exit-US-1"
        );
        for (i, route) in routes.iter().enumerate() {
            let marker = route
                .proxied_client()
                .unwrap()
                .get("http://marker.example/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert_eq!(
                marker,
                format!("exit-US-{}", i % 2),
                "reload changed probe lane {i}"
            );
        }
        // Probe infrastructure failure preserves the known healthy serving route.
        app.runtime_probe_routes.lock().unwrap().clear();
        let core_path = app.core_path().unwrap();
        app.core.write().unwrap().path = Some(dir.path().join("missing-probe-binary"));
        let checked_before = app.data.read().await.nodes[1].checked_at;
        app.verification_queue
            .lock()
            .await
            .push_back(data.nodes[1].id.clone());
        assert!(app.start_queued_verification().await.unwrap() > 0);
        tokio::time::timeout(Duration::from_secs(10), async {
            while app.scan.lock().await.running {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let failed = app.data.read().await.nodes[1].clone();
        assert!(failed.probe_error.is_none());
        assert_eq!(failed.checked_at, checked_before);
        assert!(
            app.verification_queue
                .lock()
                .await
                .contains(&data.nodes[1].id)
        );
        assert_eq!(
            app.start_queued_verification().await.unwrap(),
            0,
            "setup failure must back off"
        );
        assert!(app.connection.lock().await.routing_warning.is_none());
        assert_eq!(
            client
                .get("http://marker.example/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "exit-US-1"
        );
        app.core.write().unwrap().path = Some(core_path);
        // An actual failed node probe still blocks when the final US route is gone.
        app.apply_probe_result(
            &failed,
            crate::geo::ProbeResult {
                geo: None,
                latency_ms: None,
                error: Some("fixture unreachable".into()),
            },
            true,
        )
        .await;
        assert!(app.connection.lock().await.connected);
        assert!(
            app.connection
                .lock()
                .await
                .routing_warning
                .as_deref()
                .unwrap()
                .contains("US")
        );
        let result = client.get("http://marker.example/").send().await;
        assert!(result.is_err() || !result.unwrap().status().is_success());
        assert_eq!(
            foreign_calls.load(Ordering::SeqCst),
            0,
            "a faster JP node must never replace a US exit"
        );
        let proxies =
            crate::mihomo_api::proxies(&crate::mihomo_api::client().unwrap(), &controller)
                .await
                .unwrap();
        assert_eq!(proxies.group_exit("PIN-CURRENT").unwrap().node, "REJECT");
        // Fixed-node routing also blocks instead of silently becoming automatic.
        let mut pinned = data.clone();
        pinned.block_unavailable_regions = true;
        pinned
            .region_pins
            .insert("US".into(), pinned.nodes[0].id.clone());
        pinned.nodes[0].probe_error = Some("unverified".into());
        let yaml = crate::config::build_runtime_config_with_controller(
            &pinned,
            core.proxy_port,
            false,
            controller.port,
            &controller.secret,
            exit_port,
            &app.runtime_dir,
        )
        .unwrap()
        .yaml;
        let yaml: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(
            yaml["proxy-groups"][0]["proxies"][0].as_str(),
            Some("REJECT")
        );
        // Recovery reinstates actual routing and clears only the resolved warning.
        app.apply_probe_result(
            &failed,
            crate::geo::ProbeResult {
                geo: failed.geo.clone(),
                latency_ms: Some(11),
                error: None,
            },
            true,
        )
        .await;
        app.reload_runtime_config().await.unwrap();
        app.refresh_routing_warning().await;
        assert!(app.connection.lock().await.routing_warning.is_none());
        assert_eq!(
            client
                .get("http://marker.example/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "exit-US-1"
        );
        // Another eligible US candidate does not override the user's fixed-node intent.
        app.data
            .write()
            .await
            .region_pins
            .insert("US".into(), data.nodes[0].id.clone());
        app.refresh_routing_warning().await;
        assert!(app.connection.lock().await.routing_warning.is_some());
        app.data.write().await.direct_only = true;
        app.refresh_routing_warning().await;
        assert!(app.connection.lock().await.routing_warning.is_none());
        core.stop().await;
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core and local proxy sockets"]
    async fn real_mihomo_failed_dials_trigger_same_region_failover() {
        failed_dial_failover(false).await;
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core and local proxy sockets"]
    async fn auto_country_change_keeps_default_stream_but_closes_region_stream() {
        use crate::core::{ProbeCore, ProbePorts};
        use crate::models::{DefaultExitMode, DefaultFallback, MatchType, RouteRule, RuleTarget};
        let fixture = HttpFixture::new(|request| {
            if request.lines().next().unwrap().contains("/stream") {
                b"HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: keep-alive\r\n\r\nstream-start".to_vec()
            } else { http_response("200 OK", "", b"available-exit") }
        }).await;
        let mut data = StoredState::default();
        let proxy = serde_yaml::from_str(&format!(
            "name: Rotating\ntype: http\nserver: 127.0.0.1\nport: {}\n",
            fixture.port
        ))
        .unwrap();
        let mut node =
            nodes::build_manual_node(crate::manual::parsed_from_config(proxy).unwrap(), &[], None);
        node.geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.1","countryCode":"US","country":"US","source":"fixture","checkedAt":Utc::now()})).unwrap());
        data.nodes.push(node.clone());
        data.default_exit_mode = DefaultExitMode::Auto;
        data.fallback = DefaultFallback::Proxy;
        data.rules.push(RouteRule {
            no_resolve: None,
            id: "us-rule".into(),
            match_type: MatchType::Domain,
            value: "region.example".into(),
            target: RuleTarget::region("US"),
            enabled: true,
            subscription_id: None,
        });
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), data.clone());
        let ports = ProbePorts::allocate().unwrap();
        let exit_port = crate::core::allocate_local_port(ports.proxy_port).unwrap();
        let controller = crate::mihomo_api::ControllerInfo {
            port: ports.controller_port,
            secret: ports.secret.clone(),
        };
        let config = crate::config::build_runtime_config_with_controller(
            &data,
            ports.proxy_port,
            false,
            controller.port,
            &controller.secret,
            exit_port,
            &app.runtime_dir,
        )
        .unwrap();
        let core = ProbeCore::start(
            &app.core_path().unwrap(),
            &app.runtime_dir,
            &config.yaml,
            ports,
        )
        .await
        .unwrap();
        app.runtime_proxy_port
            .store(core.proxy_port, Ordering::SeqCst);
        app.runtime_exit_probe_port
            .store(exit_port, Ordering::SeqCst);
        *app.runtime_controller.lock().unwrap() = Some(controller);
        {
            let mut c = app.connection.lock().await;
            c.connected = true;
            c.proxy_port = Some(core.proxy_port);
        }
        let client = core.proxied_client().unwrap();
        let mut unrestricted = client
            .get("http://default.example/stream")
            .send()
            .await
            .unwrap();
        let mut restricted = client
            .get("http://region.example/stream")
            .send()
            .await
            .unwrap();
        assert_eq!(
            unrestricted.chunk().await.unwrap().unwrap().as_ref(),
            b"stream-start"
        );
        assert_eq!(
            restricted.chunk().await.unwrap().unwrap().as_ref(),
            b"stream-start"
        );
        let mut changed = node.geo.clone().unwrap();
        changed.country_code = "JP".into();
        app.apply_probe_result(
            &node,
            crate::geo::ProbeResult {
                geo: Some(changed),
                latency_ms: Some(10),
                error: None,
            },
            true,
        )
        .await;
        app.reload_runtime_config().await.unwrap();
        let ended = tokio::time::timeout(Duration::from_secs(2), restricted.chunk())
            .await
            .expect("country-constrained stream must close");
        assert!(ended.is_err() || ended.unwrap().is_none());
        assert!(
            tokio::time::timeout(Duration::from_millis(200), unrestricted.chunk())
                .await
                .is_err(),
            "unrestricted traffic must survive geography changes"
        );
        assert!(app.connection.lock().await.connected);
        assert_eq!(
            client
                .get("http://default.example/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "available-exit"
        );
        let blocked = client.get("http://region.example/").send().await;
        assert!(
            blocked.is_err() || !blocked.unwrap().status().is_success(),
            "US rule must not use the now-JP exit"
        );
        core.stop().await;
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core and local proxy sockets"]
    async fn real_mihomo_auto_default_can_fail_over_across_countries() {
        failed_dial_failover(true).await;
    }

    async fn failed_dial_failover(auto: bool) {
        use crate::core::{ProbeCore, ProbePorts};
        let first = HttpFixture::new(|_| http_response("200 OK", "", b"first-US")).await;
        let second = HttpFixture::new(|_| http_response("200 OK", "", b"second-exit")).await;
        let dir = TestDir::new();
        let mut data = StoredState::default();
        for (name, port) in [("First", first.port), ("Second", second.port)] {
            let proxy = serde_yaml::from_str(&format!(
                "name: {name}\ntype: http\nserver: 127.0.0.1\nport: {port}\n"
            ))
            .unwrap();
            let mut node = nodes::build_manual_node(
                crate::manual::parsed_from_config(proxy).unwrap(),
                &data.nodes,
                None,
            );
            node.geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.1","countryCode":"US","country":"US","source":"fixture","checkedAt":Utc::now()})).unwrap());
            data.nodes.push(node);
        }
        if auto {
            data.default_exit_mode = crate::models::DefaultExitMode::Auto;
            data.nodes[1].geo.as_mut().unwrap().country_code = "JP".into();
        }
        data.selected_region = Some("US".into());
        data.fallback = crate::models::DefaultFallback::Proxy;
        let ports = ProbePorts::allocate().unwrap();
        let exit_port = crate::core::allocate_local_port(ports.proxy_port).unwrap();
        let controller = crate::mihomo_api::ControllerInfo {
            port: ports.controller_port,
            secret: ports.secret.clone(),
        };
        let config = crate::config::build_runtime_config_with_controller(
            &data,
            ports.proxy_port,
            false,
            controller.port,
            &controller.secret,
            exit_port,
            dir.path(),
        )
        .unwrap();
        let mut yaml: serde_yaml::Value = serde_yaml::from_str(&config.yaml).unwrap();
        yaml["proxy-groups"][0]["url"] = "http://health.example/".into();
        // A long timer proves this switch comes from the dial failure, not a scheduled test.
        yaml["proxy-groups"][0]["interval"] = 3600.into();
        yaml["proxy-groups"][0]["lazy"] = false.into();
        let core_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        let core = ProbeCore::start(
            &core_path,
            dir.path(),
            &serde_yaml::to_string(&yaml).unwrap(),
            ports,
        )
        .await
        .unwrap();
        let api = crate::mihomo_api::client().unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        api.put(format!(
            "http://127.0.0.1:{}/proxies/PIN-CURRENT",
            controller.port
        ))
        .bearer_auth(&controller.secret)
        .json(&serde_json::json!({"name":"First"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
        let client = core.proxied_client().unwrap();
        assert_eq!(
            client
                .get("http://marker.example/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "first-US"
        );
        first.stop().await;
        let started = std::time::Instant::now();
        // The core recognizes an immediate refusal by its OS error text; other
        // errors enter its failure counter. Exercise client reconnection on all
        // platforms instead of assuming one request triggers every error path.
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if let Ok(response) = client.get("http://marker.example/").send().await {
                    if response.status().is_success() {
                        assert_eq!(response.text().await.unwrap(), "second-exit");
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("failed dials must trigger kernel failover without waiting for the hourly timer");
        assert_eq!(
            crate::mihomo_api::proxies(&api, &controller)
                .await
                .unwrap()
                .group_exit("PIN-CURRENT")
                .unwrap()
                .node,
            "Second"
        );
        assert_eq!(
            client
                .get("http://marker.example/")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "second-exit"
        );
        eprintln!(
            "failover (all-node auto={auto}) after failed dials: {:?}",
            started.elapsed()
        );
        core.stop().await;
    }
}
