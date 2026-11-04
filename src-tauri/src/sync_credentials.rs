use anyhow::{Context, Result, ensure};
use serde::Serialize;
use zeroize::Zeroizing;

pub const CLIENT_UPDATE: &str = "github-update-token";
pub const WEBDAV: &str = "webdav-password";
pub const ENCRYPTION: &str = "encryption-password";
pub type Rollback = Vec<(&'static str, Option<Zeroizing<String>>)>;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialStatus {
    pub webdav_password_saved: bool,
    pub encryption_password_saved: bool,
    pub error: Option<String>,
}

#[cfg(all(test, target_os = "windows"))]
mod windows_tests {
    use super::*;

    #[test]
    fn credentials_survive_a_new_process() {
        const ENV: &str = "VELA_TEST_CREDENTIAL_SERVICE";
        if let Ok(service) = std::env::var(ENV) {
            assert!(service.starts_with("app.vela.test.sync."));
            let store = SyncCredentials::native_fixture(service);
            assert_eq!(&*store.required(WEBDAV).unwrap(), "dav-test-密码-! ");
            assert_eq!(&*store.required(ENCRYPTION).unwrap(), "archive-test-密码-2");
            return;
        }
        let service = format!("app.vela.test.sync.{}", uuid::Uuid::new_v4());
        let store = SyncCredentials::native_fixture(service.clone());
        struct Cleanup(SyncCredentials);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                for key in [WEBDAV, ENCRYPTION] {
                    let _ = self.0.put(key, None);
                }
            }
        }
        let _cleanup = Cleanup(SyncCredentials::native_fixture(service.clone()));
        store
            .replace(vec![
                (WEBDAV, Zeroizing::new("dav-test-密码-! ".into())),
                (ENCRYPTION, Zeroizing::new("archive-test-密码-2".into())),
            ])
            .unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sync_credentials::windows_tests::credentials_survive_a_new_process",
                "--nocapture",
            ])
            .env(ENV, service)
            .status()
            .unwrap();
        assert!(child.success(), "Windows 凭据未能跨进程读取");
    }
}

pub struct SyncCredentials {
    service: String,
    #[cfg(test)]
    memory: Option<std::sync::Mutex<std::collections::BTreeMap<String, String>>>,
}

impl Default for SyncCredentials {
    fn default() -> Self {
        Self {
            service: "app.vela.client.sync".into(),
            #[cfg(test)]
            memory: Some(Default::default()),
        }
    }
}

fn label(key: &str) -> &str {
    match key {
        CLIENT_UPDATE => "GitHub 更新令牌",
        WEBDAV => "WebDAV 登录密码",
        ENCRYPTION => "配置加密密码",
        _ => "同步密码",
    }
}

impl SyncCredentials {
    fn entry(&self, key: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, key).context("系统凭据库不可用")
    }

    pub fn get(&self, key: &str) -> Result<Option<Zeroizing<String>>> {
        #[cfg(test)]
        if let Some(memory) = &self.memory {
            return Ok(memory.lock().unwrap().get(key).cloned().map(Zeroizing::new));
        }
        match self.entry(key)?.get_password() {
            Ok(value) if !value.is_empty() => Ok(Some(Zeroizing::new(value))),
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => {
                Err(error).with_context(|| format!("无法读取{}，请检查系统凭据库权限", label(key)))
            }
        }
    }

    pub fn required(&self, key: &str) -> Result<Zeroizing<String>> {
        self.get(key)?
            .with_context(|| format!("尚未保存{}，请在数据与同步中填写并保存", label(key)))
    }

    pub fn clear(&self, key: &str) -> Result<()> { self.put(key, None) }

    fn put(&self, key: &str, password: Option<&str>) -> Result<()> {
        #[cfg(test)]
        if let Some(memory) = &self.memory {
            let mut memory = memory.lock().unwrap();
            if let Some(value) = password {
                memory.insert(key.into(), value.into());
            } else {
                memory.remove(key);
            }
            return Ok(());
        }
        let entry = self.entry(key)?;
        if let Some(password) = password {
            entry
                .set_password(password)
                .with_context(|| format!("保存{}到系统凭据库失败", label(key)))?;
            // A fresh Entry must see the persisted value, including on Windows.
            ensure!(
                self.get(key)?.as_deref().map(|v| v.as_str()) == Some(password),
                "{}写入后无法重新读取，设置未保存",
                label(key)
            );
        } else {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    pub fn restore(&self, previous: &Rollback) -> Result<()> {
        let mut failures = Vec::new();
        for (key, value) in previous.iter().rev() {
            if self.put(key, value.as_ref().map(|v| v.as_str())).is_err() {
                failures.push(label(key));
            }
        }
        ensure!(
            failures.is_empty(),
            "未能恢复{}，请重新保存凭据",
            failures.join("、")
        );
        Ok(())
    }

    pub fn replace(&self, updates: Vec<(&'static str, Zeroizing<String>)>) -> Result<Rollback> {
        let previous = updates
            .iter()
            .map(|(key, _)| Ok((*key, self.get(key)?)))
            .collect::<Result<Rollback>>()?;
        for (key, value) in updates {
            if let Err(error) = self.put(key, Some(&value)) {
                return match self.restore(&previous) {
                    Ok(()) => Err(error).context("凭据保存失败，原有内容已恢复"),
                    Err(rollback) => Err(error).context(rollback.to_string()),
                };
            }
        }
        Ok(previous)
    }

    pub fn status(&self) -> CredentialStatus {
        let mut status = CredentialStatus::default();
        for key in [WEBDAV, ENCRYPTION] {
            match self.get(key) {
                Ok(value) => {
                    if key == WEBDAV {
                        status.webdav_password_saved = value.is_some();
                    } else {
                        status.encryption_password_saved = value.is_some();
                    }
                }
                Err(error) => status.error = Some(error.to_string()),
            }
        }
        status
    }

    #[cfg(test)]
    pub fn fixture() -> Self {
        Self {
            memory: Some(std::sync::Mutex::new(std::collections::BTreeMap::from([
                (WEBDAV.into(), "secret".into()),
                (ENCRYPTION.into(), "audit-password".into()),
            ]))),
            ..Default::default()
        }
    }

    #[cfg(all(test, target_os = "windows"))]
    pub fn native_fixture(service: String) -> Self {
        Self {
            service,
            memory: None,
        }
    }
}
