use crate::models::{
    MatchType, RouteRule, RuleTarget, StoredState, TargetKind, rule_condition_key_with_resolution,
};
use serde::Serialize;
use std::collections::HashSet;

#[derive(Clone, Copy)]
pub struct PresetRuleDef {
    pub match_type: MatchType,
    pub value: &'static str,
    pub no_resolve: bool,
}

#[derive(Clone, Copy)]
pub struct RulePresetDef {
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub category: &'static str,
    pub default_target_kind: TargetKind,
    pub target_configurable: bool,
    pub rules: &'static [PresetRuleDef],
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RulePresetEntryView {
    pub match_type: MatchType,
    pub value: String,
    pub no_resolve: bool,
    pub already_exists: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RulePresetView {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub category: String,
    pub default_target: RuleTarget,
    pub target_configurable: bool,
    pub requires_geosite: bool,
    pub requires_geoip: bool,
    pub total_count: usize,
    pub new_count: usize,
    pub duplicate_count: usize,
    pub entries: Vec<RulePresetEntryView>,
}

const PRIVATE_LAN_RULES: &[PresetRuleDef] = &[
    PresetRuleDef { match_type: MatchType::IpCidr, value: "10.0.0.0/8", no_resolve: true },
    PresetRuleDef { match_type: MatchType::IpCidr, value: "172.16.0.0/12", no_resolve: true },
    PresetRuleDef { match_type: MatchType::IpCidr, value: "192.168.0.0/16", no_resolve: true },
    PresetRuleDef { match_type: MatchType::IpCidr, value: "127.0.0.0/8", no_resolve: true },
    PresetRuleDef { match_type: MatchType::IpCidr, value: "169.254.0.0/16", no_resolve: true },
    PresetRuleDef { match_type: MatchType::IpCidr, value: "100.64.0.0/10", no_resolve: true },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "home.arpa", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainRegex, value: r"\.local$", no_resolve: false },
];

const CN_DIRECT_RULES: &[PresetRuleDef] = &[
    PresetRuleDef { match_type: MatchType::GeoSite, value: "cn", no_resolve: false },
    PresetRuleDef { match_type: MatchType::GeoIp, value: "CN", no_resolve: true },
];

const AI_SERVICES_RULES: &[PresetRuleDef] = &[
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "openai.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "chatgpt.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "oaistatic.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "oaiusercontent.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "anthropic.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "claude.ai", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "gemini.google.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "generativelanguage.googleapis.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "aistudio.google.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "cursor.sh", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "cursor.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "perplexity.ai", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "x.ai", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "grok.com", no_resolve: false },
];

const STREAMING_RULES: &[PresetRuleDef] = &[
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "netflix.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "netflix.net", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "nflxvideo.net", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "nflximg.net", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "youtube.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "youtu.be", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "googlevideo.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "disneyplus.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "bamgrid.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "spotify.com", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "scdn.co", no_resolve: false },
    PresetRuleDef { match_type: MatchType::DomainSuffix, value: "twitch.tv", no_resolve: false },
];

const AD_BLOCK_RULES: &[PresetRuleDef] = &[
    PresetRuleDef { match_type: MatchType::GeoSite, value: "category-ads-all", no_resolve: false },
];

pub const PRESETS: &[RulePresetDef] = &[
    RulePresetDef {
        id: "private-lan",
        name: "私有与局域网直连",
        summary: "确保本机回环、私有内网网段与 .local 设备始终直连，避免路由器/NAS/公司内网走代理。",
        category: "network",
        default_target_kind: TargetKind::Direct,
        target_configurable: false,
        rules: PRIVATE_LAN_RULES,
    },
    RulePresetDef {
        id: "cn-direct",
        name: "中国大陆直连",
        summary: "结合 MetaCubeX GeoSite cn 与 GeoIP CN 将国内站点与 IP 流量自动直连。",
        category: "routing",
        default_target_kind: TargetKind::Direct,
        target_configurable: false,
        rules: CN_DIRECT_RULES,
    },
    RulePresetDef {
        id: "ai-services",
        name: "AI 服务定向出口",
        summary: "将 ChatGPT、Claude、Gemini、Cursor、Perplexity 与 Grok 定向到指定地区或默认出口。",
        category: "ai",
        default_target_kind: TargetKind::Default,
        target_configurable: true,
        rules: AI_SERVICES_RULES,
    },
    RulePresetDef {
        id: "streaming",
        name: "主流流媒体定向出口",
        summary: "将 Netflix、YouTube、Disney+、Spotify 与 Twitch 定向到指定地区以稳定解锁内容。",
        category: "media",
        default_target_kind: TargetKind::Default,
        target_configurable: true,
        rules: STREAMING_RULES,
    },
    RulePresetDef {
        id: "ad-block",
        name: "常见广告拦截",
        summary: "基于 MetaCubeX GeoSite category-ads-all 拦截常见广告与追踪域名。",
        category: "security",
        default_target_kind: TargetKind::Reject,
        target_configurable: false,
        rules: AD_BLOCK_RULES,
    },
];

pub fn find_preset(id: &str) -> Option<&'static RulePresetDef> {
    PRESETS.iter().find(|preset| preset.id == id)
}

pub(crate) fn is_host_local_cidr(match_type: MatchType, value: &str) -> bool {
    if !matches!(match_type, MatchType::IpCidr | MatchType::IpCidr6) {
        return false;
    }
    let Ok(net) = value.trim().parse::<ipnet::IpNet>() else {
        return false;
    };
    let net = net.trunc();
    match net {
        ipnet::IpNet::V4(v4) => {
            let loopback: ipnet::Ipv4Net = "127.0.0.0/8".parse().unwrap();
            let link_local: ipnet::Ipv4Net = "169.254.0.0/16".parse().unwrap();
            loopback.contains(&v4) || link_local.contains(&v4)
        }
        ipnet::IpNet::V6(v6) => {
            let loopback: ipnet::Ipv6Net = "::1/128".parse().unwrap();
            let link_local: ipnet::Ipv6Net = "fe80::/10".parse().unwrap();
            loopback.contains(&v6) || link_local.contains(&v6)
        }
    }
}

pub fn local_condition_keys(state: &StoredState) -> HashSet<String> {
    state
        .rules
        .iter()
        .filter(|rule| rule.subscription_id.is_none())
        .map(RouteRule::condition_key)
        .collect()
}

pub fn list_views(state: &StoredState) -> Vec<RulePresetView> {
    let existing = local_condition_keys(state);
    PRESETS
        .iter()
        .map(|preset| {
            let mut entries = Vec::with_capacity(preset.rules.len());
            let mut duplicate_count = 0usize;
            for item in preset.rules {
                let key = rule_condition_key_with_resolution(
                    item.match_type,
                    item.value,
                    item.match_type.supports_resolution() && item.no_resolve,
                );
                let already_exists = existing.contains(&key);
                if already_exists {
                    duplicate_count += 1;
                }
                entries.push(RulePresetEntryView {
                    match_type: item.match_type,
                    value: item.value.to_string(),
                    no_resolve: item.no_resolve,
                    already_exists,
                });
            }
            let total_count = entries.len();
            RulePresetView {
                id: preset.id.to_string(),
                name: preset.name.to_string(),
                summary: preset.summary.to_string(),
                category: preset.category.to_string(),
                default_target: RuleTarget {
                    kind: preset.default_target_kind,
                    value: None,
                },
                target_configurable: preset.target_configurable,
                requires_geosite: preset
                    .rules
                    .iter()
                    .any(|item| item.match_type == MatchType::GeoSite),
                requires_geoip: preset
                    .rules
                    .iter()
                    .any(|item| item.match_type == MatchType::GeoIp),
                total_count,
                new_count: total_count.saturating_sub(duplicate_count),
                duplicate_count,
                entries,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_preset_rules_are_valid_and_internally_unique() {
        for preset in PRESETS {
            let mut keys = HashSet::new();
            for item in preset.rules {
                let rule = RouteRule {
                    id: "preset-check".into(),
                    match_type: item.match_type,
                    value: item.value.into(),
                    target: RuleTarget {
                        kind: preset.default_target_kind,
                        value: None,
                    },
                    outbound_interface: None,
                    enabled: true,
                    no_resolve: item.match_type.supports_resolution().then_some(item.no_resolve),
                    subscription_id: None,
                };
                assert!(
                    rule.validate().is_ok(),
                    "invalid preset rule in {}: {:?}",
                    preset.id,
                    rule
                );
                assert!(
                    keys.insert(rule.condition_key()),
                    "duplicate entry in preset {}: {}",
                    preset.id,
                    item.value
                );
            }
        }
    }
}
