use anyhow::{Result, anyhow, bail};
use chrono::Utc;
use serde_json::Value;
use std::time::{Duration, Instant};

use crate::core::ProbeCore;
use crate::models::{GeoInfo, ManagedNode};

pub struct ProbeResult {
    pub geo: Option<GeoInfo>,
    pub latency_ms: Option<u32>,
    pub error: Option<String>,
}

pub async fn probe_node(probe: &ProbeCore, node: &ManagedNode) -> ProbeResult {
    let mut errors = Vec::new();
    let latency = match probe.delay(&node.name).await {
        Ok(value) => Some(value),
        Err(error) => {
            errors.push(error.to_string());
            None
        }
    };
    if let Err(error) = probe.select_global(&node.name).await {
        errors.push(error.to_string());
        return ProbeResult {
            geo: None,
            latency_ms: latency,
            error: Some(errors.join("; ")),
        };
    }

    let client = match probe.proxied_client() {
        Ok(client) => client,
        Err(error) => {
            return ProbeResult {
                geo: None,
                latency_ms: latency,
                error: Some(format!("创建探测连接失败：{error}")),
            };
        }
    };
    let started = Instant::now();
    let mut geo = None;
    for provider in providers() {
        match query_provider(&client, &provider).await {
            Ok(result) => {
                geo = Some(result);
                break;
            }
            Err(error) => errors.push(error.to_string()),
        }
    }
    let local_latency = started.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let error = if geo.is_some() {
        None
    } else {
        Some(errors.join("; "))
    };
    ProbeResult {
        geo,
        latency_ms: latency.or(Some(local_latency)),
        error,
    }
}

struct Provider {
    name: &'static str,
    url: &'static str,
    parse: fn(&Value, &'static str) -> Result<GeoInfo>,
}

fn providers() -> [Provider; 3] {
    [
        Provider {
            name: "ip.sb",
            url: "https://api.ip.sb/geoip",
            parse: parse_ipsb,
        },
        Provider {
            name: "ipinfo.io",
            url: "https://ipinfo.io/json",
            parse: parse_ipinfo,
        },
        Provider {
            name: "ipwho.is",
            url: "https://ipwho.is/",
            parse: parse_ipwho,
        },
    ]
}

pub(crate) fn exit_provider_host(source: &str) -> Option<String> {
    let provider = providers()
        .into_iter()
        .find(|provider| provider.name == source)?;
    url::Url::parse(provider.url)
        .ok()?
        .host_str()
        .map(str::to_owned)
}

async fn query_provider(client: &reqwest::Client, provider: &Provider) -> Result<GeoInfo> {
    let response = client
        .get(provider.url)
        .timeout(Duration::from_secs(14))
        .send()
        .await
        .map_err(|error| anyhow!("{} 请求失败：{error}", provider.name))?;
    if !response.status().is_success() {
        bail!("{} 返回 HTTP {}", provider.name, response.status());
    }
    let content_length = response.content_length().unwrap_or(0);
    if content_length > 1024 * 1024 {
        bail!("{} 返回内容过大", provider.name);
    }
    let value: Value = response
        .json()
        .await
        .map_err(|error| anyhow!("{} 返回无效 JSON：{error}", provider.name))?;
    (provider.parse)(&value, provider.name)
}

fn parse_ipwho(value: &Value, source: &'static str) -> Result<GeoInfo> {
    if value.get("success").and_then(Value::as_bool) == Some(false) {
        bail!("ipwho.is 未返回成功状态");
    }
    let ip = string_field(value, "ip").ok_or_else(|| anyhow!("ipwho.is 缺少 IP"))?;
    let country_code = string_field(value, "country_code")
        .ok_or_else(|| anyhow!("ipwho.is 缺少国家代码"))?
        .to_ascii_uppercase();
    let country = string_field(value, "country").unwrap_or_else(|| country_code.clone());
    let city = string_field(value, "city");
    let region = string_field(value, "region");
    let connection = value.get("connection");
    let asn = connection
        .and_then(|value| value.get("asn"))
        .and_then(parse_asn);
    let organization = connection
        .and_then(|value| value.get("org"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            connection
                .and_then(|value| value.get("isp"))
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    geo_from(
        ip,
        country_code,
        country,
        city,
        region,
        asn,
        organization,
        source,
    )
}

fn parse_ipinfo(value: &Value, source: &'static str) -> Result<GeoInfo> {
    let ip = string_field(value, "ip").ok_or_else(|| anyhow!("ipinfo.io 缺少 IP"))?;
    let country_code = string_field(value, "country")
        .ok_or_else(|| anyhow!("ipinfo.io 缺少国家代码"))?
        .to_ascii_uppercase();
    let city = string_field(value, "city");
    let region = string_field(value, "region");
    let org = string_field(value, "org");
    let asn = org.as_deref().and_then(|value| {
        value
            .strip_prefix("AS")
            .and_then(|value| value.split_whitespace().next())
            .and_then(|value| value.parse::<u32>().ok())
    });
    geo_from(
        ip,
        country_code.clone(),
        country_code,
        city,
        region,
        asn,
        org,
        source,
    )
}

fn parse_ipsb(value: &Value, source: &'static str) -> Result<GeoInfo> {
    let ip = string_field(value, "ip").ok_or_else(|| anyhow!("ip.sb 缺少 IP"))?;
    let country_code = string_field(value, "country_code")
        .ok_or_else(|| anyhow!("ip.sb 缺少国家代码"))?
        .to_ascii_uppercase();
    let country = string_field(value, "country").unwrap_or_else(|| country_code.clone());
    let city = string_field(value, "city");
    let region = string_field(value, "region");
    let asn = value.get("asn").and_then(parse_asn);
    let organization = string_field(value, "organization").or_else(|| string_field(value, "isp"));
    geo_from(
        ip,
        country_code,
        country,
        city,
        region,
        asn,
        organization,
        source,
    )
}

fn geo_from(
    ip: String,
    country_code: String,
    country: String,
    city: Option<String>,
    region: Option<String>,
    asn: Option<u32>,
    organization: Option<String>,
    source: &'static str,
) -> Result<GeoInfo> {
    if ip.trim().is_empty() || country_code.len() != 2 {
        bail!("归属地数据不完整");
    }
    Ok(GeoInfo {
        ip: ip.trim().to_string(),
        country_code,
        country,
        city,
        region,
        asn,
        organization,
        source: source.to_string(),
        checked_at: Utc::now(),
    })
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn parse_asn(value: &Value) -> Option<u32> {
    let asn = value
        .as_u64()
        .or_else(|| {
            value
                .as_str()
                .and_then(|text| text.trim().trim_start_matches("AS").parse().ok())
        })
        .and_then(|value| u32::try_from(value).ok())?;
    (asn > 0).then_some(asn)
}

pub async fn check_exit_via_proxy(proxy_url: &str) -> Result<GeoInfo> {
    let proxy = reqwest::Proxy::all(proxy_url)?;
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .timeout(Duration::from_secs(14))
        .user_agent("PinRoute/0.1")
        .build()?;
    let mut errors = Vec::new();
    for provider in providers() {
        match query_provider(&client, &provider).await {
            Ok(geo) => return Ok(geo),
            Err(error) => errors.push(error.to_string()),
        }
    }
    bail!("无法验证当前出口归属地：{}", errors.join("; "))
}

pub async fn check_direct_exit() -> Result<GeoInfo> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(12))
        .user_agent("PinRoute/0.1")
        .build()?;
    let mut errors = Vec::new();
    for provider in providers() {
        match query_provider(&client, &provider).await {
            Ok(geo) => return Ok(geo),
            Err(error) => errors.push(error.to_string()),
        }
    }
    bail!("无法检测当前系统网络出口：{}", errors.join("; "))
}
