use anyhow::{Result, anyhow, bail};
use chrono::Utc;
use serde_json::Value;
use std::time::{Duration, Instant};

use crate::core::ProbeRoute;
use crate::models::{GeoInfo, ManagedNode};

pub struct ProbeResult {
    pub geo: Option<GeoInfo>,
    pub latency_ms: Option<u32>,
    pub error: Option<String>,
}

/// The configuration and DNS name can be unchanged while the real public exit
/// rotates. Send a new request through Mihomo before reusing location metadata.
pub async fn probe_node_incremental<F: std::future::Future<Output = ()>>(
    probe: &ProbeRoute,
    node: &ManagedNode,
    on_change: impl FnOnce() -> F,
) -> ProbeResult {
    probe_incremental_with(
        probe,
        node,
        &["https://api.ipify.org", "https://api.ip.sb/ip"],
        &providers(),
        on_change,
    )
    .await
}

async fn probe_incremental_with<F: std::future::Future<Output = ()>>(
    probe: &ProbeRoute,
    node: &ManagedNode,
    ip_urls: &[&str],
    providers: &[Provider],
    on_change: impl FnOnce() -> F,
) -> ProbeResult {
    let mut on_change = Some(on_change);
    if let Some(previous) = &node.geo {
        if (0..24).contains(
            &Utc::now()
                .signed_duration_since(previous.checked_at)
                .num_hours(),
        ) {
            if let Ok(client) = probe.proxied_client() {
                if probe.select_global(&node.name).await.is_ok() {
                    let started = Instant::now();
                    for url in ip_urls {
                        let result = async {
                            let response = client
                                .get(*url)
                                .timeout(Duration::from_secs(8))
                                .send()
                                .await?
                                .error_for_status()?;
                            let bytes = crate::http::limited_body(response, 1024).await?;
                            let ip = std::str::from_utf8(&bytes)?
                                .trim()
                                .parse::<std::net::IpAddr>()?;
                            Ok::<_, anyhow::Error>(ip)
                        }
                        .await;
                        if let Ok(ip) = result {
                            if previous.ip.parse::<std::net::IpAddr>().ok() == Some(ip) {
                                return ProbeResult {
                                    geo: Some(previous.clone()),
                                    latency_ms: Some(
                                        started.elapsed().as_millis().min(u32::MAX as u128) as u32,
                                    ),
                                    error: None,
                                };
                            }
                            if let Some(notify) = on_change.take() {
                                notify().await;
                            }
                            break;
                        }
                    }
                }
            }
        }
    }
    probe_with_providers(probe, node, providers).await
}

pub async fn probe_node(probe: &ProbeRoute, node: &ManagedNode) -> ProbeResult {
    probe_with_providers(probe, node, &providers()).await
}

async fn probe_with_providers(
    probe: &ProbeRoute,
    node: &ManagedNode,
    providers: &[Provider],
) -> ProbeResult {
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
    for provider in providers {
        match query_provider(&client, provider).await {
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

#[cfg(test)]
mod incremental_tests {
    use super::*;
    use crate::{
        core::{ProbeCore, ProbePorts},
        test_support::{HttpFixture, TestDir, http_response},
    };
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core and local sockets"]
    async fn parallel_mihomo_routes_do_not_cross_and_same_hostname_exit_rotation_is_detected() {
        let dir = TestDir::new();
        let mut fixtures = Vec::new();
        let mut exits = Vec::new();
        let mut lookups = Vec::new();
        let mut nodes = Vec::new();
        for i in 0..4 {
            let exit = Arc::new(Mutex::new((
                format!("203.0.113.{}", i + 1),
                "US".to_owned(),
            )));
            let queries = Arc::new(AtomicUsize::new(0));
            let (e, q) = (exit.clone(), queries.clone());
            let fixture = HttpFixture::new(move |request| {
                if request.starts_with("CONNECT") {
                    return http_response("502 Bad Gateway", "", b"test has no TLS target");
                }
                let (ip, country) = e.lock().unwrap().clone();
                if request.lines().next().unwrap().contains("/geo") {
                    q.fetch_add(1, Ordering::SeqCst);
                    http_response(
                        "200 OK",
                        "",
                        serde_json::json!({"ip":ip,"country_code":country})
                            .to_string()
                            .as_bytes(),
                    )
                } else {
                    http_response("200 OK", "", ip.as_bytes())
                }
            })
            .await;
            let proxy = serde_yaml::from_str(&format!(
                "name: Lane-{i}\ntype: http\nserver: unchanged.vendor.example\nport: {}\n",
                fixture.port
            ))
            .unwrap();
            let mut node = crate::nodes::build_manual_node(
                crate::manual::parsed_from_config(proxy).unwrap(),
                &nodes,
                None,
            );
            node.geo = Some(
                geo_from(
                    format!("203.0.113.{}", i + 1),
                    "US".into(),
                    "US".into(),
                    None,
                    None,
                    None,
                    None,
                    "fixture",
                )
                .unwrap(),
            );
            nodes.push(node);
            fixtures.push(fixture);
            exits.push(exit);
            lookups.push(queries);
        }
        let state = crate::models::StoredState {
            nodes: nodes.clone(),
            ..Default::default()
        };
        let ports = ProbePorts::allocate().unwrap();
        let yaml = crate::config::build_probe_config(
            &state,
            ports.proxy_port,
            ports.controller_port,
            &ports.secret,
            dir.path(),
        )
        .unwrap();
        let mut yaml: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        // The production DNS path is still Mihomo's; the fixture maps the stable
        // vendor hostname locally while its public exit changes behind it.
        yaml["hosts"] = serde_yaml::from_str("unchanged.vendor.example: 127.0.0.1").unwrap();
        let binary = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        let (core, routes) = ProbeCore::start_parallel(
            &binary,
            dir.path(),
            &serde_yaml::to_string(&yaml).unwrap(),
            ports,
            4,
        )
        .await
        .unwrap();
        let providers = [Provider {
            name: "fixture",
            url: "http://lookup.example/geo",
            parse: parse_ipsb,
        }];
        for _ in 0..3 {
            let results =
                futures_util::future::join_all(routes.iter().zip(&nodes).map(|(route, node)| {
                    probe_incremental_with(
                        route,
                        node,
                        &["http://lookup.example/ip"],
                        &providers,
                        || async {},
                    )
                }))
                .await;
            for (i, result) in results.into_iter().enumerate() {
                assert!(result.geo.is_some(), "lane {i}: {:?}", result.error);
                assert_eq!(result.geo.unwrap().ip, format!("203.0.113.{}", i + 1));
                assert_eq!(
                    lookups[i].load(Ordering::SeqCst),
                    0,
                    "unchanged exit should reuse metadata"
                );
            }
        }
        *exits[1].lock().unwrap() = ("198.51.100.22".into(), "JP".into());
        let notifications = AtomicUsize::new(0);
        let changed = probe_incremental_with(
            &routes[1],
            &nodes[1],
            &["http://lookup.example/ip"],
            &providers,
            || async {
                assert_eq!(
                    lookups[1].load(Ordering::SeqCst),
                    0,
                    "quarantine must precede country lookup"
                );
                notifications.fetch_add(1, Ordering::SeqCst);
            },
        )
        .await;
        let changed = changed.geo.expect("changed exit must be queried again");
        assert_eq!(
            (&*changed.ip, &*changed.country_code),
            ("198.51.100.22", "JP")
        );
        assert_eq!(lookups[1].load(Ordering::SeqCst), 1);
        assert_eq!(notifications.load(Ordering::SeqCst), 1);
        nodes[0].geo.as_mut().unwrap().checked_at = Utc::now() - chrono::Duration::hours(25);
        let stale = probe_incremental_with(
            &routes[0],
            &nodes[0],
            &["http://lookup.example/ip"],
            &providers,
            || async {},
        )
        .await;
        assert!(stale.geo.is_some());
        assert_eq!(
            lookups[0].load(Ordering::SeqCst),
            1,
            "same IP does not cache country data forever"
        );
        core.stop().await;
    }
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
    let bytes = crate::http::limited_body(response, 1024 * 1024).await?;
    let value: Value = serde_json::from_slice(&bytes)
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
    if ip.trim().parse::<std::net::IpAddr>().is_err()
        || country_code.len() != 2
        || !country_code.bytes().all(|c| c.is_ascii_alphabetic())
    {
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
        .no_proxy()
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
