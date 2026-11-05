use super::*;
use crate::sync_credentials::{ENCRYPTION, WEBDAV};

fn generated_key() -> String {
    let bytes = rand::random::<[u8; 32]>();
    use base64::Engine;
    format!(
        "vela-key-{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    )
}
impl AppInner {
    pub(super) async fn validate_new_sync_key(&self, input: &mut SyncInput) -> Result<()> {
        let credentials = self.sync_credentials.clone();
        let saved = tokio::task::spawn_blocking(move || credentials.get(ENCRYPTION)).await??;
        let supplied = input
            .encryption_password
            .as_deref()
            .filter(|v| !v.is_empty());
        let generate = input.generate_key && supplied.is_none() && saved.is_none();
        if supplied.is_none() && !generate {
            return Ok(());
        }
        if supplied.is_some() && supplied == saved.as_deref().map(|s| s.as_str()) {
            return Ok(());
        }
        let password = supplied.map(str::to_owned).unwrap_or_else(generated_key);
        ensure!(password.chars().count() >= 8, "恢复密钥或加密密码至少 8 位");
        let prefs = &input.preferences;
        let mut stores = Vec::new();
        if !prefs.webdav_url.is_empty() {
            let login = match input.webdav_password.as_ref().filter(|s| !s.is_empty()) {
                Some(s) => Zeroizing::new(s.clone()),
                None => self.sync_secret(WEBDAV).await?,
            };
            stores.push(Store::Dav(Dav::new(prefs, login)?));
        }
        if let Some(path) = prefs.icloud_dir.as_ref().filter(|s| !s.is_empty()) {
            stores.push(Store::Icloud(icloud_library_dir(Path::new(path))));
        }
        for store in stores {
            let (index, _) = store.index().await?;
            ensure!(
                !generate || index.versions.is_empty(),
                "云端已有配置，请输入另一台设备的恢复密钥或原加密密码"
            );
            for head in index.heads() {
                let bytes = store.read(&head.id).await?;
                let key = Zeroizing::new(password.clone());
                let archive = tokio::task::spawn_blocking(move || backup::decrypt(&bytes, &key)).await?
                    .context("恢复密钥无法解开云端配置，原密码未更改；如需更换密码，请使用「更换同步密钥」")?;
                ensure!(
                    archive.revision == head.id
                        && archive.content_hash == head.hash
                        && archive.parents == head.parents,
                    "云端配置校验失败，原密码未更改"
                );
            }
        }
        input.encryption_password = Some(password);
        Ok(())
    }
    pub async fn sync_recovery_key(&self) -> Result<String> {
        let _guard = self
            .sync_operation
            .try_lock()
            .context("同步进行中，请稍候")?;
        Ok(self.sync_secret(ENCRYPTION).await?.to_string())
    }
    async fn save_recovery_document(&self) -> Result<bool> {
        let key = self.sync_secret(ENCRYPTION).await?;
        let prefs = self.sync_settings.lock().await.preferences.clone();
        let Some(file) = rfd::AsyncFileDialog::new()
            .set_title("保存同步恢复资料（包含解密密钥，请妥善保管）")
            .set_file_name("Vela-sync-recovery.json")
            .save_file()
            .await
        else {
            return Ok(false);
        };
        let bytes = Zeroizing::new(serde_json::to_vec_pretty(&serde_json::json!({
            "format":"Vela sync recovery v1", "createdAt":Utc::now(), "key":&*key,
            "webdavUrl":prefs.webdav_url, "webdavUsername":prefs.webdav_username, "icloudDir":prefs.icloud_dir,
        }))?);
        storage::atomic_write(file.path(), &bytes).await?;
        Ok(true)
    }
    pub async fn export_sync_recovery(&self) -> Result<bool> {
        let _guard = self
            .sync_operation
            .try_lock()
            .context("同步进行中，请稍候")?;
        self.save_recovery_document().await
    }
    async fn commit_key_change(
        &self,
        previous: SyncSettings,
        next: SyncSettings,
        key: Zeroizing<String>,
    ) -> Result<()> {
        const ROLLBACK_KEY: &str = "encryption-rollback-key";
        let old = self.sync_secret(ENCRYPTION).await?;
        let credentials = self.sync_credentials.clone();
        tokio::task::spawn_blocking(move || credentials.replace(vec![(ROLLBACK_KEY, old)]))
            .await??;
        let journal = self.data_dir.join("sync-key-change.json");
        // No secrets in the journal. The old key is verified in the OS vault
        // before the journal permits any modification of the active key.
        storage::atomic_write(&journal, &serde_json::to_vec(&previous)?).await?;
        let result = async {
            let credentials = self.sync_credentials.clone();
            tokio::task::spawn_blocking(move || credentials.replace(vec![(ENCRYPTION, key)]))
                .await??;
            *self.sync_settings.lock().await = next;
            self.save_sync_settings().await?;
            tokio::fs::remove_file(&journal)
                .await
                .context("无法完成密钥事务")?;
            Ok::<(), anyhow::Error>(())
        }
        .await;
        if let Err(error) = result {
            self.recover_key_change()
                .await
                .context("密钥恢复未完成，已暂停同步；请重新打开同步设置重试")?;
            return Err(error.context("密钥切换失败，原目录与密钥已恢复，自动同步已暂停"));
        }
        Ok(())
    }
    pub(super) async fn recover_key_change(&self) -> Result<()> {
        let journal = self.data_dir.join("sync-key-change.json");
        if !journal.try_exists()? {
            return Ok(());
        }
        ensure!(
            std::fs::metadata(&journal)?.len() <= 1024 * 1024,
            "密钥恢复记录损坏，已暂停同步"
        );
        let mut previous: SyncSettings = serde_json::from_slice(&std::fs::read(&journal)?)
            .context("密钥恢复记录损坏，已暂停同步")?;
        previous.preferences.auto_sync = false;
        let credentials = self.sync_credentials.clone();
        tokio::task::spawn_blocking(move || {
            let old = credentials.required("encryption-rollback-key")?;
            credentials.replace(vec![(ENCRYPTION, old)])
        })
        .await??;
        *self.sync_settings.lock().await = previous;
        self.save_sync_settings().await?;
        tokio::fs::remove_file(&journal).await?;
        let mut status = self.sync_status.lock().await;
        status.heads.clear();
        status.history = None;
        status.version_count = 0;
        status.provider = None;
        status.state = "idle".into();
        status.error = None;
        status.message =
            Some("已恢复上次未完成更换前的密钥和目录，自动同步已暂停；检查后可重新开启".into());
        Ok(())
    }
    pub async fn change_sync_key(&self, password: Option<String>) -> Result<SyncStatus> {
        let _guard = self
            .sync_operation
            .try_lock()
            .context("同步进行中，请稍候")?;
        ensure!(
            self.pending_restore.lock().await.is_none(),
            "请先完成或取消待恢复的配置"
        );
        let key = Zeroizing::new(
            password
                .filter(|v| !v.is_empty())
                .unwrap_or_else(generated_key),
        );
        ensure!(key.chars().count() >= 8, "新密码至少 8 位");
        let previous = self.sync_settings.lock().await.clone();
        let mut providers = Vec::new();
        if !previous.preferences.webdav_url.is_empty() {
            providers.push(Provider::Webdav);
        }
        if previous.preferences.icloud_dir.is_some() {
            providers.push(Provider::Icloud);
        }
        ensure!(!providers.is_empty(), "请先保存同步位置");
        // Verify access with the CURRENT key first. Don't mistake an inaccessible
        // cloud library for an empty library or discard unresolved branches.
        for provider in &providers {
            let store = self.sync_store(*provider).await?;
            let (index, _) = store.index().await?;
            ensure!(
                index.heads().len() <= 1,
                "请先解决云端配置冲突，再更换同步密钥"
            );
            if let Some(head) = index.heads().first() {
                self.cloud_archive(&store, head).await?;
            }
        }
        if !self.save_recovery_document().await? {
            return Ok(self.sync_status().await);
        }
        let mut next = previous.clone();
        for provider in providers {
            let (location, version, _) = self.create_sync_library(provider, key.clone()).await?;
            match provider {
                Provider::Webdav => next.preferences.webdav_url = location,
                Provider::Icloud => next.preferences.icloud_dir = Some(location),
            }
            next.bases.insert(
                provider,
                Base {
                    revision: version.id,
                    local_hash: version.hash,
                },
            );
        }
        next.last_success = Some(Utc::now());
        self.commit_key_change(previous, next, key).await?;
        {
            let mut status = self.sync_status.lock().await;
            status.heads.clear();
            status.history = None;
            status.version_count = 0;
            status.provider = None;
            status.error = None;
            status.state = "idle".into();
        }
        self.sync_status.lock().await.message =
            Some("同步密钥已更换；旧库与恢复资料保留。请在其他设备使用新目录和新密钥".into());
        self.publish_sync().await;
        Ok(self.sync_status().await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDir;
    #[tokio::test]
    async fn generated_key_is_saved_only_locally_and_wrong_key_never_replaces_it() {
        let fixture = super::super::tests::Fixture::new(None, false);
        let dir = TestDir::new();
        let mut app = crate::test_support::app(dir.path(), Default::default());
        Arc::get_mut(&mut app).unwrap().sync_credentials = Arc::new(Default::default());
        let prefs = Preferences {
            webdav_url: fixture.url.clone(),
            webdav_username: "test".into(),
            ..Default::default()
        };
        let status = app
            .configure_sync(SyncInput {
                preferences: prefs,
                webdav_password: Some("secret".into()),
                encryption_password: None,
                generate_key: true,
            })
            .await
            .unwrap();
        let key = app.sync_secret(ENCRYPTION).await.unwrap();
        assert!(key.starts_with("vela-key-") && key.len() > 40);
        assert!(
            !serde_json::to_string(&status)
                .unwrap()
                .contains(key.as_str())
        );
        assert!(
            !std::fs::read_to_string(dir.path().join("sync-settings.json"))
                .unwrap()
                .contains(key.as_str())
        );
        app.sync_now(Provider::Webdav, None, None).await.unwrap();
        let prefs = app.sync_settings.lock().await.preferences.clone();
        assert!(
            app.configure_sync(SyncInput {
                preferences: prefs.clone(),
                webdav_password: None,
                encryption_password: Some("incorrect-password".into()),
                generate_key: false
            })
            .await
            .is_err()
        );
        assert_eq!(*app.sync_secret(ENCRYPTION).await.unwrap(), *key);
        let second_dir = TestDir::new();
        let mut second = crate::test_support::app(second_dir.path(), Default::default());
        Arc::get_mut(&mut second).unwrap().sync_credentials = Arc::new(Default::default());
        assert!(
            second
                .configure_sync(SyncInput {
                    preferences: prefs.clone(),
                    webdav_password: Some("secret".into()),
                    encryption_password: None,
                    generate_key: true
                })
                .await
                .unwrap_err()
                .to_string()
                .contains("另一台设备")
        );
        assert!(!second.sync_credentials.status().encryption_password_saved);
        second
            .configure_sync(SyncInput {
                preferences: prefs,
                webdav_password: Some("secret".into()),
                encryption_password: Some(key.to_string()),
                generate_key: false,
            })
            .await
            .unwrap();
        assert!(second.sync_now(Provider::Webdav, None, None).await.is_ok());
    }
    #[tokio::test]
    async fn key_validation_never_sends_saved_webdav_credentials_to_changed_account() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        let server = crate::test_support::HttpFixture::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            crate::test_support::http_response("404 Not Found", "", b"")
        })
        .await;
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        let prefs = Preferences {
            webdav_url: server.url(),
            webdav_username: "other".into(),
            ..Default::default()
        };
        assert!(
            app.configure_sync(SyncInput {
                preferences: prefs,
                webdav_password: None,
                encryption_password: Some("new-password".into()),
                generate_key: false
            })
            .await
            .is_err()
        );
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }
    #[tokio::test]
    async fn interrupted_key_commit_blocks_upload_then_restores_key_and_directory() {
        let fixture = super::super::tests::Fixture::new(None, false);
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        let mut previous = app.sync_settings.lock().await.clone();
        previous.preferences = Preferences {
            webdav_url: fixture.url.clone(),
            webdav_username: "test".into(),
            auto_sync: true,
            active: Some(Provider::Webdav),
            ..Default::default()
        };
        *app.sync_settings.lock().await = previous.clone();
        app.save_sync_settings().await.unwrap();
        app.sync_credentials
            .replace(vec![
                (
                    "encryption-rollback-key",
                    Zeroizing::new("audit-password".into()),
                ),
                (ENCRYPTION, Zeroizing::new("new-incomplete-key".into())),
            ])
            .unwrap();
        std::fs::write(
            dir.path().join("sync-key-change.json"),
            serde_json::to_vec(&previous).unwrap(),
        )
        .unwrap();
        assert!(app.sync_now(Provider::Webdav, None, None).await.is_err());
        assert!(
            fixture.files.lock().unwrap().is_empty(),
            "interrupted key changes must never upload into the old library"
        );
        let status = app.sync_status().await;
        assert!(status.message.unwrap().contains("已恢复"));
        assert!(!status.preferences.auto_sync);
        assert_eq!(
            *app.sync_secret(ENCRYPTION).await.unwrap(),
            "audit-password"
        );
        assert!(!dir.path().join("sync-key-change.json").exists());
        assert_eq!(
            AppInner::load_sync(dir.path()).preferences.webdav_url,
            previous.preferences.webdav_url
        );
    }
    #[tokio::test]
    async fn failed_key_commit_keeps_recovery_journal_until_settings_can_be_restored() {
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        let previous = app.sync_settings.lock().await.clone();
        let mut next = previous.clone();
        next.preferences.webdav_url = "https://example.invalid/new/".into();
        std::fs::create_dir(dir.path().join("sync-settings.json")).unwrap();
        assert!(
            app.commit_key_change(previous, next, Zeroizing::new("new-secret-password".into()))
                .await
                .is_err()
        );
        assert!(dir.path().join("sync-key-change.json").is_file());
        assert!(app.sync_secret(ENCRYPTION).await.is_err());
        std::fs::remove_dir(dir.path().join("sync-settings.json")).unwrap();
        app.sync_status().await;
        assert_eq!(
            *app.sync_secret(ENCRYPTION).await.unwrap(),
            "audit-password"
        );
        assert!(
            app.sync_settings
                .lock()
                .await
                .preferences
                .webdav_url
                .is_empty()
        );
    }
}
