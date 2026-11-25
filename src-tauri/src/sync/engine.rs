use super::{
    Base, CloudRestore, CloudVersion, Index, Preferences, Provider, Store, SyncStatus, conflicts,
    ensure_provider_supported,
};
use crate::{backup, backup::Archive, state::AppInner};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use std::{sync::Arc, time::Duration};
use zeroize::Zeroizing;

impl AppInner {
    pub async fn check_sync(&self, provider: Provider) -> Result<SyncStatus> {
        let _guard = self
            .sync_operation
            .try_lock()
            .map_err(|_| anyhow::anyhow!("同步进行中"))?;
        let store = self.sync_store(provider).await?;
        if let Store::Dav(dav) = &store {
            dav.prepare().await?;
        }
        let (index, _) = store.index().await?;
        let mut status = self.sync_status.lock().await;
        status.provider = Some(provider);
        status.heads = index.heads();
        status.version_count = index.versions.len();
        status.history = index.history_summary();
        status.error = None;
        status.message = Some(
            if status.heads.is_empty() {
                "目录可用，首次同步将创建加密配置库"
            } else {
                "已读取云端版本，请同步以检查差异"
            }
            .into(),
        );
        drop(status);
        self.publish_sync().await;
        Ok(self.sync_status().await)
    }
    pub(super) async fn cloud_archive(&self, store: &Store, version: &CloudVersion) -> Result<Archive> {
        self.cloud_archive_with_key(
            store,
            version,
            self.sync_secret(crate::sync_credentials::ENCRYPTION)
                .await?,
        )
        .await
    }
    pub(super) async fn cloud_archive_with_key(
        &self,
        store: &Store,
        version: &CloudVersion,
        password: Zeroizing<String>,
    ) -> Result<Archive> {
        let (index, _) = store.index().await?;
        let id = index
            .history
            .as_ref()
            .and_then(|h| h.protected.get(&version.id))
            .unwrap_or(&version.id);
        let bytes = store.read(id).await?;
        let archive =
            tokio::task::spawn_blocking(move || backup::decrypt(&bytes, &password)).await??;
        ensure!(
            archive.revision == version.id
                && archive.parents == version.parents
                && archive.content_hash == version.hash
                && backup::config_hash(&archive.config, &self.runtime_dir) == version.hash,
            "云端版本与加密内容不匹配"
        );
        Ok(archive)
    }
    pub(super) async fn upload_revision(
        &self,
        store: &Store,
        parents: Vec<String>,
    ) -> Result<(CloudVersion, Index)> {
        self.upload_revision_with_key(
            store,
            parents,
            self.sync_secret(crate::sync_credentials::ENCRYPTION)
                .await?,
        )
        .await
    }
    pub(super) async fn upload_revision_with_key(
        &self,
        store: &Store,
        parents: Vec<String>,
        password: Zeroizing<String>,
    ) -> Result<(CloudVersion, Index)> {
        let data = self.data.read().await.clone();
        let file_base = self.runtime_dir.clone();
        let (version, bytes) = tokio::task::spawn_blocking(move || {
            let archive = backup::archive_for_sync(&data, false, true, parents, &file_base)?;
            let version = CloudVersion {
                id: archive.revision.clone(),
                parents: archive.parents.clone(),
                created_at: archive.created_at,
                hash: archive.content_hash.clone(),
            };
            Ok::<_, anyhow::Error>((version, backup::encrypt(&archive, &password)?))
        })
        .await??;
        let index = store.commit(version.clone(), bytes).await?;
        Ok((version, index))
    }
    pub async fn sync_now(
        &self,
        provider: Provider,
        resolution: Option<String>,
        revision: Option<String>,
    ) -> Result<SyncStatus> {
        let _guard = self
            .sync_operation
            .try_lock()
            .map_err(|_| anyhow::anyhow!("同步进行中，请稍候"))?;
        self.sync_now_locked(provider, resolution, revision).await
    }

    pub(super) async fn auto_sync_if_current(&self, expected: &Preferences) -> Result<Option<String>> {
        let _guard = self
            .sync_operation
            .try_lock()
            .map_err(|_| anyhow::anyhow!("同步进行中，请稍候"))?;
        // configure_sync uses the same gate: a saved preference change cannot
        // race this check and start an obsolete automatic upload.
        let prefs = self.sync_settings.lock().await.preferences.clone();
        if !prefs.auto_sync || &prefs != expected || self.pending_restore.lock().await.is_some() {
            return Ok(None);
        }
        let Some(provider) = prefs.active else {
            return Ok(None);
        };
        ensure_provider_supported(provider)?;
        let hash = backup::config_hash(&*self.data.read().await, &self.runtime_dir);
        self.sync_now_locked(provider, None, None).await?;
        Ok(Some(hash))
    }

    pub(super) async fn sync_now_locked(
        &self,
        provider: Provider,
        resolution: Option<String>,
        revision: Option<String>,
    ) -> Result<SyncStatus> {
        {
            let mut status = self.sync_status.lock().await;
            status.busy = true;
            status.provider = Some(provider);
            status.error = None;
            status.state = "syncing".into();
            status.message = Some("正在检查配置版本…".into());
        }
        self.publish_sync().await;
        let result = self.sync_inner(provider, resolution, revision).await;
        {
            let mut status = self.sync_status.lock().await;
            status.busy = false;
            if let Err(e) = &result {
                status.error = Some(e.to_string());
                status.state = "error".into();
                status.message = Some("同步未完成，请查看具体原因".into());
            }
        }
        self.publish_sync().await;
        result?;
        Ok(self.sync_status().await)
    }
    pub(super) async fn sync_inner(
        &self,
        provider: Provider,
        resolution: Option<String>,
        revision: Option<String>,
    ) -> Result<()> {
        self.sync_secret(crate::sync_credentials::ENCRYPTION)
            .await?;
        ensure!(
            resolution
                .as_deref()
                .is_none_or(|r| r == "local" || r == "remote"),
            "同步选择无效"
        );
        let store = self.sync_store(provider).await?;
        let (index, _) = store.index().await?;
        if index.versions.is_empty() && index.history.is_none() {
            self.rotate_sync_library_inner(provider).await?;
            self.sync_status.lock().await.message = Some(
                "已创建加密同步配置，自动保留最近 50 份历史；其他设备请使用保存后的同步目录".into(),
            );
            return Ok(());
        }
        let heads = index.heads();
        // Heads the user actually saw in the conflict dialog. A branch that
        // appeared after that review must stay a conflict instead of being
        // silently marked as merged.
        let reviewed = self.sync_status.lock().await.heads.clone();
        let reviewed_parents = |current: &[CloudVersion]| -> Vec<String> {
            if reviewed.is_empty() {
                return current.iter().map(|v| v.id.clone()).collect();
            }
            reviewed
                .iter()
                .filter(|reviewed| current.iter().any(|head| head.id == reviewed.id))
                .map(|reviewed| reviewed.id.clone())
                .collect()
        };
        self.update_history_status(provider, &index).await;
        self.sync_status.lock().await.heads = heads.clone();
        let current_hash = backup::config_hash(&*self.data.read().await, &self.runtime_dir);
        let base = self
            .sync_settings
            .lock()
            .await
            .bases
            .get(&provider)
            .cloned();
        if resolution.as_deref() == Some("remote") {
            let selected = heads
                .iter()
                .find(|v| Some(v.id.as_str()) == revision.as_deref())
                .context("云端版本已变化，请重新同步后选择")?;
            let parents = reviewed_parents(&heads);
            if self
                .stage_cloud(&store, provider, selected, &current_hash, parents)
                .await?
            {
                return Ok(());
            }
            return self.preserve_sync_conflict().await;
        }
        if resolution.as_deref() == Some("local")
            || heads.is_empty()
            || (heads.len() == 1
                && base
                    .as_ref()
                    .is_some_and(|b| b.revision == heads[0].id && b.local_hash != current_hash))
        {
            // A local resolution must not silently switch the encryption key
            // of an existing library or merge unreadable remote branches.
            for head in &heads {
                self.cloud_archive(&store, head).await?;
            }
            let parents = reviewed_parents(&heads);
            let (uploaded, merged) = self.upload_revision(&store, parents).await?;
            let merged_heads = merged.heads();
            self.update_history_status(provider, &merged).await;
            self.sync_status.lock().await.heads = merged_heads.clone();
            self.record_base(provider, uploaded.id, uploaded.hash)
                .await?;
            let mut status = self.sync_status.lock().await;
            if merged_heads.len() == 1 {
                status.state = "idle".into();
                status.message = Some(
                    if provider == Provider::Icloud {
                        "加密配置版本已写入；iCloud 上传由系统继续处理"
                    } else {
                        "加密配置版本已上传"
                    }
                    .into(),
                );
                status.pending_preview = None;
            } else {
                status.state = "conflict".into();
                status.message = Some("同步期间另一台设备也有更新，两个版本均已保留".into());
            }
            return Ok(());
        }
        if heads.len() == 1 {
            let head = &heads[0];
            let archive = self.cloud_archive(&store, head).await?;
            if current_hash == head.hash
                || base
                    .as_ref()
                    .is_some_and(|b| b.revision == head.id && b.local_hash == current_hash)
            {
                self.record_base(provider, head.id.clone(), current_hash)
                    .await?;
                let mut status = self.sync_status.lock().await;
                status.state = "idle".into();
                status.message = Some("配置已同步".into());
                status.pending_preview = None;
                return Ok(());
            }
            if base.as_ref().is_some_and(|b| b.local_hash == current_hash) {
                if self
                    .stage_cloud_archive(
                        provider,
                        head,
                        archive,
                        &current_hash,
                        vec![head.id.clone()],
                    )
                    .await?
                {
                    return Ok(());
                }
            }
        }
        self.preserve_sync_conflict().await
    }

    pub(super) async fn preserve_sync_conflict(&self) -> Result<()> {
        // Preserve a durable local encrypted version before asking the user to resolve a branch.
        let data = self.data.read().await.clone();
        let password = self.sync_secret("encryption-password").await?;
        let file_base = self.runtime_dir.clone();
        conflicts::preserve(
            self.data_dir.join("sync-conflicts"),
            data,
            file_base,
            password,
        )
        .await?;
        let mut status = self.sync_status.lock().await;
        status.state = "conflict".into();
        status.message = Some("本机和云端有不同配置，已保留双方版本，请选择要应用的配置".into());
        status.pending_preview = None;
        Ok(())
    }
    pub(super) async fn stage_cloud(
        &self,
        store: &Store,
        provider: Provider,
        version: &CloudVersion,
        expected_local_hash: &str,
        parents: Vec<String>,
    ) -> Result<bool> {
        self.stage_cloud_archive(
            provider,
            version,
            self.cloud_archive(store, version).await?,
            expected_local_hash,
            parents,
        )
        .await
    }
    pub(super) async fn stage_cloud_archive(
        &self,
        provider: Provider,
        version: &CloudVersion,
        archive: Archive,
        expected_local_hash: &str,
        parents: Vec<String>,
    ) -> Result<bool> {
        let Some(preview) = self
            .stage_restore_with_context(
                archive,
                if provider == Provider::Webdav {
                    "WebDAV"
                } else {
                    "iCloud Drive"
                }
                .into(),
                Some(CloudRestore {
                    provider,
                    revision: version.id.clone(),
                    restore_history: false,
                    parents,
                }),
                Some(expected_local_hash),
            )
            .await?
        else {
            return Ok(false);
        };
        let pending = self.pending_restore.lock().await;
        ensure!(
            pending
                .as_ref()
                .is_some_and(|pending| pending.token == preview.token),
            "恢复预览已被另一项导入替换，请重新同步"
        );
        let mut status = self.sync_status.lock().await;
        status.state = "pending".into();
        status.message = Some("云端配置已就绪，确认预览后应用；当前连接保持不变".into());
        status.pending_preview = Some(preview);
        Ok(true)
    }
    pub(super) async fn record_base(
        &self,
        provider: Provider,
        revision: String,
        local_hash: String,
    ) -> Result<()> {
        let mut settings = self.sync_settings.lock().await;
        settings.bases.insert(
            provider,
            Base {
                revision,
                local_hash,
            },
        );
        settings.last_success = Some(Utc::now());
        drop(settings);
        self.save_sync_settings().await
    }
    pub(crate) async fn discard_cloud_preview(&self, token: &str) {
        {
            let mut pending = self.pending_restore.lock().await;
            if pending.as_ref().is_some_and(|p| p.token == token) {
                *pending = None;
            }
        }
        {
            let mut status = self.sync_status.lock().await;
            if status
                .pending_preview
                .as_ref()
                .is_some_and(|preview| preview.token == token)
            {
                status.pending_preview = None;
                if status.state == "pending" {
                    let conflict = status.heads.len() > 1;
                    status.state = if conflict { "conflict" } else { "idle" }.into();
                    status.message = Some(
                        if conflict {
                            "同步冲突尚未解决"
                        } else {
                            "已取消待应用的云端配置"
                        }
                        .into(),
                    );
                }
            }
        }
        self.publish_sync().await;
    }

    pub async fn sync_after_restore(&self, cloud: Option<CloudRestore>) -> Result<()> {
        self.sync_status.lock().await.pending_preview = None;
        if let Some(cloud) = cloud {
            let provider = cloud.provider;
            let (revision, heads) = if cloud.parents.len() > 1 || cloud.restore_history {
                let store = self.sync_store(provider).await?;
                let (uploaded, merged) = self.upload_revision(&store, cloud.parents).await?;
                (uploaded.id, merged.heads())
            } else {
                (cloud.revision, self.sync_status.lock().await.heads.clone())
            };
            let conflict = heads.len() > 1;
            self.record_base(
                provider,
                revision,
                backup::config_hash(&*self.data.read().await, &self.runtime_dir),
            )
            .await?;
            let mut status = self.sync_status.lock().await;
            status.heads = heads;
            status.state = if conflict { "conflict" } else { "idle" }.into();
            status.pending_preview = None;
            status.message = Some(
                if conflict {
                    "所选配置已应用；预览期间云端又有更新，所有版本已保留，请重新检查差异"
                } else {
                    "云端配置已应用，等待本机节点核验"
                }
                .into(),
            );
            drop(status);
            self.publish_sync().await;
        } else {
            let mut status = self.sync_status.lock().await;
            status.state = "idle".into();
            status.message = Some("本地配置已恢复，下一次同步将重新检查差异".into());
            drop(status);
            self.publish_sync().await;
        }
        Ok(())
    }
    pub(crate) async fn report_restore_sync_error(&self, error: &anyhow::Error) {
        let mut status = self.sync_status.lock().await;
        status.state = "error".into();
        status.error = Some(error.to_string());
        status.message = Some("配置已在本机恢复，云端版本记录未完成，请重新同步".into());
        status.pending_preview = None;
        drop(status);
        self.publish_sync().await;
    }
    pub fn start_sync_monitor(self: &Arc<Self>) {
        let inner = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let mut last_local = String::new();
            loop {
                let remote_check = tokio::select! { _ = inner.sync_notify.notified() => false, _ = tokio::time::sleep(Duration::from_secs(180)) => true };
                if remote_check {
                    if let Ok(_guard) = inner.sync_operation.try_lock() {
                        let provider = inner.sync_status.lock().await.provider;
                        if let Some(provider) = provider {
                            // Cleanup is independent of the user's sync result and
                            // has a short budget; interrupted deletes are idempotent.
                            let _ = tokio::time::timeout(
                                Duration::from_secs(8),
                                inner.maintain_history(provider),
                            )
                            .await;
                            inner.publish_sync().await;
                        }
                    }
                }
                let prefs = inner.sync_settings.lock().await.preferences.clone();
                if !prefs.auto_sync || inner.pending_restore.lock().await.is_some() {
                    continue;
                }
                let Some(provider) = prefs.active else {
                    continue;
                };
                if ensure_provider_supported(provider).is_err() {
                    continue;
                }
                let hash = backup::config_hash(&*inner.data.read().await, &inner.runtime_dir);
                if !remote_check && hash == last_local {
                    continue;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                if let Ok(Some(hash)) = inner.auto_sync_if_current(&prefs).await {
                    last_local = hash;
                }
            }
        });
    }
}
