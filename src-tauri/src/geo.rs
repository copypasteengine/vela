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

/// Recheck the exit with the same geographic source when possible. An IP-only
/// endpoint can use a different egress pool from the geographic endpoint, so
/// comparing those responses cannot establish that this node changed.
pub async fn probe_node_incremental(probe: &ProbeRoute, node: &ManagedNode) -> ProbeResult {
    probe_with_providers(probe, node, &providers()).await
}

pub async fn probe_node(probe: &ProbeRoute, node: &ManagedNode) -> ProbeResult {
    probe_with_providers(probe, node, &providers()).await
}

enum ProviderError {
    Transport(String),
    Protocol(String),
}

impl ProviderError {
    fn message(&self) -> &str {
        match self {
            Self::Transport(msg) | Self::Protocol(msg) => msg,
        }
    }
}

async fn probe_with_providers(
    probe: &ProbeRoute,
    node: &ManagedNode,
    providers: &[Provider],
) -> ProbeResult {
    if let Err(error) = probe.select_global(&node.name).await {
        return ProbeResult {
            geo: None,
            latency_ms: None,
            error: Some(error.to_string()),
        };
    }
    let client = match probe.proxied_client() {
        Ok(client) => client,
        Err(error) => {
            return ProbeResult {
                geo: None,
                latency_ms: None,
                error: Some(format!("创建探测连接失败：{error}")),
            };
        }
    };
    let mut ordered = providers.iter().collect::<Vec<_>>();
    let previous_source = node.geo.as_ref().map(|g| g.source.as_str());
    ordered.sort_by_key(|provider| previous_source != Some(provider.name));
    let started = Instant::now();
    let Some((first_provider, rest)) = ordered.split_first() else {
        return ProbeResult {
            geo: None,
            latency_ms: None,
            error: Some("缺少归属地检测服务".into()),
        };
    };
    // Run core delay check alongside the first GeoIP provider so a dead proxy
    // can be detected immediately without waiting through 5 sequential timeouts.
    let (latency, first_result) = tokio::join!(
        probe.delay(&node.name),
        query_provider_detailed(&client, first_provider)
    );
    let mut errors = Vec::new();
    let geo = match first_result {
        Ok(geo) => Some(geo),
        Err(err) => {
            let mut transport_failures = usize::from(
                first_provider.url.starts_with("https://")
                    && matches!(err, ProviderError::Transport(_)),
            );
            errors.push(err.message().to_string());
            let mut found = None;
            for provider in rest {
                // Only abort the remaining providers after latency failed AND
                // two separate HTTPS endpoints hit transport errors, so a single
                // blocked GeoIP host (or blocked gstatic.com) tries fallbacks.
                if latency.is_err() && transport_failures >= 2 {
                    break;
                }
                match query_provider_detailed(&client, provider).await {
                    Ok(geo) => {
                        found = Some(geo);
                        break;
                    }
                    Err(err) => {
                        if provider.url.starts_with("https://")
                            && matches!(err, ProviderError::Transport(_))
                        {
                            transport_failures += 1;
                        }
                        errors.push(err.message().to_string());
                    }
                }
            }
            found
        }
    };
    let elapsed = started.elapsed();
    let error = geo.is_none().then(|| summarize_provider_errors("", &errors));
    ProbeResult {
        geo,
        latency_ms: Some(
            latency.unwrap_or_else(|_| elapsed.as_millis().min(u32::MAX as u128) as u32),
        ),
        error,
    }
}

struct Provider {
    name: &'static str,
    url: &'static str,
    parse: fn(&Value, &'static str) -> Result<GeoInfo>,
}

fn providers() -> [Provider; 5] {
    [
        Provider {
            name: "ip.sb",
            url: "https://api.ip.sb/geoip",
            parse: parse_ipsb,
        },
        Provider {
            name: "geojs.io",
            url: "https://get.geojs.io/v1/ip/geo.json",
            parse: parse_geojs,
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
        Provider {
            name: "country.is",
            url: "https://api.country.is/",
            parse: parse_countryis,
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
                if request.lines().next().unwrap().contains("/other-geo") {
                    return http_response(
                        "200 OK",
                        "",
                        br#"{"ip":"192.0.2.99","country_code":"DE"}"#,
                    );
                }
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
        let providers = [
            Provider {
                // This reachable endpoint deliberately reports another exit. The
                // cached source must take precedence over the fallback order.
                name: "other-source",
                url: "http://lookup.example/other-geo",
                parse: parse_ipsb,
            },
            Provider {
                name: "fixture",
                url: "http://lookup.example/geo",
                parse: parse_ipsb,
            },
        ];
        for round in 1..=3 {
            let results = futures_util::future::join_all(
                routes
                    .iter()
                    .zip(&nodes)
                    .map(|(route, node)| probe_with_providers(route, node, &providers)),
            )
            .await;
            for (i, result) in results.into_iter().enumerate() {
                assert!(result.geo.is_some(), "lane {i}: {:?}", result.error);
                assert_eq!(result.geo.unwrap().ip, format!("203.0.113.{}", i + 1));
                assert_eq!(
                    lookups[i].load(Ordering::SeqCst),
                    round,
                    "each scheduled check refreshes country from the same source"
                );
            }
        }
        *exits[1].lock().unwrap() = ("198.51.100.22".into(), "JP".into());
        let changed = probe_with_providers(&routes[1], &nodes[1], &providers).await;
        let changed = changed.geo.expect("changed exit must be queried again");
        assert_eq!(
            (&*changed.ip, &*changed.country_code),
            ("198.51.100.22", "JP")
        );
        assert_eq!(lookups[1].load(Ordering::SeqCst), 4);
        exits[0].lock().unwrap().1 = "CA".into();
        let stale = probe_with_providers(&routes[0], &nodes[0], &providers).await;
        assert_eq!(
            stale.geo.unwrap().country_code,
            "CA",
            "same IP can have corrected geography; never reuse cached country blindly"
        );
        assert_eq!(
            lookups[0].load(Ordering::SeqCst),
            4,
            "same IP does not cache country data forever"
        );
        core.stop().await;
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core and local sockets"]
    async fn single_lane_sequential_keepalive_probes_do_not_bleed_exit_country() {
        let dir = TestDir::new();
        let keepalive = |ip: &'static str, code: &'static str| {
            let body = serde_json::json!({"ip": ip, "country_code": code}).to_string();
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                body.len(),
                body
            )
            .into_bytes()
        };
        let us_fixture = HttpFixture::new(move |_| keepalive("203.0.113.10", "US")).await;
        let jp_fixture = HttpFixture::new(move |_| keepalive("198.51.100.20", "JP")).await;
        let dead_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_port = dead_listener.local_addr().unwrap().port();
        drop(dead_listener);

        let make_node = |name: &str, port: u16| {
            let proxy = serde_yaml::from_str(&format!(
                "name: {name}\ntype: http\nserver: 127.0.0.1\nport: {port}\n"
            ))
            .unwrap();
            crate::nodes::build_manual_node(crate::manual::parsed_from_config(proxy).unwrap(), &[], None)
        };
        let nodes = vec![
            make_node("US-KeepAlive", us_fixture.port),
            make_node("JP-KeepAlive", jp_fixture.port),
            make_node("Dead-Node", dead_port),
        ];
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
        let binary = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        let (core, routes) = ProbeCore::start_parallel(&binary, dir.path(), &yaml, ports, 1)
            .await
            .unwrap();
        let providers = [Provider {
            name: "fixture",
            url: "http://lookup.example/geo",
            parse: parse_ipsb,
        }];

        let us = probe_with_providers(&routes[0], &nodes[0], &providers).await;
        let us_geo = us.geo.expect("US node should succeed");
        assert_eq!((us_geo.ip.as_str(), us_geo.country_code.as_str()), ("203.0.113.10", "US"));

        let jp = probe_with_providers(&routes[0], &nodes[1], &providers).await;
        let jp_geo = jp.geo.expect("JP node should succeed");
        assert_eq!(
            (jp_geo.ip.as_str(), jp_geo.country_code.as_str()),
            ("198.51.100.20", "JP"),
            "JP node must not inherit US keep-alive tunnel"
        );

        let dead = probe_with_providers(&routes[0], &nodes[2], &providers).await;
        assert!(
            dead.geo.is_none(),
            "dead node must fail instead of borrowing previous keep-alive tunnel: {:?}",
            dead.geo
        );

        core.stop().await;
    }

    #[test]
    fn fallback_providers_parse_geojs_and_countryis_responses() {
        let geojs = parse_geojs(
            &serde_json::json!({
                "ip": "190.103.177.131",
                "country_code": "ar",
                "country": "Argentina",
                "city": "Córdoba",
                "region": "Cordoba",
                "asn": 263812,
                "organization": "AS263812 SONDATECH S.A.S.",
                "organization_name": "SONDATECH S.A.S."
            }),
            "geojs.io",
        )
        .unwrap();
        assert_eq!(geojs.ip, "190.103.177.131");
        assert_eq!(geojs.country_code, "AR");
        assert_eq!(geojs.country, "Argentina");
        assert_eq!(geojs.city.as_deref(), Some("Córdoba"));
        assert_eq!(geojs.region.as_deref(), Some("Cordoba"));
        assert_eq!(geojs.asn, Some(263812));
        assert_eq!(geojs.organization.as_deref(), Some("SONDATECH S.A.S."));
        assert_eq!(geojs.source, "geojs.io");

        let countryis = parse_countryis(
            &serde_json::json!({
                "ip": "45.142.247.98",
                "country": "de"
            }),
            "country.is",
        )
        .unwrap();
        assert_eq!(countryis.ip, "45.142.247.98");
        assert_eq!(countryis.country_code, "DE");
        assert_eq!(countryis.country, "DE");
        assert_eq!(countryis.source, "country.is");
    }

    #[test]
    fn summarizes_provider_errors_concisely_without_raw_urls() {
        let same = vec![
            "ip.sb 无法连接".to_string(),
            "geojs.io 无法连接".to_string(),
            "ipinfo.io 无法连接".to_string(),
            "ipwho.is 无法连接".to_string(),
            "country.is 无法连接".to_string(),
        ];
        let collapsed = summarize_provider_errors("无法验证当前出口归属地", &same);
        assert_eq!(
            collapsed,
            "无法验证当前出口归属地（已尝试 5 个检测服务，均无法连接，请检查当前网络或节点）"
        );
        assert!(!collapsed.contains("https://"));

        let empty_prefix = summarize_provider_errors("", &same);
        assert_eq!(
            empty_prefix,
            "已尝试 5 个检测服务，均无法连接，请检查当前网络或节点"
        );

        let mixed_two = vec![
            "ip.sb 连接超时".to_string(),
            "geojs.io 返回 HTTP 503".to_string(),
        ];
        assert_eq!(
            summarize_provider_errors("无法验证当前出口归属地", &mixed_two),
            "无法验证当前出口归属地：ip.sb 连接超时；geojs.io 返回 HTTP 503"
        );

        let mixed_many = vec![
            "ip.sb 连接超时".to_string(),
            "geojs.io 返回 HTTP 503".to_string(),
            "ipinfo.io 无法连接".to_string(),
            "ipwho.is 返回数据格式异常".to_string(),
        ];
        assert_eq!(
            summarize_provider_errors("无法验证当前出口归属地", &mixed_many),
            "无法验证当前出口归属地：ip.sb 连接超时；geojs.io 返回 HTTP 503 等 4 个服务均失败"
        );
        assert_eq!(
            summarize_provider_errors("", &mixed_many),
            "ip.sb 连接超时；geojs.io 返回 HTTP 503 等 4 个服务均失败"
        );
        assert_eq!(
            summarize_provider_errors("无法检测当前系统网络出口", &[]),
            "无法检测当前系统网络出口"
        );
    }
}

fn summarize_reqwest_error(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "连接超时"
    } else if error.is_connect() {
        "无法连接"
    } else if error.is_decode() || error.is_body() {
        "响应异常"
    } else {
        "请求失败"
    }
}

fn summarize_provider_errors(prefix: &str, errors: &[String]) -> String {
    if errors.is_empty() {
        return prefix.to_string();
    }
    if errors.len() > 1 {
        let reasons: Vec<Option<&str>> = errors
            .iter()
            .map(|entry| {
                entry
                    .split_once(' ')
                    .map(|(_, reason)| reason.trim())
                    .filter(|r| !r.is_empty())
            })
            .collect();
        if let Some(Some(first_reason)) = reasons.first() {
            if reasons.iter().all(|r| *r == Some(*first_reason)) {
                return if prefix.is_empty() {
                    format!(
                        "已尝试 {} 个检测服务，均{first_reason}，请检查当前网络或节点",
                        errors.len()
                    )
                } else {
                    format!(
                        "{prefix}（已尝试 {} 个检测服务，均{first_reason}，请检查当前网络或节点）",
                        errors.len()
                    )
                };
            }
        }
    }
    let detail = if errors.len() <= 2 {
        errors.join("；")
    } else {
        format!("{} 等 {} 个服务均失败", errors[..2].join("；"), errors.len())
    };
    if prefix.is_empty() {
        detail
    } else {
        format!("{prefix}：{detail}")
    }
}

async fn query_provider_detailed(
    client: &reqwest::Client,
    provider: &Provider,
) -> std::result::Result<GeoInfo, ProviderError> {
    let response = client
        .get(provider.url)
        .timeout(Duration::from_secs(7))
        .send()
        .await
        .map_err(|error| {
            ProviderError::Transport(format!(
                "{} {}",
                provider.name,
                summarize_reqwest_error(&error)
            ))
        })?;
    if !response.status().is_success() {
        return Err(ProviderError::Protocol(format!(
            "{} 返回 HTTP {}",
            provider.name,
            response.status()
        )));
    }
    let bytes = crate::http::limited_body(response, 1024 * 1024)
        .await
        .map_err(|error| ProviderError::Transport(error.to_string()))?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| {
        ProviderError::Protocol(format!("{} 返回数据格式异常", provider.name))
    })?;
    (provider.parse)(&value, provider.name).map_err(|error| ProviderError::Protocol(error.to_string()))
}

async fn query_provider(client: &reqwest::Client, provider: &Provider) -> Result<GeoInfo> {
    query_provider_detailed(client, provider)
        .await
        .map_err(|err| anyhow!("{}", err.message()))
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

fn parse_geojs(value: &Value, source: &'static str) -> Result<GeoInfo> {
    let ip = string_field(value, "ip").ok_or_else(|| anyhow!("geojs.io 缺少 IP"))?;
    let country_code = string_field(value, "country_code")
        .ok_or_else(|| anyhow!("geojs.io 缺少国家代码"))?
        .to_ascii_uppercase();
    let country = string_field(value, "country").unwrap_or_else(|| country_code.clone());
    let city = string_field(value, "city");
    let region = string_field(value, "region");
    let asn = value.get("asn").and_then(parse_asn);
    let organization = string_field(value, "organization_name")
        .filter(|value| !value.eq_ignore_ascii_case("unknown"))
        .or_else(|| {
            string_field(value, "organization")
                .filter(|value| !value.eq_ignore_ascii_case("unknown"))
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

fn parse_countryis(value: &Value, source: &'static str) -> Result<GeoInfo> {
    let ip = string_field(value, "ip").ok_or_else(|| anyhow!("country.is 缺少 IP"))?;
    let country_code = string_field(value, "country")
        .ok_or_else(|| anyhow!("country.is 缺少国家代码"))?
        .to_ascii_uppercase();
    geo_from(
        ip,
        country_code.clone(),
        country_code,
        None,
        None,
        None,
        None,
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

pub async fn check_exit_via_proxy(
    proxy_url: &str,
    previous_source: Option<&str>,
) -> Result<GeoInfo> {
    let proxy = reqwest::Proxy::all(proxy_url)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .proxy(proxy)
        .pool_max_idle_per_host(0)
        .timeout(Duration::from_secs(14))
        .user_agent("Vela/0.1")
        .build()?;
    let mut errors = Vec::new();
    let mut providers = providers();
    providers.sort_by_key(|provider| previous_source != Some(provider.name));
    for provider in providers {
        match query_provider(&client, &provider).await {
            Ok(geo) => return Ok(geo),
            Err(error) => errors.push(error.to_string()),
        }
    }
    bail!(
        "{}",
        summarize_provider_errors("无法验证当前出口归属地", &errors)
    )
}

pub async fn check_direct_exit() -> Result<GeoInfo> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .timeout(Duration::from_secs(12))
        .user_agent("Vela/0.1")
        .build()?;
    let mut errors = Vec::new();
    for provider in providers() {
        match query_provider(&client, &provider).await {
            Ok(geo) => return Ok(geo),
            Err(error) => errors.push(error.to_string()),
        }
    }
    bail!(
        "{}",
        summarize_provider_errors("无法检测当前系统网络出口", &errors)
    )
}
