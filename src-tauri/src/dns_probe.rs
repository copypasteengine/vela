use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};

const DOMAIN: &str = "example.com";
pub const DEFAULT_DOMAIN: &str = DOMAIN;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeBindTarget {
    pub interface: String,
    pub ipv4: Option<std::net::Ipv4Addr>,
    pub ipv6: Option<std::net::Ipv6Addr>,
}

impl ProbeBindTarget {
    pub fn local_addr_for(&self, server_is_ipv4: bool) -> Result<IpAddr> {
        if server_is_ipv4 {
            self.ipv4
                .map(IpAddr::V4)
                .ok_or_else(|| anyhow::anyhow!("绑定网卡「{}」缺少可用 IPv4 地址", self.interface))
        } else {
            self.ipv6
                .map(IpAddr::V6)
                .ok_or_else(|| anyhow::anyhow!("绑定网卡「{}」缺少可用 IPv6 地址", self.interface))
        }
    }

    fn should_skip_for_addr(&self, server_ip: IpAddr) -> bool {
        server_ip.is_loopback()
            && !self
                .local_addr_for(server_ip.is_ipv4())
                .is_ok_and(|local| local.is_loopback())
    }
}
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub enum RecordType {
    #[default]
    A,
    AAAA,
}
impl RecordType {
    fn code(self) -> u16 {
        match self {
            Self::A => 1,
            Self::AAAA => 28,
        }
    }
    fn matches(self, ip: IpAddr) -> bool {
        match self {
            Self::A => ip.is_ipv4(),
            Self::AAAA => ip.is_ipv6(),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::A => "A / IPv4",
            Self::AAAA => "AAAA / IPv6",
        }
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DnsTestResult {
    pub record_type: RecordType,
    pub kind: String,
    pub server: String,
    pub domain: String,
    pub elapsed_ms: u64,
    pub addresses: Vec<String>,
    pub error: Option<String>,
    pub matched_rule: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bound_interface: Option<String>,
}

fn query(name: &str, kind: u16) -> Result<Vec<u8>> {
    let id = uuid::Uuid::new_v4();
    let mut bytes = vec![
        id.as_bytes()[0],
        id.as_bytes()[1],
        1,
        0,
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        0,
    ];
    ensure!(name.len() <= 253, "DNS 域名过长");
    for label in name.trim_end_matches('.').split('.') {
        ensure!(
            !label.is_empty() && label.len() <= 63 && label.is_ascii(),
            "DNS 域名无效"
        );
        bytes.push(label.len() as u8);
        bytes.extend_from_slice(label.as_bytes());
    }
    bytes.push(0);
    bytes.extend_from_slice(&kind.to_be_bytes());
    bytes.extend_from_slice(&[0, 1]);
    Ok(bytes)
}
fn word(bytes: &[u8], pos: usize) -> Result<u16> {
    let value = bytes.get(pos..pos + 2).context("DNS 响应不完整")?;
    Ok(u16::from_be_bytes([value[0], value[1]]))
}
fn name(bytes: &[u8], pos: &mut usize) -> Result<String> {
    let mut cursor = *pos;
    let mut jumped = false;
    let mut labels = Vec::new();
    for _ in 0..128 {
        let size = *bytes.get(cursor).context("DNS 名称越界")?;
        if size & 0xc0 == 0xc0 {
            let next = word(bytes, cursor)? as usize & 0x3fff;
            ensure!(next < cursor, "DNS 名称指针无效");
            if !jumped {
                *pos = cursor + 2;
                jumped = true;
            }
            cursor = next;
            continue;
        }
        ensure!(size <= 63, "DNS 标签无效");
        cursor += 1;
        if size == 0 {
            if !jumped {
                *pos = cursor;
            }
            return Ok(labels.join(".").to_ascii_lowercase());
        }
        let label = bytes
            .get(cursor..cursor + size as usize)
            .context("DNS 标签越界")?;
        labels.push(std::str::from_utf8(label)?.to_owned());
        ensure!(
            labels.iter().map(String::len).sum::<usize>() + labels.len() <= 254,
            "DNS 名称过长"
        );
        cursor += size as usize;
    }
    bail!("DNS 名称指针过多")
}
fn answers(bytes: &[u8], request: &[u8]) -> Result<Vec<IpAddr>> {
    ensure!(
        bytes.len() >= 12 && bytes[..2] == request[..2],
        "DNS 响应编号不匹配"
    );
    let flags = word(bytes, 2)?;
    ensure!(flags & 0xf800 == 0x8000, "收到无效的 DNS 响应");
    ensure!(flags & 0x0200 == 0, "DNS 响应被截断，无法验证完整解析结果");
    ensure!(flags & 0xf == 0, "DNS 服务返回错误码 {}", flags & 0xf);
    ensure!(word(bytes, 4)? == 1, "DNS 响应问题数量不匹配");
    let mut expected_pos = 12;
    let expected = name(request, &mut expected_pos)?;
    let mut pos = 12;
    let actual = name(bytes, &mut pos)?;
    ensure!(
        actual == expected
            && word(bytes, pos)? == word(request, expected_pos)?
            && word(bytes, pos + 2)? == 1,
        "DNS 响应问题不匹配"
    );
    let expected_kind = word(request, expected_pos)?;
    pos += 4;
    let count = word(bytes, 6)? as usize;
    ensure!(count <= 2048, "DNS 响应记录过多");
    let mut aliases = Vec::new();
    let mut records = Vec::new();
    for _ in 0..count {
        let owner = name(bytes, &mut pos)?;
        let kind = word(bytes, pos)?;
        let class = word(bytes, pos + 2)?;
        let size = word(bytes, pos + 8)? as usize;
        pos += 10;
        let data = bytes.get(pos..pos + size).context("DNS 记录越界")?;
        if class == 1 {
            if kind == 5 {
                let mut end = pos;
                let alias = name(bytes, &mut end)?;
                ensure!(end == pos + size, "DNS 别名记录长度不匹配");
                aliases.push((owner.clone(), alias));
            }
            if kind == expected_kind {
                let address = match (kind, data.len()) {
                    (1, 4) => Some(IpAddr::from(<[u8; 4]>::try_from(data).unwrap())),
                    (28, 16) => Some(IpAddr::from(<[u8; 16]>::try_from(data).unwrap())),
                    _ => None,
                };
                if let Some(ip) = address {
                    records.push((owner, ip));
                }
            }
        }
        pos += size;
    }
    let mut accepted = std::collections::HashSet::from([expected]);
    for _ in 0..aliases.len() {
        let before = accepted.len();
        for (owner, alias) in &aliases {
            if accepted.contains(owner) {
                accepted.insert(alias.clone());
            }
        }
        if accepted.len() == before {
            break;
        }
    }
    let mut result = records
        .into_iter()
        .filter(|(owner, _)| accepted.contains(owner))
        .map(|(_, ip)| ip)
        .collect::<Vec<_>>();
    result.sort();
    result.dedup();
    Ok(result)
}
async fn udp(
    server: SocketAddr,
    domain: &str,
    kind: u16,
    bind: Option<&ProbeBindTarget>,
) -> Result<Vec<IpAddr>> {
    let effective_bind = bind.filter(|target| !target.should_skip_for_addr(server.ip()));
    let bind_addr = if let Some(target) = effective_bind {
        SocketAddr::new(target.local_addr_for(server.is_ipv4())?, 0)
    } else if server.is_ipv4() {
        "0.0.0.0:0".parse()?
    } else {
        "[::]:0".parse()?
    };
    tokio::time::timeout(Duration::from_secs(3), async {
        let socket = tokio::net::UdpSocket::bind(bind_addr).await?;
        socket.connect(server).await?;
        let request = query(domain, kind)?;
        socket.send(&request).await?;
        let mut response = vec![0; 65535];
        let count = socket.recv(&mut response).await?;
        answers(&response[..count], &request)
    })
    .await
    .context("引导 DNS 查询超时（3 秒）")?
}
async fn doh(
    client: &reqwest::Client,
    url: &url::Url,
    domain: &str,
    record_type: RecordType,
) -> Result<Vec<IpAddr>> {
    let request = query(domain, record_type.code())?;
    let mut response = client
        .post(url.clone())
        .header("Content-Type", "application/dns-message")
        .header("Accept", "application/dns-message")
        .body(request.clone())
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                anyhow::anyhow!("HTTPS DNS 查询超时")
            } else {
                anyhow::anyhow!("HTTPS DNS 连接失败，请检查网络与证书")
            }
        })?;
    ensure!(
        response.status().is_success(),
        "HTTPS DNS 返回 HTTP {}",
        response.status()
    );
    ensure!(
        response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/dns-message")),
        "服务未返回 DNS 报文"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("HTTPS DNS 响应中断"))?
    {
        ensure!(bytes.len() + chunk.len() <= 65535, "DNS 响应过大");
        bytes.extend_from_slice(&chunk);
    }
    answers(&bytes, &request)
}
async fn upstream(
    server: &str,
    bootstrap: &[String],
    domain: &str,
    record_type: RecordType,
    bind: Option<&ProbeBindTarget>,
) -> Result<Vec<IpAddr>> {
    let url = url::Url::parse(server)?;
    let host = url.host_str().context("DNS 服务缺少域名")?;
    let mut client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8));
    match url.host() {
        Some(url::Host::Domain(_)) => {
            let mut tasks = tokio::task::JoinSet::new();
            for ip in bootstrap {
                for kind in [1, 28] {
                    let server = SocketAddr::new(ip.parse()?, 53);
                    let host = host.to_owned();
                    let bind = bind.cloned();
                    tasks.spawn(async move { udp(server, &host, kind, bind.as_ref()).await });
                }
            }
            let mut addresses = Vec::new();
            while let Some(result) = tasks.join_next().await {
                if let Ok(Ok(ips)) = result {
                    addresses.extend(ips);
                    if !addresses.is_empty() {
                        // One working bootstrap answer is enough; do not let an
                        // unreachable secondary server add its full timeout to
                        // every DoH measurement.
                        tasks.abort_all();
                        break;
                    }
                }
            }
            addresses.sort();
            addresses.dedup();
            ensure!(
                !addresses.is_empty(),
                "指定的引导 DNS 无法解析此 HTTPS DNS 服务域名"
            );
            if let Some(target) =
                bind.filter(|target| !addresses.iter().all(|ip| target.should_skip_for_addr(*ip)))
            {
                let compatible: Vec<IpAddr> = addresses
                    .iter()
                    .copied()
                    .filter(|ip| {
                        if ip.is_ipv4() {
                            target.ipv4.is_some()
                        } else {
                            target.ipv6.is_some()
                        }
                    })
                    .collect();
                ensure!(
                    !compatible.is_empty(),
                    "绑定网卡「{}」缺少与目标地址匹配的 IP 地址族",
                    target.interface
                );
                let local_ip = target.local_addr_for(compatible[0].is_ipv4())?;
                addresses = compatible
                    .into_iter()
                    .filter(|ip| ip.is_ipv4() == local_ip.is_ipv4())
                    .collect();
                client = client.local_address(local_ip);
            }
            let sockets = addresses
                .into_iter()
                .map(|ip| SocketAddr::new(ip, url.port_or_known_default().unwrap_or(443)))
                .collect::<Vec<_>>();
            client = client.resolve_to_addrs(host, &sockets);
        }
        Some(url::Host::Ipv4(ip)) => {
            if let Some(target) = bind.filter(|target| !target.should_skip_for_addr(IpAddr::V4(ip))) {
                client = client.local_address(target.local_addr_for(true)?);
            }
        }
        Some(url::Host::Ipv6(ip)) => {
            if let Some(target) = bind.filter(|target| !target.should_skip_for_addr(IpAddr::V6(ip))) {
                client = client.local_address(target.local_addr_for(false)?);
            }
        }
        None => {}
    }
    doh(&client.build()?, &url, domain, record_type).await
}
#[cfg(test)]
pub async fn test(
    preferences: crate::dns::DnsPreferences,
    domain: Option<String>,
) -> Result<Vec<DnsTestResult>> {
    test_record(preferences, domain, RecordType::A).await
}
#[cfg(test)]
pub async fn test_record(
    preferences: crate::dns::DnsPreferences,
    domain: Option<String>,
    record_type: RecordType,
) -> Result<Vec<DnsTestResult>> {
    test_record_with_bind(preferences, domain, record_type, None).await
}
pub async fn test_record_with_bind(
    mut preferences: crate::dns::DnsPreferences,
    domain: Option<String>,
    record_type: RecordType,
    bind: Option<ProbeBindTarget>,
) -> Result<Vec<DnsTestResult>> {
    preferences.normalize();
    preferences.validate()?;
    let domain = crate::dns::domain_pattern(domain.as_deref().unwrap_or(DOMAIN), false)?;
    if let Some(addresses) = preferences.host_for(&domain) {
        let addresses: Vec<String> = addresses
            .iter()
            .filter(|ip| ip.parse::<IpAddr>().is_ok_and(|ip| record_type.matches(ip)))
            .cloned()
            .collect();
        let error = addresses
            .is_empty()
            .then(|| format!("静态 hosts 中没有 {} 记录", record_type.label()));
        return Ok(vec![DnsTestResult {
            record_type,
            kind: "hosts".into(),
            server: "本机静态 hosts".into(),
            domain: domain.clone(),
            elapsed_ms: 0,
            addresses,
            error,
            matched_rule: Some(domain),
            bound_interface: None,
        }]);
    }
    let policy = preferences.policy_for(&domain);
    let matched_rule = policy.map(|(rule, _)| rule.to_owned());
    let has_bound_outbound = matched_rule
        .as_deref()
        .and_then(|rule| preferences.policy_outbound_for(rule))
        .is_some();
    let servers: Vec<(String, String)> = if let Some((_, servers)) = policy {
        servers
            .iter()
            .map(|server| {
                (
                    if server == "system" {
                        "system"
                    } else if server.starts_with("https://") {
                        "https"
                    } else {
                        "udp"
                    }
                    .into(),
                    server.clone(),
                )
            })
            .collect()
    } else {
        preferences
            .bootstrap
            .iter()
            .map(|s| ("bootstrap".into(), s.clone()))
            .chain(
                preferences
                    .upstreams
                    .iter()
                    .map(|s| ("https".into(), s.clone())),
            )
            .collect()
    };
    let mut tasks = tokio::task::JoinSet::new();
    for (index, (kind, server)) in servers.into_iter().enumerate() {
        let bootstrap = preferences.bootstrap.clone();
        let domain = domain.clone();
        let matched_rule = matched_rule.clone();
        let bind = bind.clone();
        tasks.spawn(async move {
            let start = Instant::now();
            let skip_bind_for_loopback = bind.as_ref().is_some_and(|target| match kind.as_str() {
                "bootstrap" | "udp" => crate::dns::resolver_address(&server)
                    .is_ok_and(|addr| target.should_skip_for_addr(addr.ip())),
                "system" => false,
                _ => url::Url::parse(&server).ok().is_some_and(|url| match url.host() {
                    Some(url::Host::Ipv4(ip)) => target.should_skip_for_addr(IpAddr::V4(ip)),
                    Some(url::Host::Ipv6(ip)) => target.should_skip_for_addr(IpAddr::V6(ip)),
                    Some(url::Host::Domain(host)) => {
                        host.eq_ignore_ascii_case("localhost")
                            && target.should_skip_for_addr(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
                    }
                    None => false,
                }),
            });
            let used_bind = (kind != "system" && !skip_bind_for_loopback)
                .then(|| bind.as_ref().map(|b| b.interface.clone()))
                .flatten();
            let result = tokio::time::timeout(Duration::from_secs(12), async {
                let mut result = match kind.as_str() {
                    "bootstrap" | "udp" => {
                        udp(
                            crate::dns::resolver_address(&server)?,
                            &domain,
                            record_type.code(),
                            bind.as_ref(),
                        )
                        .await?
                    }
                    "system" => tokio::net::lookup_host((domain.as_str(), 0))
                        .await?
                        .filter(|address| record_type.matches(address.ip()))
                        .map(|address| address.ip())
                        .collect(),
                    _ => upstream(&server, &bootstrap, &domain, record_type, bind.as_ref()).await?,
                };
                result.sort();
                result.dedup();
                ensure!(
                    !result.is_empty(),
                    "DNS 响应成功但没有返回测试域名的 {} 记录",
                    record_type.label()
                );
                Ok::<_, anyhow::Error>(result)
            })
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("DNS 测试超时（12 秒）")));
            let (addresses, error) = match result {
                Ok(ips) => (ips.iter().map(ToString::to_string).collect(), None),
                Err(e) => (
                    vec![],
                    Some(if has_bound_outbound && bind.is_none() {
                        format!("{e}（当前测试经由系统默认路由直连探测，未经过绑定的直连网卡出口）")
                    } else {
                        e.to_string()
                    }),
                ),
            };
            (
                index,
                DnsTestResult {
                    record_type,
                    kind,
                    server,
                    domain,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    addresses,
                    error,
                    matched_rule,
                    bound_interface: used_bind,
                },
            )
        });
    }
    let mut results = Vec::new();
    while let Some(result) = tasks.join_next().await {
        results.push(result?);
    }
    results.sort_by_key(|(index, _)| *index);
    Ok(results.into_iter().map(|(_, result)| result).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn response(request: &[u8]) -> Vec<u8> {
        let mut bytes = request.to_vec();
        bytes[2] = 0x81;
        bytes[3] = 0x80;
        bytes[7] = 1;
        bytes.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 192, 0, 2, 9]);
        bytes
    }
    struct DnsFixture {
        address: SocketAddr,
        task: tokio::task::JoinHandle<()>,
    }
    impl Drop for DnsFixture {
        fn drop(&mut self) {
            self.task.abort();
        }
    }
    impl DnsFixture {
        async fn new(last_octet: u8) -> Self {
            Self::with_ip([192, 0, 2, last_octet]).await
        }
        async fn with_ip(ip: [u8; 4]) -> Self {
            let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let address = socket.local_addr().unwrap();
            let task = tokio::spawn(async move {
                let mut bytes = [0; 4096];
                loop {
                    let (n, peer) = socket.recv_from(&mut bytes).await.unwrap();
                    let mut answer = response(&bytes[..n]);
                    let offset = answer.len() - 4;
                    answer[offset..].copy_from_slice(&ip);
                    socket.send_to(&answer, peer).await.unwrap();
                }
            });
            Self { address, task }
        }
    }

    #[tokio::test]
    async fn aaaa_uses_selected_type_for_hosts_and_real_udp_queries() {
        let mut prefs = crate::dns::DnsPreferences::default();
        prefs.hosts.insert(
            "nas.example".into(),
            vec!["192.0.2.1".into(), "fd00::1".into()],
        );
        let result = test_record(prefs.clone(), Some("nas.example".into()), RecordType::AAAA)
            .await
            .unwrap();
        assert_eq!(result[0].addresses, ["fd00::1"]);
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        prefs.policies.insert(
            "+.corp.example".into(),
            vec![socket.local_addr().unwrap().to_string()],
        );
        let fixture = tokio::spawn(async move {
            let mut bytes = [0; 512];
            let (n, peer) = socket.recv_from(&mut bytes).await.unwrap();
            assert_eq!(word(&bytes[..n], n - 4).unwrap(), 28);
            let mut answer = bytes[..n].to_vec();
            answer[2] = 0x81;
            answer[3] = 0x80;
            answer[7] = 1;
            answer.extend_from_slice(&[0xc0, 12, 0, 28, 0, 1, 0, 0, 0, 60, 0, 16]);
            answer.extend_from_slice(&"fd00::2".parse::<std::net::Ipv6Addr>().unwrap().octets());
            socket.send_to(&answer, peer).await.unwrap();
        });
        let result = test_record(prefs, Some("nas.corp.example".into()), RecordType::AAAA)
            .await
            .unwrap();
        fixture.await.unwrap();
        assert_eq!(result[0].addresses, ["fd00::2"]);
        assert_eq!(result[0].matched_rule.as_deref(), Some("+.corp.example"));
    }

    #[tokio::test]
    async fn domain_tests_use_hosts_or_private_policy_without_public_fallback() {
        let fixture = DnsFixture::new(9).await;
        let mut prefs = crate::dns::DnsPreferences::default();
        // These default services are deliberately unreachable; matching must not use them.
        prefs.bootstrap = vec!["127.0.0.1".into()];
        prefs.upstreams = vec!["https://127.0.0.1:1/dns-query".into()];
        prefs
            .policies
            .insert("+.corp.example".into(), vec![fixture.address.to_string()]);
        let results = test(prefs.clone(), Some("NAS.CORP.EXAMPLE.".into()))
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].addresses, ["192.0.2.9"]);
        assert_eq!(results[0].matched_rule.as_deref(), Some("+.corp.example"));
        prefs.hosts.insert(
            "nas.corp.example".into(),
            vec!["192.0.2.10".into(), "fd00::10".into()],
        );
        let results = test(prefs.clone(), Some("nas.corp.example".into()))
            .await
            .unwrap();
        assert_eq!(results[0].kind, "hosts");
        assert_eq!(results[0].addresses, ["192.0.2.10"]);
        drop(fixture);
        let results = test(prefs.clone(), Some("offline.corp.example".into()))
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].error.is_some());
        assert_eq!(results[0].matched_rule.as_deref(), Some("+.corp.example"));
        assert!(
            test(prefs, Some("https://invalid.example".into()))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    #[ignore = "requires prepared Mihomo"]
    async fn real_core_applies_private_dns_hosts_and_fake_ip_exclusions() {
        use crate::{
            core::{ProbeCore, ProbePorts},
            test_support::{self, TestDir},
        };
        let private = DnsFixture::new(9).await;
        let default = DnsFixture::new(20).await;
        let exact = DnsFixture::new(30).await;
        for probe in [false, true] {
            let dir = TestDir::new();
            let mut data = test_support::config();
            data.direct_only = true;
            data.dns.policies = [
                ("+.corp.example".into(), vec![private.address.to_string()]),
                ("*.corp.example".into(), vec![exact.address.to_string()]),
                (
                    "exact.corp.example".into(),
                    vec![default.address.to_string()],
                ),
            ]
            .into();
            data.dns
                .hosts
                .insert("nas.corp.example".into(), vec!["192.0.2.10".into()]);
            data.dns.fake_ip_filter = vec!["+.device.example".into()];
            let app = test_support::app(dir.path(), data.clone());
            let ports = ProbePorts::allocate().unwrap();
            let yaml = if probe {
                crate::config::build_probe_config(
                    &data,
                    ports.proxy_port,
                    ports.controller_port,
                    &ports.secret,
                    dir.path(),
                )
                .unwrap()
            } else {
                let exit = loop {
                    let candidate = crate::core::allocate_local_port(ports.proxy_port).unwrap();
                    if candidate != ports.controller_port {
                        break candidate;
                    }
                };
                crate::config::build_runtime_config_with_controller(
                    &data,
                    ports.proxy_port,
                    false,
                    ports.controller_port,
                    &ports.secret,
                    exit,
                    dir.path(),
                )
                .unwrap()
                .yaml
            };
            let reserve = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let listen = reserve.local_addr().unwrap();
            let mut config: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
            config["dns"]["listen"] = listen.to_string().into();
            // Only default upstreams are replaced by a local fixture. Policies,
            // hosts, and filter entries are the production-generated config.
            config["dns"]["nameserver"] =
                serde_yaml::to_value(vec![default.address.to_string()]).unwrap();
            config["dns"]["proxy-server-nameserver"] = config["dns"]["nameserver"].clone();
            drop(reserve);
            let process = ProbeCore::start(
                &app.core_path().unwrap(),
                dir.path(),
                &serde_yaml::to_string(&config).unwrap(),
                ports,
            )
            .await
            .unwrap();
            let result = async {
                for (name, expected) in [
                    ("corp.example", "192.0.2.9"),
                    ("a.b.corp.example", "192.0.2.9"),
                    ("a.corp.example", "192.0.2.30"),
                    ("exact.corp.example", "192.0.2.20"),
                    ("nas.corp.example", "192.0.2.10"),
                    ("a.device.example", "192.0.2.20"),
                ] {
                    let actual = udp(listen, name, 1, None).await?;
                    ensure!(
                        actual == [expected.parse::<IpAddr>()?],
                        "{name} probe={probe}: {actual:?}"
                    );
                }
                let ordinary = udp(listen, "public.example", 1, None).await?;
                let fake_net = data.dns.effective_fake_ip_net();
                ensure!(
                    ordinary.len() == 1
                        && if probe {
                            ordinary[0] == "192.0.2.20".parse::<IpAddr>()?
                        } else {
                            matches!(ordinary[0], IpAddr::V4(v4) if fake_net.contains(&v4))
                        },
                    "ordinary domain must retain its DNS mode"
                );
                Ok::<_, anyhow::Error>(())
            }
            .await;
            process.stop().await;
            result.unwrap();
        }
    }

    #[tokio::test]
    #[ignore = "requires prepared Mihomo"]
    async fn private_node_hostnames_resolve_in_runtime_and_probe_cores() {
        use crate::{
            core::{ProbeCore, ProbePorts},
            test_support::{self, HttpFixture, TestDir, http_response},
        };
        let dns = DnsFixture::with_ip([127, 0, 0, 1]).await;
        let proxy = HttpFixture::new(|_| http_response("200 OK", "", b"private-node")).await;
        for probe in [true, false] {
            let dir = TestDir::new();
            let config: serde_yaml::Value = serde_yaml::from_str(&format!(
                "name: Private Node\ntype: http\nserver: proxy.corp.example\nport: {}\n",
                proxy.port
            ))
            .unwrap();
            let mut node = crate::nodes::build_manual_node(
                crate::manual::parsed_from_config(config).unwrap(),
                &[],
                None,
            );
            let now = chrono::Utc::now();
            let geo = serde_json::from_value(serde_json::json!({"ip":"203.0.113.1","countryCode":"US","country":"US","source":"fixture","checkedAt":now})).unwrap();
            crate::nodes::apply_geo(&mut node, Some(geo), Some(1), now);
            let mut data = test_support::config();
            data.nodes = vec![node];
            data.global_proxy = true;
            data.dns.bootstrap = vec!["127.0.0.1".into()];
            data.dns.upstreams = vec!["https://127.0.0.1:1/dns-query".into()];
            data.dns
                .policies
                .insert("+.corp.example".into(), vec![dns.address.to_string()]);
            let app = test_support::app(dir.path(), data.clone());
            let ports = ProbePorts::allocate().unwrap();
            let yaml = if probe {
                crate::config::build_probe_config(
                    &data,
                    ports.proxy_port,
                    ports.controller_port,
                    &ports.secret,
                    dir.path(),
                )
                .unwrap()
            } else {
                let exit = loop {
                    let candidate = crate::core::allocate_local_port(ports.proxy_port).unwrap();
                    if candidate != ports.controller_port {
                        break candidate;
                    }
                };
                crate::config::build_runtime_config_with_controller(
                    &data,
                    ports.proxy_port,
                    false,
                    ports.controller_port,
                    &ports.secret,
                    exit,
                    dir.path(),
                )
                .unwrap()
                .yaml
            };
            let process = ProbeCore::start(&app.core_path().unwrap(), dir.path(), &yaml, ports)
                .await
                .unwrap();
            let result = async {
                if probe {
                    process.select_global("Private Node").await?;
                }
                let response = process
                    .proxied_client()?
                    .get("http://192.0.2.77/fixture")
                    .send()
                    .await?
                    .error_for_status()?
                    .text()
                    .await?;
                ensure!(response == "private-node", "unexpected forwarding response");
                Ok::<_, anyhow::Error>(())
            }
            .await;
            process.stop().await;
            result.unwrap();
        }
    }

    #[tokio::test]
    async fn doh_requires_matching_dns_answers_instead_of_http_success() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = url::Url::parse(&format!(
            "http://{}/dns-query",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let fixture = tokio::spawn(async move {
            for mode in 0..3 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut header = Vec::new();
                while !header.ends_with(b"\r\n\r\n") {
                    header.push(socket.read_u8().await.unwrap());
                }
                let header = String::from_utf8(header).unwrap().to_ascii_lowercase();
                assert!(header.starts_with("post /dns-query"));
                assert!(header.contains("application/dns-message"));
                let size = header
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .unwrap()
                    .trim()
                    .parse::<usize>()
                    .unwrap();
                let mut request = vec![0; size];
                socket.read_exact(&mut request).await.unwrap();
                let mut body = response(&request);
                if mode == 1 {
                    body[0] ^= 1;
                }
                let content_type = if mode == 2 {
                    "text/html"
                } else {
                    "application/dns-message"
                };
                socket
                    .write_all(&crate::test_support::http_response(
                        "200 OK",
                        &format!("Content-Type: {content_type}\r\n"),
                        &body,
                    ))
                    .await
                    .unwrap();
            }
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        assert_eq!(
            doh(&client, &url, DOMAIN, RecordType::A).await.unwrap(),
            ["192.0.2.9".parse::<IpAddr>().unwrap()]
        );
        assert!(
            doh(&client, &url, DOMAIN, RecordType::A)
                .await
                .unwrap_err()
                .to_string()
                .contains("编号不匹配")
        );
        assert!(
            doh(&client, &url, DOMAIN, RecordType::A)
                .await
                .unwrap_err()
                .to_string()
                .contains("DNS 报文")
        );
        fixture.await.unwrap();
    }

    #[tokio::test]
    async fn dns_queries_validate_wire_responses_and_udp_transport() {
        let q = query(DOMAIN, 1).unwrap();
        let good = response(&q);
        assert_eq!(
            answers(&good, &q).unwrap(),
            vec!["192.0.2.9".parse::<IpAddr>().unwrap()]
        );
        for position in [0, 3, 4, 12] {
            let mut bad = good.clone();
            bad[position] ^= 1;
            assert!(answers(&bad, &q).is_err());
        }
        for length in 0..good.len() {
            assert!(answers(&good[..length], &q).is_err());
        }
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = socket.local_addr().unwrap();
        let fixture = tokio::spawn(async move {
            let mut bytes = [0; 512];
            let (n, peer) = socket.recv_from(&mut bytes).await.unwrap();
            socket.send_to(&response(&bytes[..n]), peer).await.unwrap();
        });
        assert_eq!(udp(address, DOMAIN, 1, None).await.unwrap().len(), 1);
        fixture.await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires prepared Mihomo"]
    async fn real_core_routes_multi_nic_direct_node_fakeip_dns_outbound_and_live_connections() {
        use crate::{
            core::{ProbeCore, ProbePorts},
            mihomo_api::{self, ControllerInfo},
            models::{ManagedNode, MatchType, RouteRule, RuleTarget, TargetKind},
            network_interfaces,
            telemetry,
            test_support::{self, TestDir},
        };
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let custom_fake_net: ipnet::Ipv4Net = "198.19.0.0/16".parse().unwrap();
        let ifaces = network_interfaces::list_network_interfaces(&[], Some(custom_fake_net))
            .await
            .unwrap();
        let physical = ifaces
            .iter()
            .find(|i| i.is_default && !i.ipv4.is_empty())
            .or_else(|| ifaces.iter().find(|i| i.is_physical && !i.ipv4.is_empty()))
            .or_else(|| ifaces.iter().find(|i| i.usable && !i.ipv4.is_empty()))
            .expect("host must have at least one active IPv4 physical interface");
        let lan_ip: std::net::Ipv4Addr = physical.ipv4[0].parse().unwrap();
        let iface_name = physical.name.clone();

        // Bind a real HTTP echo server on the physical NIC's IPv4 so Mihomo dials it via `interface-name: <iface_name>`.
        let http_listener = tokio::net::TcpListener::bind((lan_ip, 0)).await.unwrap();
        let http_port = http_listener.local_addr().unwrap().port();
        let http_task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _peer)) = http_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /hold ") {
                        tokio::time::sleep(Duration::from_millis(900)).await;
                    }
                    let _ = stream
                        .write_all(&crate::test_support::http_response(
                            "200 OK",
                            "Content-Type: text/plain\r\nConnection: close\r\n",
                            b"via-direct-nic",
                        ))
                        .await;
                });
            }
        });

        // Bind a real UDP DNS server on the physical NIC's IPv4 for `+.corp.example` (bound to DNS-OUT-1).
        let bound_dns_socket = tokio::net::UdpSocket::bind((lan_ip, 0)).await.unwrap();
        let bound_dns_addr = bound_dns_socket.local_addr().unwrap();
        let bound_dns_hits = Arc::new(AtomicUsize::new(0));
        let bound_dns_hits_clone = Arc::clone(&bound_dns_hits);
        let bound_dns_task = tokio::spawn(async move {
            let mut bytes = [0u8; 512];
            loop {
                let Ok((n, peer)) = bound_dns_socket.recv_from(&mut bytes).await else {
                    break;
                };
                bound_dns_hits_clone.fetch_add(1, Ordering::SeqCst);
                let mut answer = bytes[..n].to_vec();
                answer[2] = 0x81;
                answer[3] = 0x80;
                answer[7] = 1;
                answer.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
                answer.extend_from_slice(&lan_ip.octets());
                let _ = bound_dns_socket.send_to(&answer, peer).await;
            }
        });

        let plain_dns = DnsFixture::new(33).await;
        let default_dns = DnsFixture::new(44).await;

        let dir = TestDir::new();
        let mut data = test_support::config();
        data.direct_only = false;
        data.global_proxy = false;
        data.dns_enhanced = true;
        data.default_outbound_interface = Some(iface_name.clone());
        data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({
            "ip": "203.0.113.10",
            "countryCode": "US",
            "country": "US",
            "source": "fixture",
            "checkedAt": chrono::Utc::now()
        })).unwrap());
        data.selected_region = Some("US".into());
        data.nodes.push(ManagedNode {
            id: "direct-nic-1".into(),
            name: "LAN Direct NIC".into(),
            protocol: "direct".into(),
            server: String::new(),
            port: 0,
            subscription_id: None,
            manual: true,
            proxy: serde_yaml::from_str(&format!(
                "name: \"LAN Direct NIC\"\ntype: direct\ninterface-name: \"{iface_name}\""
            ))
            .unwrap(),
            geo: None,
            latency_ms: None,
            checked_at: None,
            probe_error: None,
        });
        data.rules = vec![RouteRule {
            id: "r-corp".into(),
            match_type: MatchType::DomainSuffix,
            value: "corp.example".into(),
            target: RuleTarget {
                kind: TargetKind::Node,
                value: Some("direct-nic-1".into()),
            },
            outbound_interface: None,
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        }];
        data.dns.fake_ip_range = Some("198.19.0.1/16".into());
        data.dns
            .policies
            .insert("+.corp.example".into(), vec![bound_dns_addr.to_string()]);
        data.dns
            .policy_outbounds
            .insert("+.corp.example".into(), "direct-nic-1".into());
        data.dns
            .policies
            .insert("+.plain.example".into(), vec![plain_dns.address.to_string()]);

        let app = test_support::app(dir.path(), data.clone());
        let ports = ProbePorts::allocate().unwrap();
        let proxy_port = ports.proxy_port;
        let controller = ControllerInfo {
            port: ports.controller_port,
            secret: ports.secret.clone(),
        };
        let exit_port = loop {
            let candidate = crate::core::allocate_local_port(ports.proxy_port).unwrap();
            if candidate != ports.controller_port {
                break candidate;
            }
        };
        let built = crate::config::build_runtime_config_with_controller(
            &data,
            ports.proxy_port,
            false,
            ports.controller_port,
            &ports.secret,
            exit_port,
            dir.path(),
        )
        .unwrap();

        let reserve = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dns_listen = reserve.local_addr().unwrap();
        let mut yaml_doc: serde_yaml::Value = serde_yaml::from_str(&built.yaml).unwrap();
        yaml_doc["dns"]["listen"] = dns_listen.to_string().into();
        yaml_doc["dns"]["nameserver"] =
            serde_yaml::to_value(vec![default_dns.address.to_string()]).unwrap();
        yaml_doc["dns"]["proxy-server-nameserver"] = yaml_doc["dns"]["nameserver"].clone();
        drop(reserve);

        let process = ProbeCore::start(
            &app.core_path().unwrap(),
            dir.path(),
            &serde_yaml::to_string(&yaml_doc).unwrap(),
            ports,
        )
        .await
        .unwrap();

        let result: Result<()> = async {
            // 1. Ordinary domain gets Fake-IP inside 198.19.0.0/16 (NOT 198.18.0.0/16).
            let ordinary = udp(dns_listen, "public.example", 1, None).await?;
            ensure!(
                ordinary.len() == 1
                    && matches!(ordinary[0], IpAddr::V4(v4) if custom_fake_net.contains(&v4)),
                "expected 198.19.0.0/16 fake-ip for public.example, got {ordinary:?}"
            );

            // 2. Domain with bound DNS outbound stays in Fake-IP (198.19.0.0/16), while unbound policy returns real IP.
            let corp_dns = udp(dns_listen, "app.corp.example", 1, None).await?;
            ensure!(
                corp_dns.len() == 1
                    && matches!(corp_dns[0], IpAddr::V4(v4) if custom_fake_net.contains(&v4)),
                "bound policy domain must stay in 198.19.0.0/16 fake-ip, got {corp_dns:?}"
            );
            let plain_res = udp(dns_listen, "app.plain.example", 1, None).await?;
            ensure!(
                plain_res == ["192.0.2.33".parse::<IpAddr>()?],
                "unbound policy domain must return real IP, got {plain_res:?}"
            );

            // 3. Flush Fake-IP cache via live controller REST API.
            let ctrl_client = mihomo_api::client()?;
            mihomo_api::flush_fakeip_cache(&ctrl_client, &controller).await?;

            // 4. Verify DNS-OUT-1 proxy group exists and selects our `type: direct` node.
            let paths = mihomo_api::proxy_paths(
                &ctrl_client,
                &controller,
                vec!["DNS-OUT-1".into(), "NODE-r-corp".into()],
            )
            .await?;
            let dns_out_now = paths.proxies.get("DNS-OUT-1").and_then(|p| p.now.as_deref());
            ensure!(
                dns_out_now == Some("LAN Direct NIC"),
                "expected DNS-OUT-1 -> LAN Direct NIC, got {dns_out_now:?}"
            );

            // 5. Real HTTP request via mixed-port to app.corp.example:<http_port>:
            //    Resolves via 192.168.5.122:<bound_dns_port>#DNS-OUT-1 and routes via NODE-r-corp -> LAN Direct NIC (`en0`)!
            let proxy_client = reqwest::Client::builder()
                .no_proxy()
                .proxy(reqwest::Proxy::all(format!(
                    "http://127.0.0.1:{proxy_port}"
                ))?)
                .timeout(Duration::from_secs(6))
                .build()?;
            let body = proxy_client
                .get(format!("http://app.corp.example:{http_port}/ping"))
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?;
            ensure!(body == "via-direct-nic", "unexpected echo body: {body}");
            ensure!(
                bound_dns_hits.load(Ordering::SeqCst) > 0,
                "bound DNS server on physical NIC never received a query via #DNS-OUT-1!"
            );

            // 6. Hold a live request open and verify real Mihomo `/connections` -> Vela telemetry attribution!
            let hold_client = proxy_client.clone();
            let hold_url = format!("http://app.corp.example:{http_port}/hold");
            let hold_task = tokio::spawn(async move { hold_client.get(hold_url).send().await });
            let mut matched_conn = None;
            for _ in 0..25 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let raw = mihomo_api::connections(&ctrl_client, &controller).await?;
                let enriched = telemetry::enrich_connections_with_context(
                    raw,
                    &data,
                    Some(&iface_name),
                    false,
                    chrono::Utc::now(),
                );
                if let Some(conn) = enriched
                    .connections
                    .into_iter()
                    .find(|c| c.host.eq_ignore_ascii_case("app.corp.example"))
                {
                    matched_conn = Some(conn);
                    break;
                }
            }
            let hold_resp = hold_task.await??.error_for_status()?.text().await?;
            ensure!(hold_resp == "via-direct-nic");
            let conn = matched_conn.ok_or_else(|| anyhow::anyhow!("did not observe live app.corp.example connection in /connections"))?;
            ensure!(conn.exit_kind == "direct", "expected exit_kind=direct, got {:?}", conn.exit_kind);
            ensure!(
                conn.exit_node.as_deref() == Some("LAN Direct NIC"),
                "expected exit_node=LAN Direct NIC, got {:?}",
                conn.exit_node
            );
            ensure!(
                conn.outbound_interface.as_deref() == Some(iface_name.as_str()),
                "expected outbound_interface={iface_name}, got {:?}",
                conn.outbound_interface
            );
            ensure!(
                conn.outbound_interface_source.as_deref() == Some("node"),
                "expected outbound_interface_source=node, got {:?}",
                conn.outbound_interface_source
            );

            Ok(())
        }
        .await;

        process.stop().await;
        http_task.abort();
        bound_dns_task.abort();
        result.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core and a real active host NIC"]
    async fn real_core_routes_orthogonal_rule_outbound_interface_for_direct_and_proxy_rules() {
        use crate::{
            core::{ProbeCore, ProbePorts},
            mihomo_api::{self, ControllerInfo},
            models::{ManagedNode, MatchType, RouteRule, RuleTarget, TargetKind},
            network_interfaces, telemetry,
            test_support::{self, TestDir},
        };
        use std::net::{IpAddr, SocketAddr};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let ifaces = network_interfaces::list_network_interfaces(&[], None)
            .await
            .unwrap();
        let real_nic = ifaces
            .iter()
            .find(|i| i.usable && i.is_physical && !i.ipv4.is_empty())
            .or_else(|| ifaces.iter().find(|i| i.usable && !i.ipv4.is_empty()))
            .expect("host must have an active IPv4 NIC");
        let iface_name = real_nic.name.clone();
        let lan_ip: std::net::Ipv4Addr = real_nic.ipv4[0].parse().unwrap();

        // Real HTTP target server bound on the physical NIC IP (serves direct-nic rule).
        let http_listener = tokio::net::TcpListener::bind(SocketAddr::from((lan_ip, 0)))
            .await
            .unwrap();
        let http_port = http_listener.local_addr().unwrap().port();
        let http_task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = http_listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /hold ") {
                        tokio::time::sleep(Duration::from_millis(750)).await;
                    }
                    let body = b"orthogonal-direct-nic";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.write_all(body).await;
                });
            }
        });

        // Real HTTP proxy fixture bound on the physical NIC IP (acts as JP proxy dialed through rule NIC).
        let proxy_listener = tokio::net::TcpListener::bind(SocketAddr::from((lan_ip, 0)))
            .await
            .unwrap();
        let jp_proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy_task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = proxy_listener.accept().await {
                tokio::spawn(async move {
                    loop {
                        let mut header = Vec::new();
                        while !header.ends_with(b"\r\n\r\n") {
                            let Ok(byte) = stream.read_u8().await else {
                                return;
                            };
                            header.push(byte);
                            if header.len() > 16384 {
                                return;
                            }
                        }
                        if header.starts_with(b"CONNECT ") {
                            if stream
                                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                                .await
                                .is_err()
                            {
                                return;
                            }
                            continue;
                        }
                        let req = String::from_utf8_lossy(&header);
                        if req.contains("/hold") {
                            tokio::time::sleep(Duration::from_millis(750)).await;
                        }
                        let body = b"orthogonal-jp-proxy-nic";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.write_all(body).await;
                        return;
                    }
                });
            }
        });

        let dir = TestDir::new();
        let mut data = test_support::config();
        data.direct_only = false;
        data.global_proxy = false;
        data.dns_enhanced = true;
        data.default_outbound_interface = None;
        data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({
            "ip": "203.0.113.10", "countryCode": "US", "country": "US",
            "source": "fixture", "checkedAt": chrono::Utc::now()
        })).unwrap());
        data.selected_region = Some("US".into());
        data.nodes.push(ManagedNode {
            id: "jp-lan".into(),
            name: "JP LAN Proxy".into(),
            protocol: "http".into(),
            server: lan_ip.to_string(),
            port: jp_proxy_port,
            subscription_id: None,
            manual: true,
            proxy: serde_yaml::from_str(&format!(
                "name: \"JP LAN Proxy\"\ntype: http\nserver: \"{lan_ip}\"\nport: {jp_proxy_port}"
            ))
            .unwrap(),
            geo: Some(serde_json::from_value(serde_json::json!({
                "ip": "203.0.113.81", "countryCode": "JP", "country": "Japan",
                "source": "fixture", "checkedAt": chrono::Utc::now()
            })).unwrap()),
            latency_ms: Some(15),
            checked_at: Some(chrono::Utc::now()),
            probe_error: None,
        });
        data.dns
            .hosts
            .insert("app.direct-nic.example".into(), vec![lan_ip.to_string()]);
        data.rules = vec![
            RouteRule {
                id: "r-direct-nic".into(),
                match_type: MatchType::DomainSuffix,
                value: "direct-nic.example".into(),
                target: RuleTarget {
                    kind: TargetKind::Direct,
                    value: None,
                },
                outbound_interface: Some(iface_name.clone()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "r-proxy-nic".into(),
                match_type: MatchType::DomainSuffix,
                value: "proxy-nic.example".into(),
                target: RuleTarget::region("JP"),
                outbound_interface: Some(iface_name.clone()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
        ];

        let app = test_support::app(dir.path(), data.clone());
        let ports = ProbePorts::allocate().unwrap();
        let proxy_port = ports.proxy_port;
        let controller = ControllerInfo {
            port: ports.controller_port,
            secret: ports.secret.clone(),
        };
        let exit_port = loop {
            let candidate = crate::core::allocate_local_port(ports.proxy_port).unwrap();
            if candidate != ports.controller_port {
                break candidate;
            }
        };
        let built = crate::config::build_runtime_config_with_controller(
            &data,
            ports.proxy_port,
            false,
            ports.controller_port,
            &ports.secret,
            exit_port,
            dir.path(),
        )
        .unwrap();

        let process = ProbeCore::start(
            &app.core_path().unwrap(),
            dir.path(),
            &built.yaml,
            ports,
        )
        .await
        .unwrap();

        let result: Result<()> = async {
            let ctrl_client = mihomo_api::client()?;
            let proxy_client = reqwest::Client::builder()
                .no_proxy()
                .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{proxy_port}"))?)
                .timeout(Duration::from_secs(6))
                .build()?;

            // 1. Direct + Rule NIC routes directly to physical NIC server and attributes source="rule".
            let hold_direct_client = proxy_client.clone();
            let hold_direct_url = format!("http://app.direct-nic.example:{http_port}/hold");
            let hold_direct = tokio::spawn(async move { hold_direct_client.get(hold_direct_url).send().await });
            let mut direct_conn = None;
            for _ in 0..25 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let raw = mihomo_api::connections(&ctrl_client, &controller).await?;
                let enriched = telemetry::enrich_connections_with_context(
                    raw,
                    &data,
                    Some(&iface_name),
                    false,
                    chrono::Utc::now(),
                );
                if let Some(conn) = enriched
                    .connections
                    .into_iter()
                    .find(|c| c.host.eq_ignore_ascii_case("app.direct-nic.example"))
                {
                    direct_conn = Some(conn);
                    break;
                }
            }
            let direct_body = hold_direct.await??.error_for_status()?.text().await?;
            ensure!(direct_body == "orthogonal-direct-nic", "unexpected body: {direct_body}");
            let direct_conn = direct_conn.ok_or_else(|| anyhow::anyhow!("did not observe app.direct-nic.example in /connections"))?;
            ensure!(direct_conn.exit_kind == "direct", "got {:?}", direct_conn.exit_kind);
            ensure!(direct_conn.exit_node.as_deref() == Some("DIRECT"), "got {:?}", direct_conn.exit_node);
            ensure!(direct_conn.outbound_interface.as_deref() == Some(iface_name.as_str()));
            ensure!(direct_conn.outbound_interface_source.as_deref() == Some("rule"), "got {:?}", direct_conn.outbound_interface_source);

            // 2. Region JP + Rule NIC routes through cloned JP proxy bound to physical NIC and unwraps telemetry + strategy_exits!
            let hold_proxy_client = proxy_client.clone();
            let hold_proxy_url = format!("http://api.proxy-nic.example:80/hold");
            let hold_proxy = tokio::spawn(async move { hold_proxy_client.get(hold_proxy_url).send().await });
            let mut proxy_conn = None;
            for _ in 0..25 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let raw = mihomo_api::connections(&ctrl_client, &controller).await?;
                let enriched = telemetry::enrich_connections_with_context(
                    raw,
                    &data,
                    Some(&iface_name),
                    false,
                    chrono::Utc::now(),
                );
                if let Some(conn) = enriched
                    .connections
                    .into_iter()
                    .find(|c| c.host.eq_ignore_ascii_case("api.proxy-nic.example"))
                {
                    proxy_conn = Some(conn);
                    break;
                }
            }
            let proxy_body = hold_proxy.await??.error_for_status()?.text().await?;
            ensure!(proxy_body == "orthogonal-jp-proxy-nic", "unexpected body: {proxy_body}");
            let proxy_conn = proxy_conn.ok_or_else(|| anyhow::anyhow!("did not observe api.proxy-nic.example in /connections"))?;
            ensure!(proxy_conn.exit_kind == "proxy", "got {:?}", proxy_conn.exit_kind);
            ensure!(proxy_conn.exit_node.as_deref() == Some("JP LAN Proxy"), "got {:?}", proxy_conn.exit_node);
            ensure!(proxy_conn.country_code.as_deref() == Some("JP"), "got {:?}", proxy_conn.country_code);
            ensure!(proxy_conn.outbound_interface.as_deref() == Some(iface_name.as_str()));
            ensure!(proxy_conn.outbound_interface_source.as_deref() == Some("rule"), "got {:?}", proxy_conn.outbound_interface_source);

            // 3. Verify strategy_exits unwraps synthetic proxy names back to real ManagedNode names.
            {
                let mut conn_state = app.connection.lock().await;
                conn_state.connected = true;
            }
            *app.runtime_controller.lock().unwrap() = Some(controller.clone());
            let exits = app
                .strategy_exits(Some(vec!["r-direct-nic".into(), "r-proxy-nic".into()]))
                .await?;
            let jp_exit = exits
                .rules
                .iter()
                .find(|r| r.rule_id.as_deref() == Some("r-proxy-nic"))
                .expect("r-proxy-nic exit");
            ensure!(
                jp_exit.active_node.as_deref() == Some("JP LAN Proxy"),
                "strategy_exits must unwrap synthetic proxy name, got {:?}",
                jp_exit.active_node
            );
            ensure!(jp_exit.country_code.as_deref() == Some("JP"));
            ensure!(jp_exit.error.is_none(), "unexpected error: {:?}", jp_exit.error);

            let dir_exit = exits
                .rules
                .iter()
                .find(|r| r.rule_id.as_deref() == Some("r-direct-nic"))
                .expect("r-direct-nic exit");
            ensure!(dir_exit.error.is_none(), "unexpected error: {:?}", dir_exit.error);

            // Silence unused import warning for IpAddr if needed.
            let _ = IpAddr::V4(lan_ip);
            Ok(())
        }
        .await;

        process.stop().await;
        http_task.abort();
        proxy_task.abort();
        result.unwrap();
    }

    #[tokio::test]
    async fn bound_probe_uses_target_ip_and_rejects_missing_family_without_fallback() {
        let fixture = DnsFixture::new(42).await;
        let mut prefs = crate::dns::DnsPreferences::default();
        prefs.policies.insert(
            "+.bound.example".into(),
            vec![fixture.address.to_string()],
        );
        prefs
            .policy_outbounds
            .insert("+.bound.example".into(), "direct-1".into());
        let bind = ProbeBindTarget {
            interface: "lo-test".into(),
            ipv4: Some(std::net::Ipv4Addr::LOCALHOST),
            ipv6: None,
        };
        let ok = test_record_with_bind(
            prefs.clone(),
            Some("a.bound.example".into()),
            RecordType::A,
            Some(bind.clone()),
        )
        .await
        .unwrap();
        assert_eq!(ok[0].addresses, ["192.0.2.42"]);
        assert_eq!(ok[0].bound_interface.as_deref(), Some("lo-test"));
        assert!(ok[0].error.is_none());

        // IPv6 resolver with IPv4-only bound NIC must fail explicitly without OS fallback note.
        let mut v6_prefs = crate::dns::DnsPreferences::default();
        v6_prefs
            .policies
            .insert("+.v6.example".into(), vec!["[2001:db8::1]:53".into()]);
        v6_prefs
            .policy_outbounds
            .insert("+.v6.example".into(), "direct-1".into());
        let fail = test_record_with_bind(
            v6_prefs,
            Some("a.v6.example".into()),
            RecordType::A,
            Some(bind),
        )
        .await
        .unwrap();
        let err = fail[0].error.as_deref().unwrap_or_default();
        assert!(err.contains("缺少可用 IPv6 地址"), "unexpected err: {err}");
        assert!(!err.contains("未经过绑定的直连网卡出口"), "unexpected fallback note: {err}");
    }

    #[tokio::test]
    async fn test_record_exempts_loopback_resolver_from_interface_bind() {
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = sock.local_addr().unwrap().port();
        let responder = tokio::spawn(async move {
            let mut buf = [0u8; 512];
            let Ok((len, peer)) = sock.recv_from(&mut buf).await else {
                return;
            };
            if len < 12 {
                return;
            }
            let mut reply = Vec::with_capacity(len + 16);
            reply.extend_from_slice(&buf[..2]);
            reply.extend_from_slice(&[0x81, 0x80]); // QR=1, RD=1, RA=1, NOERROR
            reply.extend_from_slice(&[0x00, 0x01]); // QDCOUNT=1
            reply.extend_from_slice(&[0x00, 0x01]); // ANCOUNT=1
            reply.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
            reply.extend_from_slice(&buf[12..len]);
            // Name pointer to offset 12, type A, class IN, TTL 60, rdlen 4, 203.0.113.42
            reply.extend_from_slice(&[0xc0, 0x0c, 0x00, 0x01, 0x00, 0x01]);
            reply.extend_from_slice(&60u32.to_be_bytes());
            reply.extend_from_slice(&[0x00, 0x04, 203, 0, 113, 42]);
            let _ = sock.send_to(&reply, peer).await;
        });

        let mut prefs = crate::dns::DnsPreferences::default();
        prefs
            .policies
            .insert("+.localtest.example".into(), vec![format!("127.0.0.1:{port}")]);
        let non_local_bind = ProbeBindTarget {
            interface: "en0".into(),
            ipv4: Some("192.0.2.10".parse().unwrap()),
            ipv6: None,
        };
        let results = test_record_with_bind(
            prefs,
            Some("a.localtest.example".into()),
            RecordType::A,
            Some(non_local_bind),
        )
        .await
        .unwrap();
        responder.await.unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].error.is_none(), "unexpected error: {:?}", results[0].error);
        assert_eq!(results[0].addresses, vec!["203.0.113.42"]);
        assert_eq!(results[0].bound_interface, None);
    }
}
