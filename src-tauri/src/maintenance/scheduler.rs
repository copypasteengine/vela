use super::MaintenancePreferences;
use crate::{
    models::{ManagedNode, StoredState, SubscriptionSource},
    state::AppInner,
};
use anyhow::Result;
use chrono::{DateTime, Utc};
use std::{
    collections::HashSet,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

pub(super) fn subscription_due(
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
    if !node.needs_geo_verification() {
        return false;
    }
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
            n.needs_geo_verification()
                && data.node_available(n)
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

impl AppInner {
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
            queue.retain(|id| {
                data.node(id)
                    .is_some_and(|n| n.needs_geo_verification() && data.node_available(n))
            });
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

pub(super) fn active_verification_targets(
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
            node.needs_geo_verification()
                && data.node_available(node)
                && (active.contains(&node.name)
                    || default.as_ref().is_some_and(|exit| exit.node == node.name))
                && verification_due(node, data.maintenance.verification_minutes, now)
        })
        .map(|node| node.id.clone())
        .collect()
}
