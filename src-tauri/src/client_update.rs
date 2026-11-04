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
    pub checked_at: chrono::DateTime<chrono::Utc>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub token_saved: bool,
    pub release: Option<ClientRelease>,
    pub current_version: String,
}
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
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
    match response.status().as_u16() {
        401 | 403 => anyhow::bail!("GitHub 拒绝访问：请检查令牌权限、有效期或 API 访问额度"),
        404 => anyhow::bail!(
            "无法读取私有仓库的 Release，请确认令牌允许访问此仓库且具有 Contents 只读权限"
        ),
        _ => ensure!(
            response.status().is_success(),
            "GitHub 返回 HTTP {}",
            response.status()
        ),
    }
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
