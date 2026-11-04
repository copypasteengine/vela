use crate::{models::ActionResult, state::AppInner};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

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
        }
    }
}

impl DnsPreferences {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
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
        for map in [&mut self.policies, &mut self.hosts] {
            for values in map.values_mut() {
                *values = values.iter().map(|value| value.trim().to_owned()).collect();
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

    pub fn apply_to(
        &self,
        root: &mut serde_yaml::Mapping,
        dns: &mut serde_yaml::Mapping,
    ) -> Result<()> {
        use serde_yaml::Value;
        if !self.policies.is_empty() {
            let policies = self
                .policies
                .iter()
                .map(|(domain, servers)| Ok((domain_pattern(domain, true)?, servers)))
                .collect::<Result<BTreeMap<_, _>>>()?;
            let policies = serde_yaml::to_value(policies)?;
            dns.insert("nameserver-policy".into(), policies.clone());
            dns.insert("proxy-server-nameserver-policy".into(), policies);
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
            // Private domain policies and static hosts return real addresses.
            for domain in self
                .fake_ip_filter
                .iter()
                .chain(self.policies.keys())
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
        // Validate DNS even when disconnected or enhanced DNS is currently off.
        // A direct-only candidate needs no verified node and never starts TUN.
        let mut candidate = self.data.read().await.clone();
        candidate.dns = preferences.clone();
        candidate.direct_only = true;
        candidate.dns_enhanced = true;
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
}
