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

    #[cfg(test)]
    pub fn normalized(self) -> Result<Self> {
        let default_fake: ipnet::Ipv4Net = "198.18.0.0/16".parse().unwrap();
        self.normalized_with_fake_ip(default_fake)
    }

    pub fn normalized_with_fake_ip(mut self, fake_ip_net: ipnet::Ipv4Net) -> Result<Self> {
        ensure!(
            (1280..=9000).contains(&self.mtu),
            "TUN MTU 应在 1280 至 9000 之间"
        );
        ensure!(self.excluded_routes.len() <= 128, "TUN 排除网段最多 128 条");
        let mut routes = std::collections::BTreeSet::new();
        let fake = ipnet::IpNet::V4(fake_ip_net.trunc());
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
                "不能排除全部网络（/0），请填写实际需要绕过 TUN 的网段"
            );
            let net = net.trunc();
            // Excluding fake IP addresses bypasses the only component that can resolve them.
            ensure!(
                !net.contains(&fake.addr()) && !fake.contains(&net.addr()),
                "排除网段不能覆盖智能 DNS 使用的 {fake}"
            );
            routes.insert(net.to_string());
        }
        self.excluded_routes = routes.into_iter().collect();
        Ok(self)
    }
}

pub fn validate_network_invariants(
    state: &crate::models::StoredState,
    own_tun_interfaces: &[String],
) -> Result<()> {
    state.dns.validate()?;
    let fake_net = state.dns.effective_fake_ip_net();
    state.tun.clone().normalized_with_fake_ip(fake_net)?;
    for (domain, node_id) in &state.dns.policy_outbounds {
        let node = state
            .node(node_id)
            .ok_or_else(|| anyhow::anyhow!("域名专用 DNS（{domain}）绑定的直连节点已不存在"))?;
        ensure!(
            node.is_direct(),
            "域名专用 DNS（{domain}）仅支持绑定直连网卡节点"
        );
        ensure!(
            state.node_available(node),
            "域名专用 DNS（{domain}）绑定的节点来源已停用"
        );
    }
    if let Some(iface) = state.default_outbound_interface.as_deref() {
        ensure!(
            !crate::network_interfaces::is_own_tun_interface(iface, own_tun_interfaces),
            "默认出站网卡不能指向应用自身的 TUN 接口"
        );
    }
    for node in state
        .nodes
        .iter()
        .filter(|node| node.is_direct() && state.node_available(node))
    {
        if let Some(iface) = state.effective_node_interface(node) {
            ensure!(
                !crate::network_interfaces::is_own_tun_interface(iface, own_tun_interfaces),
                "直连节点「{}」绑定的网卡不能指向应用自身的 TUN 接口",
                node.name
            );
        }
    }
    for rule in state.rules.iter().filter(|rule| rule.enabled) {
        if let Some(iface) = rule.outbound_interface_trimmed() {
            ensure!(
                !crate::network_interfaces::is_own_tun_interface(iface, own_tun_interfaces),
                "规则「{}」绑定的出站网卡不能指向应用自身的 TUN 接口",
                rule.value
            );
        }
    }
    if state.dns.fake_ip_range.is_some() {
        for (name, nic_net) in
            crate::network_interfaces::active_interface_ipv4_nets(own_tun_interfaces, None)
        {
            let overlaps = (nic_net.prefix_len() <= fake_net.prefix_len()
                && nic_net.contains(&fake_net.network()))
                || (fake_net.prefix_len() <= nic_net.prefix_len()
                    && fake_net.contains(&nic_net.network()));
            ensure!(
                !overlaps,
                "Fake-IP 地址段（{fake_net}）与当前网卡「{name}」所在网段（{nic_net}）重叠，请改用未冲突网段（如 198.19.0.1/16）"
            );
        }
    }
    Ok(())
}

impl crate::state::AppInner {
    pub async fn set_tun_preferences(
        self: &std::sync::Arc<Self>,
        preferences: TunPreferences,
    ) -> Result<crate::models::ActionResult> {
        let fake_ip_net = self.data.read().await.dns.effective_fake_ip_net();
        let preferences = preferences.normalized_with_fake_ip(fake_ip_net)?;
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

    #[test]
    fn rejects_overlap_between_custom_fake_ip_range_and_excluded_routes() {
        let custom_fake: ipnet::Ipv4Net = "198.19.0.0/16".parse().unwrap();
        let conflict = TunPreferences {
            mtu: 9000,
            excluded_routes: vec!["198.19.0.0/16".into()],
        }
        .normalized_with_fake_ip(custom_fake);
        assert!(conflict.is_err());

        let allowed = TunPreferences {
            mtu: 9000,
            excluded_routes: vec!["198.18.0.0/16".into()],
        }
        .normalized_with_fake_ip(custom_fake);
        assert!(allowed.is_ok());
    }
}
