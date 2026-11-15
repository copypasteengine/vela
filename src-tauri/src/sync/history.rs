//! V2 uses separate directories and filenames; old clients encounter an invalid
//! v1 manifest and stop. Payload retirement never rewrites authenticated parents.
use super::*;

const GRACE_DAYS: i64 = 7;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct History {
    schema: u32,
    keep: usize,
    policy: (u64, String),
    retired: BTreeMap<String, DateTime<Utc>>,
    pub(super) protected: BTreeMap<String, String>,
    deleted: HashSet<String>,
    copies: BTreeMap<String, String>,
    released: BTreeMap<String, DateTime<Utc>>,
}
impl Default for History {
    fn default() -> Self {
        Self {
            schema: 2,
            keep: 50,
            policy: (0, String::new()),
            retired: BTreeMap::new(),
            protected: BTreeMap::new(),
            deleted: HashSet::new(),
            copies: BTreeMap::new(),
            released: BTreeMap::new(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(super) enum Event {
    Policy {
        order: (u64, String),
        keep: usize,
    },
    Retire {
        ids: Vec<String>,
        at: DateTime<Utc>,
    },
    Protect {
        revision: String,
        copy: String,
    },
    Deleted {
        ids: Vec<String>,
    },
    Release {
        revision: String,
        copy: String,
        at: DateTime<Utc>,
    },
}
impl History {
    pub(super) fn apply(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Policy { order, keep } => {
                ensure!((1..=10000).contains(&keep), "请保留 1 至 10000 份历史版本");
                ensure!(uuid::Uuid::parse_str(&order.1).is_ok(), "历史管理记录无效");
                if order > self.policy {
                    self.policy = order;
                    self.keep = keep;
                }
            }
            Event::Retire { ids, at } => {
                for id in ids {
                    self.retired
                        .entry(id)
                        .and_modify(|old| *old = (*old).min(at))
                        .or_insert(at);
                }
            }
            Event::Protect { revision, copy } => {
                ensure!(uuid::Uuid::parse_str(&copy).is_ok(), "保留副本 ID 无效");
                self.copies.insert(copy, revision);
            }
            Event::Release { revision, copy, at } => {
                ensure!(
                    uuid::Uuid::parse_str(&copy).is_ok()
                        && uuid::Uuid::parse_str(&revision).is_ok(),
                    "重要版本记录无效"
                );
                self.copies.insert(copy.clone(), revision);
                self.released
                    .entry(copy)
                    .and_modify(|old| *old = (*old).min(at))
                    .or_insert(at);
            }
            Event::Deleted { ids } => {
                self.deleted.extend(ids);
            }
        }
        self.protected.clear();
        for (copy, revision) in &self.copies {
            if !self.released.contains_key(copy) {
                self.protected
                    .entry(revision.clone())
                    .or_insert(copy.clone());
            }
        }
        Ok(())
    }
    fn cleanup_entries(&self) -> BTreeMap<String, DateTime<Utc>> {
        self.retired
            .iter()
            .chain(self.released.iter())
            .map(|(id, at)| (id.clone(), *at))
            .collect()
    }
    pub(super) fn validate(&self, ids: &HashSet<&str>) -> Result<()> {
        ensure!(
            self.schema == 2,
            "此历史格式需要更新版本的 Vela，未修改云端内容"
        );
        ensure!((1..=10000).contains(&self.keep), "历史保留数量无效");
        ensure!(
            self.retired
                .keys()
                .chain(self.protected.keys())
                .all(|id| ids.contains(id.as_str())),
            "历史管理记录仍在同步，请稍后重试"
        );
        ensure!(
            self.deleted
                .iter()
                .all(|id| self.retired.contains_key(id) || self.released.contains_key(id)),
            "历史清理记录未就绪"
        );
        ensure!(
            self.copies
                .iter()
                .all(|(copy, revision)| uuid::Uuid::parse_str(copy).is_ok()
                    && !ids.contains(copy.as_str())
                    && ids.contains(revision.as_str())),
            "保留副本关系无效"
        );
        ensure!(
            self.released.keys().all(|id| self.copies.contains_key(id)),
            "副本释放记录未就绪"
        );
        ensure!(
            self.protected
                .values()
                .all(|id| uuid::Uuid::parse_str(id).is_ok()),
            "保留副本无效"
        );
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySummary {
    keep: usize,
    available: usize,
    protected: usize,
    pending_cleanup: usize,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    version: CloudVersion,
    protected: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryView {
    pub provider: Provider,
    pub history: Option<HistorySummary>,
    pub items: Vec<HistoryItem>,
}
impl Index {
    pub(super) fn history_summary(&self) -> Option<HistorySummary> {
        self.history.as_ref().map(|h| HistorySummary {
            keep: h.keep,
            available: self
                .versions
                .iter()
                .filter(|v| !h.retired.contains_key(&v.id) || h.protected.contains_key(&v.id))
                .count(),
            protected: h.protected.len(),
            pending_cleanup: h.retired.len() + h.released.len() - h.deleted.len(),
        })
    }
    fn retirement_candidates(&self) -> Vec<String> {
        let Some(history) = &self.history else {
            return vec![];
        };
        let heads = self.heads();
        if heads.len() != 1 {
            return vec![];
        } // unresolved branches preserve all history
        let mut versions = self
            .versions
            .iter()
            .filter(|v| {
                v.id != heads[0].id
                    && !history.retired.contains_key(&v.id)
                    && !history.protected.contains_key(&v.id)
            })
            .collect::<Vec<_>>();
        versions.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        versions
            .into_iter()
            .skip(history.keep.saturating_sub(1))
            .map(|v| v.id.clone())
            .collect()
    }
}
pub(super) fn is_v2_name(name: &str) -> bool {
    name.strip_prefix("library-v2-")
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}
pub(super) fn is_v2_dir(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_v2_name)
        || dir
            .parent()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .is_some_and(is_v2_name)
}
impl Store {
    pub(super) async fn initialize_v2(&self) -> Result<()> {
        // Invalid v1 data is intentional: older clients must fail closed.
        let sentinel = br#"{"versions":[{"requires":"Vela history v2"}]}"#;
        match self {
            Store::Dav(dav) => {
                dav.prepare().await?;
                let response = dav
                    .request(reqwest::Method::PUT, "index.json")?
                    .header("If-None-Match", "*")
                    .body(sentinel.as_slice())
                    .send()
                    .await?;
                ensure!(response.status().is_success(), "无法初始化新配置库");
            }
            Store::Icloud(dir) => {
                std::fs::create_dir_all(dir)?;
                atomic_sync(&dir.join("revision-requires-v2.json"), sentinel)?;
            }
        }
        Ok(())
    }
    async fn history_event(&self, event: Event) -> Result<Index> {
        match self {
            Store::Dav(dav) => {
                for _ in 0..4 {
                    let (mut index, guard) = dav.writable_index().await?;
                    let mut event = event.clone();
                    if let Event::Retire { ids, .. } = &mut event {
                        let candidates = index
                            .retirement_candidates()
                            .into_iter()
                            .collect::<HashSet<_>>();
                        ids.retain(|id| candidates.contains(id));
                    }
                    index
                        .history
                        .as_mut()
                        .context("请先启用历史自动管理")?
                        .apply(event)?;
                    index.validate()?;
                    let response = guard
                        .apply(
                            dav.request(reqwest::Method::PUT, dav.index_name())?
                                .header("Content-Type", "application/json"),
                        )?
                        .body(serde_json::to_vec(&index)?)
                        .send()
                        .await?;
                    if response.status() == reqwest::StatusCode::PRECONDITION_FAILED {
                        continue;
                    }
                    ensure!(
                        response.status().is_success(),
                        "历史管理保存失败：HTTP {}",
                        response.status()
                    );
                    return Ok(index);
                }
                bail!("其他设备正在更新历史记录，请重试")
            }
            Store::Icloud(dir) => {
                let dir = dir.clone();
                tokio::task::spawn_blocking(move || {
                    coordinated(&dir, true, |dir| {
                        let mut index = read_local_index(dir)?;
                        let mut event = event;
                        if let Event::Retire { ids, .. } = &mut event {
                            let candidates = index
                                .retirement_candidates()
                                .into_iter()
                                .collect::<HashSet<_>>();
                            ids.retain(|id| candidates.contains(id));
                        }
                        index
                            .history
                            .as_mut()
                            .context("请先启用历史自动管理")?
                            .apply(event.clone())?;
                        index.validate()?;
                        atomic_sync(
                            &dir.join(format!("history-{}.json", uuid::Uuid::new_v4())),
                            &serde_json::to_vec(&event)?,
                        )?;
                        Ok(index)
                    })
                })
                .await?
            }
        }
    }
    async fn copy_protected(&self, id: &str, bytes: Vec<u8>) -> Result<()> {
        match self {
            Store::Dav(dav) => {
                let response = dav
                    .request(reqwest::Method::PUT, &format!("versions/{id}.velabackup"))?
                    .header("If-None-Match", "*")
                    .body(bytes.clone())
                    .send()
                    .await?;
                ensure!(response.status().is_success(), "重要版本副本保存失败");
            }
            Store::Icloud(dir) => {
                let dir = dir.clone();
                let id = id.to_owned();
                let data = bytes.clone();
                tokio::task::spawn_blocking(move || {
                    coordinated(&dir, true, |dir| {
                        atomic_sync(&dir.join(format!("{id}.velabackup")), &data)
                    })
                })
                .await??;
            }
        }
        ensure!(
            self.read(id).await? == bytes,
            "重要版本副本校验失败，尚未标记保留"
        );
        Ok(())
    }
    async fn delete_payload(&self, id: &str) -> Result<()> {
        ensure!(uuid::Uuid::parse_str(id).is_ok(), "清理版本 ID 无效");
        match self {
            Store::Dav(dav) => {
                let response = dav
                    .request(
                        reqwest::Method::DELETE,
                        &format!("versions/{id}.velabackup"),
                    )?
                    .send()
                    .await?;
                ensure!(
                    response.status().is_success()
                        || response.status() == reqwest::StatusCode::NOT_FOUND,
                    "历史文件清理失败：HTTP {}",
                    response.status()
                );
            }
            Store::Icloud(dir) => {
                let path = dir.join(format!("{id}.velabackup"));
                tokio::task::spawn_blocking(move || {
                    coordinated(&path, true, |path| match std::fs::remove_file(path) {
                        Ok(()) => Ok(()),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        Err(e) => Err(e.into()),
                    })
                })
                .await??;
            }
        }
        Ok(())
    }
}
impl AppInner {
    pub(super) async fn update_history_status(&self, provider: Provider, index: &Index) {
        let mut status = self.sync_status.lock().await;
        if status.provider != Some(provider) {
            return;
        }
        status.version_count = index.versions.len();
        status.history = index.history_summary();
    }
    pub(super) async fn maintain_history(&self, provider: Provider) {
        if self.sync_status.lock().await.state != "idle"
            || self.pending_restore.lock().await.is_some()
        {
            return;
        }
        let result = async {
            let store = self.sync_store(provider).await?;
            let (mut index, _) = store.index().await?;
            if index.history.is_none() || index.heads().len() != 1 {
                return Ok(());
            }
            // Read back and authenticate the committed replacement before retiring anything.
            self.cloud_archive(&store, &index.heads()[0]).await?;
            let ids = index.retirement_candidates();
            if !ids.is_empty() {
                index = store
                    .history_event(Event::Retire {
                        ids,
                        at: Utc::now(),
                    })
                    .await?;
            }
            self.update_history_status(provider, &index).await;
            let history = index.history.as_ref().unwrap();
            let prefs = self.sync_settings.lock().await.preferences.clone();
            let location = match provider {
                Provider::Webdav => prefs.webdav_url,
                Provider::Icloud => prefs.icloud_dir.unwrap_or_default(),
            };
            use sha2::{Digest, Sha256};
            let observed_path = self.data_dir.join(format!(
                "history-observed-{:x}.json",
                Sha256::digest(location.as_bytes())
            ));
            let mut observed: BTreeMap<String, DateTime<Utc>> = std::fs::read(&observed_path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            let now = Utc::now();
            let cleanup = history.cleanup_entries();
            observed.retain(|id, _| cleanup.contains_key(id) && !history.deleted.contains(id));
            for id in cleanup.keys().filter(|id| !history.deleted.contains(*id)) {
                observed.entry(id.clone()).or_insert(now);
            }
            storage::atomic_write(&observed_path, &serde_json::to_vec(&observed)?).await?;
            // Wait a full grace period on THIS device, even when another device's
            // clock is wrong or old retirement records arrive out of order.
            let candidates = cleanup
                .iter()
                .filter(|(id, at)| {
                    !history.deleted.contains(*id)
                        && now.signed_duration_since(**at).num_days() >= GRACE_DAYS
                        && observed.get(*id).is_some_and(|at| {
                            now.signed_duration_since(*at).num_days() >= GRACE_DAYS
                        })
                })
                .map(|(id, _)| id.clone())
                .take(8)
                .collect::<Vec<_>>();
            for id in candidates {
                let (fresh, _) = store.index().await?;
                if fresh.heads().len() != 1
                    || fresh.heads().iter().any(|v| v.id == id)
                    || fresh
                        .history
                        .as_ref()
                        .is_some_and(|h| h.protected.values().any(|copy| copy == &id))
                {
                    break;
                }
                store.delete_payload(&id).await?;
                index = store
                    .history_event(Event::Deleted { ids: vec![id] })
                    .await?;
            }
            self.update_history_status(provider, &index).await;
            Ok::<(), anyhow::Error>(())
        }
        .await;
        if result.is_err() {
            self.sync_status.lock().await.message =
                Some("配置已同步；历史整理暂未完成，下次同步会重试".into());
        }
    }
    pub async fn cloud_history(&self, provider: Provider) -> Result<HistoryView> {
        let _guard = self
            .sync_operation
            .try_lock()
            .context("同步进行中，请稍候")?;
        let (index, _) = self.sync_store(provider).await?.index().await?;
        let mut versions = index
            .versions
            .iter()
            .filter(|v| {
                index.history.as_ref().is_none_or(|h| {
                    !h.retired.contains_key(&v.id) || h.protected.contains_key(&v.id)
                })
            })
            .map(|v| HistoryItem {
                version: v.clone(),
                protected: index
                    .history
                    .as_ref()
                    .is_some_and(|h| h.protected.contains_key(&v.id)),
            })
            .collect::<Vec<_>>();
        versions.sort_by(|a, b| b.version.created_at.cmp(&a.version.created_at));
        // Keep the summary and rows from the same provider and index read.
        // Merely viewing another library must not mutate the active sync status.
        Ok(HistoryView {
            provider,
            history: index.history_summary(),
            items: versions,
        })
    }
    pub async fn set_history_retention(
        &self,
        provider: Provider,
        keep: usize,
    ) -> Result<SyncStatus> {
        let _guard = self
            .sync_operation
            .try_lock()
            .context("同步进行中，请稍候")?;
        ensure!((1..=10000).contains(&keep), "请保留 1 至 10000 份历史版本");
        let store = self.sync_store(provider).await?;
        let (index, _) = store.index().await?;
        let history = index
            .history
            .context("请先启用历史自动管理，旧配置库会完整保留")?;
        let index = store
            .history_event(Event::Policy {
                order: (
                    history
                        .policy
                        .0
                        .checked_add(1)
                        .context("历史设置序号无效")?,
                    uuid::Uuid::new_v4().to_string(),
                ),
                keep,
            })
            .await?;
        self.update_history_status(provider, &index).await;
        self.publish_sync().await;
        Ok(self.sync_status().await)
    }
    pub async fn protect_cloud_version(&self, provider: Provider, revision: String) -> Result<()> {
        let _guard = self
            .sync_operation
            .try_lock()
            .context("同步进行中，请稍候")?;
        let store = self.sync_store(provider).await?;
        let (index, _) = store.index().await?;
        let history = index.history.as_ref().context("请先启用历史自动管理")?;
        ensure!(
            !history.retired.contains_key(&revision) || history.protected.contains_key(&revision),
            "此版本已归入待清理历史，请选择仍保留的版本"
        );
        if history.protected.contains_key(&revision) {
            return Ok(());
        }
        let version = index
            .versions
            .iter()
            .find(|v| v.id == revision)
            .context("版本不存在")?;
        let bytes = store.read(&revision).await?;
        let key = self
            .sync_secret(crate::sync_credentials::ENCRYPTION)
            .await?;
        let encrypted = bytes.clone();
        let archive =
            tokio::task::spawn_blocking(move || backup::decrypt(&encrypted, &key)).await??;
        ensure!(
            archive.revision == version.id
                && archive.parents == version.parents
                && archive.content_hash == version.hash
                && backup::config_hash(&archive.config, &self.runtime_dir) == version.hash,
            "云端版本与加密内容不匹配，未标记重要"
        );
        let copy = uuid::Uuid::new_v4().to_string();
        // Copy first. A concurrent retirement may delete the original, never this
        // separate object; don't promise protection until registration succeeds.
        store.copy_protected(&copy, bytes).await?;
        let index = store
            .history_event(Event::Protect { revision, copy })
            .await?;
        self.update_history_status(provider, &index).await;
        self.publish_sync().await;
        Ok(())
    }
    pub async fn unprotect_cloud_version(
        &self,
        provider: Provider,
        revision: String,
    ) -> Result<()> {
        let _guard = self
            .sync_operation
            .try_lock()
            .context("同步进行中，请稍候")?;
        let store = self.sync_store(provider).await?;
        let (index, _) = store.index().await?;
        let history = index.history.as_ref().context("尚未启用历史管理")?;
        // Release every copy currently observed; a simultaneous new protection on
        // another device remains protected, just like concurrent version branches.
        let copies = history
            .copies
            .iter()
            .filter(|(_, id)| *id == &revision)
            .map(|(copy, _)| copy.clone())
            .collect::<Vec<_>>();
        for copy in copies {
            store
                .history_event(Event::Release {
                    revision: revision.clone(),
                    copy,
                    at: Utc::now(),
                })
                .await?;
        }
        self.update_history_status(provider, &store.index().await?.0)
            .await;
        self.publish_sync().await;
        Ok(())
    }
    pub async fn preview_cloud_version(
        &self,
        provider: Provider,
        revision: String,
    ) -> Result<SyncStatus> {
        let _guard = self
            .sync_operation
            .try_lock()
            .context("同步进行中，请稍候")?;
        let store = self.sync_store(provider).await?;
        let (index, _) = store.index().await?;
        let version = index
            .versions
            .iter()
            .find(|v| v.id == revision)
            .context("版本不存在")?;
        ensure!(
            index.history.as_ref().is_none_or(
                |h| !h.retired.contains_key(&revision) || h.protected.contains_key(&revision)
            ),
            "此版本已自动清理，请选择保留的版本"
        );
        let reviewed_parents = index
            .heads()
            .iter()
            .map(|version| version.id.clone())
            .collect::<Vec<_>>();
        self.sync_status.lock().await.heads = index.heads();
        self.sync_status.lock().await.provider = Some(provider);
        self.update_history_status(provider, &index).await;
        let hash = backup::config_hash(&*self.data.read().await, &self.runtime_dir);
        if self
            .stage_cloud(&store, provider, version, &hash, reviewed_parents)
            .await?
        {
            if let Some(pending) = self.pending_restore.lock().await.as_mut() {
                if let Some(cloud) = pending.cloud.as_mut() {
                    cloud.restore_history = true;
                }
            }
        }
        self.publish_sync().await;
        Ok(self.sync_status().await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDir;
    fn version(parents: Vec<String>, time: i64) -> CloudVersion {
        CloudVersion {
            id: uuid::Uuid::new_v4().to_string(),
            parents,
            created_at: Utc::now() + chrono::Duration::seconds(time),
            hash: "a".repeat(64),
        }
    }
    fn chain(count: usize) -> Index {
        let mut index = Index {
            history: Some(History {
                keep: 2,
                ..Default::default()
            }),
            ..Default::default()
        };
        for n in 0..count {
            let parents = index
                .versions
                .last()
                .map(|v| vec![v.id.clone()])
                .unwrap_or_default();
            index.versions.push(version(parents, n as i64));
        }
        index
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    async fn viewing_and_editing_other_library_keeps_provider_summary_and_rows_together() {
        let dir = TestDir::new();
        let library = dir
            .path()
            .join(format!("library-v2-{}", uuid::Uuid::new_v4()));
        let store = Store::Icloud(library.join("Vela-configuration"));
        store.initialize_v2().await.unwrap();
        for version in chain(3).versions {
            store
                .commit(version, b"history-fixture".to_vec())
                .await
                .unwrap();
        }
        let app = crate::test_support::app(dir.path(), Default::default());
        app.sync_settings.lock().await.preferences.icloud_dir =
            Some(library.to_string_lossy().into());
        {
            let mut status = app.sync_status.lock().await;
            status.provider = Some(Provider::Webdav);
            status.version_count = 9;
            status.history = Some(HistorySummary {
                keep: 100,
                available: 9,
                protected: 0,
                pending_cleanup: 0,
            });
        }
        let first = app.cloud_history(Provider::Icloud).await.unwrap();
        assert_eq!(first.provider, Provider::Icloud);
        assert_eq!(first.items.len(), 3);
        assert_eq!(first.history.unwrap().keep, 50);
        app.set_history_retention(Provider::Icloud, 20)
            .await
            .unwrap();
        let updated = app.cloud_history(Provider::Icloud).await.unwrap();
        assert_eq!(updated.history.unwrap().keep, 20);
        assert_eq!(updated.items.len(), 3);
        let status = app.sync_status.lock().await;
        assert_eq!(status.provider, Some(Provider::Webdav));
        assert_eq!(status.version_count, 9);
        assert_eq!(status.history.as_ref().unwrap().keep, 100);
    }
    #[test]
    fn long_history_has_no_save_count_cap_and_retention_preserves_heads_and_conflicts() {
        let mut index = chain(2501);
        index.validate().unwrap();
        assert_eq!(index.retirement_candidates().len(), 2499);
        let head = index.heads()[0].id.clone();
        let oldest = index.versions[0].id.clone();
        index
            .history
            .as_mut()
            .unwrap()
            .apply(Event::Protect {
                revision: oldest.clone(),
                copy: uuid::Uuid::new_v4().to_string(),
            })
            .unwrap();
        assert_eq!(index.retirement_candidates().len(), 2498);
        assert!(!index.retirement_candidates().contains(&oldest));
        assert!(!index.retirement_candidates().contains(&head));
        index.versions.push(version(vec![oldest], 3000));
        assert!(index.retirement_candidates().is_empty());
    }
    #[test]
    fn out_of_order_history_events_converge_and_missing_ancestry_blocks_cleanup() {
        let index = chain(4);
        let ids = index.retirement_candidates();
        let events = vec![
            Event::Policy {
                order: (2, uuid::Uuid::from_u128(2).to_string()),
                keep: 100,
            },
            Event::Policy {
                order: (1, uuid::Uuid::from_u128(1).to_string()),
                keep: 20,
            },
            Event::Retire {
                ids: ids.clone(),
                at: Utc::now(),
            },
            Event::Protect {
                revision: ids[0].clone(),
                copy: uuid::Uuid::new_v4().to_string(),
            },
            Event::Deleted { ids: ids.clone() },
        ];
        let mut left = index.clone();
        let mut right = index.clone();
        for event in events.clone() {
            left.history.as_mut().unwrap().apply(event).unwrap();
        }
        for event in events.into_iter().rev() {
            right.history.as_mut().unwrap().apply(event).unwrap();
        }
        left.validate().unwrap();
        right.validate().unwrap();
        let l = left.history.unwrap();
        let r = right.history.unwrap();
        assert_eq!(l.keep, r.keep);
        assert_eq!(l.retired, r.retired);
        assert_eq!(l.protected, r.protected);
        assert_eq!(l.deleted, r.deleted);
        let mut broken = index;
        broken.versions.remove(0);
        assert!(broken.validate().is_err());
    }
    #[tokio::test]
    async fn conditional_history_updates_preserve_concurrent_policy_and_versions() {
        let fixture = super::super::tests::Fixture::new(None, false);
        let Store::Dav(mut dav) = fixture.store() else {
            unreachable!()
        };
        dav.base = dav
            .base
            .join(&format!("library-v2-{}/", uuid::Uuid::new_v4()))
            .unwrap();
        let store = Store::Dav(dav);
        store.initialize_v2().await.unwrap();
        let versions = chain(4).versions;
        for v in &versions {
            store
                .commit(v.clone(), b"encrypted-fixture".to_vec())
                .await
                .unwrap();
        }
        store
            .history_event(Event::Policy {
                order: (1, uuid::Uuid::new_v4().to_string()),
                keep: 2,
            })
            .await
            .unwrap();
        let stale = store.index().await.unwrap().0.retirement_candidates();
        // Another device increases retention before the retirement CAS.
        store
            .history_event(Event::Policy {
                order: (2, uuid::Uuid::new_v4().to_string()),
                keep: 4,
            })
            .await
            .unwrap();
        let index = store
            .history_event(Event::Retire {
                ids: stale,
                at: Utc::now(),
            })
            .await
            .unwrap();
        assert!(index.history.unwrap().retired.is_empty());
        assert_eq!(
            store.read(&versions[0].id).await.unwrap(),
            b"encrypted-fixture"
        );
    }
    // This exercises the public iCloud APIs, which are available only where an
    // iCloud Drive client exists. Shared history and WebDAV tests run everywhere.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[tokio::test]
    async fn icloud_cleanup_waits_locally_protection_survives_retirement_and_offline_edits_conflict()
     {
        let dir = TestDir::new();
        let library = dir
            .path()
            .join(format!("library-v2-{}", uuid::Uuid::new_v4()));
        let store = Store::Icloud(library.join("Vela-configuration"));
        store.initialize_v2().await.unwrap();
        let app = crate::test_support::app(dir.path(), Default::default());
        app.sync_settings.lock().await.preferences.icloud_dir =
            Some(library.to_string_lossy().into());
        let mut versions = Vec::new();
        for _ in 0..4 {
            let parents = versions
                .last()
                .map(|v: &CloudVersion| vec![v.id.clone()])
                .unwrap_or_default();
            versions.push(app.upload_revision(&store, parents).await.unwrap().0);
        }
        app.set_history_retention(Provider::Icloud, 2)
            .await
            .unwrap();
        let stale = store.index().await.unwrap().0.retirement_candidates();
        app.protect_cloud_version(Provider::Icloud, versions[0].id.clone())
            .await
            .unwrap();
        let old = Utc::now() - chrono::Duration::days(8);
        store
            .history_event(Event::Retire {
                ids: stale,
                at: old,
            })
            .await
            .unwrap();
        app.sync_status.lock().await.state = "idle".into();
        app.maintain_history(Provider::Icloud).await;
        // Even old cloud retirements get a full grace period after first local observation.
        assert!(store.read(&versions[1].id).await.is_ok());
        let observed = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("history-observed-")
            })
            .unwrap()
            .path();
        let timestamps = BTreeMap::from([(versions[1].id.clone(), old)]);
        std::fs::write(&observed, serde_json::to_vec(&timestamps).unwrap()).unwrap();
        let payload = library
            .join("Vela-configuration")
            .join(format!("{}.velabackup", versions[1].id));
        std::fs::remove_file(&payload).unwrap();
        std::fs::create_dir(&payload).unwrap(); // simulate a delete failure
        app.maintain_history(Provider::Icloud).await;
        assert_eq!(app.sync_status.lock().await.state, "idle");
        assert!(
            app.sync_status
                .lock()
                .await
                .message
                .as_deref()
                .unwrap()
                .contains("历史整理暂未完成")
        );
        assert!(
            !store
                .index()
                .await
                .unwrap()
                .0
                .history
                .unwrap()
                .deleted
                .contains(&versions[1].id)
        );
        // A crash after deletion but before its completion record is harmless:
        // retrying a missing payload completes the same retirement.
        std::fs::remove_dir(&payload).unwrap();
        app.maintain_history(Provider::Icloud).await;
        assert!(store.read(&versions[1].id).await.is_err());
        let index = store.index().await.unwrap().0;
        assert_eq!(index.versions.len(), 4, "causal metadata must remain");
        assert!(
            index
                .history
                .as_ref()
                .unwrap()
                .deleted
                .contains(&versions[1].id)
        );
        // Protected copy is independent of the original payload (concurrent cleanup).
        store.delete_payload(&versions[0].id).await.unwrap();
        assert!(app.cloud_archive(&store, &versions[0]).await.is_ok());
        let base_hash = backup::config_hash(&*app.data.read().await, &app.runtime_dir);
        app.sync_settings.lock().await.bases.insert(
            Provider::Icloud,
            Base {
                revision: versions[1].id.clone(),
                local_hash: base_hash,
            },
        );
        app.data.write().await.rules.push(serde_json::from_value(serde_json::json!({"id":"offline", "matchType":"domain", "value":"offline.example", "target":{"kind":"direct"}, "enabled":true})).unwrap());
        let result = app.sync_now(Provider::Icloud, None, None).await.unwrap();
        assert_eq!(result.state, "conflict");
        assert_eq!(store.index().await.unwrap().0.versions.len(), 4);
        // Returning without local changes can still read the current head.
        app.data.write().await.rules.clear();
        assert_eq!(
            app.sync_now(Provider::Icloud, None, None)
                .await
                .unwrap()
                .state,
            "idle"
        );
        let before = store.index().await.unwrap().0.heads()[0].id.clone();
        let preview = app
            .preview_cloud_version(Provider::Icloud, versions[0].id.clone())
            .await
            .unwrap();
        app.apply_restore(preview.pending_preview.unwrap().token)
            .await
            .unwrap();
        let after = store.index().await.unwrap().0;
        assert_ne!(
            after.heads()[0].id,
            before,
            "history restore appends a new revision"
        );
        assert_eq!(after.heads()[0].parents, vec![before]);
    }
    #[tokio::test]
    async fn incomplete_icloud_metadata_is_not_treated_as_empty_and_old_clients_fail_closed() {
        let dir = TestDir::new();
        let library = dir
            .path()
            .join(format!("library-v2-{}", uuid::Uuid::new_v4()));
        let store = Store::Icloud(library.clone());
        store.initialize_v2().await.unwrap();
        assert!(
            serde_json::from_slice::<Index>(
                &std::fs::read(library.join("revision-requires-v2.json")).unwrap()
            )
            .is_err()
        );
        let child = version(vec![uuid::Uuid::new_v4().to_string()], 0);
        atomic_sync(
            &library.join(format!("entry-{}.json", child.id)),
            &serde_json::to_vec(&child).unwrap(),
        )
        .unwrap();
        assert!(store.index().await.is_err());
        assert!(
            store
                .commit(version(vec![], 0), b"new".to_vec())
                .await
                .is_err()
        );
    }
    #[test]
    fn releasing_an_important_copy_converges_even_when_protection_arrives_late() {
        let mut index = chain(4);
        let revision = index.versions[0].id.clone();
        let copy = uuid::Uuid::new_v4().to_string();
        let history = index.history.as_mut().unwrap();
        history
            .apply(Event::Release {
                revision: revision.clone(),
                copy: copy.clone(),
                at: Utc::now(),
            })
            .unwrap();
        history
            .apply(Event::Protect {
                revision: revision.clone(),
                copy,
            })
            .unwrap();
        assert!(history.protected.is_empty());
        history
            .apply(Event::Protect {
                revision: revision.clone(),
                copy: uuid::Uuid::new_v4().to_string(),
            })
            .unwrap();
        assert!(history.protected.contains_key(&revision));
        index.validate().unwrap();
    }
}
