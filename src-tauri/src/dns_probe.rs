use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};

const DOMAIN: &str = "example.com";
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DnsTestResult {
    pub kind: String,
    pub server: String,
    pub domain: String,
    pub elapsed_ms: u64,
    pub addresses: Vec<String>,
    pub error: Option<String>,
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
async fn udp(server: SocketAddr, domain: &str, kind: u16) -> Result<Vec<IpAddr>> {
    tokio::time::timeout(Duration::from_secs(3), async {
        let socket = tokio::net::UdpSocket::bind(if server.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })
        .await?;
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
async fn doh(client: &reqwest::Client, url: &url::Url) -> Result<Vec<IpAddr>> {
    let request = query(DOMAIN, 1)?;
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
async fn upstream(server: &str, bootstrap: &[String]) -> Result<Vec<IpAddr>> {
    let url = url::Url::parse(server)?;
    let host = url.host_str().context("DNS 服务缺少域名")?;
    let mut client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8));
    if matches!(url.host(), Some(url::Host::Domain(_))) {
        let mut tasks = tokio::task::JoinSet::new();
        for ip in bootstrap {
            for kind in [1, 28] {
                let server = SocketAddr::new(ip.parse()?, 53);
                let host = host.to_owned();
                tasks.spawn(async move { udp(server, &host, kind).await });
            }
        }
        let mut addresses = Vec::new();
        while let Some(result) = tasks.join_next().await {
            if let Ok(Ok(ips)) = result {
                addresses.extend(ips);
            }
        }
        addresses.sort();
        addresses.dedup();
        ensure!(
            !addresses.is_empty(),
            "指定的引导 DNS 无法解析此 HTTPS DNS 服务域名"
        );
        let sockets = addresses
            .into_iter()
            .map(|ip| SocketAddr::new(ip, url.port_or_known_default().unwrap_or(443)))
            .collect::<Vec<_>>();
        client = client.resolve_to_addrs(host, &sockets);
    }
    doh(&client.build()?, &url).await
}
pub async fn test(mut preferences: crate::dns::DnsPreferences) -> Result<Vec<DnsTestResult>> {
    preferences.normalize();
    preferences.validate()?;
    let mut tasks = tokio::task::JoinSet::new();
    for (index, (kind, server)) in preferences
        .bootstrap
        .iter()
        .map(|s| ("bootstrap", s))
        .chain(preferences.upstreams.iter().map(|s| ("https", s)))
        .enumerate()
    {
        let kind = kind.to_owned();
        let server = server.clone();
        let bootstrap = preferences.bootstrap.clone();
        tasks.spawn(async move {
            let start = Instant::now();
            let result = tokio::time::timeout(Duration::from_secs(12), async {
                let result = if kind == "bootstrap" {
                    udp(SocketAddr::new(server.parse()?, 53), DOMAIN, 1).await?
                } else {
                    upstream(&server, &bootstrap).await?
                };
                ensure!(
                    !result.is_empty(),
                    "DNS 响应成功但没有返回测试域名的 A 记录"
                );
                Ok::<_, anyhow::Error>(result)
            })
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("DNS 测试超时（12 秒）")));
            let (addresses, error) = match result {
                Ok(ips) => (ips.iter().map(ToString::to_string).collect(), None),
                Err(e) => (vec![], Some(e.to_string())),
            };
            (
                index,
                DnsTestResult {
                    kind,
                    server,
                    domain: DOMAIN.into(),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    addresses,
                    error,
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
            doh(&client, &url).await.unwrap(),
            ["192.0.2.9".parse::<IpAddr>().unwrap()]
        );
        assert!(
            doh(&client, &url)
                .await
                .unwrap_err()
                .to_string()
                .contains("编号不匹配")
        );
        assert!(
            doh(&client, &url)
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
        assert_eq!(udp(address, DOMAIN, 1).await.unwrap().len(), 1);
        fixture.await.unwrap();
    }
}
