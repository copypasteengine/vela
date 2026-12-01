use super::{FetchedSubscription, ParsedSubscription, USER_AGENT};
use crate::models::{SubscriptionFetchMode, SubscriptionSource, SubscriptionUsage};
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use url::Url;

// Reading is shared by node refresh and rule import. Only the caller that
// actually refreshes nodes may persist a subscription update error.
pub async fn read_subscription_bundle(
    source: &SubscriptionSource,
    data_dir: &std::path::Path,
    proxy_port: Option<u16>,
) -> Result<(ParsedSubscription, Option<SubscriptionUsage>)> {
    let (content, usage, effective_proxy_port) = if let Some(content) = source.content.clone() {
        (content, source.usage.clone(), proxy_port)
    } else if let Some(url) = source.url.as_deref() {
        let (fetched, used_port) =
            fetch_subscription_with_mode(url, None, None, source.fetch_mode, proxy_port, None)
                .await
                .map_err(|error| anyhow!("下载订阅失败：{error}"))?;
        (fetched.content, fetched.usage, used_port)
    } else {
        bail!("订阅没有可用的下载地址");
    };
    let parsed = crate::rule_resources::resolve(
        &content,
        &source.id,
        data_dir,
        effective_proxy_port,
        true,
    )
    .await?;
    Ok((parsed, usage))
}

pub async fn fetch_subscription_with_mode(
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
    mode: SubscriptionFetchMode,
    proxy_port: Option<u16>,
    job: Option<&crate::operations::Operation>,
) -> Result<(FetchedSubscription, Option<u16>)> {
    match mode {
        SubscriptionFetchMode::Direct => {
            let fetched =
                fetch_subscription_progress(url, etag, last_modified, None, job).await?;
            Ok((fetched, None))
        }
        SubscriptionFetchMode::Proxy => {
            let port = proxy_port
                .ok_or_else(|| anyhow!("此订阅已设为仅走代理更新，请先连接代理后再刷新"))?;
            let fetched =
                fetch_subscription_progress(url, etag, last_modified, Some(port), job).await?;
            Ok((fetched, Some(port)))
        }
        SubscriptionFetchMode::Auto => {
            match fetch_subscription_progress(url, etag, last_modified, None, job).await {
                Ok(fetched) => Ok((fetched, None)),
                Err(direct_error) => {
                    let Some(port) = proxy_port else {
                        return Err(direct_error);
                    };
                    if let Some(op) = job {
                        op.phase("直连下载失败，正在自动切换本地代理重试");
                    }
                    match fetch_subscription_progress(url, etag, last_modified, Some(port), job)
                        .await
                    {
                        Ok(fetched) => Ok((fetched, Some(port))),
                        Err(proxy_error) => Err(anyhow!(
                            "直连失败（{direct_error}），通过代理重试也失败（{proxy_error}）"
                        )),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub async fn fetch_subscription(url: &str, proxy_port: Option<u16>) -> Result<FetchedSubscription> {
    fetch_subscription_conditional(url, None, None, proxy_port).await
}

#[cfg(test)]
pub async fn fetch_subscription_conditional(
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
    proxy_port: Option<u16>,
) -> Result<FetchedSubscription> {
    fetch_subscription_progress(url, etag, last_modified, proxy_port, None).await
}
pub async fn fetch_subscription_progress(
    url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
    proxy_port: Option<u16>,
    job: Option<&crate::operations::Operation>,
) -> Result<FetchedSubscription> {
    let parsed = Url::parse(url).context("订阅链接格式不正确")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        bail!("订阅链接必须是 http 或 https");
    }
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(35));
    if let Some(port) = proxy_port {
        builder = builder.proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))?);
    }
    let client = builder.build()?;
    let mut request = client.get(parsed.as_str()).header("Accept", "*/*");
    if let Some(etag) = etag {
        request = request.header("If-None-Match", etag);
    }
    if let Some(modified) = last_modified {
        request = request.header("If-Modified-Since", modified);
    }
    let mut response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            anyhow!("订阅下载超时，请检查网络或稍后重试")
        } else if error.is_connect() {
            anyhow!("无法连接订阅服务器，请检查链接或网络")
        } else {
            anyhow!("无法下载订阅：{error}")
        }
    })?;
    let not_modified = response.status() == reqwest::StatusCode::NOT_MODIFIED;
    if not_modified && etag.is_none() && last_modified.is_none() {
        bail!("订阅服务器返回了无对应本地版本的 304 响应");
    }
    if !response.status().is_success() && !not_modified {
        bail!("订阅服务器返回 HTTP {}", response.status());
    }
    let usage = parse_response_usage(response.headers());
    let etag = response
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let last_modified = response
        .headers()
        .get("last-modified")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if not_modified {
        return Ok(FetchedSubscription {
            content: String::new(),
            host: parsed.host_str().unwrap_or("订阅").into(),
            usage,
            etag,
            last_modified,
            not_modified,
        });
    }
    const MAX_BYTES: usize = 12 * 1024 * 1024;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BYTES as u64)
    {
        bail!("订阅内容超过 12 MB，已拒绝导入");
    }
    let total = response.content_length();
    if let Some(job) = job {
        job.progress("下载订阅", 0, total);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.context("读取订阅内容失败")? {
        if chunk.len() > MAX_BYTES - bytes.len() {
            bail!("订阅内容超过 12 MB，已拒绝导入");
        }
        bytes.extend_from_slice(&chunk);
        if let Some(job) = job {
            job.progress("下载订阅", bytes.len() as u64, total);
        }
    }
    let text = String::from_utf8(bytes).context("订阅不是有效的 UTF-8 文本")?;
    if text.trim_start().starts_with("<") && text.to_ascii_lowercase().contains("<html") {
        bail!("订阅返回的是网页而不是节点配置，请检查链接或订阅格式");
    }
    Ok(FetchedSubscription {
        content: text,
        host: parsed.host_str().unwrap_or("订阅").to_string(),
        usage,
        etag,
        last_modified,
        not_modified,
    })
}

fn parse_response_usage(headers: &reqwest::header::HeaderMap) -> Option<SubscriptionUsage> {
    const NAMES: [&str; 4] = [
        "subscription-userinfo",
        "x-subscription-userinfo",
        "subscription-user-info",
        "x-userinfo",
    ];
    NAMES.iter().find_map(|name| {
        headers
            .get(*name)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_subscription_userinfo)
    })
}

pub(super) fn parse_subscription_userinfo(raw: &str) -> Option<SubscriptionUsage> {
    let mut upload = 0u64;
    let mut download = 0u64;
    let mut total = 0u64;
    let mut expire = None;
    let mut recognized = false;
    for part in raw.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let parsed = parse_usage_number(value);
        match key.trim().to_ascii_lowercase().as_str() {
            "upload" => {
                upload = parsed.unwrap_or(0);
                recognized = true;
            }
            "download" => {
                download = parsed.unwrap_or(0);
                recognized = true;
            }
            "total" => {
                total = parsed.unwrap_or(0);
                recognized = true;
            }
            "expire" | "expires" => {
                expire = parsed.filter(|value| *value > 0);
                recognized = true;
            }
            _ => {}
        }
    }
    if !recognized {
        return None;
    }
    let expires_at = expire.and_then(|value| {
        let seconds = if value > 10_000_000_000 {
            value / 1000
        } else {
            value
        };
        i64::try_from(seconds)
            .ok()
            .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
    });
    Some(SubscriptionUsage {
        upload_bytes: upload,
        download_bytes: download,
        total_bytes: total,
        expires_at,
        updated_at: Utc::now(),
    })
}

fn parse_usage_number(value: &str) -> Option<u64> {
    let value = value.trim();
    value.parse::<u64>().ok().or_else(|| {
        value
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite() && *number >= 0.0)
            .map(|number| number as u64)
    })
}
