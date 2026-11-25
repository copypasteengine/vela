use crate::{backup, backup::RestorePreview, state::AppInner, storage};
#[allow(unused_imports)]
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, HashSet}, path::Path};
#[allow(unused_imports)]
use zeroize::Zeroizing;

mod config;
mod conflicts;
mod engine;
pub(crate) mod history;
mod keys;
mod store;
mod webdav;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
use store::{
    Dav, Store, atomic_sync, coordinated, dav_url, icloud_library_dir, read_local_index,
    same_dav_account,
};
#[allow(unused_imports)]
use webdav::IndexGuard;
#[cfg(test)]
#[allow(unused_imports)]
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Webdav,
    Icloud,
}

fn ensure_provider_supported(provider: Provider) -> Result<()> {
    ensure!(
        provider != Provider::Icloud || cfg!(any(target_os = "macos", target_os = "windows")),
        "此平台没有 iCloud Drive 客户端，请使用 WebDAV 同步"
    );
    Ok(())
}
#[derive(Debug, Clone)]
pub struct CloudRestore {
    pub provider: Provider,
    pub revision: String,
    pub restore_history: bool,
    // Resolve only branches the user actually reviewed; a later remote edit stays a conflict.
    pub parents: Vec<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    pub active: Option<Provider>,
    pub auto_sync: bool,
    pub webdav_url: String,
    pub webdav_username: String,
    pub icloud_dir: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncSettings {
    pub preferences: Preferences,
    pub bases: BTreeMap<Provider, Base>,
    pub last_success: Option<DateTime<Utc>>,
}
pub(crate) async fn pause_after_recovery(
    data_dir: &Path,
    settings: &mut SyncSettings,
) -> Result<()> {
    settings.preferences.auto_sync = false;
    storage::atomic_write(
        &data_dir.join("sync-settings.json"),
        &serde_json::to_vec_pretty(settings)?,
    )
    .await?;
    // Keep the notice on failure so a restart cannot silently re-enable uploads
    // of the empty/recovered configuration.
    let _ = tokio::fs::remove_file(data_dir.join("recovery-notice.txt")).await;
    Ok(())
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Base {
    pub revision: String,
    pub local_hash: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudVersion {
    pub id: String,
    pub parents: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub hash: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Index {
    versions: Vec<CloudVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history: Option<history::History>,
}
impl Index {
    fn add_version(&mut self, version: CloudVersion) -> Result<()> {
        if let Some(existing) = self.versions.iter().find(|item| item.id == version.id) {
            ensure!(existing == &version, "云端版本 ID 冲突，未覆盖原版本");
        } else {
            self.versions.push(version);
        }
        self.validate()
    }

    fn validate(&self) -> Result<()> {
        // Resource limits are based on encoded bytes, not the lifetime number of saves.
        ensure!(
            serde_json::to_vec(self)?.len() <= backup::MAX_ARCHIVE,
            "云端版本目录超过安全读取大小，请创建新配置库"
        );
        let mut ids = HashSet::new();
        let mut children = BTreeMap::<&str, Vec<&str>>::new();
        let mut indegree = BTreeMap::new();
        for v in &self.versions {
            ensure!(
                uuid::Uuid::parse_str(&v.id).is_ok() && ids.insert(v.id.as_str()),
                "云端版本索引损坏"
            );
            ensure!(
                v.parents.len() <= 2000,
                "同时存在的未合并版本过多，请先解决冲突"
            );
            let parents = v.parents.iter().collect::<HashSet<_>>();
            ensure!(parents.len() == v.parents.len(), "云端父版本重复");
            indegree.insert(v.id.as_str(), parents.len());
            for parent in parents {
                children.entry(parent).or_default().push(&v.id);
            }
        }
        ensure!(
            children.keys().all(|id| ids.contains(id)),
            "云端父版本尚未就绪，请等待同步完成；不会创建覆盖版本"
        );
        let mut queue = indegree
            .iter()
            .filter_map(|(id, n)| (*n == 0).then_some(*id))
            .collect::<Vec<_>>();
        let mut visited = 0;
        while let Some(id) = queue.pop() {
            visited += 1;
            for child in children.get(id).into_iter().flatten() {
                let count = indegree.get_mut(child).unwrap();
                *count -= 1;
                if *count == 0 {
                    queue.push(child);
                }
            }
        }
        ensure!(
            visited == self.versions.len(),
            "云端版本关系包含循环，已停止同步"
        );
        if let Some(history) = &self.history {
            history.validate(&ids)?;
        }
        Ok(())
    }
    fn heads(&self) -> Vec<CloudVersion> {
        let ancestors = self
            .versions
            .iter()
            .flat_map(|v| v.parents.iter())
            .collect::<HashSet<_>>();
        let mut heads = self
            .versions
            .iter()
            .filter(|v| !ancestors.contains(&v.id))
            .cloned()
            .collect::<Vec<_>>();
        heads.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        heads
    }
}
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub credentials: crate::sync_credentials::CredentialStatus,
    pub version_count: usize,
    pub history: Option<history::HistorySummary>,
    pub revision: u64,
    pub preferences: Preferences,
    pub busy: bool,
    pub state: String,
    pub message: Option<String>,
    pub error: Option<String>,
    pub last_success: Option<DateTime<Utc>>,
    pub provider: Option<Provider>,
    pub heads: Vec<CloudVersion>,
    pub pending_preview: Option<RestorePreview>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncInput {
    pub preferences: Preferences,
    pub webdav_password: Option<String>,
    pub encryption_password: Option<String>,
    #[serde(default)]
    pub generate_key: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    pub elapsed_ms: u64,
    pub message: String,
}

