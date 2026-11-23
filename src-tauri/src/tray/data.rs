use crate::{
    models::{AppSnapshot, StrategyExitView},
    state::AppInner,
    sync_util::MutexExt,
};
use std::sync::atomic::Ordering;

/// Full node/source data is rebuilt only after persisted changes. The one-second
/// refresh copies connection/progress fields, independently of catalogue size.
pub struct SnapshotCache {
    revision: u64,
    snapshot: AppSnapshot,
}
impl SnapshotCache {
    pub async fn new(inner: &AppInner) -> Self {
        let revision = inner.tray_revision.load(Ordering::SeqCst);
        Self {
            revision,
            snapshot: inner.snapshot().await,
        }
    }
    pub async fn refresh(&mut self, inner: &AppInner) -> (&AppSnapshot, bool) {
        let revision = inner.tray_revision.load(Ordering::SeqCst);
        let changed = revision != self.revision;
        if changed {
            self.snapshot = inner.snapshot().await;
            self.revision = revision;
        } else {
            self.snapshot.scan = inner.scan.lock().await.clone();
            self.snapshot.connection = inner.connection.lock().await.clone();
            self.snapshot.direct_exit = inner.direct_exit.lock_recover().clone();
            self.snapshot.pending_verifications = inner.verification_queue.lock().await.len();
        }
        (&self.snapshot, changed)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ActiveRoute {
    pub view: Option<StrategyExitView>,
    pub session: Option<chrono::DateTime<chrono::Utc>>,
    pub revision: u64,
    pub updated: Option<std::time::Instant>,
}
impl ActiveRoute {
    pub fn current(&self, snapshot: &AppSnapshot, revision: u64) -> Option<&StrategyExitView> {
        (snapshot.connection.connected
            && self.session == snapshot.connection.started_at
            && self.revision == revision
            && self
                .updated
                .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(12)))
        .then_some(self.view.as_ref())
        .flatten()
    }
}
