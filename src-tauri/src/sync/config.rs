use super::{
    Base, CloudVersion, ConnectionTest, Dav, Index, Provider, Store, SyncInput, SyncSettings,
    SyncStatus, dav_url, ensure_provider_supported, icloud_library_dir, same_dav_account,
};
use crate::{state::AppInner, storage};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use zeroize::Zeroizing;

impl AppInner {
    /// Start a new library under a unique directory. The old index and every
    /// encrypted revision remain untouched, including other devices' branches.
    pub async fn rotate_sync_library(&self, provider: Provider) -> Result<SyncStatus> {
        let _operation = self
            .sync_operation
            .try_lock()
            .map_err(|_| anyhow::anyhow!("同步进行中，请稍候"))?;
        {
            let mut status = self.sync_status.lock().await;
            status.busy = true;
            status.error = None;
            status.message = Some("正在创建新配置库…".into());
        }
        self.publish_sync().await;
        let result = self.rotate_sync_library_inner(provider).await;
        {
            let mut status = self.sync_status.lock().await;
            status.busy = false;
            if let Err(error) = &result {
                status.error = Some(error.to_string());
                status.message = None;
            }
        }
        self.publish_sync().await;
        result?;
        Ok(self.sync_status().await)
    }

    pub(super) async fn create_sync_library(
        &self,
        provider: Provider,
        password: Zeroizing<String>,
    ) -> Result<(String, CloudVersion, Index)> {
        let store = self.sync_store(provider).await?;
        let name = format!("library-v2-{}", uuid::Uuid::new_v4());
        let (store, location) = match store {
            Store::Dav(mut dav) => {
                // Re-rotating an already rotated library must not nest
                // library-v2-* directories inside each other.
                let mut base = dav.base.clone();
                let path = base.path().trim_end_matches('/').to_string();
                if let Some((parent, last)) = path.rsplit_once('/') {
                    if last.starts_with("library-v2-") {
                        base.set_path(&format!("{parent}/"));
                    }
                }
                dav.prepare().await?;
                dav.base = base.join(&format!("{name}/"))?;
                let location = dav.base.to_string();
                (Store::Dav(dav), location)
            }
            Store::Icloud(directory) => {
                let current = directory.parent().context("iCloud 目录无效")?;
                let parent = if current
                    .file_name()
                    .and_then(|value| value.to_str())
                    .is_some_and(|value| value.starts_with("library-v2-"))
                {
                    current.parent().unwrap_or(current)
                } else {
                    current
                };
                let location = parent.join(&name);
                let location = location.to_string_lossy().into_owned();
                (
                    Store::Icloud(parent.join(&name).join("Vela-configuration")),
                    location,
                )
            }
        };
        store.initialize_v2().await?;
        let (uploaded, index) = self
            .upload_revision_with_key(&store, Vec::new(), password.clone())
            .await?;
        self.cloud_archive_with_key(&store, &uploaded, password)
            .await?;
        Ok((location, uploaded, index))
    }
    pub(super) async fn rotate_sync_library_inner(&self, provider: Provider) -> Result<()> {
        let previous = self.sync_settings.lock().await.clone();
        let password = self
            .sync_secret(crate::sync_credentials::ENCRYPTION)
            .await?;
        let (location, uploaded, index) = self.create_sync_library(provider, password).await?;
        {
            let mut settings = self.sync_settings.lock().await;
            match provider {
                Provider::Webdav => settings.preferences.webdav_url = location.clone(),
                Provider::Icloud => settings.preferences.icloud_dir = Some(location.clone()),
            }
            settings.bases.insert(
                provider,
                Base {
                    revision: uploaded.id,
                    local_hash: uploaded.hash,
                },
            );
            settings.last_success = Some(Utc::now());
        }
        if let Err(error) = self.save_sync_settings().await {
            *self.sync_settings.lock().await = previous;
            return Err(error.context(format!(
                "新配置库已创建于 {location}，本机仍使用原目录；请重新保存同步位置"
            )));
        }
        let mut pending = self.pending_restore.lock().await;
        let invalidate_preview = pending
            .as_ref()
            .and_then(|p| p.cloud.as_ref())
            .is_some_and(|cloud| cloud.provider == provider);
        if invalidate_preview {
            *pending = None;
        }
        drop(pending);
        {
            let mut status = self.sync_status.lock().await;
            status.provider = Some(provider);
            status.version_count = index.versions.len();
            status.history = index.history_summary();
            status.heads = index.heads();
            if invalidate_preview {
                status.pending_preview = None;
            }
            status.error = None;
            status.state = if status.pending_preview.is_some() {
                "pending"
            } else {
                "idle"
            }
            .into();
            status.message =
                Some("已创建新配置库，旧目录与历史版本完整保留；其他设备请改用新目录".into());
        }
        Ok(())
    }

    pub fn load_sync(data_dir: &Path) -> SyncSettings {
        std::fs::read(data_dir.join("sync-settings.json"))
            .ok()
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or_default()
    }
    pub(super) async fn save_sync_settings(&self) -> Result<()> {
        let _write = self.storage_write.lock().await;
        let data = self.sync_settings.lock().await.clone();
        storage::atomic_write(
            &self.data_dir.join("sync-settings.json"),
            &serde_json::to_vec_pretty(&data)?,
        )
        .await
    }
    pub async fn sync_status(&self) -> SyncStatus {
        if let Ok(_guard) = self.sync_operation.try_lock() {
            if let Err(error) = self.recover_key_change().await {
                self.sync_status.lock().await.error = Some(error.to_string());
            }
        }
        let credentials = self.sync_credentials.clone();
        let credentials = tokio::task::spawn_blocking(move || credentials.status())
            .await
            .unwrap_or_else(|_| crate::sync_credentials::CredentialStatus {
                error: Some("读取系统凭据失败，请重试".into()),
                ..Default::default()
            });
        let settings = self.sync_settings.lock().await;
        let mut status = self.sync_status.lock().await;
        status.revision += 1;
        let mut snapshot = status.clone();
        snapshot.preferences = settings.preferences.clone();
        snapshot.last_success = settings.last_success;
        snapshot.credentials = credentials;
        snapshot
    }
    pub(super) async fn publish_sync(&self) {
        self.emit("vela://sync", self.sync_status().await);
    }

    pub(super) async fn sync_secret(&self, key: &'static str) -> Result<Zeroizing<String>> {
        ensure!(
            !self.data_dir.join("sync-key-change.json").exists(),
            "上次密钥更换尚未完成，请重新打开同步设置以恢复；本次未上传配置"
        );
        let credentials = self.sync_credentials.clone();
        tokio::task::spawn_blocking(move || credentials.required(key)).await?
    }
    pub async fn test_webdav(&self, input: SyncInput) -> Result<ConnectionTest> {
        let _guard = self
            .sync_operation
            .try_lock()
            .map_err(|_| anyhow::anyhow!("同步进行中，请稍候"))?;
        let password = match input.webdav_password.filter(|p| !p.is_empty()) {
            Some(password) => Zeroizing::new(password),
            None => {
                let saved = self.sync_settings.lock().await.preferences.clone();
                ensure!(
                    same_dav_account(&saved, &input.preferences),
                    "服务器或账号已变更，请重新输入 WebDAV 登录密码"
                );
                self.sync_secret(crate::sync_credentials::WEBDAV).await?
            }
        };
        let mut dav = Dav::new(&input.preferences, password)?;
        dav.client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(10))
            .build()?;
        dav.test_connection().await
    }
    pub async fn configure_sync(&self, mut input: SyncInput) -> Result<SyncStatus> {
        let _guard = self
            .sync_operation
            .try_lock()
            .map_err(|_| anyhow::anyhow!("同步进行中，请稍候"))?;
        self.recover_key_change().await?;
        let mut prefs = input.preferences.clone();
        prefs.webdav_url = prefs.webdav_url.trim().to_string();
        prefs.webdav_username = prefs.webdav_username.trim().to_string();
        if let Some(provider) = prefs.active {
            ensure_provider_supported(provider)?;
        }
        if let Some(password) = input.encryption_password.as_ref().filter(|p| !p.is_empty()) {
            ensure!(password.chars().count() >= 8, "同步加密密码至少 8 位");
        }
        if !prefs.webdav_url.is_empty() {
            dav_url(&prefs.webdav_url)?;
            ensure!(!prefs.webdav_username.is_empty(), "请填写 WebDAV 用户名");
            if input.webdav_password.as_ref().is_none_or(|p| p.is_empty()) {
                let saved = self.sync_settings.lock().await.preferences.clone();
                ensure!(
                    same_dav_account(&saved, &prefs),
                    "服务器或账号已变更，请重新输入 WebDAV 登录密码"
                );
                self.sync_secret(crate::sync_credentials::WEBDAV).await?;
            }
        }
        if prefs.active == Some(Provider::Webdav) {
            ensure!(!prefs.webdav_url.is_empty(), "请填写 WebDAV 目录地址");
        }
        if prefs.active == Some(Provider::Icloud) {
            ensure!(
                prefs.icloud_dir.as_ref().is_some_and(|d| !d.is_empty()),
                "请选择 iCloud Drive 目录"
            );
        }
        input.preferences = prefs.clone();
        self.validate_new_sync_key(&mut input).await?;
        if (!prefs.webdav_url.is_empty() || prefs.icloud_dir.is_some())
            && input
                .encryption_password
                .as_ref()
                .is_none_or(|p| p.is_empty())
        {
            self.sync_secret(crate::sync_credentials::ENCRYPTION)
                .await?;
        }
        if prefs.auto_sync {
            ensure!(prefs.active.is_some(), "请先选择一个自动同步来源");
        }
        let updates = [
            ("webdav-password", input.webdav_password),
            ("encryption-password", input.encryption_password),
        ]
        .into_iter()
        .filter_map(|(key, value)| {
            value
                .filter(|p| !p.is_empty())
                .map(|p| (key, Zeroizing::new(p)))
        })
        .collect();
        let credentials = self.sync_credentials.clone();
        let previous_secrets =
            tokio::task::spawn_blocking(move || credentials.replace(updates)).await??;
        let mut settings = self.sync_settings.lock().await;
        let previous_settings = settings.clone();
        let webdav_changed = prefs.webdav_url != settings.preferences.webdav_url
            || prefs.webdav_username != settings.preferences.webdav_username;
        let icloud_changed = prefs.icloud_dir != settings.preferences.icloud_dir;
        if webdav_changed {
            settings.bases.remove(&Provider::Webdav);
        }
        if icloud_changed {
            settings.bases.remove(&Provider::Icloud);
        }
        settings.preferences = prefs;
        drop(settings);
        if let Err(error) = self.save_sync_settings().await {
            *self.sync_settings.lock().await = previous_settings;
            let credentials = self.sync_credentials.clone();
            return match tokio::task::spawn_blocking(move || credentials.restore(&previous_secrets))
                .await?
            {
                Ok(()) => Err(error).context("同步设置保存失败，原设置和密码已恢复"),
                Err(rollback) => Err(error).context(rollback.to_string()),
            };
        }
        let invalidate_preview = {
            let mut pending = self.pending_restore.lock().await;
            let changed = pending
                .as_ref()
                .and_then(|p| p.cloud.as_ref())
                .is_some_and(|cloud| match cloud.provider {
                    Provider::Webdav => webdav_changed,
                    Provider::Icloud => icloud_changed,
                });
            if changed {
                *pending = None;
            }
            changed
        };
        let mut status = self.sync_status.lock().await;
        status.error = None;
        if invalidate_preview {
            status.pending_preview = None;
            status.heads.clear();
            status.state = "idle".into();
            status.message = Some("同步位置已更改，请重新同步以读取新位置的配置".into());
        }
        drop(status);
        self.publish_sync().await;
        self.sync_notify.notify_one();
        Ok(self.sync_status().await)
    }
    pub async fn pick_icloud_dir(&self) -> Result<Option<String>> {
        ensure_provider_supported(Provider::Icloud)?;
        let mut dialog = rfd::AsyncFileDialog::new().set_title("选择 iCloud Drive 中的专用目录");
        if let Some(home) = std::env::var_os("HOME") {
            let path = PathBuf::from(home).join("Library/Mobile Documents/com~apple~CloudDocs");
            if path.is_dir() {
                dialog = dialog.set_directory(path);
            }
        }
        let Some(folder) = dialog.pick_folder().await else {
            return Ok(None);
        };
        #[cfg(target_os = "macos")]
        {
            use objc2_foundation::{NSFileManager, NSString, NSURL};
            let url = NSURL::fileURLWithPath(&NSString::from_str(&folder.path().to_string_lossy()));
            ensure!(
                NSFileManager::defaultManager().isUbiquitousItemAtURL(&url),
                "所选目录尚未由 iCloud Drive 管理，请确认已登录 iCloud 并选择其内的文件夹"
            );
        }
        Ok(Some(folder.path().to_string_lossy().into()))
    }
    pub(super) async fn sync_store(&self, provider: Provider) -> Result<Store> {
        ensure_provider_supported(provider)?;
        let prefs = self.sync_settings.lock().await.preferences.clone();
        match provider {
            Provider::Webdav => {
                ensure!(!prefs.webdav_url.is_empty(), "请先保存 WebDAV 服务器地址");
                let password = self.sync_secret("webdav-password").await?;
                Ok(Store::Dav(Dav::new(&prefs, password)?))
            }
            Provider::Icloud => {
                let dir =
                    PathBuf::from(prefs.icloud_dir.context("请先选择 iCloud Drive 专用目录")?);
                ensure!(
                    dir.is_dir(),
                    "iCloud Drive 目录不可用，请登录 iCloud 或等待目录下载"
                );
                Ok(Store::Icloud(icloud_library_dir(&dir)))
            }
        }
    }
}
