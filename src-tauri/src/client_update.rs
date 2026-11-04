use crate::{state::AppInner, sync_credentials::CLIENT_UPDATE};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use zeroize::Zeroizing;

const REPOSITORY: &str = "https://github.com/copypasteengine/vela";
const API: &str = "https://api.github.com/repos/copypasteengine/vela/releases/latest";
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientRelease {
    pub version: String,
    pub update_available: bool,
    pub notes: String,
    pub page_url: String,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    #[serde(skip)]
    pub asset: Option<Asset>,
    #[serde(skip)]
    pub checksum_asset: Option<u64>,
    pub checked_at: chrono::DateTime<chrono::Utc>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub token_saved: bool,
    pub release: Option<ClientRelease>,
    pub current_version: String,
    pub downloaded_path: Option<String>,
}
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    digest: Option<String>,
    name: String,
    size: u64,
    state: String,
}
fn parse_release(bytes: &[u8], current: &str, os: &str, arch: &str) -> Result<ClientRelease> {
    let release: Release = serde_json::from_slice(bytes).context("GitHub 返回了无效的版本信息")?;
    ensure!(!release.draft && !release.prerelease, "仅支持正式发布版本");
    let version = semver::Version::parse(
        release
            .tag_name
            .strip_prefix('v')
            .context("发布标签格式不受支持")?,
    )?;
    ensure!(version.pre.is_empty(), "暂不提示预发布版本");
    let suffix = match (os, arch) {
        ("windows", "x86_64") => Some("x64-windows-setup.exe"),
        ("macos", "aarch64") => Some("aarch64-macos.pkg"),
        ("linux", "x86_64") => Some("x64-linux.AppImage"),
        _ => None,
    };
    let name = suffix.map(|suffix| format!("Vela-{version}-{suffix}"));
    let asset_name = name.filter(|name| {
        release
            .assets
            .iter()
            .any(|asset| &asset.name == name && asset.size > 0 && asset.state == "uploaded")
    });
    let asset = release
        .assets
        .iter()
        .find(|a| Some(&a.name) == asset_name.as_ref())
        .cloned();
    let checksum_asset = release
        .assets
        .iter()
        .find(|a| {
            a.name == "SHA256SUMS.txt"
                && a.size > 0
                && a.size <= 256 * 1024
                && a.state == "uploaded"
        })
        .map(|a| a.id);
    let download_url = asset_name
        .as_ref()
        .map(|name| format!("{REPOSITORY}/releases/download/{}/{name}", release.tag_name));
    Ok(ClientRelease {
        update_available: version > semver::Version::parse(current)?,
        version: version.to_string(),
        notes: release
            .body
            .unwrap_or_else(|| "此版本未提供更新说明".into()),
        page_url: format!("{REPOSITORY}/releases/tag/{}", release.tag_name),
        asset_name,
        download_url,
        asset,
        checksum_asset,
        checked_at: chrono::Utc::now(),
    })
}
async fn fetch_release(
    client: &reqwest::Client,
    endpoint: &str,
    token: &str,
    current: &str,
) -> Result<ClientRelease> {
    let response = client
        .get(endpoint)
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("连接 GitHub 失败，请检查网络后重试"))?;
    check_response(&response)?;
    let body = crate::http::limited_body(response, 1024 * 1024).await?;
    let release = parse_release(&body, current, std::env::consts::OS, std::env::consts::ARCH)?;
    Ok(release)
}
impl AppInner {
    pub async fn client_update_status(&self) -> Result<UpdateStatus> {
        let credentials = self.sync_credentials.clone();
        let token_saved = tokio::task::spawn_blocking(move || {
            credentials.get(CLIENT_UPDATE).map(|token| token.is_some())
        })
        .await??;
        Ok(UpdateStatus {
            token_saved,
            release: self.client_release.lock().await.clone(),
            current_version: env!("CARGO_PKG_VERSION").into(),
            downloaded_path: self
                .downloaded_file
                .lock()
                .unwrap()
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
        })
    }
    pub async fn set_client_update_token(
        self: &Arc<Self>,
        token: Option<String>,
    ) -> Result<UpdateStatus> {
        let _guard = self.client_update_operation.lock().await;
        let credentials = self.sync_credentials.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            if let Some(token) = token {
                let token = Zeroizing::new(token);
                ensure!(
                    !token.trim().is_empty()
                        && token.len() <= 512
                        && token.bytes().all(|b| b.is_ascii_graphic()),
                    "请输入有效的 GitHub 令牌；删除请使用“清除令牌”"
                );
                credentials.replace(vec![(CLIENT_UPDATE, token)])?;
            } else {
                credentials.clear(CLIENT_UPDATE)?;
            }
            Ok(())
        })
        .await??;
        *self.client_release.lock().await = None;
        self.client_update_status().await
    }
    pub async fn check_client_update(self: &Arc<Self>) -> Result<UpdateStatus> {
        let _guard = self
            .client_update_operation
            .try_lock()
            .context("正在检查客户端更新")?;
        let credentials = self.sync_credentials.clone();
        let token = tokio::task::spawn_blocking(move || credentials.get(CLIENT_UPDATE)).await??;
        let token = token.context(
            "仓库为私有，请先保存具有该仓库 Contents 只读权限的 GitHub 令牌，或在浏览器中查看版本",
        )?;
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(format!("Vela/{}", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(15));
        if let Some(port) = self.subscription_proxy_port().await {
            builder = builder.proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))?);
        }
        let client = builder.build()?;
        let release =
            fetch_release(&client, API, token.as_str(), env!("CARGO_PKG_VERSION")).await?;
        *self.client_release.lock().await = Some(release);
        self.client_update_status().await
    }
    pub async fn open_client_release(&self, download: bool) -> Result<()> {
        let release = self.client_release.lock().await.clone();
        let url = if download {
            release
                .and_then(|r| r.download_url)
                .context("当前平台没有已确认的安装包，请先检查更新或打开版本页")?
        } else {
            release
                .map(|r| r.page_url)
                .unwrap_or_else(|| format!("{REPOSITORY}/releases/latest"))
        };
        // URLs are generated from fixed repository coordinates, never from IPC.
        tokio::task::spawn_blocking(move || crate::core_manager::open_url(&url)).await?
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_order_and_platform_selection_are_exact() {
        let bytes = serde_json::to_vec(&serde_json::json!({"tag_name":"v0.1.100","body":"修复说明", "draft":false,"prerelease":false,
            "assets":[{"name":"Vela-0.1.100-x64-windows-setup.exe","size":100,"state":"uploaded"}]})).unwrap();
        let release = parse_release(&bytes, "0.1.99", "windows", "x86_64").unwrap();
        assert!(release.update_available);
        assert!(
            release
                .download_url
                .unwrap()
                .ends_with("x64-windows-setup.exe")
        );
        assert!(
            !parse_release(&bytes, "0.1.101", "windows", "x86_64")
                .unwrap()
                .update_available
        );
        assert!(
            parse_release(&bytes, "0.1.99", "macos", "aarch64")
                .unwrap()
                .download_url
                .is_none()
        );
    }
    #[tokio::test]
    async fn private_release_request_authenticates_and_does_not_follow_redirects() {
        use crate::test_support::{HttpFixture, http_response};
        let server = HttpFixture::new(|request| {
            assert!(request.to_ascii_lowercase().contains("authorization: bearer fixture-update-token"));
            if request.starts_with("GET /release ") { http_response("200 OK", "", br#"{"tag_name":"v0.2.0","body":"Detailed changes","draft":false,"prerelease":false,"assets":[]}"#) }
            else if request.starts_with("GET /redirect ") { http_response("302 Found", "Location: http://127.0.0.1:1/should-not-receive-token\r\n", b"") }
            else { http_response("403 Forbidden", "", b"private response") }
        }).await;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let root = format!("http://127.0.0.1:{}", server.port);
        let release = fetch_release(
            &client,
            &format!("{root}/release"),
            "fixture-update-token",
            "0.1.55",
        )
        .await
        .unwrap();
        assert!(release.update_available);
        assert_eq!(release.notes, "Detailed changes");
        let denied = fetch_release(
            &client,
            &format!("{root}/denied"),
            "fixture-update-token",
            "0.1.55",
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(denied.contains("GitHub 拒绝访问"));
        assert!(!denied.contains("fixture-update-token"));
        assert!(
            fetch_release(
                &client,
                &format!("{root}/redirect"),
                "fixture-update-token",
                "0.1.55"
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("302")
        );
    }
    #[tokio::test]
    async fn update_credentials_stay_out_of_saved_configuration() {
        let dir = crate::test_support::TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        let status = app
            .set_client_update_token(Some("github_fixture_secret".into()))
            .await
            .unwrap();
        assert!(status.token_saved);
        assert!(
            !serde_json::to_string(&app.snapshot().await)
                .unwrap()
                .contains("github_fixture_secret")
        );
        assert!(
            !serde_json::to_string(&*app.data.read().await)
                .unwrap()
                .contains("github_fixture_secret")
        );
        assert!(!app.set_client_update_token(None).await.unwrap().token_saved);
    }
}

fn check_response(response: &reqwest::Response) -> Result<()> {
    match response.status().as_u16() {
        401 => anyhow::bail!("GitHub 拒绝访问：令牌无效或已过期，请生成并保存新令牌"),
        403 | 429
            if response
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|v| v == "0")
                || response.headers().contains_key("retry-after")
                || response.status().as_u16() == 429 =>
        {
            anyhow::bail!("GitHub API 访问额度耗尽或请求过于频繁，请稍后重试")
        }
        403 => anyhow::bail!(
            "GitHub 拒绝访问：请授予此仓库 Contents 只读权限，并确认组织已批准令牌访问"
        ),
        404 => anyhow::bail!(
            "无法读取 Release：仓库尚未发布，或令牌没有此私有仓库的 Contents 只读权限"
        ),
        _ => ensure!(
            response.status().is_success(),
            "GitHub 返回 HTTP {}",
            response.status()
        ),
    }
    Ok(())
}
fn allowed_asset_redirect(url: &url::Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && matches!(
            url.host_str(),
            Some(
                "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github.com"
            )
        )
}
async fn asset_response(
    client: &reqwest::Client,
    endpoint: &str,
    token: &str,
) -> Result<reqwest::Response> {
    asset_response_with_policy(client, endpoint, token, allowed_asset_redirect).await
}
async fn asset_response_with_policy(
    client: &reqwest::Client,
    endpoint: &str,
    token: &str,
    allowed: impl Fn(&url::Url) -> bool,
) -> Result<reqwest::Response> {
    let mut response = client
        .get(endpoint)
        .bearer_auth(token)
        .header("Accept", "application/octet-stream")
        .send()
        .await
        .context("无法连接 GitHub 下载服务")?;
    for _ in 0..3 {
        if !response.status().is_redirection() {
            check_response(&response)?;
            return Ok(response);
        }
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .context("GitHub 下载缺少跳转地址")?;
        let next = url::Url::parse(location).context("GitHub 下载跳转地址无效")?;
        ensure!(allowed(&next), "已拒绝不可信的安装包下载跳转");
        // No default Authorization or cookies: the bearer token is used only
        // for the fixed GitHub API endpoint, never forwarded to a CDN.
        response = client
            .get(next)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("连接安装包下载服务器失败，请重试"))?;
    }
    anyhow::bail!("安装包下载跳转次数过多")
}
fn checksum_digest(value: &str) -> Result<String> {
    let digest = value.strip_prefix("sha256:").unwrap_or(value);
    ensure!(
        digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
        "安装包 SHA-256 格式无效"
    );
    Ok(digest.to_ascii_lowercase())
}
fn manifest_digest(bytes: &[u8], name: &str) -> Result<String> {
    let mut found = None;
    for line in std::str::from_utf8(bytes)?.lines() {
        let Some((hash, file)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if file.trim_start().trim_start_matches('*') == name {
            ensure!(found.is_none(), "校验清单含重复安装包记录");
            found = Some(checksum_digest(hash)?);
        }
    }
    found.context("校验清单缺少此安装包，已停止下载")
}
struct PartialFile(std::path::PathBuf);
impl Drop for PartialFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
async fn stage_download(
    response: reqwest::Response,
    destination: &std::path::Path,
    size: u64,
    digest: &str,
    job: &crate::operations::Operation,
) -> Result<PartialFile> {
    use sha2::{Digest, Sha256};
    use tokio::io::AsyncWriteExt;
    let path = destination.with_file_name(format!(".vela-download-{}.part", uuid::Uuid::new_v4()));
    // Create synchronously so cancellation cannot race a detached fs::open and
    // leave a file created after the cleanup guard has already run.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .context("无法创建安装包下载文件")?;
    let part = PartialFile(path);
    let mut file = tokio::fs::File::from_std(file);
    let mut response = response;
    let mut received = 0u64;
    let mut hash = Sha256::new();
    ensure!(
        response.content_length().is_none_or(|n| n == size),
        "安装包大小与 Release 不一致，已停止下载"
    );
    job.progress("下载安装包", 0, Some(size));
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("安装包下载中断，请重试"))?
    {
        received += chunk.len() as u64;
        ensure!(received <= size, "安装包超过声明大小");
        hash.update(&chunk);
        file.write_all(&chunk)
            .await
            .context("安装包写入失败，请检查可用空间")?;
        job.progress("下载安装包", received, Some(size));
    }
    job.phase("验证 SHA-256");
    ensure!(
        received == size && format!("{:x}", hash.finalize()) == digest,
        "安装包大小或 SHA-256 校验失败，文件已丢弃，请重新检查版本后下载"
    );
    file.sync_all().await?;
    drop(file);
    Ok(part)
}
impl AppInner {
    pub async fn download_client_update(
        self: &Arc<Self>,
        operation_id: String,
    ) -> Result<Option<String>> {
        let _guard = self
            .client_update_operation
            .try_lock()
            .context("正在处理客户端更新")?;
        let release = self
            .client_release
            .lock()
            .await
            .clone()
            .context("请先检查客户端更新")?;
        let asset = release.asset.context("此版本没有适合本机的安装包")?;
        ensure!(
            asset.id > 0 && asset.size > 0 && asset.size <= 1024 * 1024 * 1024,
            "安装包标识或大小无效，请重新检查版本"
        );
        // Select a destination before starting the cancellable transfer. Dropping
        // a native file-dialog future does not reliably close its OS dialog.
        let Some(file) = rfd::AsyncFileDialog::new()
            .set_title("保存 Vela 安装包")
            .set_file_name(&asset.name)
            .save_file()
            .await
        else {
            return Ok(None);
        };
        let destination = file.path().to_path_buf();
        let credentials = self.sync_credentials.clone();
        let token = tokio::task::spawn_blocking(move || credentials.get(CLIENT_UPDATE))
            .await??
            .context("请先保存 GitHub 只读令牌")?;
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Vela installer download")
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(45));
        if let Some(port) = self.subscription_proxy_port().await {
            builder = builder.proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))?);
        }
        let client = builder.build()?;
        let work = async {
            self.download_job.phase("读取安装包校验信息");
            let digest = if let Some(digest) = asset.digest.as_deref() {
                checksum_digest(digest)?
            } else {
                let id = release
                    .checksum_asset
                    .filter(|id| *id > 0)
                    .context("此 Release 未提供安装包 SHA-256 校验信息")?;
                let response = asset_response(
                    &client,
                    &format!(
                        "https://api.github.com/repos/copypasteengine/vela/releases/assets/{id}"
                    ),
                    &token,
                )
                .await?;
                manifest_digest(
                    &crate::http::limited_body(response, 256 * 1024).await?,
                    &asset.name,
                )?
            };
            let response = asset_response(
                &client,
                &format!(
                    "https://api.github.com/repos/copypasteengine/vela/releases/assets/{}",
                    asset.id
                ),
                &token,
            )
            .await?;
            stage_download(
                response,
                &destination,
                asset.size,
                &digest,
                &self.download_job,
            )
            .await
        };
        let part = self
            .download_job
            .run(operation_id, async {
                tokio::time::timeout(Duration::from_secs(3600), work)
                    .await
                    .context("安装包下载超过一小时，请重试")?
            })
            .await?;
        // The verified file is committed outside the cancellable region.
        tokio::fs::rename(&part.0, &destination)
            .await
            .context("校验已通过，但无法保存到目标位置，请选择其它路径重新下载")?;
        *self.downloaded_file.lock().unwrap() = Some(destination.clone());
        Ok(Some(destination.to_string_lossy().into_owned()))
    }
    pub async fn open_download_directory(&self) -> Result<()> {
        let path = self
            .downloaded_file
            .lock()
            .unwrap()
            .clone()
            .context("尚未下载安装包")?;
        ensure!(path.is_file(), "安装包已移动或删除，请重新下载");
        let dir = path.parent().context("下载目录无效")?.to_path_buf();
        tokio::task::spawn_blocking(move || crate::core_manager::open_path(&dir)).await?
    }
}

#[cfg(test)]
mod download_tests {
    use super::*;
    use crate::test_support::{HttpFixture, TestDir, http_response};
    use sha2::{Digest, Sha256};
    fn client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
    }
    #[tokio::test]
    async fn verified_transfer_preserves_old_file_and_cleans_bad_partials() {
        let server = HttpFixture::new(|_| http_response("200 OK", "", b"installer fixture")).await;
        let dir = TestDir::new();
        let path = dir.path().join("installer.exe");
        std::fs::write(&path, b"old installer").unwrap();
        let job = crate::operations::Operation::default();
        let response = client().get(server.url()).send().await.unwrap();
        assert!(
            stage_download(response, &path, 17, &"0".repeat(64), &job)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"old installer");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let response = client().get(server.url()).send().await.unwrap();
        let part = stage_download(
            response,
            &path,
            17,
            &format!("{:x}", Sha256::digest(b"installer fixture")),
            &job,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&part.0).unwrap(), b"installer fixture");
        tokio::fs::rename(&part.0, &path).await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"installer fixture");
    }
    #[tokio::test]
    async fn redirect_never_forwards_token_and_untrusted_hosts_are_rejected() {
        let destination = HttpFixture::new(|request| {
            assert!(!request.to_ascii_lowercase().contains("authorization"));
            http_response("200 OK", "", b"asset")
        })
        .await;
        let address = destination.url();
        let source = HttpFixture::new(move |request| {
            assert!(
                request
                    .to_ascii_lowercase()
                    .contains("authorization: bearer test-secret")
            );
            http_response("302 Found", &format!("Location: {address}\r\n"), b"")
        })
        .await;
        let response = asset_response_with_policy(&client(), &source.url(), "test-secret", |u| {
            u.host_str() == Some("127.0.0.1")
        })
        .await
        .unwrap();
        assert_eq!(response.bytes().await.unwrap().as_ref(), b"asset");
        assert!(
            asset_response(&client(), &source.url(), "test-secret")
                .await
                .unwrap_err()
                .to_string()
                .contains("不可信")
        );
        for url in [
            "http://release-assets.githubusercontent.com/file",
            "https://github.com.attacker.example/file",
            "https://user:secret@github.com/file",
            "https://github.com:444/file",
        ] {
            assert!(!allowed_asset_redirect(&url.parse().unwrap()));
        }
    }
    #[tokio::test]
    async fn cancelled_stream_closes_socket_and_removes_partial_file() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut header = vec![];
            while !header.ends_with(b"\r\n\r\n") {
                header.push(socket.read_u8().await.unwrap());
            }
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9999\r\n\r\nx")
                .await
                .unwrap();
            let mut byte = [0];
            tokio::time::timeout(Duration::from_secs(3), socket.read(&mut byte))
                .await
                .unwrap()
                .unwrap_or_else(|e| {
                    assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset);
                    0
                })
        });
        let response = client()
            .get(format!("http://{address}/asset"))
            .send()
            .await
            .unwrap();
        let dir = TestDir::new();
        let path = dir.path().join("asset.exe");
        let job = crate::operations::Operation::default();
        let id = uuid::Uuid::new_v4().to_string();
        let cancel = async {
            while !job.status().is_some_and(|s| s.received > 0) {
                tokio::task::yield_now().await;
            }
            assert!(job.cancel(&id));
        };
        let digest = "0".repeat(64);
        let (result, _) = tokio::join!(
            job.run(
                id.clone(),
                stage_download(response, &path, 9999, &digest, &job)
            ),
            cancel
        );
        assert!(result.is_err());
        assert_eq!(server.await.unwrap(), 0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    #[test]
    fn checksum_manifest_requires_one_exact_filename_and_sha256() {
        let hash = "a".repeat(64);
        assert_eq!(
            manifest_digest(format!("{hash}  Vela.exe\n").as_bytes(), "Vela.exe").unwrap(),
            hash
        );
        assert!(
            manifest_digest(
                format!("{hash}  Vela.exe\n{hash}  Vela.exe\n").as_bytes(),
                "Vela.exe"
            )
            .is_err()
        );
        assert!(
            manifest_digest(format!("{hash}  Vela.exe.other\n").as_bytes(), "Vela.exe").is_err()
        );
    }
}
