use crate::{models::ActionResult, state::AppInner};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const DEFAULT_FAKE_IP_RANGE: &str = "198.18.0.1/16";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DnsPreferences {
    pub bootstrap: Vec<String>,
    pub upstreams: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub policies: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fake_ip_filter: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub hosts: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fake_ip_range: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub policy_outbounds: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub direct_nameserver: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub direct_nameserver_follow_policy: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Default for DnsPreferences {
    fn default() -> Self {
        Self {
            bootstrap: vec!["223.5.5.5".into(), "119.29.29.29".into()],
            upstreams: vec![
                "https://dns.alidns.com/dns-query".into(),
                "https://doh.pub/dns-query".into(),
            ],
            policies: BTreeMap::new(),
            fake_ip_filter: Vec::new(),
            hosts: BTreeMap::new(),
            fake_ip_range: None,
            policy_outbounds: BTreeMap::new(),
            direct_nameserver: Vec::new(),
            direct_nameserver_follow_policy: false,
        }
    }
}

impl DnsPreferences {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn effective_fake_ip_range(&self) -> String {
        self.fake_ip_range
            .as_deref()
            .and_then(|raw| Self::parse_fake_ip_range(raw).ok())
            .map(|(canonical, _)| canonical)
            .unwrap_or_else(|| DEFAULT_FAKE_IP_RANGE.to_string())
    }

    pub fn effective_fake_ip_net(&self) -> ipnet::Ipv4Net {
        self.fake_ip_range
            .as_deref()
            .and_then(|raw| Self::parse_fake_ip_range(raw).ok())
            .map(|(_, net)| net)
            .unwrap_or_else(|| "198.18.0.0/16".parse().unwrap())
    }

    pub fn parse_fake_ip_range(raw: &str) -> Result<(String, ipnet::Ipv4Net)> {
        let trimmed = raw.trim();
        ensure!(!trimmed.is_empty(), "Fake-IP 地址段不能为空");
        ensure!(
            !trimmed.chars().any(char::is_whitespace),
            "Fake-IP 地址段不能包含空白字符"
        );
        let net: ipnet::Ipv4Net = trimmed
            .parse()
            .context("Fake-IP 地址段需使用 IPv4 CIDR 格式，例如 198.19.0.1/16")?;
        ensure!(
            (8..=24).contains(&net.prefix_len()),
            "Fake-IP 网段掩码需在 /8 至 /24 之间，确保有足够的可用虚拟 IP"
        );
        let base = net.trunc();
        let allowed_blocks: [ipnet::Ipv4Net; 5] = [
            "198.18.0.0/15".parse().unwrap(),
            "10.0.0.0/8".parse().unwrap(),
            "172.16.0.0/12".parse().unwrap(),
            "192.168.0.0/16".parse().unwrap(),
            "100.64.0.0/10".parse().unwrap(),
        ];
        ensure!(
            allowed_blocks.iter().any(|block| {
                block.prefix_len() <= base.prefix_len() && block.contains(&base.network())
            }),
            "Fake-IP 地址段只能使用 RFC 2544（198.18.0.0/15）、内网保留段（10/8、172.16/12、192.168/16）或 CGNAT（100.64/10）"
        );
        let first_host = std::net::Ipv4Addr::from(u32::from(base.network()).saturating_add(1));
        Ok((format!("{first_host}/{}", base.prefix_len()), base))
    }

    pub fn normalize(&mut self) {
        for list in [
            &mut self.bootstrap,
            &mut self.upstreams,
            &mut self.fake_ip_filter,
        ] {
            let mut seen = std::collections::HashSet::new();
            *list = list
                .iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty() && seen.insert(s.clone()))
                .collect();
        }
        {
            let mut seen = std::collections::HashSet::new();
            self.direct_nameserver = self
                .direct_nameserver
                .iter()
                .filter_map(|s| {
                    if s.chars().any(char::is_control) {
                        return Some(s.clone());
                    }
                    let trimmed = s.trim();
                    if trimmed.is_empty() || !seen.insert(trimmed.to_owned()) {
                        None
                    } else {
                        Some(trimmed.to_owned())
                    }
                })
                .collect();
        }
        for map in [&mut self.policies, &mut self.hosts] {
            for values in map.values_mut() {
                *values = values.iter().map(|value| value.trim().to_owned()).collect();
            }
        }
        if let Some(raw) = self.fake_ip_range.take() {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                match Self::parse_fake_ip_range(trimmed) {
                    Ok((canonical, _)) => {
                        if canonical != DEFAULT_FAKE_IP_RANGE {
                            self.fake_ip_range = Some(canonical);
                        }
                    }
                    Err(_) => {
                        self.fake_ip_range = Some(trimmed.to_owned());
                    }
                }
            }
        }
        let policy_keys = self
            .policies
            .keys()
            .filter_map(|domain| domain_pattern(domain, true).ok())
            .collect::<std::collections::HashSet<_>>();
        let raw_outbounds = std::mem::take(&mut self.policy_outbounds);
        for (domain, node_id) in raw_outbounds {
            let node_id = node_id.trim();
            if node_id.is_empty() {
                continue;
            }
            if let Ok(canonical) = domain_pattern(&domain, true) {
                if policy_keys.contains(&canonical) {
                    self.policy_outbounds.insert(canonical, node_id.to_owned());
                }
            } else if self.policies.contains_key(domain.trim()) {
                self.policy_outbounds
                    .insert(domain.trim().to_owned(), node_id.to_owned());
            }
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=8).contains(&self.bootstrap.len()),
            "引导 DNS 需要 1 至 8 个 IP 地址"
        );
        for entry in &self.bootstrap {
            let ip = entry
                .parse::<std::net::IpAddr>()
                .context("引导 DNS 必须是 IPv4 或 IPv6 地址，不能填写域名或端口")?;
            ensure!(
                !ip.is_unspecified() && !ip.is_multicast(),
                "引导 DNS 不能使用未指定或组播地址"
            );
        }
        ensure!(
            (1..=8).contains(&self.upstreams.len()),
            "加密 DNS 需要 1 至 8 个 HTTPS 地址"
        );
        for entry in &self.upstreams {
            ensure!(
                entry.len() <= 2048 && !entry.chars().any(char::is_whitespace),
                "加密 DNS 地址过长或含有空白字符"
            );
            let url = url::Url::parse(entry).context("加密 DNS 地址格式无效")?;
            ensure!(
                url.scheme() == "https" && url.host_str().is_some() && url.port() != Some(0),
                "加密 DNS 仅支持有效的 HTTPS 地址"
            );
            ensure!(
                url.username().is_empty() && url.password().is_none() && url.fragment().is_none(),
                "加密 DNS 地址不能包含账号、密码或 # 附加参数"
            );
        }
        ensure!(self.policies.len() <= 64, "域名专用 DNS 最多 64 条");
        let mut domains = std::collections::HashSet::new();
        for (domain, servers) in &self.policies {
            let canonical = domain_pattern(domain, true)?;
            ensure!(
                domains.insert(canonical),
                "域名专用 DNS 存在重复规则：{domain}"
            );
            ensure!(
                (1..=8).contains(&servers.len()),
                "每条域名专用 DNS 需要 1 至 8 个解析器"
            );
            for server in servers {
                validate_resolver(server)?;
            }
        }
        ensure!(self.fake_ip_filter.len() <= 128, "Fake-IP 例外最多 128 条");
        for domain in &self.fake_ip_filter {
            domain_pattern(domain, true)?;
        }
        ensure!(self.hosts.len() <= 128, "静态 hosts 最多 128 条");
        domains.clear();
        for (domain, addresses) in &self.hosts {
            ensure!(
                domains.insert(domain_pattern(domain, false)?),
                "静态 hosts 存在重复域名：{domain}"
            );
            ensure!(
                (1..=8).contains(&addresses.len()),
                "每条 hosts 需要 1 至 8 个 IP 地址"
            );
            for address in addresses {
                valid_ip(address)?;
            }
        }
        let fake_net = if let Some(raw) = self.fake_ip_range.as_deref() {
            Self::parse_fake_ip_range(raw)?.1
        } else {
            self.effective_fake_ip_net()
        };
        for entry in &self.bootstrap {
            if let Ok(std::net::IpAddr::V4(v4)) = entry.parse::<std::net::IpAddr>() {
                ensure!(
                    !fake_net.contains(&v4),
                    "Fake-IP 地址段不能覆盖引导 DNS 地址 {entry}"
                );
            }
        }
        for addresses in self.hosts.values() {
            for address in addresses {
                if let Ok(std::net::IpAddr::V4(v4)) = address.parse::<std::net::IpAddr>() {
                    ensure!(
                        !fake_net.contains(&v4),
                        "Fake-IP 地址段不能覆盖静态 hosts 地址 {address}"
                    );
                }
            }
        }
        let mut canonical_policies = BTreeMap::new();
        for (domain, servers) in &self.policies {
            let canonical = domain_pattern(domain, true)?;
            canonical_policies.insert(canonical, servers);
            for server in servers {
                if let Some(ip) = resolver_ipv4(server) {
                    ensure!(
                        !fake_net.contains(&ip),
                        "Fake-IP 地址段（{fake_net}）与域名专用 DNS 地址 {ip} 冲突，请更换虚拟地址段"
                    );
                }
            }
        }
        ensure!(self.policy_outbounds.len() <= 64, "域名专用 DNS 出口绑定最多 64 条");
        let mut outbound_domains = std::collections::HashSet::new();
        for (domain, node_id) in &self.policy_outbounds {
            let canonical = domain_pattern(domain, true)?;
            ensure!(
                outbound_domains.insert(canonical.clone()),
                "域名专用 DNS 存在重复的出口绑定：{domain}"
            );
            ensure!(
                !node_id.trim().is_empty(),
                "域名专用 DNS 的查询出口不能为空：{domain}"
            );
            let servers = canonical_policies
                .get(&canonical)
                .ok_or_else(|| anyhow::anyhow!("查询出口绑定缺少对应的域名专用 DNS：{domain}"))?;
            ensure!(
                !servers.iter().any(|s| s == "system"),
                "跟随系统解析的 DNS 策略不能指定查询出口：{domain}"
            );
        }
        ensure!(self.direct_nameserver.len() <= 8, "直连 DNS 最多 8 个");
        for server in &self.direct_nameserver {
            ensure!(
                !server.chars().any(char::is_control),
                "直连 DNS 不能包含控制字符"
            );
            validate_resolver(server)?;
            if let Some(ip) = resolver_ipv4(server) {
                ensure!(
                    !fake_net.contains(&ip),
                    "Fake-IP 地址段（{fake_net}）与直连 DNS 地址 {ip} 冲突，请更换虚拟地址段"
                );
            }
        }
        Ok(())
    }

    pub fn policy_for(&self, domain: &str) -> Option<(&str, &[String])> {
        self.policies
            .iter()
            .filter_map(|(pattern, servers)| {
                let pattern_value = domain_pattern(pattern, true).ok()?;
                let (suffix, includes_root) = if let Some(suffix) = pattern_value.strip_prefix("+.")
                {
                    (suffix, true)
                } else if let Some(suffix) = pattern_value.strip_prefix("*.") {
                    (suffix, false)
                } else {
                    return (domain == pattern_value).then_some((
                        usize::MAX,
                        pattern.as_str(),
                        servers.as_slice(),
                    ));
                };
                (domain
                    .strip_suffix(&format!(".{suffix}"))
                    .is_some_and(|prefix| {
                        !prefix.is_empty() && (includes_root || !prefix.contains('.'))
                    })
                    || (includes_root && domain == suffix))
                    .then_some((
                        suffix.len() * 2 + usize::from(!includes_root),
                        pattern.as_str(),
                        servers.as_slice(),
                    ))
            })
            .max_by_key(|(priority, _, _)| *priority)
            .map(|(_, pattern, servers)| (pattern, servers))
    }

    pub fn host_for(&self, domain: &str) -> Option<&[String]> {
        self.hosts
            .iter()
            .find(|(host, _)| domain_pattern(host, false).is_ok_and(|value| value == domain))
            .map(|(_, addresses)| addresses.as_slice())
    }

    pub fn policy_outbound_for(&self, domain: &str) -> Option<&str> {
        let canonical = domain_pattern(domain, true).ok()?;
        self.policy_outbounds
            .iter()
            .find_map(|(pattern, node_id)| {
                (domain_pattern(pattern, true).ok().as_deref() == Some(canonical.as_str()))
                    .then_some(node_id.trim())
                    .filter(|id| !id.is_empty())
            })
    }

    pub fn apply_to(
        &self,
        root: &mut serde_yaml::Mapping,
        dns: &mut serde_yaml::Mapping,
        outbound_aliases: &BTreeMap<String, String>,
    ) -> Result<()> {
        use serde_yaml::Value;
        let mut outbound_domains = std::collections::HashSet::new();
        if !self.policies.is_empty() {
            let mut outbound_by_domain = BTreeMap::new();
            for (domain, node_id) in &self.policy_outbounds {
                if let Ok(canonical) = domain_pattern(domain, true) {
                    if let Some(alias) = outbound_aliases.get(node_id.trim()) {
                        outbound_domains.insert(canonical.clone());
                        outbound_by_domain.insert(canonical, alias.as_str());
                    }
                }
            }
            let policies = self
                .policies
                .iter()
                .map(|(domain, servers)| {
                    let canonical = domain_pattern(domain, true)?;
                    let resolved = if let Some(alias) = outbound_by_domain.get(&canonical) {
                        servers
                            .iter()
                            .map(|server| {
                                if server == "system" {
                                    server.clone()
                                } else {
                                    format!("{server}#{alias}")
                                }
                            })
                            .collect()
                    } else {
                        servers.clone()
                    };
                    Ok((canonical, resolved))
                })
                .collect::<Result<BTreeMap<_, _>>>()?;
            let policies = serde_yaml::to_value(policies)?;
            dns.insert("nameserver-policy".into(), policies.clone());
            dns.insert("proxy-server-nameserver-policy".into(), policies);
        }
        if !self.direct_nameserver.is_empty() {
            dns.insert(
                "direct-nameserver".into(),
                serde_yaml::to_value(&self.direct_nameserver)?,
            );
        }
        if self.direct_nameserver_follow_policy {
            dns.insert("direct-nameserver-follow-policy".into(), Value::Bool(true));
        }
        if !self.hosts.is_empty() {
            let hosts = self
                .hosts
                .iter()
                .map(|(domain, addresses)| Ok((domain_pattern(domain, false)?, addresses)))
                .collect::<Result<BTreeMap<_, _>>>()?;
            root.insert("hosts".into(), serde_yaml::to_value(hosts)?);
            dns.insert("use-hosts".into(), Value::Bool(true));
        }
        if let Some(Value::Sequence(filter)) = dns.get_mut(Value::String("fake-ip-filter".into())) {
            // Private domain policies without a bound outbound return real addresses;
            // policies routed via a bound outbound stay in Fake-IP so domain rules apply across all ports.
            for domain in self
                .fake_ip_filter
                .iter()
                .chain(self.policies.keys().filter(|domain| {
                    domain_pattern(domain, true)
                        .ok()
                        .is_none_or(|canonical| !outbound_domains.contains(&canonical))
                }))
                .chain(self.hosts.keys())
            {
                let value = Value::String(domain_pattern(domain, true)?);
                if !filter.contains(&value) {
                    filter.push(value);
                }
            }
        }
        Ok(())
    }
}

fn resolver_ipv4(value: &str) -> Option<std::net::Ipv4Addr> {
    if value == "system" {
        return None;
    }
    if value.starts_with("https://") {
        let url = url::Url::parse(value).ok()?;
        let host = url.host_str()?;
        return host.parse::<std::net::Ipv4Addr>().ok();
    }
    match resolver_address(value).ok()?.ip() {
        std::net::IpAddr::V4(v4) => Some(v4),
        std::net::IpAddr::V6(_) => None,
    }
}

pub fn domain_pattern(value: &str, allow_pattern: bool) -> Result<String> {
    let value = value
        .trim()
        .strip_suffix('.')
        .unwrap_or(value.trim())
        .to_ascii_lowercase();
    let (prefix, domain) = if allow_pattern && (value.starts_with("+.") || value.starts_with("*."))
    {
        (&value[..2], &value[2..])
    } else {
        ("", value.as_str())
    };
    ensure!(
        !domain.is_empty()
            && domain.len() <= 253
            && domain.split('.').all(|label| !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')),
        "DNS 域名无效：{value}；请使用域名或 +.example.com / *.example.com，国际域名请使用 Punycode"
    );
    ensure!(
        domain.parse::<std::net::IpAddr>().is_err(),
        "DNS 匹配项应填写域名，不能是 IP 地址"
    );
    Ok(format!("{prefix}{domain}"))
}

fn valid_ip(value: &str) -> Result<std::net::IpAddr> {
    let ip = value
        .parse::<std::net::IpAddr>()
        .context("请填写有效的 IPv4 或 IPv6 地址")?;
    ensure!(
        !ip.is_unspecified() && !ip.is_multicast(),
        "DNS 地址不能使用未指定或组播地址"
    );
    Ok(ip)
}

pub fn resolver_address(value: &str) -> Result<std::net::SocketAddr> {
    if let Ok(address) = value.parse::<std::net::SocketAddr>() {
        ensure!(address.port() != 0, "DNS 端口不能为 0");
        valid_ip(&address.ip().to_string())?;
        return Ok(address);
    }
    Ok(std::net::SocketAddr::new(valid_ip(value)?, 53))
}

fn validate_resolver(value: &str) -> Result<()> {
    if value == "system" {
        return Ok(());
    }
    if value.starts_with("https://") {
        let url = url::Url::parse(value).context("域名专用 DNS 的 HTTPS 地址无效")?;
        ensure!(
            value.len() <= 2048
                && !value.chars().any(char::is_whitespace)
                && url.host_str().is_some()
                && url.port() != Some(0)
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none(),
            "域名专用 DNS 的 HTTPS 地址不能包含账号、密码、空白或 # 参数"
        );
    } else {
        resolver_address(value).context("域名专用 DNS 请填写 IP、IP:端口、HTTPS 地址或 system")?;
    }
    Ok(())
}

impl AppInner {
    pub async fn set_dns_preferences(
        self: &Arc<Self>,
        mut preferences: DnsPreferences,
    ) -> Result<ActionResult> {
        preferences.normalize();
        preferences.validate()?;
        let _guard = self.lock_config_after_background_scan().await?;
        {
            let connection = self.connection.lock().await;
            let data = self.data.read().await;
            ensure!(
                !(connection.connected
                    && data.connection_mode == crate::models::ConnectionMode::Tun
                    && data.dns.effective_fake_ip_range() != preferences.effective_fake_ip_range()),
                "请先断开 TUN 连接，再修改虚拟地址段（Fake-IP）；重新连接后生效"
            );
        }
        // Validate DNS even when disconnected or enhanced DNS is currently off.
        // A direct-only candidate retains direct outbound nodes for DNS binding checks.
        let mut candidate = self.data.read().await.clone();
        candidate.dns = preferences.clone();
        candidate.direct_only = true;
        candidate.dns_enhanced = true;
        let own_tun = self.own_tun_interface_names().await;
        crate::tun::validate_network_invariants(&candidate, &own_tun)?;
        let core = self.core_path().context("请先安装内核，再保存 DNS 设置")?;
        let config = crate::config::build_runtime_config(
            &candidate,
            candidate.proxy_port,
            false,
            &self.runtime_dir,
        )?;
        crate::core::validate_config(&core, &self.runtime_dir, &config.yaml).await?;
        self.transact_routing_data_locked(|data| {
            data.dns = preferences;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("DNS 设置已保存，后续节点核验也会使用这些策略".into()),
        })
    }

    pub async fn test_dns(
        self: &Arc<Self>,
        mut preferences: DnsPreferences,
        domain: Option<String>,
        record_type: crate::dns_probe::RecordType,
    ) -> Result<Vec<crate::dns_probe::DnsTestResult>> {
        preferences.normalize();
        preferences.validate()?;
        let probe_domain =
            domain_pattern(domain.as_deref().unwrap_or(crate::dns_probe::DEFAULT_DOMAIN), false)?;
        let matched_outbound_iface = {
            let data = self.data.read().await;
            let policy_node_iface = preferences
                .policy_for(&probe_domain)
                .and_then(|(rule, _)| preferences.policy_outbound_for(rule))
                .and_then(|node_id| data.node(node_id))
                .filter(|node| node.is_direct() && data.node_available(node))
                .and_then(|node| data.effective_node_interface(node).map(str::to_owned));
            let global_iface = data
                .default_outbound_interface
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            policy_node_iface.or(global_iface)
        };
        let bind = if let Some(iface) = matched_outbound_iface {
            let (ipv4, ipv6) = crate::network_interfaces::interface_bind_ips(&iface).await;
            Some(crate::dns_probe::ProbeBindTarget {
                interface: iface,
                ipv4,
                ipv6,
            })
        } else {
            None
        };
        crate::dns_probe::test_record_with_bind(preferences, domain, record_type, bind).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_matching_is_specific_and_validation_rejects_ambiguous_input() {
        let mut prefs = DnsPreferences::default();
        prefs.policies = [
            ("+.corp.example".into(), vec!["192.0.2.1".into()]),
            ("*.corp.example".into(), vec!["192.0.2.2:5353".into()]),
            ("nas.corp.example".into(), vec!["system".into()]),
            (
                "+.dept.corp.example".into(),
                vec!["https://dns.example/query".into()],
            ),
        ]
        .into();
        prefs.validate().unwrap();
        for (domain, expected) in [
            ("corp.example", "+.corp.example"),
            ("a.corp.example", "*.corp.example"),
            ("a.b.corp.example", "+.corp.example"),
            ("nas.corp.example", "nas.corp.example"),
            ("a.dept.corp.example", "+.dept.corp.example"),
        ] {
            assert_eq!(prefs.policy_for(domain).unwrap().0, expected);
        }
        assert!(prefs.policy_for("notcorp.example").is_none());
        prefs
            .policies
            .insert("NAS.CORP.EXAMPLE.".into(), vec!["system".into()]);
        assert!(prefs.validate().is_err());
        for bad in [
            "*.example",
            "bad domain",
            "127.0.0.1",
            "a..example",
            "example..",
        ] {
            assert!(domain_pattern(bad, false).is_err(), "{bad}");
        }
        for bad in [
            "0.0.0.0",
            "192.0.2.1:0",
            "dns.example:53",
            "https://user@dns.example/query",
            "https://dns.example/query#proxy",
        ] {
            assert!(validate_resolver(bad).is_err(), "{bad}");
        }
        let legacy: DnsPreferences = serde_json::from_str(
            r#"{"bootstrap":["1.1.1.1"],"upstreams":["https://dns.example/query"]}"#,
        )
        .unwrap();
        let encoded = serde_json::to_value(legacy).unwrap();
        assert_eq!(
            encoded.as_object().unwrap().len(),
            2,
            "empty additions must not change legacy backup hashes"
        );
    }

    #[test]
    fn rejects_dns_cycles_and_unsupported_upstream_parameters() {
        let mut prefs = DnsPreferences::default();
        for bad in ["dns.example", "1.1.1.1:53", "0.0.0.0", "224.0.0.1"] {
            prefs.bootstrap = vec![bad.into()];
            assert!(prefs.validate().is_err(), "{bad}");
        }
        prefs.bootstrap = vec!["::1".into(), "1.1.1.1".into()];
        for bad in [
            "http://dns.example/dns-query",
            "https://user:pass@dns.example/dns-query",
            "https://dns.example/dns-query#proxy",
            "https://dns.example:0/dns-query",
            "https://dns.example/with space",
        ] {
            prefs.upstreams = vec![bad.into()];
            assert!(prefs.validate().is_err(), "{bad}");
        }
        prefs.upstreams = vec![
            " https://dns.example/dns-query ".into(),
            "https://dns.example/dns-query".into(),
        ];
        prefs.normalize();
        prefs.validate().unwrap();
        assert_eq!(prefs.upstreams.len(), 1);
    }

    #[test]
    fn fake_ip_range_and_policy_outbounds_validate_and_emit_correctly() {
        let mut prefs = DnsPreferences::default();
        prefs.fake_ip_range = Some("198.19.0.1/16".into());
        prefs.policies = [
            ("+.corp.example".into(), vec!["198.18.0.2".into()]),
            ("+.system.example".into(), vec!["system".into()]),
            ("+.plain.example".into(), vec!["223.5.5.5".into()]),
        ]
        .into();
        prefs.policy_outbounds = [("+.corp.example".into(), "direct-1".into())].into();
        prefs.validate().unwrap();
        assert_eq!(prefs.effective_fake_ip_range(), "198.19.0.1/16");

        let mut collision = prefs.clone();
        collision.policies.insert("+.bad.example".into(), vec!["198.19.0.2".into()]);
        assert!(collision.validate().is_err());

        for bad in ["8.8.8.8/16", "198.18.0.1/32", "198.18.0.1/7", "not-cidr"] {
            let mut p = DnsPreferences::default();
            p.fake_ip_range = Some(bad.into());
            assert!(p.validate().is_err(), "expected err for {bad}");
        }

        let outbounds: BTreeMap<String, String> =
            [("direct-1".into(), "DNS-OUT-1".into())].into();
        let mut root = serde_yaml::Mapping::new();
        let mut dns_map = serde_yaml::Mapping::new();
        dns_map.insert(
            serde_yaml::Value::String("fake-ip-filter".into()),
            serde_yaml::Value::Sequence(Vec::new()),
        );
        prefs.apply_to(&mut root, &mut dns_map, &outbounds).unwrap();
        let policy = dns_map
            .get(serde_yaml::Value::String("nameserver-policy".into()))
            .unwrap()
            .as_mapping()
            .unwrap();
        let corp_entries = policy
            .get(serde_yaml::Value::String("+.corp.example".into()))
            .unwrap()
            .as_sequence()
            .unwrap();
        assert_eq!(corp_entries[0].as_str(), Some("198.18.0.2#DNS-OUT-1"));
        let filter: Vec<&str> = dns_map
            .get(serde_yaml::Value::String("fake-ip-filter".into()))
            .unwrap()
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(!filter.contains(&"+.corp.example"));
        assert!(filter.contains(&"+.system.example"));
        assert!(filter.contains(&"+.plain.example"));

        let encoded = serde_json::to_value(DnsPreferences::default()).unwrap();
        assert_eq!(encoded.as_object().unwrap().len(), 2);
    }

    #[test]
    fn direct_nameserver_and_follow_policy_validate_and_emit() {
        let mut prefs = DnsPreferences::default();
        prefs.direct_nameserver = vec![
            " 223.5.5.5 ".into(),
            "223.5.5.5".into(),
            "114.114.114.114:53".into(),
            "https://doh.pub/dns-query".into(),
            "system".into(),
        ];
        prefs.direct_nameserver_follow_policy = true;
        prefs.normalize();
        prefs.validate().unwrap();
        assert_eq!(prefs.direct_nameserver.len(), 4);

        // Control char must be rejected (not trimmed away by normalize).
        let mut ctrl = DnsPreferences::default();
        ctrl.direct_nameserver = vec!["1.1.1.1\n".into()];
        ctrl.normalize();
        assert!(ctrl.validate().is_err());

        // Fake-IP overlap rejected.
        let mut overlap = DnsPreferences::default();
        overlap.direct_nameserver = vec!["198.18.0.2".into()];
        assert!(overlap.validate().is_err());

        // Max 8 enforced.
        let mut too_many = DnsPreferences::default();
        too_many.direct_nameserver = (1..=9).map(|i| format!("192.0.2.{i}")).collect();
        assert!(too_many.validate().is_err());

        let mut root = serde_yaml::Mapping::new();
        let mut dns_map = serde_yaml::Mapping::new();
        prefs.apply_to(&mut root, &mut dns_map, &BTreeMap::new()).unwrap();
        assert_eq!(
            dns_map["direct-nameserver"].as_sequence().unwrap().len(),
            4
        );
        assert_eq!(
            dns_map["direct-nameserver-follow-policy"].as_bool(),
            Some(true)
        );
    }
}
