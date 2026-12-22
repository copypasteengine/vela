use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_yaml::Value;
use std::collections::BTreeMap;

pub const DATA_VERSION: u32 = 4;
/// Device-local override sentinel meaning "ignore synced interface binding on this device and follow default outbound."
pub const INTERFACE_OVERRIDE_DEFAULT: &str = "__default__";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoredState {
    pub version: u32,
    pub subscriptions: Vec<SubscriptionSource>,
    pub nodes: Vec<ManagedNode>,
    pub rules: Vec<RouteRule>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rule_resources: BTreeMap<String, crate::rule_resources::Resource>,
    pub selected_region: Option<String>,
    pub default_exit_mode: DefaultExitMode,
    pub region_pins: BTreeMap<String, String>,
    pub fallback: DefaultFallback,
    pub direct_only: bool,
    pub global_proxy: bool,
    #[serde(default, rename = "selectedNodeId", skip_serializing)]
    pub legacy_selected_node_id: Option<String>,
    #[serde(default, rename = "mode", skip_serializing)]
    pub legacy_mode: Option<LegacyRouteMode>,
    pub connection_mode: ConnectionMode,
    pub allow_lan: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lan_listen_interfaces: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lan_allowed_ips: Vec<String>,
    pub proxy_port: u16,
    pub dns_enhanced: bool,
    #[serde(default, skip_serializing_if = "crate::dns::DnsPreferences::is_default")]
    pub dns: crate::dns::DnsPreferences,
    #[serde(default, skip_serializing_if = "crate::tun::TunPreferences::is_default")]
    pub tun: crate::tun::TunPreferences,
    pub ipv6_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_outbound_interface: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub direct_interface_overrides: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rule_interface_overrides: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub close_connections_on_switch: bool,
    pub silent_start: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_connect: bool,
    #[serde(
        default,
        skip_serializing_if = "crate::system_proxy::SystemProxyBypassPreferences::is_default"
    )]
    pub system_proxy_bypass: crate::system_proxy::SystemProxyBypassPreferences,
    #[serde(
        default,
        skip_serializing_if = "RoutingStrategyPreferences::is_default"
    )]
    pub routing_strategy: RoutingStrategyPreferences,
    pub theme: ThemePreference,
    pub core_auto_check: bool,
    pub core_auto_update: bool,
    pub geoip: crate::geodata::GeoPreferences,
    pub maintenance: crate::maintenance::MaintenancePreferences,
    /// Runtime-only: missing resources pause rules without changing user intent.
    #[serde(skip)]
    pub geoip_unavailable: bool,
    #[serde(skip)]
    pub block_unavailable_regions: bool,
    #[serde(skip)]
    pub node_stability_scores: BTreeMap<String, u8>,
}

impl Default for StoredState {
    fn default() -> Self {
        Self {
            version: DATA_VERSION,
            subscriptions: Vec::new(),
            nodes: Vec::new(),
            rules: Vec::new(),
            rule_resources: BTreeMap::new(),
            selected_region: None,
            default_exit_mode: DefaultExitMode::Region,
            region_pins: BTreeMap::new(),
            fallback: DefaultFallback::default(),
            direct_only: false,
            global_proxy: false,
            legacy_selected_node_id: None,
            legacy_mode: None,
            connection_mode: ConnectionMode::default(),
            allow_lan: false,
            lan_listen_interfaces: Vec::new(),
            lan_allowed_ips: Vec::new(),
            proxy_port: 7890,
            dns_enhanced: true,
            dns: Default::default(),
            tun: Default::default(),
            ipv6_enabled: false,
            default_outbound_interface: None,
            direct_interface_overrides: BTreeMap::new(),
            rule_interface_overrides: BTreeMap::new(),
            close_connections_on_switch: false,
            silent_start: true,
            auto_connect: false,
            system_proxy_bypass: Default::default(),
            routing_strategy: Default::default(),
            theme: ThemePreference::default(),
            core_auto_check: true,
            core_auto_update: false,
            geoip: Default::default(),
            maintenance: Default::default(),
            geoip_unavailable: false,
            block_unavailable_regions: false,
            node_stability_scores: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DefaultExitMode {
    #[default]
    Region,
    Auto,
}

impl StoredState {
    pub fn normalize(&mut self) {
        self.version = DATA_VERSION;
        self.nodes.retain(|node| !node.name.trim().is_empty());
        self.default_outbound_interface = self
            .default_outbound_interface
            .take()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        self.lan_listen_interfaces =
            crate::core::normalize_lan_listen_interfaces(&self.lan_listen_interfaces);
        if let Ok(normalized) = crate::core::normalize_lan_allowed_ips(&self.lan_allowed_ips) {
            self.lan_allowed_ips = normalized;
        }
        let node_ids: std::collections::HashSet<&str> =
            self.nodes.iter().map(|node| node.id.as_str()).collect();
        let direct_node_ids: std::collections::HashSet<&str> = self
            .nodes
            .iter()
            .filter(|node| node.is_direct())
            .map(|node| node.id.as_str())
            .collect();
        let overrides = std::mem::take(&mut self.direct_interface_overrides);
        self.direct_interface_overrides = overrides
            .into_iter()
            .filter_map(|(id, iface)| {
                if iface.chars().any(char::is_control) {
                    return None;
                }
                let trimmed = iface.trim();
                if trimmed.is_empty() || trimmed.len() > 128 {
                    return None;
                }
                let node = self.nodes.iter().find(|n| n.id == id)?;
                if trimmed == INTERFACE_OVERRIDE_DEFAULT {
                    return (!node.is_direct()).then(|| (id, trimmed.to_string()));
                }
                (!crate::network_interfaces::is_own_tun_interface(trimmed, &[]))
                    .then(|| (id, trimmed.to_string()))
            })
            .collect();
        self.dns.normalize();
        let policy_keys: std::collections::HashMap<String, Vec<String>> = self
            .dns
            .policies
            .iter()
            .filter_map(|(domain, servers)| {
                crate::dns::domain_pattern(domain, true)
                    .ok()
                    .map(|canonical| (canonical, servers.clone()))
            })
            .collect();
        self.dns.policy_outbounds.retain(|domain, node_id| {
            crate::dns::domain_pattern(domain, true)
                .ok()
                .and_then(|canonical| policy_keys.get(&canonical))
                .is_some_and(|servers| !servers.iter().any(|server| server == "system"))
                && direct_node_ids.contains(node_id.as_str())
        });
        if let Some(node_id) = self.legacy_selected_node_id.take() {
            if let Some(geo) = self
                .nodes
                .iter()
                .find(|node| node.id == node_id)
                .and_then(|node| node.geo.as_ref())
            {
                let code = geo.country_code.to_ascii_uppercase();
                if self.selected_region.is_none() {
                    self.selected_region = Some(code.clone());
                }
                self.region_pins.entry(code).or_insert(node_id);
            }
        }
        if let Some(mode) = self.legacy_mode.take() {
            match mode {
                LegacyRouteMode::Rules => self.fallback = DefaultFallback::Proxy,
                LegacyRouteMode::RuleDirect => self.fallback = DefaultFallback::Direct,
                LegacyRouteMode::Global => {
                    self.global_proxy = true;
                    self.fallback = DefaultFallback::Direct;
                }
            }
        }
        let pins = std::mem::take(&mut self.region_pins);
        self.region_pins = pins
            .into_iter()
            .filter_map(|(code, node_id)| {
                let code = code.trim().to_ascii_uppercase();
                self.nodes
                    .iter()
                    .find(|node| node.id == node_id && !node.is_direct())?;
                // A verified country change must not silently unpin a user's
                // fixed route. The runtime blocks this pin until corrected.
                Some((code, node_id))
            })
            .collect();
        if let Some(code) = self.selected_region.clone() {
            let code = code.trim().to_ascii_uppercase();
            self.selected_region =
                (code.len() == 2 && code.bytes().all(|c| c.is_ascii_alphabetic())).then_some(code);
        }
        let subscription_ids = self
            .subscriptions
            .iter()
            .map(|source| source.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        for rule in &mut self.rules {
            rule.outbound_interface = if rule.target.kind == TargetKind::Reject {
                None
            } else {
                rule.outbound_interface
                    .take()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
            };
        }
        self.rules.retain(|rule| {
            if rule.validate().is_err() || rule.value.trim().is_empty() {
                return false;
            }
            rule.subscription_id
                .as_deref()
                .is_none_or(|id| subscription_ids.contains(id))
                && (rule.target.kind != TargetKind::Node
                    || rule
                        .target
                        .value
                        .as_deref()
                        .is_some_and(|id| node_ids.contains(id)))
        });
        let rule_overrides = std::mem::take(&mut self.rule_interface_overrides);
        self.rule_interface_overrides = rule_overrides
            .into_iter()
            .filter_map(|(id, iface)| {
                if iface.chars().any(char::is_control) {
                    return None;
                }
                let trimmed = iface.trim();
                if trimmed.is_empty() || trimmed.len() > 128 {
                    return None;
                }
                let rule = self.rules.iter().find(|r| r.id == id)?;
                if rule.target.kind == TargetKind::Reject {
                    return None;
                }
                if trimmed == INTERFACE_OVERRIDE_DEFAULT {
                    return Some((id, trimmed.to_string()));
                }
                (!crate::network_interfaces::is_own_tun_interface(trimmed, &[]))
                    .then(|| (id, trimmed.to_string()))
            })
            .collect();
    }

    pub fn source_enabled(&self, id: Option<&str>) -> bool {
        id.is_none_or(|id| {
            self.subscriptions
                .iter()
                .find(|s| s.id == id)
                .is_some_and(|s| s.enabled)
        })
    }
    pub fn node_available(&self, node: &ManagedNode) -> bool {
        self.source_enabled(node.subscription_id.as_deref())
    }
    fn base_rule_pause_reason(&self, rule: &RouteRule, geoip_unavailable: bool) -> Option<String> {
        if !rule.enabled {
            Some("规则已停用".into())
        } else if !self.source_enabled(rule.subscription_id.as_deref()) {
            Some("来源已停用".into())
        } else if self.direct_only {
            Some("直连模式下暂停".into())
        } else if self.global_proxy {
            Some("全局模式下暂停".into())
        } else if rule.match_type == MatchType::GeoIp && !self.geoip.enabled {
            Some("GeoIP 已关闭".into())
        } else if rule.match_type == MatchType::GeoIp && geoip_unavailable {
            Some("等待 GeoIP 数据库；可先连接代理再下载".into())
        } else if crate::rule_resources::key(rule.match_type, &rule.value).is_some_and(|key| !self.rule_resources.contains_key(&key)) {
            Some("等待规则资源；请重新导入订阅或刷新资源".into())
        } else if crate::rule_resources::key(rule.match_type, &rule.value).and_then(|key| self.rule_resources.get(&key)).is_some_and(|r| r.needs_geoip()) && (!self.geoip.enabled || geoip_unavailable) {
            Some("规则集需要 GeoIP 数据库；请开启并下载数据库".into())
        } else if rule.target.kind == TargetKind::Node
            && rule
                .target
                .value
                .as_deref()
                .and_then(|id| self.node(id))
                .is_some_and(|n| !self.node_available(n))
        {
            Some("目标节点来源已停用".into())
        } else {
            None
        }
    }
    pub fn ordered_rules(&self) -> Vec<&RouteRule> {
        self.rules.iter().collect()
    }
    /// Resolve once per config/snapshot, never scan all earlier rules per row.
    pub fn rule_pause_reasons(&self) -> std::collections::HashMap<String, String> {
        self.rule_pause_reasons_with_geo(self.geoip_unavailable)
    }

    pub fn rule_pause_reasons_with_geo(
        &self,
        geoip_unavailable: bool,
    ) -> std::collections::HashMap<String, String> {
        let mut paused = std::collections::HashMap::new();
        let mut first = std::collections::HashMap::<String, (usize, &RouteRule)>::new();
        for (index, rule) in self.ordered_rules().into_iter().enumerate() {
            if let Some(reason) = self.base_rule_pause_reason(rule, geoip_unavailable) {
                paused.insert(rule.id.clone(), reason);
                continue;
            }
            let key = rule.condition_key();
            if let Some((priority, winner)) = first.get(&key) {
                let source = winner
                    .subscription_id
                    .as_deref()
                    .and_then(|id| self.subscriptions.iter().find(|s| s.id == id))
                    .map_or("本地规则", |s| s.name.as_str());
                let kind = if winner.target.kind == rule.target.kind
                    && winner.target.value == rule.target.value
                    && self.effective_rule_interface(winner) == self.effective_rule_interface(rule)
                {
                    "条件重复，沿用"
                } else {
                    "目标冲突，优先采用"
                };
                paused.insert(
                    rule.id.clone(),
                    format!("{kind}第 {priority} 条（{source}）"),
                );
            } else {
                first.insert(key, (index + 1, rule));
            }
        }
        paused
    }
    #[cfg(test)]
    pub fn rule_pause_reason(&self, rule: &RouteRule) -> Option<String> {
        self.rule_pause_reasons().remove(&rule.id)
    }
    #[cfg(test)]
    pub fn rule_effective(&self, rule: &RouteRule) -> bool {
        self.rule_pause_reason(rule).is_none()
    }
    pub fn node(&self, id: &str) -> Option<&ManagedNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn effective_node_interface<'a>(&'a self, node: &'a ManagedNode) -> Option<&'a str> {
        if let Some(overridden) = self
            .direct_interface_overrides
            .get(&node.id)
            .map(String::as_str)
            .filter(|raw| !raw.chars().any(char::is_control))
            .map(str::trim)
            .filter(|value| !value.is_empty() && value.len() <= 128)
        {
            if overridden == INTERFACE_OVERRIDE_DEFAULT {
                if !node.is_direct() {
                    return None;
                }
            } else {
                return Some(overridden);
            }
        }
        node.proxy_interface_name()
    }

    pub fn node_interface_overridden(&self, node: &ManagedNode) -> bool {
        self.direct_interface_overrides
            .get(&node.id)
            .map(String::as_str)
            .filter(|raw| !raw.chars().any(char::is_control))
            .map(str::trim)
            .filter(|value| !value.is_empty() && value.len() <= 128)
            .is_some_and(|value| {
                if value == INTERFACE_OVERRIDE_DEFAULT {
                    !node.is_direct()
                } else {
                    true
                }
            })
    }

    pub fn effective_rule_interface<'a>(&'a self, rule: &'a RouteRule) -> Option<&'a str> {
        if rule.target.kind == TargetKind::Reject {
            return None;
        }
        if let Some(overridden) = self
            .rule_interface_overrides
            .get(&rule.id)
            .map(String::as_str)
            .filter(|raw| !raw.chars().any(char::is_control))
            .map(str::trim)
            .filter(|value| !value.is_empty() && value.len() <= 128)
        {
            return (overridden != INTERFACE_OVERRIDE_DEFAULT).then_some(overridden);
        }
        rule.outbound_interface_trimmed()
    }

    pub fn rule_interface_overridden(&self, rule: &RouteRule) -> bool {
        if rule.target.kind == TargetKind::Reject {
            return false;
        }
        self.rule_interface_overrides
            .get(&rule.id)
            .map(String::as_str)
            .filter(|raw| !raw.chars().any(char::is_control))
            .map(str::trim)
            .is_some_and(|value| !value.is_empty() && value.len() <= 128)
    }
}

pub fn default_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NodeFilter {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclude_info_nodes: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_pattern: Option<String>,
}

impl NodeFilter {
    pub fn is_default(&self) -> bool {
        !self.exclude_info_nodes
            && self
                .exclude_pattern
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
    }

    pub fn normalized(mut self) -> Self {
        self.exclude_pattern = self
            .exclude_pattern
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubscriptionFetchMode {
    #[default]
    Auto,
    Direct,
    Proxy,
}

impl SubscriptionFetchMode {
    pub fn is_default(&self) -> bool {
        *self == Self::Auto
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionSource {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_enabled")]
    pub auto_update: bool,
    #[serde(default, skip_serializing_if = "SubscriptionFetchMode::is_default")]
    pub fetch_mode: SubscriptionFetchMode,
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: Option<DateTime<Utc>>,
    pub node_count: usize,
    pub last_error: Option<String>,
    #[serde(default)]
    pub import_rules: bool,
    #[serde(default)]
    pub rule_count: usize,
    #[serde(default)]
    pub rule_import_note: Option<String>,
    #[serde(default)]
    pub usage: Option<SubscriptionUsage>,
    #[serde(default)]
    pub refresh: crate::maintenance::RefreshMetadata,
    #[serde(default, skip_serializing_if = "NodeFilter::is_default")]
    pub node_filter: NodeFilter,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionUsage {
    pub upload_bytes: u64,
    pub download_bytes: u64,
    pub total_bytes: u64,
    pub expires_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedNode {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub protocol: String,
    pub server: String,
    pub port: u16,
    pub subscription_id: Option<String>,
    pub manual: bool,
    pub proxy: Value,
    pub geo: Option<GeoInfo>,
    pub latency_ms: Option<u32>,
    pub checked_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub probe_error: Option<String>,
}

impl ManagedNode {
    pub fn is_direct(&self) -> bool {
        self.protocol.eq_ignore_ascii_case("direct")
    }

    pub fn needs_geo_verification(&self) -> bool {
        !self.is_direct()
    }

    pub fn is_rule_target_ready(&self) -> bool {
        self.is_direct() || (self.geo.is_some() && self.probe_error.is_none())
    }

    pub fn proxy_interface_name(&self) -> Option<&str> {
        self.proxy["interface-name"]
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoInfo {
    pub ip: String,
    pub country_code: String,
    pub country: String,
    pub city: Option<String>,
    pub region: Option<String>,
    pub asn: Option<u32>,
    pub organization: Option<String>,
    pub source: String,
    pub checked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LegacyRouteMode {
    Rules,
    #[default]
    RuleDirect,
    Global,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DefaultFallback {
    #[default]
    Direct,
    Proxy,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RoutingPolicy {
    Direct,
    Split,
    Global,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionMode {
    #[default]
    SystemProxy,
    Tun,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ThemePreference {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AutoSelectStrategy {
    #[default]
    UrlTest,
    Fallback,
}

pub const DEFAULT_HEALTH_CHECK_URL: &str = "https://www.gstatic.com/generate_204";
pub const DEFAULT_HEALTH_CHECK_INTERVAL_SECS: u64 = 60;
pub const DEFAULT_HEALTH_CHECK_TOLERANCE_MS: u64 = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RoutingStrategyPreferences {
    pub strategy: AutoSelectStrategy,
    pub health_check_url: String,
    pub interval_secs: u64,
    pub tolerance_ms: u64,
}

impl Default for RoutingStrategyPreferences {
    fn default() -> Self {
        Self {
            strategy: AutoSelectStrategy::UrlTest,
            health_check_url: DEFAULT_HEALTH_CHECK_URL.into(),
            interval_secs: DEFAULT_HEALTH_CHECK_INTERVAL_SECS,
            tolerance_ms: DEFAULT_HEALTH_CHECK_TOLERANCE_MS,
        }
    }
}

impl RoutingStrategyPreferences {
    pub fn is_default(&self) -> bool {
        self.strategy == AutoSelectStrategy::UrlTest
            && self.health_check_url == DEFAULT_HEALTH_CHECK_URL
            && self.interval_secs == DEFAULT_HEALTH_CHECK_INTERVAL_SECS
            && self.tolerance_ms == DEFAULT_HEALTH_CHECK_TOLERANCE_MS
    }

    pub fn normalized(mut self) -> Result<Self, String> {
        let trimmed = self.health_check_url.trim();
        let url_str = if trimmed.is_empty() {
            DEFAULT_HEALTH_CHECK_URL
        } else {
            trimmed
        };
        if url_str.len() > 256 || url_str.chars().any(char::is_whitespace) {
            return Err("健康检查 URL 格式无效或过长".into());
        }
        let parsed = url::Url::parse(url_str).map_err(|_| "健康检查 URL 格式无效".to_string())?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err("健康检查 URL 必须是有效的 http 或 https 地址".into());
        }
        if !(30..=600).contains(&self.interval_secs) {
            return Err("巡检间隔需在 30–600 秒之间".into());
        }
        if self.tolerance_ms > 500 {
            return Err("延迟切换容差需在 0–500 ms 之间".into());
        }
        self.health_check_url = url_str.to_string();
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MatchType {
    Domain,
    DomainSuffix,
    DomainKeyword,
    DomainRegex,
    ProcessName,
    ProcessPath,
    IpCidr,
    IpCidr6,
    SrcIpCidr,
    GeoIp,
    GeoSite,
    RuleSet,
    DstPort,
    InName,
    InPort,
    Network,
}

impl MatchType {
    pub fn is_process(self) -> bool {
        matches!(self, Self::ProcessName | Self::ProcessPath)
    }

    pub fn preserves_case(self) -> bool {
        matches!(self, Self::DomainRegex | Self::InName) || self.is_process()
    }

    pub fn supports_resolution(self) -> bool {
        matches!(self, Self::IpCidr | Self::IpCidr6 | Self::GeoIp | Self::RuleSet)
    }

    pub fn legacy_no_resolve(self) -> bool {
        matches!(self, Self::IpCidr | Self::IpCidr6)
    }

    pub fn clash_name(self) -> &'static str {
        match self {
            Self::Domain => "DOMAIN",
            Self::DomainSuffix => "DOMAIN-SUFFIX",
            Self::DomainKeyword => "DOMAIN-KEYWORD",
            Self::DomainRegex => "DOMAIN-REGEX",
            Self::ProcessName => "PROCESS-NAME",
            Self::ProcessPath => "PROCESS-PATH",
            Self::IpCidr => "IP-CIDR",
            Self::IpCidr6 => "IP-CIDR6",
            Self::SrcIpCidr => "SRC-IP-CIDR",
            Self::GeoIp => "GEOIP",
            Self::GeoSite => "GEOSITE",
            Self::RuleSet => "RULE-SET",
            Self::DstPort => "DST-PORT",
            Self::InName => "IN-NAME",
            Self::InPort => "IN-PORT",
            Self::Network => "NETWORK",
        }
    }
}

pub fn normalize_dst_port_spec(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("端口规则不能为空，例如 443、8000-8080 或 80/443".into());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("端口规则不能包含空白字符".into());
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() > 16 {
        return Err("单条端口规则最多包含 16 个端口或范围分段".into());
    }
    let mut normalized = Vec::with_capacity(parts.len());
    for part in parts {
        if part.is_empty() {
            return Err("端口规则格式无效，不能出现空的 / 分段".into());
        }
        if let Some((start_raw, end_raw)) = part.split_once('-') {
            let start = start_raw
                .parse::<u16>()
                .ok()
                .filter(|&p| p >= 1)
                .ok_or_else(|| format!("端口范围起始值无效：{start_raw}"))?;
            let end = end_raw
                .parse::<u16>()
                .ok()
                .filter(|&p| p >= 1)
                .ok_or_else(|| format!("端口范围结束值无效：{end_raw}"))?;
            if start > end {
                return Err(format!("端口范围起始值不能大于结束值：{part}"));
            }
            normalized.push(format!("{start}-{end}"));
        } else {
            let port = part
                .parse::<u16>()
                .ok()
                .filter(|&p| p >= 1)
                .ok_or_else(|| format!("端口号需为 1–65535 的整数：{part}"))?;
            normalized.push(port.to_string());
        }
    }
    Ok(normalized.join("/"))
}

pub fn normalize_network_spec(value: &str) -> Result<String, String> {
    let lower = value.trim().to_ascii_lowercase();
    match lower.as_str() {
        "tcp" | "udp" => Ok(lower),
        _ => Err("传输协议仅支持 tcp 或 udp".into()),
    }
}

pub fn rule_condition_key(match_type: MatchType, value: &str) -> String {
    let trimmed = value.trim();
    let normalized = match match_type {
        MatchType::Domain | MatchType::DomainSuffix => trimmed
            .trim_start_matches("+.")
            .trim_start_matches("*.")
            .trim_end_matches('.')
            .to_ascii_lowercase(),
        MatchType::DomainKeyword | MatchType::GeoSite => trimmed.to_ascii_lowercase(),
        MatchType::RuleSet => trimmed.into(),
        MatchType::GeoIp => trimmed.to_ascii_uppercase(),
        MatchType::IpCidr | MatchType::IpCidr6 | MatchType::SrcIpCidr => trimmed
            .parse::<ipnet::IpNet>()
            .map(|net| net.trunc().to_string())
            .unwrap_or_else(|_| trimmed.into()),
        MatchType::DstPort | MatchType::InPort => normalize_dst_port_spec(trimmed).unwrap_or_else(|_| trimmed.into()),
        MatchType::Network => trimmed.to_ascii_lowercase(),
        MatchType::DomainRegex | MatchType::ProcessName | MatchType::ProcessPath | MatchType::InName => trimmed.into(),
    };
    format!("{}|{normalized}", match_type.clash_name())
}

pub fn rule_condition_key_with_resolution(match_type: MatchType, value: &str, no_resolve: bool) -> String {
    let key = rule_condition_key(match_type, value);
    if match_type.supports_resolution() {
        format!("{key}|no-resolve={no_resolve}")
    } else {
        key
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TargetKind {
    Region,
    Node,
    Direct,
    Reject,
    Default,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuleTarget {
    pub kind: TargetKind,
    pub value: Option<String>,
}

impl RuleTarget {
    #[cfg(test)]
    pub fn region(code: impl Into<String>) -> Self {
        Self {
            kind: TargetKind::Region,
            value: Some(code.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteRule {
    pub id: String,
    pub match_type: MatchType,
    pub value: String,
    pub target: RuleTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outbound_interface: Option<String>,
    pub enabled: bool,
    /// None preserves the behavior of configurations saved before schema 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_resolve: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_id: Option<String>,
}

fn is_valid_domain_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn validate_domain_rule_value(match_type: MatchType, raw: &str) -> Result<(), String> {
    let stripped = raw
        .strip_prefix("*.")
        .or_else(|| raw.strip_prefix("+."))
        .unwrap_or(raw);
    let clean = stripped.strip_suffix('.').unwrap_or(stripped);
    if clean.is_empty() || clean.len() > 253 {
        return Err("域名格式不正确".into());
    }
    let mut label_count = 0usize;
    for label in clean.split('.') {
        if !is_valid_domain_label(label) {
            return Err("域名格式不正确".into());
        }
        label_count += 1;
    }
    if match_type == MatchType::Domain && label_count < 2 {
        let lower = clean.to_ascii_lowercase();
        if !matches!(lower.as_str(), "localhost" | "ip6-localhost" | "ip6-loopback") {
            return Err("域名格式不正确".into());
        }
    }
    Ok(())
}

impl RouteRule {
    pub fn outbound_interface_trimmed(&self) -> Option<&str> {
        if self.target.kind == TargetKind::Reject {
            return None;
        }
        self.outbound_interface
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub fn no_resolve(&self) -> bool {
        self.match_type.supports_resolution()
            && self.no_resolve.unwrap_or_else(|| self.match_type.legacy_no_resolve())
    }

    pub fn condition_key(&self) -> String {
        rule_condition_key_with_resolution(self.match_type, &self.value, self.no_resolve())
    }

    pub fn validate(&self) -> Result<(), String> {
        let value = self.value.trim();
        let max_length = if self.match_type == MatchType::ProcessPath {
            1024
        } else {
            256
        };
        if value.is_empty() || value.len() > max_length {
            return Err("规则内容不能为空或过长".into());
        }
        match self.match_type {
            MatchType::Domain | MatchType::DomainSuffix => {
                validate_domain_rule_value(self.match_type, value)?;
            }
            MatchType::DomainKeyword => {
                if value.chars().any(|ch| ch.is_whitespace() || ch == ',') {
                    return Err("域名关键字不能包含空格或逗号".into());
                }
            }
            MatchType::DomainRegex => {
                regex::Regex::new(value).map_err(|_| "域名正则表达式格式不正确".to_string())?;
            }
            MatchType::ProcessName | MatchType::ProcessPath => {
                if value
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, ',' | '*' | '?'))
                {
                    return Err("进程规则需填写准确名称或路径，不能包含逗号、控制字符或通配符".into());
                }
                if self.match_type == MatchType::ProcessName {
                    if value.contains(['/', '\\']) {
                        return Err("进程名不能包含目录，请选择进程路径匹配".into());
                    }
                } else {
                    let bytes = value.as_bytes();
                    let windows_absolute = bytes.len() > 3
                        && bytes[0].is_ascii_alphabetic()
                        && bytes[1] == b':'
                        && matches!(bytes[2], b'/' | b'\\');
                    if !value.starts_with('/') && !value.starts_with("\\\\") && !windows_absolute {
                        return Err("进程路径必须是绝对路径".into());
                    }
                    if value.ends_with(['/', '\\']) {
                        return Err("进程路径需包含可执行文件名".into());
                    }
                }
            }
            MatchType::IpCidr => {
                value
                    .parse::<ipnet::IpNet>()
                    .map_err(|_| "IP-CIDR 格式不正确，例如 10.0.0.0/8".to_string())?;
            }
            MatchType::IpCidr6 => {
                let network = value
                    .parse::<ipnet::IpNet>()
                    .map_err(|_| "IP-CIDR6 格式不正确，例如 2001:db8::/32".to_string())?;
                if !network.addr().is_ipv6() {
                    return Err("IP-CIDR6 需要 IPv6 网段".into());
                }
            }
            MatchType::SrcIpCidr => {
                value
                    .parse::<ipnet::IpNet>()
                    .map_err(|_| "SRC-IP-CIDR 格式不正确，例如 192.168.1.0/24 或 fd00::/8".to_string())?;
            }
            MatchType::GeoSite => { crate::rule_resources::validate_geosite_name(value).map_err(|e| e.to_string())?; }
            MatchType::RuleSet => { if value.len() > 192 || !value.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.@!".contains(&b)) { return Err("规则集标识无效，请选择已导入的资源".into()); } }
            MatchType::GeoIp => {
                let normalized = value.to_ascii_uppercase();
                if normalized.len() != 2 || !normalized.chars().all(|ch| ch.is_ascii_alphabetic()) {
                    return Err("GEOIP 需要使用两位国家代码，例如 CN".into());
                }
            }
            MatchType::DstPort | MatchType::InPort => {
                normalize_dst_port_spec(value)?;
            }
            MatchType::InName => {
                if self.value.chars().any(char::is_control)
                    || value.len() > 128
                    || value.chars().any(|ch| ch.is_whitespace() || ch == ',')
                {
                    return Err("入站名称不能为空，且不能包含空格、逗号或控制字符（例如 vela-lan-0）".into());
                }
            }
            MatchType::Network => {
                normalize_network_spec(value)?;
            }
        }
        match self.target.kind {
            TargetKind::Region => {
                let code = self.target.value.as_deref().unwrap_or_default();
                if code.len() != 2 {
                    return Err("请选择有效的国家或地区".into());
                }
            }
            TargetKind::Node => {
                if self.target.value.as_deref().unwrap_or_default().is_empty() {
                    return Err("请选择节点".into());
                }
            }
            TargetKind::Direct | TargetKind::Reject | TargetKind::Default => {}
        }
        if let Some(iface) = self.outbound_interface.as_deref() {
            let trimmed = iface.trim();
            if !trimmed.is_empty() {
                if trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
                    return Err("出站网卡名称无效".into());
                }
                if crate::network_interfaces::is_own_tun_interface(trimmed, &[]) {
                    return Err("规则出站网卡不能指向应用自身的 TUN 接口".into());
                }
                if self.target.kind == TargetKind::Reject {
                    return Err("拒绝规则不支持指定出站网卡".into());
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleInput {
    #[serde(default)]
    pub insert_first: bool,
    #[serde(default)]
    pub before_rule_id: Option<String>,
    pub match_type: MatchType,
    pub value: String,
    pub target: RuleTarget,
    #[serde(default)]
    pub outbound_interface: Option<String>,
    pub enabled: Option<bool>,
    #[serde(default)]
    pub no_resolve: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RuleBatchAction {
    Enable,
    Disable,
    SetTarget { target: RuleTarget },
    SetOutboundInterface {
        #[serde(default, rename = "outboundInterface")]
        outbound_interface: Option<String>,
    },
    Delete,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleBatchInput {
    pub rule_ids: Vec<String>,
    pub action: RuleBatchAction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionInput {
    pub name: Option<String>,
    pub url: Option<String>,
    pub content: Option<String>,
    pub import_rules: Option<bool>,
    pub auto_update: Option<bool>,
    #[serde(default)]
    pub fetch_mode: Option<SubscriptionFetchMode>,
    #[serde(default)]
    pub node_filter: Option<NodeFilter>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchSettings {
    pub autostart_enabled: bool,
    pub silent_start: bool,
    pub auto_connect: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualNodeInput {
    pub name: Option<String>,
    pub protocol: ManualProtocol,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub interface_name: Option<String>,
    pub password: Option<String>,
    pub uuid: Option<String>,
    pub cipher: Option<String>,
    pub sni: Option<String>,
    pub tls: Option<bool>,
    pub network: Option<String>,
    pub host: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ManualProtocol {
    Shadowsocks,
    Trojan,
    Vmess,
    Vless,
    Hysteria2,
    Tuic,
    Direct,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanState {
    pub running: bool,
    pub background: bool,
    pub total: usize,
    pub done: usize,
    pub failed: usize,
    pub current: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionState {
    pub connected: bool,
    pub starting: bool,
    pub helper_installed: bool,
    pub helper_outdated: bool,
    pub helper_version: Option<String>,
    pub core_pid: Option<u32>,
    pub proxy_port: Option<u16>,
    pub started_at: Option<DateTime<Utc>>,
    // Only a request through the private default-exit listener may populate this result.
    // Node scan history belongs to NodeView/StrategyExitView, never this field.
    pub exit_geo: Option<GeoInfo>,
    pub exit_checking: bool,
    pub exit_error: Option<String>,
    pub upload_bps: Option<u64>,
    pub download_bps: Option<u64>,
    pub traffic_checked_at: Option<DateTime<Utc>>,
    pub error: Option<String>,
    pub warning: Option<String>,
    pub routing_warning: Option<String>,
}

impl ConnectionState {
    pub(crate) fn clear_network_check_warning(&mut self) {
        if self
            .warning
            .as_deref()
            .is_some_and(|warning| warning.starts_with("网络冲突检查未完成："))
        {
            self.warning = None;
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeView {
    pub available: bool,
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub server: String,
    pub port: u16,
    pub manual: bool,
    pub dialer_proxy: Option<String>,
    pub subscription_id: Option<String>,
    pub subscription_name: Option<String>,
    pub geo: Option<GeoInfo>,
    pub latency_ms: Option<u32>,
    pub checked_at: Option<DateTime<Utc>>,
    pub probe_error: Option<String>,
    pub selected: bool,
    pub region_pinned: bool,
    pub pinned_region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_interface_name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interface_overridden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface_online: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stability: Option<crate::telemetry_store::NodeStabilitySummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_cache: Option<crate::telemetry_store::CachedNodeProbe>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionView {
    pub enabled: bool,
    pub auto_update: bool,
    pub fetch_mode: SubscriptionFetchMode,
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    pub node_count: usize,
    pub created_at: DateTime<Utc>,
    pub updated_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub import_rules: bool,
    pub rule_count: usize,
    pub rule_import_note: Option<String>,
    pub traffic: Option<SubscriptionTrafficView>,
    pub checked_at: Option<DateTime<Utc>>,
    pub refresh_note: Option<String>,
    pub node_filter: NodeFilter,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionTrafficView {
    pub upload_bytes: u64,
    pub download_bytes: u64,
    pub used_bytes: u64,
    pub total_bytes: Option<u64>,
    pub remaining_bytes: Option<u64>,
    pub expires_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionView {
    pub code: String,
    pub node_count: usize,
    pub best_latency_ms: Option<u32>,
    pub fastest_node_id: Option<String>,
    pub fastest_node_name: Option<String>,
    pub pinned_node_id: Option<String>,
    pub pinned_node_name: Option<String>,
    #[serde(default)]
    pub pinned_node_unavailable: bool,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StrategyExitView {
    pub rule_id: Option<String>,
    pub group_name: Option<String>,
    pub active_node: Option<String>,
    pub country_code: Option<String>,
    pub last_verified_ip: Option<String>,
    pub last_verified_at: Option<DateTime<Utc>>,
    pub delay_ms: Option<u32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StrategyExitSnapshot {
    pub connected: bool,
    pub default_exit: StrategyExitView,
    pub rules: Vec<StrategyExitView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveConnectionView {
    pub id: String,
    pub host: String,
    pub destination_ip: String,
    pub destination_port: String,
    pub network: String,
    pub inbound: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound_port: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound_user: Option<String>,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ip: Option<String>,
    pub process: Option<String>,
    pub process_path: Option<String>,
    pub rule: String,
    pub rule_payload: String,
    pub chains: Vec<String>,
    pub exit_kind: String,
    pub exit_node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outbound_interface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outbound_interface_source: Option<String>,
    pub country_code: Option<String>,
    pub last_verified_ip: Option<String>,
    pub last_verified_at: Option<DateTime<Utc>>,
    pub started_at: Option<DateTime<Utc>>,
    pub upload: u64,
    pub download: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedConnectionView {
    #[serde(flatten)]
    pub connection: LiveConnectionView,
    pub closed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficRankingItem {
    pub key: String,
    pub label: String,
    pub upload: u64,
    pub download: u64,
    pub total: u64,
    pub connection_count: u64,
    pub active_count: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LeadConnectionView {
    pub process: Option<String>,
    pub host: String,
    pub exit_node: Option<String>,
    pub country_code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionsSnapshot {
    pub connected: bool,
    pub session_id: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
    pub upload_total: u64,
    pub download_total: u64,
    pub memory_bytes: Option<u64>,
    #[serde(default)]
    pub active_count: usize,
    #[serde(default)]
    pub lead_connection: Option<LeadConnectionView>,
    pub connections: Vec<LiveConnectionView>,
    #[serde(default)]
    pub recent_closed: Vec<ClosedConnectionView>,
    #[serde(default)]
    pub process_stats: Vec<TrafficRankingItem>,
    #[serde(default)]
    pub host_stats: Vec<TrafficRankingItem>,
    #[serde(default)]
    pub interface_stats: Vec<TrafficRankingItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KernelTraffic {
    pub session_id: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub upload_bps: u64,
    pub download_bps: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct KernelStatus {
    pub traffic: Option<KernelTraffic>,
    pub connections: Option<ConnectionsSnapshot>,
    pub history: Vec<KernelTraffic>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KernelLogEntry {
    pub timestamp: DateTime<Utc>,
    pub level: String,
    pub payload: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreStatus {
    pub available: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    pub source: String,
    pub user_dir: String,
    pub binary_name: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub checked_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub auto_check: bool,
    pub auto_update: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub catalogue_revision: u64,
    pub pending_verifications: usize,
    pub revision: u64,
    pub rules_revision: String,
    pub version: String,
    pub platform: String,
    pub data_dir: String,
    pub subscriptions: Vec<SubscriptionView>,
    pub nodes: Vec<NodeView>,
    pub regions: Vec<RegionView>,
    pub rule_count: usize,
    pub enabled_rule_count: usize,
    pub local_rule_count: usize,
    pub subscription_rule_count: usize,
    pub selected_region: Option<String>,
    pub default_exit_mode: DefaultExitMode,
    pub selected_region_pin: Option<String>,
    pub fallback: DefaultFallback,
    pub direct_only: bool,
    pub global_proxy: bool,
    pub connection_mode: ConnectionMode,
    pub allow_lan: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lan_listen_interfaces: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lan_allowed_ips: Vec<String>,
    pub proxy_port: u16,
    pub lan_endpoint: Option<String>,
    pub scan: ScanState,
    pub connection: ConnectionState,
    pub core_available: bool,
    pub core_version: Option<String>,
    pub core: CoreStatus,
    pub direct_exit: Option<GeoInfo>,
    pub dns_enhanced: bool,
    pub dns: crate::dns::DnsPreferences,
    #[serde(default, skip_serializing_if = "crate::tun::TunPreferences::is_default")]
    pub tun: crate::tun::TunPreferences,
    pub ipv6_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_outbound_interface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_outbound_interface: Option<String>,
    pub close_connections_on_switch: bool,
    pub auto_connect: bool,
    pub system_proxy_bypass: crate::system_proxy::SystemProxyBypassPreferences,
    pub routing_strategy: RoutingStrategyPreferences,
    pub theme: ThemePreference,
    pub maintenance: crate::maintenance::MaintenancePreferences,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSnapshot {
    pub revision: u64,
    pub scan: ScanState,
    pub connection: ConnectionState,
    pub direct_exit: Option<GeoInfo>,
    pub pending_verifications: usize,
    pub core: CoreStatus,
    pub core_available: bool,
    pub core_version: Option<String>,
    pub lan_endpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum SnapshotUpdate {
    Full(AppSnapshot),
    Live(LiveSnapshot),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RuleSourceFilter {
    #[default]
    All,
    Local,
    Subscription,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleQuery {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub source: RuleSourceFilter,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub match_type: Option<MatchType>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_rule_limit")]
    pub limit: usize,
}

pub fn default_rule_limit() -> usize {
    50
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleListItem {
    #[serde(flatten)]
    pub rule: RouteRule,
    pub priority: usize,
    pub source_name: Option<String>,
    pub effective: bool,
    pub pause_reason: Option<String>,
    pub can_move_up: bool,
    pub can_move_down: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_outbound_interface: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interface_overridden: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RulePage {
    pub items: Vec<RuleListItem>,
    pub total: usize,
    pub filtered_total: usize,
    pub enabled_total: usize,
    pub local_total: usize,
    pub subscription_total: usize,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionResult {
    pub snapshot: AppSnapshot,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectRegionInput {
    pub code: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionPinInput {
    pub region: String,
    pub node_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{GeoInfo, ManagedNode, MatchType, RouteRule, RuleTarget, StoredState, TargetKind};

    #[test]
    fn duplicate_rules_keep_source_priority_across_refresh_and_disabled_winners() {
        let mut state = StoredState::default();
        for id in ["source-a", "source-b"] {
            state.subscriptions.push(
                serde_json::from_value(serde_json::json!({
                    "id": id, "name": id, "createdAt": chrono::Utc::now(), "nodeCount": 0
                }))
                .unwrap(),
            );
        }
        let rule = |id: &str, source: Option<&str>, target| RouteRule {
            no_resolve: None,
            id: id.into(),
            match_type: MatchType::DomainSuffix,
            value: "Example.COM".into(),
            target: RuleTarget {
                kind: target,
                value: None,
            },
            outbound_interface: None,
            enabled: true,
            subscription_id: source.map(String::from),
        };
        // Unified rule ordering preserves exact list order across local & subscription rules.
        state.rules = vec![
            rule("a", Some("source-a"), TargetKind::Direct),
            rule("b", Some("source-b"), TargetKind::Reject),
        ];
        state.normalize();
        assert_eq!(state.rules[0].id, "a");
        let paused = state.rule_pause_reasons();
        assert!(!paused.contains_key("a"));
        assert!(paused["b"].contains("目标冲突") && paused["b"].contains("source-a"));
        state.subscriptions[0].enabled = false;
        assert!(!state.rule_pause_reasons().contains_key("b"));
        state.subscriptions[0].enabled = true;
        state.rules[0].enabled = false;
        assert!(!state.rule_pause_reasons().contains_key("b"));
        state.rules[0].enabled = true;
        // Inserting a local rule at the top gives it highest priority; moving it below
        // a subscription rule lets the subscription rule take precedence.
        state.rules.insert(0, rule("local", None, TargetKind::Direct));
        state.normalize();
        let paused = state.rule_pause_reasons();
        assert!(!paused.contains_key("local"));
        assert!(paused["a"].contains("条件重复") && paused["b"].contains("目标冲突"));
        // Stored records are retained so disabling/removing the winner can
        // restore the next source without importing anything again.
        assert_eq!(state.rules.len(), 3);
        state.rules.remove(0);
        assert!(!state.rule_pause_reasons().contains_key("a"));
    }

    #[test]
    fn condition_keys_normalize_domains_and_networks_but_preserve_regex_case() {
        use super::rule_condition_key as key;
        assert_eq!(
            key(MatchType::DomainSuffix, "+.Example.COM."),
            key(MatchType::DomainSuffix, "example.com")
        );
        assert_eq!(
            key(MatchType::IpCidr, "192.0.2.5/24"),
            key(MatchType::IpCidr, "192.0.2.0/24")
        );
        assert_ne!(
            key(MatchType::DomainRegex, "^Example"),
            key(MatchType::DomainRegex, "^example")
        );
        assert_ne!(
            key(MatchType::Domain, "example.com"),
            key(MatchType::DomainSuffix, "example.com")
        );
    }

    #[test]
    fn legacy_node_selection_migrates_to_region_pin() {
        let raw = r#"{
          "version": 1,
          "subscriptions": [],
          "nodes": [{
            "id": "legacy-node",
            "name": "Legacy",
            "type": "ss",
            "server": "127.0.0.1",
            "port": 443,
            "subscriptionId": null,
            "manual": true,
            "proxy": {
              "name": "Legacy",
              "type": "ss",
              "server": "127.0.0.1",
              "port": 443,
              "cipher": "aes-128-gcm",
              "password": "test"
            },
            "geo": {
              "ip": "203.0.113.10",
              "countryCode": "US",
              "country": "United States",
              "source": "legacy",
              "checkedAt": "2026-01-01T00:00:00Z"
            },
            "latencyMs": null,
            "checkedAt": null
          }],
          "rules": [],
          "selectedNodeId": "legacy-node",
          "regionPins": { "US": "legacy-node" },
          "mode": "rules"
        }"#;

        let mut state: StoredState = serde_json::from_str(raw).unwrap();
        assert_eq!(
            state.legacy_selected_node_id.as_deref(),
            Some("legacy-node")
        );
        assert!(state.selected_region.is_none());
        assert_eq!(state.connection_mode, super::ConnectionMode::SystemProxy);
        assert!(!state.allow_lan);
        assert!(state.dns_enhanced);
        assert!(state.silent_start);

        state.normalize();
        assert!(state.legacy_selected_node_id.is_none());
        assert_eq!(state.selected_region.as_deref(), Some("US"));
        assert_eq!(
            state.region_pins.get("US").map(String::as_str),
            Some("legacy-node")
        );
        assert_eq!(state.fallback, super::DefaultFallback::Proxy);
    }

    #[test]
    fn normalize_removes_rules_for_deleted_nodes() {
        let mut state = StoredState::default();
        state.rules.push(RouteRule {
            no_resolve: None,
            id: "missing-node-rule".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget {
                kind: TargetKind::Node,
                value: Some("deleted-node".into()),
            },
            outbound_interface: None,
            enabled: true,
            subscription_id: None,
        });
        state.normalize();
        assert!(state.rules.is_empty());
    }

    #[test]
    fn normalize_preserves_pin_intent_and_blocks_when_node_country_changes() {
        let mut state = StoredState::default();
        state.nodes.push(ManagedNode {
            id: "jp-node".into(),
            name: "Tokyo".into(),
            protocol: "ss".into(),
            server: "example.com".into(),
            port: 443,
            subscription_id: None,
            manual: true,
            proxy: serde_yaml::Value::Mapping(serde_yaml::Mapping::new()),
            geo: Some(GeoInfo {
                ip: "203.0.113.10".into(),
                country_code: "JP".into(),
                country: "Japan".into(),
                city: None,
                region: None,
                asn: None,
                organization: None,
                source: "test".into(),
                checked_at: chrono::Utc::now(),
            }),
            latency_ms: Some(40),
            checked_at: Some(chrono::Utc::now()),
            probe_error: None,
        });
        state.region_pins.insert("US".into(), "jp-node".into());
        state.normalize();
        assert!(state.region_pins.contains_key("US"));
        state.selected_region = Some("US".into());
        let mut other = state.nodes[0].clone();
        other.id = "us-alternative".into();
        other.name = "Other US".into();
        other.geo.as_mut().unwrap().country_code = "US".into();
        state.nodes.push(other);
        assert!(
            crate::config::validate_for_connect(&state)
                .unwrap_err()
                .to_string()
                .contains("固定节点")
        );
    }

    #[test]
    fn rule_batch_set_outbound_interface_deserializes_camel_case() {
        let parsed: super::RuleBatchInput = serde_json::from_str(
            r#"{"ruleIds":["r1"],"action":{"kind":"setOutboundInterface","outboundInterface":"en5"}}"#,
        )
        .unwrap();
        match parsed.action {
            super::RuleBatchAction::SetOutboundInterface { outbound_interface } => {
                assert_eq!(outbound_interface.as_deref(), Some("en5"));
            }
            _ => panic!("expected SetOutboundInterface variant"),
        }

        let cleared: super::RuleBatchInput = serde_json::from_str(
            r#"{"ruleIds":["r1"],"action":{"kind":"setOutboundInterface","outboundInterface":null}}"#,
        )
        .unwrap();
        match cleared.action {
            super::RuleBatchAction::SetOutboundInterface { outbound_interface } => {
                assert_eq!(outbound_interface, None);
            }
            _ => panic!("expected SetOutboundInterface variant"),
        }
    }
}
