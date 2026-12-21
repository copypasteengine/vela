use super::{
    MaintenancePreferences, PendingSubscription, RefreshMetadata, SUBSCRIPTION_PREVIEW_TTL,
    SourceDiff, SubscriptionPreview, SubscriptionPreviewSource, same_source, subscription_due,
};
use crate::{
    app::{build_imported_rules, merge_refreshed_subscription_rules, subscription_rule_note},
    models::{ActionResult, ManagedNode, StoredState, SubscriptionFetchMode, SubscriptionSource},
    nodes,
    state::AppInner,
    subscription::fetch_subscription_with_mode,
};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use sha2::{Digest, Sha256};
use std::{collections::{HashMap, HashSet}, sync::Arc};

/// Bumped whenever subscription rule parsing changes meaning. Older hashes no
/// longer match, so an unchanged upstream file (or HTTP 304) is parsed again.
/// p2: policy groups such as "🎯 全球直连" resolve to their default route.
/// p3: single-label DOMAIN-SUFFIX values, provider-aware groups, and fallback
///     group semantics + granular ruleImportNote counts.
const RULE_PARSE_EPOCH: &str = "p3:";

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

    pub async fn set_subscription_fetch_mode(
        self: &Arc<Self>,
        id: String,
        mode: SubscriptionFetchMode,
    ) -> Result<ActionResult> {
        let _guard = self.config_apply.lock().await;
        let old = {
            let mut data = self.data.write().await;
            let source = data
                .subscriptions
                .iter_mut()
                .find(|s| s.id == id)
                .context("订阅不存在")?;
            ensure!(
                source.url.is_some() && source.content.is_none(),
                "本地粘贴内容的订阅无需设置网络通道"
            );
            std::mem::replace(&mut source.fetch_mode, mode)
        };
        if let Err(error) = self.persist().await {
            if let Some(source) = self
                .data
                .write()
                .await
                .subscriptions
                .iter_mut()
                .find(|s| s.id == id)
            {
                source.fetch_mode = old;
            }
            return Err(error);
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                match mode {
                    SubscriptionFetchMode::Auto => "订阅通道已设为自动（直连失败时自动回退代理）",
                    SubscriptionFetchMode::Direct => "订阅通道已设为仅直连更新",
                    SubscriptionFetchMode::Proxy => "订阅通道已设为仅走本地代理更新",
                }
                .into(),
            ),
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
        let mut next = preview.next.clone();
        let sources = preview.sources.clone();
        let note = preview
            .commit_note
            .clone()
            .unwrap_or_else(|| preview.view.note.clone());
        let committed_at = Utc::now();
        let existing_ids: HashSet<String> = self
            .data
            .read()
            .await
            .subscriptions
            .iter()
            .map(|s| s.id.clone())
            .collect();
        let target_ids: HashSet<&str> = sources.iter().map(|s| s.id.as_str()).collect();
        for item in &mut next.subscriptions {
            if target_ids.contains(item.id.as_str()) {
                item.updated_at = Some(committed_at);
                if !existing_ids.contains(&item.id) {
                    item.created_at = committed_at;
                }
            }
        }
        self.transact_routing_data_locked(|data| { *data = next; Ok(()) }).await?;
        *pending = None; drop(pending); drop(_config);
        self.finish_subscriptions_refresh(&sources, note).await
    }

    pub async fn preview_all_subscriptions(self: &Arc<Self>) -> Result<SubscriptionPreview> {
        let _refresh = self
            .subscription_refresh
            .try_lock()
            .context("已有订阅正在更新，请稍候")?;
        self.prepare_user_edit().await?;
        *self.pending_subscription.lock().await = None;
        let eligible = self
            .data
            .read()
            .await
            .subscriptions
            .iter()
            .filter(|s| s.enabled && s.url.is_some() && s.content.is_none())
            .cloned()
            .collect::<Vec<_>>();
        ensure!(!eligible.is_empty(), "没有可刷新的启用远端订阅");

        let port = self.subscription_proxy_port().await;
        let total = eligible.len();
        let mut fetched_list = Vec::with_capacity(total);
        for (idx, source) in eligible.iter().enumerate() {
            self.subscription_job
                .phase(&format!("检查订阅 ({}/{})：{}", idx + 1, total, source.name));
            let res = self.fetch_and_parse_source(source, port, false, false).await;
            fetched_list.push((source.clone(), res));
        }

        let _config = self.lock_config_after_background_scan().await?;
        self.ensure_not_scanning().await?;
        let current = self.data.read().await.clone();
        for (source, _) in &fetched_list {
            let latest = current
                .subscriptions
                .iter()
                .find(|s| s.id == source.id)
                .context("订阅列表已变化，请重试全部刷新")?;
            ensure!(same_source(latest, source), "订阅设置已变化，请重试全部刷新");
        }

        let mut next = current.clone();
        let mut succeeded_sources = Vec::new();
        let mut source_summaries = Vec::with_capacity(total);
        let mut combined_added = Vec::new();
        let mut combined_removed = Vec::new();
        let mut combined_changed = Vec::new();
        let mut combined_filtered = Vec::new();
        let mut rules_before_total = 0usize;
        let mut rules_after_total = 0usize;
        let mut updated_count = 0usize;
        let mut unchanged_count = 0usize;
        let mut failed_count = 0usize;

        for (source, res) in fetched_list {
            let prev_rules = next
                .rules
                .iter()
                .filter(|r| r.subscription_id.as_deref() == Some(source.id.as_str()))
                .count();
            match res {
                Err(error) => {
                    failed_count += 1;
                    let msg = error.to_string();
                    if let Some(item) = next.subscriptions.iter_mut().find(|s| s.id == source.id) {
                        item.last_error = Some(msg.clone());
                        item.refresh.checked_at = Some(Utc::now());
                        item.refresh.failures = item.refresh.failures.saturating_add(1);
                    }
                    rules_before_total += prev_rules;
                    rules_after_total += prev_rules;
                    source_summaries.push(SubscriptionPreviewSource {
                        source_id: source.id,
                        source_name: source.name,
                        status: "failed".into(),
                        added: Vec::new(),
                        removed: Vec::new(),
                        changed: Vec::new(),
                        filtered: Vec::new(),
                        rules_before: prev_rules,
                        rules_after: prev_rules,
                        rule_note: None,
                        note: None,
                        error: Some(msg),
                    });
                }
                Ok((fetched, parsed, hash, has_resources)) => {
                    let mut trial = next.clone();
                    match self
                        .stage_source_into_state(
                            &next,
                            &mut trial,
                            &source,
                            fetched,
                            parsed,
                            hash,
                            has_resources,
                        )
                        .await
                    {
                        Err(error) => {
                            failed_count += 1;
                            let msg = error.to_string();
                            if let Some(item) = next.subscriptions.iter_mut().find(|s| s.id == source.id) {
                                item.last_error = Some(msg.clone());
                                item.refresh.checked_at = Some(Utc::now());
                                item.refresh.failures = item.refresh.failures.saturating_add(1);
                            }
                            rules_before_total += prev_rules;
                            rules_after_total += prev_rules;
                            source_summaries.push(SubscriptionPreviewSource {
                                source_id: source.id,
                                source_name: source.name,
                                status: "failed".into(),
                                added: Vec::new(),
                                removed: Vec::new(),
                                changed: Vec::new(),
                                filtered: Vec::new(),
                                rules_before: prev_rules,
                                rules_after: prev_rules,
                                rule_note: None,
                                note: None,
                                error: Some(msg),
                            });
                        }
                        Ok(diff) => {
                            next = trial;
                            if diff.status == "updated" {
                                updated_count += 1;
                            } else {
                                unchanged_count += 1;
                            }
                            combined_added.extend(diff.added.iter().cloned());
                            combined_removed.extend(diff.removed.iter().cloned());
                            combined_changed.extend(diff.changed.iter().cloned());
                            combined_filtered.extend(diff.filtered.iter().cloned());
                            rules_before_total += diff.rules_before;
                            rules_after_total += diff.rules_after;
                            succeeded_sources.push(source.clone());
                            source_summaries.push(SubscriptionPreviewSource {
                                source_id: source.id,
                                source_name: source.name,
                                status: diff.status.into(),
                                added: diff.added,
                                removed: diff.removed,
                                changed: diff.changed,
                                filtered: diff.filtered,
                                rules_before: diff.rules_before,
                                rules_after: diff.rules_after,
                                rule_note: diff.rule_note,
                                note: Some(diff.note),
                                error: None,
                            });
                        }
                    }
                }
            }
        }

        let note = if updated_count == 0 && unchanged_count == 0 {
            format!("全部 {total} 个订阅刷新失败，未做任何修改")
        } else if failed_count == 0 {
            format!("已检查 {total} 个订阅：{updated_count} 个有更新，{unchanged_count} 个无变化")
        } else {
            format!(
                "已检查 {total} 个订阅：{updated_count} 个有更新，{unchanged_count} 个无变化，{failed_count} 个失败"
            )
        };
        self.subscription_job.phase("检查完整配置容量");
        let capacity = if !succeeded_sources.is_empty() {
            Some(self.check_capacity(&next).await?)
        } else {
            None
        };
        let view = SubscriptionPreview {
            capacity,
            token: uuid::Uuid::new_v4().to_string(),
            source_name: format!("全部订阅（{total} 个）"),
            added: combined_added,
            removed: combined_removed,
            changed: combined_changed,
            filtered: combined_filtered,
            rules_before: rules_before_total,
            rules_after: rules_after_total,
            rule_note: None,
            note,
            sources: source_summaries,
        };
        self.store_subscription_preview(PendingSubscription::new_batch(
            view.clone(),
            serde_json::to_vec(&current)?,
            next,
            succeeded_sources,
        ))
        .await;
        Ok(view)
    }

    pub(super) async fn refresh_subscription_impl(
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
        self.finish_subscriptions_refresh(&[source], note).await
    }

    async fn finish_subscriptions_refresh(self: &Arc<Self>, sources: &[SubscriptionSource], note: String) -> Result<ActionResult> {
        let source_ids: HashSet<&str> = sources.iter().map(|s| s.id.as_str()).collect();
        let any_enabled = sources.iter().any(|s| s.enabled);
        {
            let data = self.data.read().await;
            let mut queue = self.verification_queue.lock().await;
            for node in data.nodes.iter().filter(|n| {
                n.needs_geo_verification()
                    && data.node_available(n)
                    && (n
                        .subscription_id
                        .as_deref()
                        .is_some_and(|id| source_ids.contains(id))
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
                if any_enabled {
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

    async fn fetch_and_parse_source(
        &self,
        source: &SubscriptionSource,
        port: Option<u16>,
        conditional: bool,
        report_progress: bool,
    ) -> Result<(
        crate::subscription::FetchedSubscription,
        Option<crate::subscription::ParsedSubscription>,
        Option<String>,
        bool,
    )> {
        let (fetched, effective_port) = if let Some(content) = &source.content {
            (
                crate::subscription::FetchedSubscription {
                    content: content.clone(),
                    host: String::new(),
                    usage: source.usage.clone(),
                    etag: None,
                    last_modified: None,
                    not_modified: false,
                },
                port,
            )
        } else {
            let can_revalidate = conditional
                && !source.refresh.has_resources
                && source
                    .refresh
                    .content_hash
                    .as_deref()
                    .is_some_and(|hash| hash.starts_with(RULE_PARSE_EPOCH))
                && source
                    .refresh
                    .fetched_at
                    .is_some_and(|at| (0..24).contains(&(Utc::now() - at).num_hours()));
            fetch_subscription_with_mode(
                source.url.as_deref().context("订阅没有下载地址")?,
                source.refresh.etag.as_deref().filter(|_| can_revalidate),
                source
                    .refresh
                    .last_modified
                    .as_deref()
                    .filter(|_| can_revalidate),
                source.fetch_mode,
                port,
                report_progress.then_some(&self.subscription_job),
            )
            .await?
        };
        if report_progress {
            self.subscription_job.phase("解析订阅并下载规则与节点资源");
        }
        let hash = if fetched.not_modified {
            source.refresh.content_hash.clone()
        } else {
            Some(format!(
                "{RULE_PARSE_EPOCH}{:x}",
                Sha256::digest(fetched.content.as_bytes())
            ))
        };
        let has_resources = if fetched.not_modified {
            source.refresh.has_resources
        } else {
            crate::rule_resources::has_dependencies(&fetched.content)
        };
        let unchanged = !has_resources
            && (fetched.not_modified
                || (hash.is_some() && hash == source.refresh.content_hash));
        let parsed = if unchanged {
            None
        } else {
            let resource_port = match source.fetch_mode {
                crate::models::SubscriptionFetchMode::Direct => None,
                crate::models::SubscriptionFetchMode::Auto
                | crate::models::SubscriptionFetchMode::Proxy => effective_port.or(port),
            };
            let parsed = crate::rule_resources::resolve(
                &fetched.content,
                &source.id,
                &self.data_dir,
                resource_port,
                source.import_rules,
            )
            .await?;
            Some(parsed)
        };
        Ok((fetched, parsed, hash, has_resources))
    }

    async fn stage_source_into_state(
        &self,
        before: &StoredState,
        next: &mut StoredState,
        source: &SubscriptionSource,
        fetched: crate::subscription::FetchedSubscription,
        parsed: Option<crate::subscription::ParsedSubscription>,
        hash: Option<String>,
        has_resources: bool,
    ) -> Result<SourceDiff> {
        let mut note = "订阅内容未变化".to_string();
        let mut status = "unchanged";
        let mut filtered_names = Vec::new();
        let rules_before = before
            .rules
            .iter()
            .filter(|r| r.subscription_id.as_deref() == Some(source.id.as_str()))
            .count();
        if let Some(parsed) = parsed {
            let (kept_proxies, excluded) =
                crate::subscription::filter_proxies(parsed.proxies.clone(), &source.node_filter)?;
            filtered_names = excluded;
            crate::rule_resources::merge(next, parsed.resources.clone());
            let previous = before
                .nodes
                .iter()
                .filter(|n| n.subscription_id.as_deref() == Some(&source.id))
                .cloned()
                .collect::<Vec<_>>();
            let others = next
                .nodes
                .iter()
                .filter(|n| n.subscription_id.as_deref() != Some(&source.id))
                .cloned()
                .collect::<Vec<_>>();
            let replacement =
                nodes::build_subscription_nodes(&source.id, &previous, &others, kept_proxies)?;
            let old_ids = previous.iter().map(|n| n.id.clone()).collect::<HashSet<_>>();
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
            next.nodes = next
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
            nodes::invalidate_changed_verification(&before.nodes, &mut next.nodes);
            nodes::validate_dependencies(&next.nodes)?;
            let old_signatures = nodes::verification_signatures(&before.nodes);
            let new_signatures = nodes::verification_signatures(&next.nodes);
            let changed = next
                .nodes
                .iter()
                .filter(|n| {
                    n.subscription_id.as_deref() == Some(&source.id)
                        && old_signatures.contains_key(&n.id)
                        && old_signatures.get(&n.id) != new_signatures.get(&n.id)
                })
                .count();
            if old_signatures != new_signatures {
                self.validate_complete_nodes(&next.nodes).await?;
            }
            let old_enabled = before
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
            next.rules = merge_refreshed_subscription_rules(&next.rules, &source.id, rules);
            next.normalize();
            if crate::backup::full_config_hash(before) != crate::backup::full_config_hash(next) {
                status = "updated";
                next.subscriptions
                    .iter_mut()
                    .find(|s| s.id == source.id)
                    .unwrap()
                    .updated_at = Some(Utc::now());
                let filtered_hint = if filtered_names.is_empty() {
                    String::new()
                } else {
                    format!("、已过滤 {}", filtered_names.len())
                };
                note = format!(
                    "订阅已更新：新增 {added}、参数变化 {changed}、移除 {removed}{filtered_hint} 个节点；规则已同步"
                );
            } else if !filtered_names.is_empty() {
                note = format!("订阅内容未变化（已过滤 {} 个节点）", filtered_names.len());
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

        let old_signatures = nodes::verification_signatures(&before.nodes);
        let new_signatures = nodes::verification_signatures(&next.nodes);
        let in_source = |node: &&ManagedNode| node.subscription_id.as_deref() == Some(source.id.as_str());
        let added = next
            .nodes
            .iter()
            .filter(in_source)
            .filter(|n| !old_signatures.contains_key(&n.id))
            .map(|n| n.name.clone())
            .collect();
        let removed = before
            .nodes
            .iter()
            .filter(in_source)
            .filter(|n| !new_signatures.contains_key(&n.id))
            .map(|n| n.name.clone())
            .collect();
        let changed = next
            .nodes
            .iter()
            .filter(in_source)
            .filter(|n| {
                old_signatures.contains_key(&n.id)
                    && old_signatures.get(&n.id) != new_signatures.get(&n.id)
            })
            .map(|n| n.name.clone())
            .collect();
        let rules_after = next
            .rules
            .iter()
            .filter(|r| r.subscription_id.as_deref() == Some(source.id.as_str()))
            .count();
        let rule_note = next
            .subscriptions
            .iter()
            .find(|s| s.id == source.id)
            .and_then(|s| s.rule_import_note.clone());

        Ok(SourceDiff {
            status,
            added,
            removed,
            changed,
            filtered: filtered_names,
            rules_before,
            rules_after,
            rule_note,
            note,
        })
    }

    pub(super) async fn refresh_source(
        self: &Arc<Self>,
        source: &SubscriptionSource,
        conditional: bool,
    ) -> Result<String> {
        self.prepare_source(source, conditional, false).await
    }

    async fn prepare_source(self: &Arc<Self>, source: &SubscriptionSource, conditional: bool, preview_only: bool) -> Result<String> {
        let port = self.subscription_proxy_port().await;
        let (fetched, parsed, hash, has_resources) = self
            .fetch_and_parse_source(source, port, conditional, preview_only)
            .await?;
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
        if preview_only {
            self.subscription_job.phase("校验节点与前置代理");
        }
        let diff = self
            .stage_source_into_state(
                &current,
                &mut next,
                source,
                fetched,
                parsed,
                hash,
                has_resources,
            )
            .await?;
        let note = diff.note.clone();
        if preview_only {
            self.subscription_job.phase("检查完整配置容量");
            let capacity = Some(self.check_capacity(&next).await?);
            let view = SubscriptionPreview {
                capacity,
                token: uuid::Uuid::new_v4().to_string(),
                source_name: source.name.clone(),
                added: diff.added,
                removed: diff.removed,
                changed: diff.changed,
                filtered: diff.filtered,
                rules_before: diff.rules_before,
                rules_after: diff.rules_after,
                rule_note: diff.rule_note,
                note: diff.note,
                sources: Vec::new(),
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
}
