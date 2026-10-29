use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_yaml::Value;
use std::collections::BTreeMap;

pub const DATA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoredState {
    pub version: u32,
    pub subscriptions: Vec<SubscriptionSource>,
    pub nodes: Vec<ManagedNode>,
    pub rules: Vec<RouteRule>,
    pub selected_region: Option<String>,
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
    pub dns_enhanced: bool,
    pub ipv6_enabled: bool,
    pub silent_start: bool,
    pub theme: ThemePreference,
    pub core_auto_check: bool,
    pub core_auto_update: bool,
}

impl Default for StoredState {
    fn default() -> Self {
        Self {
            version: DATA_VERSION,
            subscriptions: Vec::new(),
            nodes: Vec::new(),
            rules: Vec::new(),
            selected_region: None,
            region_pins: BTreeMap::new(),
            fallback: DefaultFallback::default(),
            direct_only: false,
            global_proxy: false,
            legacy_selected_node_id: None,
            legacy_mode: None,
            connection_mode: ConnectionMode::default(),
            allow_lan: false,
            dns_enhanced: true,
            ipv6_enabled: false,
            silent_start: true,
            theme: ThemePreference::default(),
            core_auto_check: true,
            core_auto_update: false,
        }
    }
}

impl StoredState {
    pub fn normalize(&mut self) {
        if self.version == 0 {
            self.version = DATA_VERSION;
        }
        self.nodes.retain(|node| !node.name.trim().is_empty());
        let node_ids: std::collections::HashSet<&str> =
            self.nodes.iter().map(|node| node.id.as_str()).collect();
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
                let node = self.nodes.iter().find(|node| node.id == node_id)?;
                let geo = node.geo.as_ref()?;
                geo.country_code
                    .eq_ignore_ascii_case(&code)
                    .then_some((code, node_id))
            })
            .collect();
        if let Some(code) = self.selected_region.clone() {
            let code = code.trim().to_ascii_uppercase();
            let available = self.nodes.iter().any(|node| {
                node.geo
                    .as_ref()
                    .is_some_and(|geo| geo.country_code.eq_ignore_ascii_case(&code))
            });
            if !available {
                self.selected_region = None;
            } else {
                self.selected_region = Some(code);
            }
        }
        let subscription_ids = self
            .subscriptions
            .iter()
            .map(|source| source.id.as_str())
            .collect::<std::collections::HashSet<_>>();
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
        self.rules
            .sort_by_key(|rule| rule.subscription_id.is_some());
    }

    pub fn node(&self, id: &str) -> Option<&ManagedNode> {
        self.nodes.iter().find(|node| node.id == id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionSource {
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MatchType {
    Domain,
    DomainSuffix,
    DomainKeyword,
    DomainRegex,
    IpCidr,
    IpCidr6,
    GeoIp,
}

impl MatchType {
    pub fn clash_name(self) -> &'static str {
        match self {
            Self::Domain => "DOMAIN",
            Self::DomainSuffix => "DOMAIN-SUFFIX",
            Self::DomainKeyword => "DOMAIN-KEYWORD",
            Self::DomainRegex => "DOMAIN-REGEX",
            Self::IpCidr => "IP-CIDR",
            Self::IpCidr6 => "IP-CIDR6",
            Self::GeoIp => "GEOIP",
        }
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_id: Option<String>,
}

impl RouteRule {
    pub fn validate(&self) -> Result<(), String> {
        let value = self.value.trim();
        if value.is_empty() || value.len() > 256 {
            return Err("规则内容不能为空或过长".into());
        }
        match self.match_type {
            MatchType::Domain | MatchType::DomainSuffix => {
                let value = value.trim_start_matches("*.");
                if !value
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
                    || !value.contains('.')
                {
                    return Err("域名格式不正确".into());
                }
            }
            MatchType::DomainKeyword => {
                if value.chars().any(|ch| ch.is_whitespace() || ch == ',') {
                    return Err("域名关键字不能包含空格或逗号".into());
                }
            }
            MatchType::DomainRegex => {
                regex::Regex::new(value).map_err(|_| "域名正则表达式格式不正确".to_string())?;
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
            MatchType::GeoIp => {
                let normalized = value.to_ascii_uppercase();
                if normalized.len() != 2 || !normalized.chars().all(|ch| ch.is_ascii_alphabetic()) {
                    return Err("GEOIP 需要使用两位国家代码，例如 CN".into());
                }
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
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleInput {
    pub match_type: MatchType,
    pub value: String,
    pub target: RuleTarget,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionInput {
    pub name: Option<String>,
    pub url: Option<String>,
    pub content: Option<String>,
    pub import_rules: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchSettings {
    pub autostart_enabled: bool,
    pub silent_start: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualNodeInput {
    pub name: Option<String>,
    pub protocol: ManualProtocol,
    pub server: String,
    pub port: u16,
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
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanState {
    pub running: bool,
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
    pub exit_ip: Option<String>,
    pub exit_country: Option<String>,
    pub upload_bps: Option<u64>,
    pub download_bps: Option<u64>,
    pub traffic_checked_at: Option<DateTime<Utc>>,
    pub error: Option<String>,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeView {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub server: String,
    pub port: u16,
    pub manual: bool,
    pub subscription_id: Option<String>,
    pub subscription_name: Option<String>,
    pub geo: Option<GeoInfo>,
    pub latency_ms: Option<u32>,
    pub checked_at: Option<DateTime<Utc>>,
    pub probe_error: Option<String>,
    pub selected: bool,
    pub region_pinned: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionView {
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
    pub source: String,
    pub process: Option<String>,
    pub process_path: Option<String>,
    pub rule: String,
    pub rule_payload: String,
    pub chains: Vec<String>,
    pub exit_kind: String,
    pub exit_node: Option<String>,
    pub country_code: Option<String>,
    pub last_verified_ip: Option<String>,
    pub last_verified_at: Option<DateTime<Utc>>,
    pub started_at: Option<DateTime<Utc>>,
    pub upload: u64,
    pub download: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionsSnapshot {
    pub connected: bool,
    pub updated_at: DateTime<Utc>,
    pub upload_total: u64,
    pub download_total: u64,
    pub connections: Vec<LiveConnectionView>,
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
    pub fallback: DefaultFallback,
    pub direct_only: bool,
    pub global_proxy: bool,
    pub connection_mode: ConnectionMode,
    pub allow_lan: bool,
    pub lan_endpoint: Option<String>,
    pub scan: ScanState,
    pub connection: ConnectionState,
    pub core_available: bool,
    pub core_version: Option<String>,
    pub core: CoreStatus,
    pub direct_exit: Option<GeoInfo>,
    pub dns_enhanced: bool,
    pub ipv6_enabled: bool,
    pub theme: ThemePreference,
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
    pub can_move_up: bool,
    pub can_move_down: bool,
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
            id: "missing-node-rule".into(),
            match_type: MatchType::DomainSuffix,
            value: "example.com".into(),
            target: RuleTarget {
                kind: TargetKind::Node,
                value: Some("deleted-node".into()),
            },
            enabled: true,
            subscription_id: None,
        });
        state.normalize();
        assert!(state.rules.is_empty());
    }

    #[test]
    fn normalize_removes_region_pin_when_node_country_changes() {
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
        assert!(state.region_pins.is_empty());
    }
}
