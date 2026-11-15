use crate::{
    backup::{self, Archive, RestorePreview},
    state::AppInner,
    storage,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use zeroize::Zeroizing;

mod conflicts;
pub(crate) mod history;
mod keys;
mod webdav;
use webdav::IndexGuard;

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

fn dav_url(value: &str) -> Result<url::Url> {
    let mut url = url::Url::parse(value.trim()).context("WebDAV 地址无效")?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "WebDAV 需使用无内嵌凭据的 HTTP / HTTPS 目录地址"
    );
    url.set_path(&format!("{}/", url.path().trim_end_matches('/')));
    Ok(url)
}

fn same_dav_account(previous: &Preferences, next: &Preferences) -> bool {
    match (dav_url(&previous.webdav_url), dav_url(&next.webdav_url)) {
        (Ok(a), Ok(b)) => {
            a.origin() == b.origin()
                && previous.webdav_username.trim() == next.webdav_username.trim()
        }
        _ => false,
    }
}

#[cfg(target_os = "macos")]
fn coordinated<T>(
    path: &Path,
    write: bool,
    operation: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    use objc2::AnyThread;
    use objc2_foundation::{
        NSFileCoordinator, NSFileCoordinatorReadingOptions, NSFileCoordinatorWritingOptions,
        NSString, NSURL,
    };
    use std::{cell::RefCell, ptr::NonNull};
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let coordinator = NSFileCoordinator::initWithFilePresenter(NSFileCoordinator::alloc(), None);
    let operation = RefCell::new(Some(operation));
    let result = RefCell::new(None);
    let mut error = None;
    let accessor = block2::StackBlock::new(|url: NonNull<NSURL>| {
        // The URL is provided for the synchronous coordinated accessor's lifetime.
        let url = unsafe { url.as_ref() };
        let value = url.path().context("iCloud 文件路径不可用").and_then(|p| {
            operation
                .borrow_mut()
                .take()
                .context("文件协调器重复调用")?(&PathBuf::from(p.to_string()))
        });
        *result.borrow_mut() = Some(value);
    });
    if write {
        coordinator.coordinateWritingItemAtURL_options_error_byAccessor(
            &url,
            NSFileCoordinatorWritingOptions::ForMerging,
            Some(&mut error),
            &accessor,
        );
    } else {
        coordinator.coordinateReadingItemAtURL_options_error_byAccessor(
            &url,
            NSFileCoordinatorReadingOptions::empty(),
            Some(&mut error),
            &accessor,
        );
    }
    if let Some(error) = error {
        bail!("iCloud 文件协调失败：{error}");
    }
    result
        .into_inner()
        .context("iCloud 文件尚不可用，请等待系统下载后重试")?
}
#[cfg(not(target_os = "macos"))]
fn coordinated<T>(
    path: &Path,
    _write: bool,
    operation: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    operation(path)
}
fn atomic_sync(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path.parent().context("目录无效")?;
    std::fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".vela-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        storage::restrict_file(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}
struct Dav {
    client: reqwest::Client,
    base: url::Url,
    username: String,
    password: Zeroizing<String>,
}

fn read_local_index(dir: &Path) -> Result<Index> {
    let v2 = history::is_v2_dir(dir);
    let mut index = Index {
        history: v2.then(history::History::default),
        ..Default::default()
    };
    let mut total_bytes = 0u64;
    let mut events = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".icloud") && !(v2 && name.ends_with(".velabackup.icloud")) {
            bail!("iCloud 版本仍在等待下载，请待系统同步完成后重试");
        }
        if name.ends_with(".json") {
            total_bytes += entry.metadata()?.len();
            ensure!(
                total_bytes <= backup::MAX_ARCHIVE as u64,
                "云端版本目录超过安全读取大小，请创建新配置库"
            );
        }
        if v2 && name.starts_with("history-") && name.ends_with(".json") {
            ensure!(entry.metadata()?.len() <= 1024 * 1024, "历史记录过大");
            events.push(serde_json::from_slice::<history::Event>(&std::fs::read(
                entry.path(),
            )?)?);
            continue;
        }
        if !name.starts_with(if v2 { "entry-" } else { "revision-" }) || !name.ends_with(".json") {
            continue;
        }

        ensure!(entry.metadata()?.len() < 1024 * 1024, "iCloud 版本清单过大");
        index.versions.push(
            serde_json::from_slice(&std::fs::read(entry.path())?)
                .context("iCloud 版本清单损坏或尚未下载完成")?,
        );
    }
    if let Some(history) = &mut index.history {
        for event in events {
            history.apply(event)?;
        }
    }
    index.validate()?;
    Ok(index)
}

impl Dav {
    fn index_name(&self) -> &'static str {
        if history::is_v2_name(
            self.base
                .path()
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(""),
        ) {
            "index-v2.json"
        } else {
            "index.json"
        }
    }
    fn empty_index(&self) -> Index {
        Index {
            history: (self.index_name() != "index.json").then(history::History::default),
            ..Default::default()
        }
    }
    fn new(preferences: &Preferences, password: Zeroizing<String>) -> Result<Self> {
        ensure!(
            !preferences.webdav_username.trim().is_empty(),
            "请填写 WebDAV 用户名"
        );
        Ok(Self {
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(60))
                .build()?,
            base: dav_url(&preferences.webdav_url)?,
            username: preferences.webdav_username.trim().into(),
            password,
        })
    }

    async fn test_connection(&self) -> Result<ConnectionTest> {
        let start = std::time::Instant::now();
        let response = self
            .request(reqwest::Method::from_bytes(b"MKCOL")?, "")?
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("无法连接 WebDAV，请检查地址、网络与证书"))?;
        ensure!(
            response.status().is_success() || response.status() == 405,
            "WebDAV 目录不可用：HTTP {}，请检查登录密码及目录权限",
            response.status()
        );
        let name = format!(".vela-test-{}.txt", uuid::Uuid::new_v4());
        let content = format!("Vela connection test {}", uuid::Uuid::new_v4());
        let response = self
            .request(reqwest::Method::PUT, &name)?
            .header("If-None-Match", "*")
            .body(content.clone())
            .send()
            .await;
        // A timed-out PUT may have succeeded remotely; attempt cleanup in that case too.
        if let Ok(response) = &response {
            ensure!(
                response.status().is_success(),
                "WebDAV 写入测试失败：HTTP {}",
                response.status()
            );
        }
        let result = async {
            response.map_err(|_| anyhow::anyhow!("WebDAV 写入测试超时或连接中断"))?;
            self.test_write_conditions(&name, &content).await
        }
        .await;
        let cleanup = self.request(reqwest::Method::DELETE, &name)?.send().await;
        ensure!(
            cleanup.is_ok_and(|r| r.status().is_success() || r.status() == 404),
            "测试文件清理失败，请检查删除权限并删除目录中的 {name}"
        );
        result?;
        Ok(ConnectionTest {
            elapsed_ms: start.elapsed().as_millis() as u64,
            message: "WebDAV 登录、读写、删除和防覆盖测试通过，临时文件已清理".into(),
        })
    }
    fn request(&self, method: reqwest::Method, relative: &str) -> Result<reqwest::RequestBuilder> {
        Ok(self
            .client
            .request(method, self.base.join(relative)?)
            // Some reverse proxies weaken/remove validators when compressing
            // responses. Use the stored representation for conditional writes.
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .basic_auth(&self.username, Some(&*self.password)))
    }
    async fn body(response: reqwest::Response) -> Result<Vec<u8>> {
        let mut response = response;
        ensure!(
            response
                .content_length()
                .is_none_or(|n| n <= backup::MAX_ARCHIVE as u64),
            "云端文件超过限制"
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.context("读取云端内容中断")? {
            ensure!(
                bytes.len() + chunk.len() <= backup::MAX_ARCHIVE,
                "云端文件超过限制"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
    async fn prepare(&self) -> Result<()> {
        for relative in ["", "versions/"] {
            let response = self
                .request(reqwest::Method::from_bytes(b"MKCOL")?, relative)?
                .send()
                .await
                .context("无法连接 WebDAV")?;
            ensure!(
                response.status().is_success()
                    || response.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED,
                "无法创建 WebDAV 专用目录：HTTP {}",
                response.status()
            );
        }
        Ok(())
    }
}
enum Store {
    Dav(Dav),
    Icloud(PathBuf),
}

// A user may select an existing library itself, including one created by an
// earlier version. New libraries always use the Vela directory name.
fn icloud_library_dir(selected: &Path) -> PathBuf {
    let is_library = selected
        .file_name()
        .is_some_and(|name| name == "Vela-configuration")
        || std::fs::read_dir(selected).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let name = name
                    .strip_suffix(".icloud")
                    .unwrap_or(&name)
                    .trim_start_matches('.');
                name.starts_with("revision-") && name.ends_with(".json")
            })
        });
    if is_library {
        selected.to_owned()
    } else {
        selected.join("Vela-configuration")
    }
}

impl Store {
    async fn index(&self) -> Result<(Index, IndexGuard)> {
        match self {
            Self::Dav(dav) => dav.read_index().await,
            Self::Icloud(dir) => {
                let dir = dir.clone();
                if !dir.exists() {
                    return Ok((Index::default(), IndexGuard::Unavailable));
                }
                tokio::task::spawn_blocking(move || {
                    coordinated(&dir, false, |dir| {
                        if !dir.exists() {
                            return Ok((Index::default(), IndexGuard::Unavailable));
                        }
                        Ok((read_local_index(dir)?, IndexGuard::Unavailable))
                    })
                })
                .await?
            }
        }
    }
    async fn read(&self, id: &str) -> Result<Vec<u8>> {
        ensure!(uuid::Uuid::parse_str(id).is_ok(), "云端版本 ID 无效");
        match self {
            Self::Dav(dav) => {
                for extension in [backup::EXTENSION, backup::LEGACY_EXTENSION] {
                    let response = dav
                        .request(reqwest::Method::GET, &format!("versions/{id}.{extension}"))?
                        .send()
                        .await
                        .context("无法下载云端配置")?;
                    if response.status() == reqwest::StatusCode::NOT_FOUND {
                        continue;
                    }
                    ensure!(
                        response.status().is_success(),
                        "下载云端配置返回 HTTP {}",
                        response.status()
                    );
                    return Dav::body(response).await;
                }
                bail!("云端配置文件不存在，请等待同步完成后重试")
            }
            Self::Icloud(dir) => {
                let directory = dir.clone();
                let id = id.to_owned();
                tokio::task::spawn_blocking(move || {
                    for extension in [backup::EXTENSION, backup::LEGACY_EXTENSION] {
                        let path = directory.join(format!("{id}.{extension}"));
                        match std::fs::metadata(&path) {
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                // An evicted iCloud file may only have a placeholder.
                                // Still coordinate its logical path so macOS can download it.
                                if !directory
                                    .join(format!(".{id}.{extension}.icloud"))
                                    .try_exists()?
                                {
                                    continue;
                                }
                            }
                            Err(error) => return Err(error.into()),
                            Ok(_) => {}
                        }
                        return coordinated(&path, false, |path| {
                            ensure!(
                                std::fs::metadata(path)?.len() <= backup::MAX_ARCHIVE as u64,
                                "配置包过大"
                            );
                            Ok(std::fs::read(path)?)
                        });
                    }
                    bail!("云端版本正在等待 iCloud 下载，请稍后重试")
                })
                .await?
            }
        }
    }
    async fn commit(&self, version: CloudVersion, bytes: Vec<u8>) -> Result<Index> {
        match self {
            Self::Dav(dav) => {
                dav.prepare().await?;
                // Reject exhausted or invalid graphs before uploading. A later
                // concurrent edit is revalidated before each conditional PUT.
                dav.writable_index().await?.0.add_version(version.clone())?;
                let response = dav
                    .request(
                        reqwest::Method::PUT,
                        &format!("versions/{}.velabackup", version.id),
                    )?
                    .header(reqwest::header::IF_NONE_MATCH, "*")
                    .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                    .body(bytes)
                    .send()
                    .await
                    .context("上传配置版本失败")?;
                ensure!(
                    response.status().is_success(),
                    "上传配置版本返回 HTTP {}",
                    response.status()
                );
                for _ in 0..4 {
                    let (mut index, guard) = dav.writable_index().await?;
                    index.add_version(version.clone())?;
                    let request = dav
                        .request(reqwest::Method::PUT, dav.index_name())?
                        .header(reqwest::header::CONTENT_TYPE, "application/json");
                    let response = guard
                        .apply(request)?
                        .body(serde_json::to_vec(&index)?)
                        .send()
                        .await
                        .context("更新 WebDAV 索引失败")?;
                    if response.status() == reqwest::StatusCode::PRECONDITION_FAILED {
                        continue;
                    }
                    ensure!(
                        response.status().is_success(),
                        "更新索引返回 HTTP {}，加密版本已保留",
                        response.status()
                    );
                    return Ok(index);
                }
                bail!("云端持续发生并发修改，加密版本已保留，请稍后重新同步")
            }
            Self::Icloud(dir) => {
                let dir = dir.clone();
                tokio::task::spawn_blocking(move || {
                    std::fs::create_dir_all(&dir).context("iCloud 目录不可写")?;
                    coordinated(&dir, true, |dir| {
                        read_local_index(dir)?.add_version(version.clone())?;
                        ensure!(
                            !dir.join(format!("{}.velabackup", version.id)).exists()
                                && !dir
                                    .join(format!("{}.{}", version.id, backup::LEGACY_EXTENSION))
                                    .exists()
                                && !dir
                                    .join(format!(
                                        "{}{}.json",
                                        if history::is_v2_dir(dir) {
                                            "entry-"
                                        } else {
                                            "revision-"
                                        },
                                        version.id
                                    ))
                                    .exists(),
                            "此配置版本已存在，未覆盖原文件"
                        );
                        atomic_sync(&dir.join(format!("{}.velabackup", version.id)), &bytes)?;
                        // Immutable manifests preserve branches across devices; local coordination is not a cloud lock.
                        atomic_sync(
                            &dir.join(format!(
                                "{}{}.json",
                                if history::is_v2_dir(dir) {
                                    "entry-"
                                } else {
                                    "revision-"
                                },
                                version.id
                            )),
                            &serde_json::to_vec(&version)?,
                        )
                    })
                })
                .await??;
                Ok(self.index().await?.0)
            }
        }
    }
}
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

    async fn create_sync_library(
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
    async fn rotate_sync_library_inner(&self, provider: Provider) -> Result<()> {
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
    async fn save_sync_settings(&self) -> Result<()> {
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
    async fn publish_sync(&self) {
        self.emit("vela://sync", self.sync_status().await);
    }

    async fn sync_secret(&self, key: &'static str) -> Result<Zeroizing<String>> {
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
    async fn sync_store(&self, provider: Provider) -> Result<Store> {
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
    async fn cloud_archive(&self, store: &Store, version: &CloudVersion) -> Result<Archive> {
        self.cloud_archive_with_key(
            store,
            version,
            self.sync_secret(crate::sync_credentials::ENCRYPTION)
                .await?,
        )
        .await
    }
    async fn cloud_archive_with_key(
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
    async fn upload_revision(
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
    async fn upload_revision_with_key(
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

    async fn auto_sync_if_current(&self, expected: &Preferences) -> Result<Option<String>> {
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

    async fn sync_now_locked(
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
    async fn sync_inner(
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

    async fn preserve_sync_conflict(&self) -> Result<()> {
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
    async fn stage_cloud(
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
    async fn stage_cloud_archive(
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
    async fn record_base(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDir;
    use std::{
        collections::HashMap,
        io::{Read, Write},
        net::TcpListener,
        sync::{
            Mutex,
            atomic::{AtomicBool, Ordering},
        },
    };

    fn version(parents: Vec<String>) -> CloudVersion {
        CloudVersion {
            id: uuid::Uuid::new_v4().to_string(),
            parents,
            created_at: Utc::now(),
            hash: "a".repeat(64),
        }
    }

    #[tokio::test]
    async fn delayed_auto_sync_respects_saved_preferences_and_restore_previews() {
        let fixture = Fixture::new(None, false);
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        let expected = Preferences {
            active: Some(Provider::Webdav),
            auto_sync: true,
            webdav_url: fixture.url.clone(),
            webdav_username: "test".into(),
            ..Default::default()
        };
        app.sync_settings.lock().await.preferences = expected.clone();
        let mut disabled = expected.clone();
        disabled.auto_sync = false;
        app.configure_sync(SyncInput {
            preferences: disabled,
            webdav_password: None,
            encryption_password: None,
            generate_key: false,
        })
        .await
        .unwrap();
        // This is the task waking after its debounce with the old preferences.
        assert!(app.auto_sync_if_current(&expected).await.unwrap().is_none());
        let mut changed = expected.clone();
        changed.active = Some(Provider::Icloud);
        app.sync_settings.lock().await.preferences = changed;
        assert!(app.auto_sync_if_current(&expected).await.unwrap().is_none());
        let mut changed = expected.clone();
        changed.webdav_url.push_str("other-library/");
        app.sync_settings.lock().await.preferences = changed;
        assert!(app.auto_sync_if_current(&expected).await.unwrap().is_none());

        app.sync_settings.lock().await.preferences = expected.clone();
        let archive = backup::archive(
            &*app.data.read().await,
            false,
            true,
            vec![],
            &app.runtime_dir,
        )
        .unwrap();
        app.stage_restore(archive, "fixture".into()).await.unwrap();
        assert!(app.auto_sync_if_current(&expected).await.unwrap().is_none());
        assert!(
            fixture.files.lock().unwrap().is_empty(),
            "obsolete automatic jobs must not upload"
        );
        assert!(!app.sync_status.lock().await.busy);
        *app.pending_restore.lock().await = None;

        assert!(app.auto_sync_if_current(&expected).await.unwrap().is_some());
        assert!(
            !fixture.files.lock().unwrap().is_empty(),
            "current automatic jobs still upload"
        );
        app.sync_settings.lock().await.preferences.auto_sync = false;
        assert!(
            app.sync_now(Provider::Webdav, None, None).await.is_ok(),
            "manual sync remains available"
        );
    }

    #[tokio::test]
    async fn cloud_libraries_read_legacy_backups_and_write_only_vela_versions() {
        let bytes = include_bytes!("../test-data/legacy-pinroute.prbackup").to_vec();
        let archived = backup::decrypt(&bytes, "legacy-fixture-password").unwrap();
        let old = CloudVersion {
            id: archived.revision.clone(),
            parents: vec![],
            created_at: archived.created_at,
            hash: archived.content_hash.clone(),
        };
        let index = Index {
            versions: vec![old.clone()],
            ..Default::default()
        };
        let fixture = Fixture::new(None, false);
        {
            let mut files = fixture.files.lock().unwrap();
            files.insert(
                "/library/index.json".into(),
                serde_json::to_vec(&index).unwrap(),
            );
            files.insert(
                format!("/library/versions/{}.prbackup", old.id),
                bytes.clone(),
            );
        }
        let dir = TestDir::new();
        let library = dir.path().join("old-library");
        std::fs::create_dir(&library).unwrap();
        std::fs::write(library.join(format!("{}.prbackup", old.id)), &bytes).unwrap();
        std::fs::write(
            library.join(format!("revision-{}.json", old.id)),
            serde_json::to_vec(&old).unwrap(),
        )
        .unwrap();
        assert_eq!(icloud_library_dir(&library), library);
        assert_eq!(
            icloud_library_dir(dir.path()),
            dir.path().join("Vela-configuration")
        );
        let pending_library = dir.path().join("pending-library");
        std::fs::create_dir(&pending_library).unwrap();
        std::fs::write(
            pending_library.join(format!(".revision-{}.json.icloud", old.id)),
            b"placeholder",
        )
        .unwrap();
        assert_eq!(icloud_library_dir(&pending_library), pending_library);
        for store in [fixture.store(), Store::Icloud(library.clone())] {
            let decoded = backup::decrypt(
                &store.read(&old.id).await.unwrap(),
                "legacy-fixture-password",
            )
            .unwrap();
            assert_eq!(backup::config_hash(&decoded.config, dir.path()), old.hash);
            let next = version(vec![old.id.clone()]);
            let updated = store
                .commit(next.clone(), b"new-version".to_vec())
                .await
                .unwrap();
            assert_eq!(updated.versions.len(), 2);
            assert_eq!(store.read(&next.id).await.unwrap(), b"new-version");
            assert_eq!(store.read(&old.id).await.unwrap(), bytes);
            match &store {
                Store::Dav(_) => {
                    let mut files = fixture.files.lock().unwrap();
                    assert!(
                        files.contains_key(&format!("/library/versions/{}.velabackup", next.id))
                    );
                    assert!(
                        !files.contains_key(&format!("/library/versions/{}.prbackup", next.id))
                    );
                    files.insert(
                        format!("/library/versions/{}.velabackup", old.id),
                        b"damaged".to_vec(),
                    );
                }
                Store::Icloud(path) => {
                    assert!(path.join(format!("{}.velabackup", next.id)).is_file());
                    assert!(!path.join(format!("{}.prbackup", next.id)).exists());
                    std::fs::write(path.join(format!("{}.velabackup", old.id)), b"damaged")
                        .unwrap();
                }
            }
            // Only absence allows the legacy suffix fallback; a damaged new file
            // must surface an error rather than silently restore another file.
            assert!(
                backup::decrypt(
                    &store.read(&old.id).await.unwrap(),
                    "legacy-fixture-password"
                )
                .is_err()
            );
        }
    }

    #[test]
    fn version_graph_preserves_branches_and_rejects_cycles_or_incomplete_history() {
        let root = version(vec![]);
        let left = version(vec![root.id.clone()]);
        let right = version(vec![root.id.clone()]);
        let mut index = Index {
            versions: vec![root.clone(), left.clone(), right.clone()],
            ..Default::default()
        };
        index.validate().unwrap();
        assert_eq!(index.heads().len(), 2);
        index
            .versions
            .push(version(vec![left.id.clone(), right.id.clone()]));
        index.validate().unwrap();
        assert_eq!(index.heads().len(), 1);
        let mut cycle = Index {
            versions: vec![left.clone(), right.clone()],
            ..Default::default()
        };
        cycle.versions[0].parents = vec![right.id];
        cycle.versions[1].parents = vec![left.id];
        assert!(cycle.validate().is_err());
        assert!(
            Index {
                versions: vec![version(vec![uuid::Uuid::new_v4().to_string()])],
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }

    #[tokio::test]
    async fn recovery_sync_pause_survives_restart_and_retains_notice_on_write_failure() {
        let dir = TestDir::new();
        let mut settings = SyncSettings::default();
        settings.preferences.auto_sync = true;
        settings.preferences.active = Some(Provider::Webdav);
        std::fs::write(dir.path().join("recovery-notice.txt"), "recovered").unwrap();
        pause_after_recovery(dir.path(), &mut settings)
            .await
            .unwrap();
        assert!(!AppInner::load_sync(dir.path()).preferences.auto_sync);
        assert!(!dir.path().join("recovery-notice.txt").exists());

        let failing = TestDir::new();
        settings.preferences.auto_sync = true;
        std::fs::write(failing.path().join("recovery-notice.txt"), "recovered").unwrap();
        std::fs::create_dir(failing.path().join("sync-settings.json")).unwrap();
        assert!(
            pause_after_recovery(failing.path(), &mut settings)
                .await
                .is_err()
        );
        assert!(!settings.preferences.auto_sync);
        assert!(failing.path().join("recovery-notice.txt").exists());
    }

    #[tokio::test]
    async fn coordinated_local_files_preserve_concurrent_branches_and_encrypted_versions() {
        // This exercises NSFileCoordinator and immutable manifests locally. It
        // deliberately makes no claim about another device's iCloud service.
        let dir = TestDir::new();
        let store = Store::Icloud(dir.path().join("library"));
        let root = version(vec![]);
        store
            .commit(root.clone(), b"encrypted-root".to_vec())
            .await
            .unwrap();
        let left = version(vec![root.id.clone()]);
        let right = version(vec![root.id.clone()]);
        store
            .commit(left.clone(), b"encrypted-left".to_vec())
            .await
            .unwrap();
        let branches = store
            .commit(right.clone(), b"encrypted-right".to_vec())
            .await
            .unwrap();
        assert_eq!(branches.heads().len(), 2);
        assert_eq!(store.read(&left.id).await.unwrap(), b"encrypted-left");
        let merged = store
            .commit(
                version(vec![left.id, right.id.clone()]),
                b"resolved".to_vec(),
            )
            .await
            .unwrap();
        assert_eq!(merged.heads().len(), 1);
        // A device can publish after the reviewed branches were chosen. The
        // resolution must not silently absorb that unreviewed configuration.
        let late = version(vec![right.id]);
        let after_late = store
            .commit(late.clone(), b"unreviewed".to_vec())
            .await
            .unwrap();
        assert_eq!(after_late.heads().len(), 2);
        assert!(after_late.heads().iter().any(|head| head.id == late.id));
        assert_eq!(store.read(&root.id).await.unwrap(), b"encrypted-root");
        assert!(store.read("../../private").await.is_err());
    }

    #[derive(Clone, Copy)]
    enum Etags {
        Strong,
        Weak,
        Missing,
        HeadOnly,
        PropfindOnly,
        IdentityOnly,
    }

    pub(super) struct Fixture {
        pub(super) url: String,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
        pub(super) files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
        conditions: Arc<Mutex<Vec<String>>>,
        paused_read: Arc<
            Mutex<
                Option<(
                    tokio::sync::oneshot::Sender<()>,
                    std::sync::mpsc::Receiver<()>,
                )>,
            >,
        >,
    }
    impl Fixture {
        pub(super) fn new(conflict: Option<CloudVersion>, weak: bool) -> Self {
            Self::with_etags(conflict, if weak { Etags::Weak } else { Etags::Strong })
        }

        fn with_etags(conflict: Option<CloudVersion>, etags: Etags) -> Self {
            Self::with_options(conflict, etags, None)
        }

        fn with_options(
            conflict: Option<CloudVersion>,
            etags: Etags,
            fault: Option<&'static str>,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let url = format!("http://{}/library/", listener.local_addr().unwrap());
            let stop = Arc::new(AtomicBool::new(false));
            let files = Arc::new(Mutex::new(HashMap::<String, Vec<u8>>::new()));
            let conditions = Arc::new(Mutex::new(Vec::new()));
            let paused_read = Arc::new(Mutex::new(
                None::<(
                    tokio::sync::oneshot::Sender<()>,
                    std::sync::mpsc::Receiver<()>,
                )>,
            ));
            let pause = paused_read.clone();
            let (s, f, c) = (stop.clone(), files.clone(), conditions.clone());
            let thread = std::thread::spawn(move || {
                let mut conflict = conflict;
                let mut revision = 0u64;
                'serve: while !s.load(Ordering::SeqCst) {
                    let (mut stream, _) = match listener.accept() {
                        Ok(v) => v,
                        Err(_) => {
                            std::thread::sleep(Duration::from_millis(5));
                            continue;
                        }
                    };
                    // macOS can inherit the listener's nonblocking flag. Wait
                    // for the full request instead of closing on WouldBlock.
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut request = Vec::new();
                    let mut buf = [0u8; 4096];
                    let end = loop {
                        let count = match stream.read(&mut buf) {
                            Ok(0) | Err(_) => continue 'serve,
                            Ok(count) => count,
                        };
                        request.extend_from_slice(&buf[..count]);
                        if let Some(p) = request.windows(4).position(|v| v == b"\r\n\r\n") {
                            break p + 4;
                        }
                        assert!(request.len() < 32768);
                    };
                    let header = String::from_utf8_lossy(&request[..end]).to_string();
                    let lower = header.to_ascii_lowercase();
                    assert!(
                        lower.contains(
                            "authorization: basic dGVzdDpzZWNyZXQ="
                                .to_ascii_lowercase()
                                .as_str()
                        )
                    );
                    let content_len = lower
                        .lines()
                        .find_map(|l| {
                            l.strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    while request.len() < end + content_len {
                        let n = match stream.read(&mut buf) {
                            Ok(0) | Err(_) => continue 'serve,
                            Ok(count) => count,
                        };
                        request.extend_from_slice(&buf[..n]);
                    }
                    let mut parts = header.lines().next().unwrap().split_whitespace();
                    let method = parts.next().unwrap();
                    let path = parts.next().unwrap();
                    let mut files = f.lock().unwrap();
                    let mut status = 200;
                    let mut body = Vec::new();
                    match method {
                        "MKCOL" => status = 201,
                        "DELETE" => {
                            files.remove(path);
                            status = 204;
                        }
                        "GET" | "HEAD" => {
                            let condition = lower
                                .lines()
                                .find_map(|line| line.strip_prefix("if-match:").map(str::trim));
                            if let Some(value) = files.get(path) {
                                if condition.is_some_and(|etag| etag != format!("\"{revision}\"")) {
                                    status = 412;
                                } else if method == "GET" {
                                    body = value.clone();
                                }
                            } else {
                                status = 404;
                            }
                        }
                        "PROPFIND" if matches!(etags, Etags::PropfindOnly) => {
                            assert!(lower.contains("depth: 0"));
                            if files.contains_key(path) {
                                status = 207;
                                body = format!("<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{path}</d:href><d:propstat><d:prop><d:getetag>&quot;{revision}&quot;</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>").into_bytes();
                            } else {
                                status = 404;
                            }
                        }
                        "PUT" => {
                            let supplied = lower
                                .lines()
                                .find(|l| {
                                    l.starts_with("if-match:") || l.starts_with("if-none-match:")
                                })
                                .unwrap_or("")
                                .to_string();
                            c.lock().unwrap().push(supplied.clone());
                            if fault.is_some_and(|name| supplied.starts_with(name)) {
                                files.insert(path.into(), request[end..end + content_len].to_vec());
                                status = 201;
                            } else if path.ends_with("index.json")
                                || path.ends_with("index-v2.json")
                            {
                                if let Some(remote) = conflict.take() {
                                    let index = Index {
                                        versions: vec![remote],
                                        ..Default::default()
                                    };
                                    files.insert(path.into(), serde_json::to_vec(&index).unwrap());
                                    revision += 1;
                                    status = 412;
                                } else if (files.contains_key(path)
                                    && supplied != format!("if-match: \"{revision}\""))
                                    || (!files.contains_key(path) && supplied != "if-none-match: *")
                                {
                                    status = 412;
                                } else {
                                    files.insert(
                                        path.into(),
                                        request[end..end + content_len].to_vec(),
                                    );
                                    revision += 1;
                                    status = 201;
                                }
                            } else if fault == Some("reject-updates")
                                && supplied.starts_with("if-match:")
                            {
                                status = 412;
                            } else if matches!(fault, Some("accept-stale" | "write-on-412"))
                                && revision > 1
                                && supplied == "if-match: \"1\""
                            {
                                files.insert(path.into(), request[end..end + content_len].to_vec());
                                status = if fault == Some("write-on-412") {
                                    412
                                } else {
                                    201
                                };
                            } else if (files.contains_key(path)
                                && supplied != format!("if-match: \"{revision}\""))
                                || (!files.contains_key(path) && supplied != "if-none-match: *")
                            {
                                status = 412;
                            } else {
                                files.insert(path.into(), request[end..end + content_len].to_vec());
                                revision += 1;
                                status = 201;
                            }
                        }
                        _ => status = 405,
                    }
                    let revision = if fault == Some("fixed-etag") {
                        1
                    } else {
                        revision
                    };
                    let etag = match etags {
                        Etags::Strong => format!("ETag: \"{revision}\"\r\n"),
                        Etags::Weak => format!("ETag: W/\"{revision}\"\r\n"),
                        Etags::HeadOnly if method == "HEAD" => format!("ETag: \"{revision}\"\r\n"),
                        Etags::IdentityOnly
                            if lower
                                .lines()
                                .any(|line| line == "accept-encoding: identity") =>
                        {
                            format!("ETag: \"{revision}\"\r\n")
                        }
                        _ => String::new(),
                    };
                    let response = format!(
                        "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\n{etag}Connection: close\r\n\r\n",
                        body.len()
                    );
                    if method == "GET" && path.ends_with(".velabackup") {
                        if let Some((started, resume)) = pause.lock().unwrap().take() {
                            let _ = started.send(());
                            resume.recv_timeout(Duration::from_secs(15)).unwrap();
                        }
                    }
                    let _ = stream
                        .write_all(response.as_bytes())
                        .and_then(|_| stream.write_all(&body));
                }
            });
            Self {
                url,
                stop,
                thread: Some(thread),
                files,
                conditions,
                paused_read,
            }
        }
        fn pause_next_archive_read(
            &self,
        ) -> (
            tokio::sync::oneshot::Receiver<()>,
            std::sync::mpsc::Sender<()>,
        ) {
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (resume_tx, resume_rx) = std::sync::mpsc::channel();
            *self.paused_read.lock().unwrap() = Some((started_tx, resume_rx));
            (started_rx, resume_tx)
        }
        pub(super) fn store(&self) -> Store {
            Store::Dav(Dav {
                client: reqwest::Client::builder()
                    .no_proxy()
                    .timeout(Duration::from_secs(5))
                    .build()
                    .unwrap(),
                base: url::Url::parse(&self.url).unwrap(),
                username: "test".into(),
                password: Zeroizing::new("secret".into()),
            })
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            self.thread.take().unwrap().join().unwrap();
        }
    }

    #[tokio::test]
    async fn connection_test_reports_auth_and_cleans_up_after_read_failure() {
        use crate::test_support::{HttpFixture, http_response};
        for delete_status in ["204 No Content", "403 Forbidden"] {
            let requests = Arc::new(Mutex::new(Vec::new()));
            let recorded = requests.clone();
            let fixture = HttpFixture::new(move |request| {
                let method = request.split_whitespace().next().unwrap();
                recorded.lock().unwrap().push(method.to_owned());
                let status = match method {
                    "MKCOL" | "PUT" => "201 Created",
                    "DELETE" => delete_status,
                    _ => "401 Unauthorized",
                };
                http_response(status, "", b"")
            })
            .await;
            let preferences = Preferences {
                webdav_url: fixture.url(),
                webdav_username: "test".into(),
                ..Default::default()
            };
            let error = Dav::new(&preferences, Zeroizing::new("not-a-real-password".into()))
                .unwrap()
                .test_connection()
                .await
                .unwrap_err();
            if delete_status.starts_with("204") {
                assert!(
                    error.to_string().contains("读取测试失败：HTTP 401"),
                    "{error:#}"
                );
            } else {
                assert!(
                    error.to_string().contains("清理失败")
                        && error.to_string().contains(".vela-test-"),
                    "{error:#}"
                );
            }
            assert_eq!(*requests.lock().unwrap(), ["MKCOL", "PUT", "GET", "DELETE"]);
        }
        let fixture = HttpFixture::new(|_| http_response("401 Unauthorized", "", b"")).await;
        let preferences = Preferences {
            webdav_url: fixture.url(),
            webdav_username: "test".into(),
            ..Default::default()
        };
        assert!(
            Dav::new(&preferences, Zeroizing::new("wrong-password".into()))
                .unwrap()
                .test_connection()
                .await
                .unwrap_err()
                .to_string()
                .contains("登录密码")
        );
    }

    #[tokio::test]
    async fn webdav_second_sync_without_etag_is_read_only_and_keeps_the_remote_version() {
        for etags in [
            Etags::Missing,
            Etags::Weak,
            Etags::HeadOnly,
            Etags::PropfindOnly,
        ] {
            let fixture = Fixture::with_etags(None, etags);
            let dir = TestDir::new();
            let app = crate::test_support::app(dir.path(), Default::default());
            {
                let mut settings = app.sync_settings.lock().await;
                settings.preferences.webdav_url = fixture.url.clone();
                settings.preferences.webdav_username = "test".into();
            }
            let first = app.sync_now(Provider::Webdav, None, None).await.unwrap();
            assert_eq!(first.state, "idle");
            assert_eq!(first.version_count, 1);
            let files = fixture.files.lock().unwrap().clone();
            let writes = fixture.conditions.lock().unwrap().len();
            app.check_sync(Provider::Webdav).await.unwrap();
            for _ in 0..2 {
                let next = app.sync_now(Provider::Webdav, None, None).await.unwrap();
                assert_eq!(next.state, "idle");
                assert_eq!(next.message.as_deref(), Some("配置已同步"));
                assert_eq!(next.version_count, 1);
                assert!(next.error.is_none());
            }
            assert_eq!(*fixture.files.lock().unwrap(), files);
            assert_eq!(fixture.conditions.lock().unwrap().len(), writes);
        }
    }

    #[tokio::test]
    async fn connection_test_rejects_ignored_preconditions_and_cleans_up() {
        for ignored in ["if-none-match:", "if-match:"] {
            let fixture = Fixture::with_options(None, Etags::Strong, Some(ignored));
            let Store::Dav(dav) = fixture.store() else {
                unreachable!()
            };
            let error = dav.test_connection().await.unwrap_err();
            assert!(
                error.to_string().contains("未正确执行条件写入"),
                "{error:#}"
            );
            assert!(fixture.files.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn connection_test_rejects_missing_write_validators_and_cleans_up() {
        for etags in [Etags::Missing, Etags::Weak] {
            let fixture = Fixture::with_etags(None, etags);
            let Store::Dav(dav) = fixture.store() else {
                unreachable!()
            };
            let error = dav.test_connection().await.unwrap_err();
            assert!(error.to_string().contains("版本标记"), "{error:#}");
            assert!(fixture.files.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn connection_test_verifies_updates_with_get_head_and_propfind_validators() {
        for etags in [
            Etags::Strong,
            Etags::HeadOnly,
            Etags::PropfindOnly,
            Etags::IdentityOnly,
        ] {
            let fixture = Fixture::with_etags(None, etags);
            let Store::Dav(dav) = fixture.store() else {
                unreachable!()
            };
            dav.test_connection().await.unwrap();
            assert!(fixture.files.lock().unwrap().is_empty());
            let conditions = fixture.conditions.lock().unwrap();
            assert_eq!(conditions.len(), 5);
            assert_eq!(conditions[3], "if-match: \"1\"");
            assert_eq!(
                conditions[4], conditions[3],
                "retrying the old validator must be rejected"
            );
        }
    }

    #[tokio::test]
    async fn webdav_requests_original_representation_when_proxy_encoding_hides_etags() {
        let fixture = Fixture::with_etags(None, Etags::IdentityOnly);
        let store = fixture.store();
        let root = version(vec![]);
        store
            .commit(root.clone(), b"encrypted-root".to_vec())
            .await
            .unwrap();
        let next = version(vec![root.id.clone()]);
        let index = store
            .commit(next.clone(), b"encrypted-next".to_vec())
            .await
            .unwrap();
        assert_eq!(index.versions.len(), 2);
        assert_eq!(index.heads()[0], next);
        assert_eq!(store.read(&root.id).await.unwrap(), b"encrypted-root");
        assert_eq!(store.read(&next.id).await.unwrap(), b"encrypted-next");
    }

    #[tokio::test]
    async fn connection_test_rejects_broken_updates_and_stale_version_overwrites() {
        for (behavior, expected) in [
            ("reject-updates", "无法安全更新已有文件"),
            ("fixed-etag", "版本标记未更新"),
            ("accept-stale", "旧版本覆盖新文件"),
            ("write-on-412", "测试文件内容不一致"),
        ] {
            let fixture = Fixture::with_options(None, Etags::Strong, Some(behavior));
            let Store::Dav(dav) = fixture.store() else {
                unreachable!()
            };
            let error = dav.test_connection().await.unwrap_err();
            assert!(
                error.to_string().contains(expected),
                "{behavior}: {error:#}"
            );
            assert!(
                fixture.files.lock().unwrap().is_empty(),
                "{behavior}: temporary file was not cleaned up"
            );
        }
    }

    #[tokio::test]
    async fn webdav_without_etag_can_preview_and_restore_a_new_remote_version() {
        let fixture = Fixture::with_etags(None, Etags::Missing);
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        {
            let mut settings = app.sync_settings.lock().await;
            settings.preferences.webdav_url = fixture.url.clone();
            settings.preferences.webdav_username = "test".into();
        }
        app.upload_revision(&fixture.store(), vec![]).await.unwrap();
        let first = app.sync_now(Provider::Webdav, None, None).await.unwrap();
        let mut index = fixture.store().index().await.unwrap().0;
        let mut remote_data = app.data.read().await.clone();
        remote_data.rules.push(serde_json::from_value(serde_json::json!({
            "id":"remote", "matchType":"domain", "value":"remote.example", "target":{"kind":"direct"}, "enabled":true,
        })).unwrap());
        let archive = backup::archive(
            &remote_data,
            false,
            true,
            vec![first.heads[0].id.clone()],
            &app.runtime_dir,
        )
        .unwrap();
        index
            .add_version(CloudVersion {
                id: archive.revision.clone(),
                parents: archive.parents.clone(),
                created_at: archive.created_at,
                hash: archive.content_hash.clone(),
            })
            .unwrap();
        {
            let mut files = fixture.files.lock().unwrap();
            files.insert(
                "/library/index.json".into(),
                serde_json::to_vec(&index).unwrap(),
            );
            files.insert(
                format!("/library/versions/{}.velabackup", archive.revision),
                backup::encrypt(&archive, "audit-password").unwrap(),
            );
        }
        let files = fixture.files.lock().unwrap().clone();
        let writes = fixture.conditions.lock().unwrap().len();
        let preview = app.sync_now(Provider::Webdav, None, None).await.unwrap();
        assert_eq!(preview.state, "pending");
        assert!(app.data.read().await.rules.is_empty());
        app.apply_restore(preview.pending_preview.unwrap().token)
            .await
            .unwrap();
        assert_eq!(app.data.read().await.rules[0].value, "remote.example");
        assert_eq!(
            app.sync_now(Provider::Webdav, None, None)
                .await
                .unwrap()
                .state,
            "idle"
        );
        assert_eq!(*fixture.files.lock().unwrap(), files);
        assert_eq!(fixture.conditions.lock().unwrap().len(), writes);
        app.save_rule(None, serde_json::from_value(serde_json::json!({
            "matchType":"domain", "value":"local.example", "target":{"kind":"direct"}, "enabled":true,
        })).unwrap()).await.unwrap();
        assert!(
            app.sync_now(Provider::Webdav, None, None)
                .await
                .unwrap_err()
                .to_string()
                .contains("强 ETag")
        );
        let failed = app.sync_status().await;
        assert!(!failed.busy);
        assert_eq!(
            failed.message.as_deref(),
            Some("同步未完成，请查看具体原因")
        );
        assert_eq!(*fixture.files.lock().unwrap(), files);
        assert_eq!(fixture.conditions.lock().unwrap().len(), writes);
    }

    #[tokio::test]
    async fn webdav_metadata_etag_is_paired_with_a_fresh_index_after_concurrent_changes() {
        use crate::test_support::{HttpFixture, http_response};
        for changes_after_metadata in [false, true] {
            let initial = version(vec![]);
            let latest = version(vec![initial.id.clone()]);
            let old_body = serde_json::to_vec(&Index {
                versions: vec![initial.clone()],
                ..Default::default()
            })
            .unwrap();
            let new_body = serde_json::to_vec(&Index {
                versions: vec![initial, latest.clone()],
                ..Default::default()
            })
            .unwrap();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let recorded = requests.clone();
            let fixture = HttpFixture::new(move |request| {
                let mut requests = recorded.lock().unwrap();
                requests.push(request.clone());
                let condition = request.lines().find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("if-match:")
                        .map(|value| value.trim().to_owned())
                });
                match request.split_whitespace().next().unwrap() {
                    "HEAD" => {
                        let revision = if changes_after_metadata && requests.len() == 2 {
                            1
                        } else {
                            2
                        };
                        http_response("200 OK", &format!("ETag: \"{revision}\"\r\n"), b"")
                    }
                    "GET" if condition.as_deref() == Some("\"1\"") => {
                        http_response("412 Precondition Failed", "", b"")
                    }
                    "GET" => http_response(
                        "200 OK",
                        "",
                        if requests.len() == 1 {
                            &old_body
                        } else {
                            &new_body
                        },
                    ),
                    _ => panic!("unexpected request: {request}"),
                }
            })
            .await;
            let preferences = Preferences {
                webdav_url: fixture.url(),
                webdav_username: "test".into(),
                ..Default::default()
            };
            let dav = Dav::new(&preferences, Zeroizing::new("secret".into())).unwrap();
            let (index, guard) = dav.writable_index().await.unwrap();
            assert_eq!(index.heads()[0].id, latest.id);
            assert!(matches!(guard, IndexGuard::Etag(value) if value == "\"2\""));
            assert_eq!(
                requests.lock().unwrap().len(),
                if changes_after_metadata { 6 } else { 3 }
            );
            assert!(
                requests
                    .lock()
                    .unwrap()
                    .last()
                    .unwrap()
                    .to_ascii_lowercase()
                    .contains("if-match: \"2\"")
            );
        }
    }

    #[tokio::test]
    async fn saved_credentials_are_reused_and_failed_settings_restore_passwords() {
        let fixture = Fixture::new(None, false);
        let dir = TestDir::new();
        let mut app = crate::test_support::app(dir.path(), Default::default());
        Arc::get_mut(&mut app).unwrap().sync_credentials = Arc::new(Default::default());
        let prefs = Preferences {
            webdav_url: fixture.url.clone(),
            webdav_username: "test".into(),
            ..Default::default()
        };
        let input = |dav: Option<&str>, encryption: Option<&str>| SyncInput {
            preferences: prefs.clone(),
            webdav_password: dav.map(str::to_owned),
            encryption_password: encryption.map(str::to_owned),
            generate_key: false,
        };
        let missing = app
            .configure_sync(input(Some("secret"), None))
            .await
            .unwrap_err();
        assert!(missing.to_string().contains("配置加密密码"));
        assert!(!app.sync_credentials.status().webdav_password_saved);
        let tested = app.test_webdav(input(Some("secret"), None)).await.unwrap();
        assert!(tested.message.contains("清理"));
        assert!(fixture.files.lock().unwrap().is_empty());
        assert!(!app.sync_credentials.status().webdav_password_saved);
        let status = app
            .configure_sync(input(Some("secret"), Some("audit-password")))
            .await
            .unwrap();
        assert!(
            status.credentials.webdav_password_saved
                && status.credentials.encryption_password_saved
        );
        app.configure_sync(input(None, None)).await.unwrap();
        app.test_webdav(input(None, None)).await.unwrap();
        app.sync_now(Provider::Webdav, None, None).await.unwrap();
        assert!(
            fixture
                .files
                .lock()
                .unwrap()
                .keys()
                .any(|p| p.ends_with(".velabackup"))
        );
        let mut changed = input(None, None);
        changed.preferences.webdav_username = "other-account".into();
        assert!(
            app.test_webdav(changed)
                .await
                .unwrap_err()
                .to_string()
                .contains("重新输入")
        );
        std::fs::remove_file(dir.path().join("sync-settings.json")).unwrap();
        std::fs::create_dir(dir.path().join("sync-settings.json")).unwrap();
        assert!(
            app.configure_sync(input(Some("changed"), None))
                .await
                .is_err()
        );
        assert_eq!(
            &*app.sync_secret("webdav-password").await.unwrap(),
            "secret"
        );
        assert_eq!(
            &*app.sync_secret("encryption-password").await.unwrap(),
            "audit-password"
        );
    }

    #[tokio::test]
    async fn schema_two_cloud_archives_remain_readable_without_spurious_local_edits() {
        use sha2::{Digest, Sha256};
        let fixture = Fixture::new(None, false);
        let dir = TestDir::new();
        let mut data = crate::models::StoredState::default();
        data.rules.push(
            serde_json::from_value(serde_json::json!({
                "id":"old-cidr", "matchType":"ipCidr", "value":"203.0.113.0/24",
                "target":{"kind":"direct"}, "enabled":true,
            }))
            .unwrap(),
        );
        let mut archive = backup::archive(&data, false, true, vec![], dir.path()).unwrap();
        archive.config.version = 2;
        // Reproduce the pre-upgrade hash directly, without the new hash helper.
        archive.content_hash = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&archive.config).unwrap())
        );
        let version = CloudVersion {
            id: archive.revision.clone(),
            parents: vec![],
            created_at: archive.created_at,
            hash: archive.content_hash.clone(),
        };
        let store = fixture.store();
        store
            .commit(
                version.clone(),
                backup::encrypt(&archive, "audit-password").unwrap(),
            )
            .await
            .unwrap();
        let app = crate::test_support::app(dir.path(), data);
        {
            let mut settings = app.sync_settings.lock().await;
            settings.preferences.webdav_url = fixture.url.clone();
            settings.preferences.webdav_username = "test".into();
            settings.bases.insert(
                Provider::Webdav,
                Base {
                    revision: version.id.clone(),
                    local_hash: version.hash.clone(),
                },
            );
        }
        let restored = app.cloud_archive(&store, &version).await.unwrap();
        assert_eq!(restored.config.version, 2);
        assert!(restored.config.rules[0].no_resolve());
        assert_eq!(
            backup::config_hash(&*app.data.read().await, &app.runtime_dir),
            version.hash
        );
        let status = app.sync_now(Provider::Webdav, None, None).await.unwrap();
        assert_eq!(status.state, "idle");
        assert_eq!(
            status.version_count, 1,
            "an upgrade alone must not publish a new configuration"
        );
        assert!(status.pending_preview.is_none());
    }

    #[tokio::test]
    async fn library_rotation_preserves_branches_and_rolls_back_settings_on_write_failure() {
        let providers = [Provider::Webdav, Provider::Icloud];
        for provider in providers
            .into_iter()
            .filter(|p| ensure_provider_supported(*p).is_ok())
        {
            for fail_save in [false, true] {
                let fixture = Fixture::new(None, false);
                let local = TestDir::new();
                let cloud = TestDir::new();
                let app =
                    crate::test_support::app(local.path(), crate::models::StoredState::default());
                {
                    let mut settings = app.sync_settings.lock().await;
                    settings.preferences.webdav_url = fixture.url.clone();
                    settings.preferences.webdav_username = "test".into();
                    settings.preferences.icloud_dir = Some(cloud.path().to_string_lossy().into());
                }
                let previous = app.sync_settings.lock().await.clone();
                let old = app.sync_store(provider).await.unwrap();
                let root = version(vec![]);
                let left = version(vec![root.id.clone()]);
                let right = version(vec![root.id.clone()]);
                for (revision, bytes) in [
                    (root.clone(), b"encrypted-root"),
                    (left.clone(), b"encrypted-left"),
                    (right.clone(), b"encrypted-next"),
                ] {
                    old.commit(revision, bytes.to_vec()).await.unwrap();
                }
                let old_index = serde_json::to_value(old.index().await.unwrap().0).unwrap();
                if fail_save {
                    std::fs::create_dir(local.path().join("sync-settings.json")).unwrap();
                }
                let result = app.rotate_sync_library(provider).await;
                assert_eq!(
                    serde_json::to_value(old.index().await.unwrap().0).unwrap(),
                    old_index
                );
                assert_eq!(old.read(&left.id).await.unwrap(), b"encrypted-left");
                assert_eq!(old.read(&right.id).await.unwrap(), b"encrypted-next");
                assert_eq!(old.index().await.unwrap().0.heads().len(), 2);
                assert!(!app.sync_status().await.busy);
                if fail_save {
                    assert!(result.unwrap_err().to_string().contains("本机仍使用原目录"));
                    assert_eq!(
                        serde_json::to_value(&*app.sync_settings.lock().await).unwrap(),
                        serde_json::to_value(previous).unwrap()
                    );
                    let new_archives = match provider {
                        Provider::Webdav => fixture
                            .files
                            .lock()
                            .unwrap()
                            .keys()
                            .filter(|p| p.contains("/library-") && p.ends_with(".velabackup"))
                            .count(),
                        Provider::Icloud => std::fs::read_dir(cloud.path())
                            .unwrap()
                            .filter_map(Result::ok)
                            .filter(|e| e.file_name().to_string_lossy().starts_with("library-"))
                            .count(),
                    };
                    assert_eq!(
                        new_archives, 1,
                        "completed new library must remain recoverable"
                    );
                } else {
                    let status = result.unwrap();
                    assert_eq!(status.version_count, 1);
                    assert_eq!(status.heads.len(), 1);
                    assert!(status.heads[0].parents.is_empty());
                    let new = app.sync_store(provider).await.unwrap();
                    let archive = app.cloud_archive(&new, &status.heads[0]).await.unwrap();
                    assert_eq!(
                        archive.content_hash,
                        backup::config_hash(&*app.data.read().await, &app.runtime_dir)
                    );
                    assert_eq!(
                        serde_json::to_value(AppInner::load_sync(local.path())).unwrap(),
                        serde_json::to_value(&*app.sync_settings.lock().await).unwrap()
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn real_webdav_download_detects_local_edits_and_preserves_encrypted_conflict() {
        let fixture = Fixture::new(None, false);
        let store = fixture.store();
        let root_dir = TestDir::new();
        let base_data = crate::models::StoredState::default();
        let base_archive =
            backup::archive(&base_data, false, true, vec![], root_dir.path()).unwrap();
        let cloud_version = |a: &Archive| CloudVersion {
            id: a.revision.clone(),
            parents: a.parents.clone(),
            created_at: a.created_at,
            hash: a.content_hash.clone(),
        };
        let base = cloud_version(&base_archive);
        store
            .commit(
                base.clone(),
                backup::encrypt(&base_archive, "audit-password").unwrap(),
            )
            .await
            .unwrap();
        let mut remote_data = base_data.clone();
        remote_data.rules.push(serde_json::from_value(serde_json::json!({
            "id":"remote", "matchType":"domain", "value":"remote.example", "target":{"kind":"direct"}, "enabled":true,
        })).unwrap());
        let remote = backup::archive(
            &remote_data,
            false,
            true,
            vec![base.id.clone()],
            root_dir.path(),
        )
        .unwrap();
        store
            .commit(
                cloud_version(&remote),
                backup::encrypt(&remote, "audit-password").unwrap(),
            )
            .await
            .unwrap();

        for edit in [false, true] {
            let local_dir = TestDir::new();
            let app = crate::test_support::app(local_dir.path(), base_data.clone());
            {
                let mut settings = app.sync_settings.lock().await;
                settings.preferences.webdav_url = fixture.url.clone();
                settings.preferences.webdav_username = "test".into();
                settings.bases.insert(
                    Provider::Webdav,
                    Base {
                        revision: base.id.clone(),
                        local_hash: base.hash.clone(),
                    },
                );
            }
            app.persist().await.unwrap();
            let (started, resume) = fixture.pause_next_archive_read();
            let task_app = app.clone();
            let task =
                tokio::spawn(async move { task_app.sync_now(Provider::Webdav, None, None).await });
            tokio::time::timeout(Duration::from_secs(5), started)
                .await
                .unwrap()
                .unwrap();
            if edit {
                app.save_rule(None, serde_json::from_value(serde_json::json!({
                    "matchType":"domain", "value":"local.example", "target":{"kind":"direct"}, "enabled":true,
                })).unwrap()).await.unwrap();
            }
            resume.send(()).unwrap();
            let status = tokio::time::timeout(Duration::from_secs(10), task)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            if edit {
                assert_eq!(status.state, "conflict");
                assert!(status.pending_preview.is_none());
                assert!(app.pending_restore.lock().await.is_none());
                let file = std::fs::read_dir(local_dir.path().join("sync-conflicts"))
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap()
                    .path();
                let preserved =
                    backup::decrypt(&std::fs::read(file).unwrap(), "audit-password").unwrap();
                assert_eq!(preserved.config.rules[0].value, "local.example");
                assert_eq!(app.data.read().await.rules[0].value, "local.example");
            } else {
                assert_eq!(status.state, "pending");
                assert_eq!(
                    app.pending_restore
                        .lock()
                        .await
                        .as_ref()
                        .unwrap()
                        .archive
                        .config
                        .rules[0]
                        .value,
                    "remote.example"
                );
                assert!(app.data.read().await.rules.is_empty());
                // The same optimistic check also protects edits after preview.
                app.save_rule(None, serde_json::from_value(serde_json::json!({
                    "matchType":"domain", "value":"after-preview.example", "target":{"kind":"direct"}, "enabled":true,
                })).unwrap()).await.unwrap();
                assert!(
                    app.apply_restore(status.pending_preview.unwrap().token)
                        .await
                        .unwrap_err()
                        .to_string()
                        .contains("预览后")
                );
            }
        }
    }

    #[tokio::test]
    async fn webdav_retries_412_and_keeps_both_versions_with_conditional_writes() {
        for etags in [Etags::Strong, Etags::HeadOnly, Etags::PropfindOnly] {
            let remote = version(vec![]);
            let fixture = Fixture::with_etags(Some(remote.clone()), etags);
            let store = fixture.store();
            let local = version(vec![]);
            let result = store
                .commit(local.clone(), b"encrypted-local".to_vec())
                .await
                .unwrap();
            assert_eq!(result.heads().len(), 2);
            assert!(result.versions.iter().any(|v| v.id == remote.id));
            assert_eq!(store.read(&local.id).await.unwrap(), b"encrypted-local");
            let conditions = fixture.conditions.lock().unwrap().clone();
            assert!(conditions.iter().any(|v| v == "if-none-match: *"));
            assert!(conditions.iter().any(|v| v.starts_with("if-match:")));
            let merged = store
                .commit(version(vec![remote.id, local.id]), b"resolved".to_vec())
                .await
                .unwrap();
            assert_eq!(merged.heads().len(), 1);
        }
    }
    #[tokio::test]
    async fn webdav_without_a_strong_validator_can_read_but_cannot_overwrite_an_index() {
        for etags in [Etags::Missing, Etags::Weak] {
            let fixture = Fixture::with_etags(None, etags);
            fixture.files.lock().unwrap().insert(
                "/library/index.json".into(),
                serde_json::to_vec(&Index::default()).unwrap(),
            );
            let original = fixture.files.lock().unwrap().clone();
            assert!(fixture.store().index().await.is_ok());
            let error = fixture
                .store()
                .commit(version(vec![]), b"never-uploaded".to_vec())
                .await
                .unwrap_err();
            assert!(error.to_string().contains("强 ETag"));
            assert_eq!(*fixture.files.lock().unwrap(), original);
            assert!(fixture.conditions.lock().unwrap().is_empty());
        }
    }
}
