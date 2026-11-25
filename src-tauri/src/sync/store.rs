use super::{CloudVersion, ConnectionTest, Index, IndexGuard, Preferences, history};
use crate::{backup, storage};
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use zeroize::Zeroizing;

pub(super) fn dav_url(value: &str) -> Result<url::Url> {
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

pub(super) fn same_dav_account(previous: &Preferences, next: &Preferences) -> bool {
    match (dav_url(&previous.webdav_url), dav_url(&next.webdav_url)) {
        (Ok(a), Ok(b)) => {
            a.origin() == b.origin()
                && previous.webdav_username.trim() == next.webdav_username.trim()
        }
        _ => false,
    }
}

#[cfg(target_os = "macos")]
pub(super) fn coordinated<T>(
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
pub(super) fn coordinated<T>(
    path: &Path,
    _write: bool,
    operation: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    operation(path)
}
pub(super) fn atomic_sync(path: &Path, bytes: &[u8]) -> Result<()> {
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
pub(super) struct Dav {
    pub(super) client: reqwest::Client,
    pub(super) base: url::Url,
    pub(super) username: String,
    pub(super) password: Zeroizing<String>,
}

pub(super) fn read_local_index(dir: &Path) -> Result<Index> {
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
    pub(super) fn index_name(&self) -> &'static str {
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
    pub(super) fn empty_index(&self) -> Index {
        Index {
            history: (self.index_name() != "index.json").then(history::History::default),
            ..Default::default()
        }
    }
    pub(super) fn new(preferences: &Preferences, password: Zeroizing<String>) -> Result<Self> {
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

    pub(super) async fn test_connection(&self) -> Result<ConnectionTest> {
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
    pub(super) fn request(&self, method: reqwest::Method, relative: &str) -> Result<reqwest::RequestBuilder> {
        Ok(self
            .client
            .request(method, self.base.join(relative)?)
            // Some reverse proxies weaken/remove validators when compressing
            // responses. Use the stored representation for conditional writes.
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .basic_auth(&self.username, Some(&*self.password)))
    }
    pub(super) async fn body(response: reqwest::Response) -> Result<Vec<u8>> {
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
    pub(super) async fn prepare(&self) -> Result<()> {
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
pub(super) enum Store {
    Dav(Dav),
    Icloud(PathBuf),
}

// A user may select an existing library itself, including one created by an
// earlier version. New libraries always use the Vela directory name.
pub(super) fn icloud_library_dir(selected: &Path) -> PathBuf {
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
    pub(super) async fn index(&self) -> Result<(Index, IndexGuard)> {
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
    pub(super) async fn read(&self, id: &str) -> Result<Vec<u8>> {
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
    pub(super) async fn commit(&self, version: CloudVersion, bytes: Vec<u8>) -> Result<Index> {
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
