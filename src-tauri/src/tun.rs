use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TunPreferences {
    pub mtu: u16,
    pub excluded_routes: Vec<String>,
}
impl Default for TunPreferences {
    fn default() -> Self {
        Self {
            mtu: 9000,
            excluded_routes: Vec::new(),
        }
    }
}
impl TunPreferences {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn normalized(mut self) -> Result<Self> {
        ensure!(
            (1280..=9000).contains(&self.mtu),
            "TUN MTU 应在 1280 至 9000 之间"
        );
        ensure!(self.excluded_routes.len() <= 128, "TUN 排除网段最多 128 条");
        let mut routes = std::collections::BTreeSet::new();
        for value in &self.excluded_routes {
            let value = value.trim();
            let net: ipnet::IpNet = if let Ok(ip) = value.parse::<std::net::IpAddr>() {
                ipnet::IpNet::from(ip)
            } else {
                value
                    .parse()
                    .context("TUN 排除网段需使用 IPv4 / IPv6 CIDR，例如 10.0.0.0/8")?
            };
            ensure!(
                net.prefix_len() != 0,
                "不能排除全部网络（/0），请填写 VPN 实际使用的网段"
            );
            let net = net.trunc();
            // Excluding fake IP addresses bypasses the only component that can resolve them.
            let fake: ipnet::IpNet = "198.18.0.0/16".parse().unwrap();
            ensure!(
                !net.contains(&fake.addr()) && !fake.contains(&net.addr()),
                "排除网段不能覆盖智能 DNS 使用的 198.18.0.0/16"
            );
            routes.insert(net.to_string());
        }
        self.excluded_routes = routes.into_iter().collect();
        Ok(self)
    }
}
impl crate::state::AppInner {
    pub async fn set_tun_preferences(
        self: &std::sync::Arc<Self>,
        preferences: TunPreferences,
    ) -> Result<crate::models::ActionResult> {
        let preferences = preferences.normalized()?;
        self.transact_routing_data(|data| {
            data.tun = preferences;
            Ok(())
        })
        .await?;
        Ok(crate::models::ActionResult {
            snapshot: self.snapshot().await,
            message: Some("TUN 兼容性设置已保存，下次 TUN 连接生效".into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_and_canonicalizes_routes() {
        let prefs = TunPreferences {
            mtu: 1400,
            excluded_routes: vec![
                "10.1.2.3/8".into(),
                "10.0.0.0/8".into(),
                "fd00::123/64".into(),
            ],
        }
        .normalized()
        .unwrap();
        assert_eq!(prefs.excluded_routes, ["10.0.0.0/8", "fd00::/64"]);
        for route in [
            "0.0.0.0/0",
            "::/0",
            "198.18.0.0/15",
            "198.18.1.0/24",
            "bad/24",
        ] {
            assert!(
                TunPreferences {
                    excluded_routes: vec![route.into()],
                    ..Default::default()
                }
                .normalized()
                .is_err(),
                "{route}"
            );
        }
        assert!(
            TunPreferences {
                mtu: 1279,
                ..Default::default()
            }
            .normalized()
            .is_err()
        );
    }
    #[test]
    fn settings_are_device_local_and_config_uses_them() {
        let mut state = crate::models::StoredState {
            direct_only: true,
            ..Default::default()
        };
        state.tun = TunPreferences {
            mtu: 1400,
            excluded_routes: vec!["10.0.0.0/8".into(), "fd00::/64".into()],
        };
        assert_eq!(
            crate::backup::portable_config(&state, false).tun,
            TunPreferences::default()
        );
        assert_eq!(crate::backup::portable_config(&state, true).tun, state.tun);
        let runtime =
            crate::config::build_runtime_config(&state, 7890, true, std::path::Path::new("/tmp"))
                .unwrap();
        let yaml: serde_yaml::Value = serde_yaml::from_str(&runtime.yaml).unwrap();
        assert_eq!(yaml["tun"]["mtu"].as_u64(), Some(1400));
        assert_eq!(
            yaml["tun"]["route-exclude-address"][1].as_str(),
            Some("fd00::/64")
        );
    }
}
