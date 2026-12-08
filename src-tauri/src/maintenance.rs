use crate::models::{StoredState, SubscriptionSource};
use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

mod refresh;
mod scheduler;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[allow(unused_imports)]
use scheduler::{active_verification_targets, verification_due};
use scheduler::subscription_due;
pub(crate) use scheduler::verification_routing_key;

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
pub struct SubscriptionPreviewSource {
    pub source_id: String,
    pub source_name: String,
    pub status: String,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
    pub filtered: Vec<String>,
    pub rules_before: usize,
    pub rules_after: usize,
    pub rule_note: Option<String>,
    pub note: Option<String>,
    pub error: Option<String>,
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
    #[serde(default)]
    pub filtered: Vec<String>,
    pub rules_before: usize,
    pub rules_after: usize,
    pub rule_note: Option<String>,
    pub note: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SubscriptionPreviewSource>,
}
pub struct PendingSubscription {
    pub view: SubscriptionPreview,
    pub commit_note: Option<String>,
    pub baseline: Vec<u8>,
    pub next: StoredState,
    pub sources: Vec<SubscriptionSource>,
    pub created: std::time::Instant,
    pub(super) expiry_task: Option<tokio::task::AbortHandle>,
}
const SUBSCRIPTION_PREVIEW_TTL: Duration = Duration::from_secs(300);

impl PendingSubscription {
    pub(crate) fn new(view: SubscriptionPreview, baseline: Vec<u8>, next: StoredState, source: SubscriptionSource) -> Self {
        Self::new_batch(view, baseline, next, vec![source])
    }
    pub(crate) fn new_batch(view: SubscriptionPreview, baseline: Vec<u8>, next: StoredState, sources: Vec<SubscriptionSource>) -> Self {
        Self { view, commit_note: None, baseline, next, sources, created: std::time::Instant::now(), expiry_task: None }
    }
    pub(crate) fn with_commit_note(mut self, note: String) -> Self {
        self.commit_note = Some(note);
        self
    }
}

impl Drop for PendingSubscription {
    fn drop(&mut self) {
        if let Some(task) = self.expiry_task.take() {
            task.abort();
        }
    }
}

pub(super) fn same_source(a: &SubscriptionSource, b: &SubscriptionSource) -> bool {
    a.url == b.url
        && a.content == b.content
        && a.import_rules == b.import_rules
        && a.enabled == b.enabled
        && a.fetch_mode == b.fetch_mode
        && a.auto_update == b.auto_update
        && a.node_filter == b.node_filter
}

pub(super) struct SourceDiff {
    pub(super) status: &'static str,
    pub(super) added: Vec<String>,
    pub(super) removed: Vec<String>,
    pub(super) changed: Vec<String>,
    pub(super) filtered: Vec<String>,
    pub(super) rules_before: usize,
    pub(super) rules_after: usize,
    pub(super) rule_note: Option<String>,
    pub(super) note: String,
}
