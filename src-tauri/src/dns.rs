use crate::{models::ActionResult, state::AppInner};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DnsPreferences {
    pub bootstrap: Vec<String>,
    pub upstreams: Vec<String>,
}

impl Default for DnsPreferences {
    fn default() -> Self {
        Self {
            bootstrap: vec!["223.5.5.5".into(), "119.29.29.29".into()],
            upstreams: vec![
                "https://dns.alidns.com/dns-query".into(),
                "https://doh.pub/dns-query".into(),
            ],
        }
    }
}

impl DnsPreferences {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn normalize(&mut self) {
        for list in [&mut self.bootstrap, &mut self.upstreams] {
            let mut seen = std::collections::HashSet::new();
            *list = list
                .iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty() && seen.insert(s.clone()))
                .collect();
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
        Ok(())
    }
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
            message: Some("DNS 上游已保存，后续节点核验也会使用这些地址".into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
