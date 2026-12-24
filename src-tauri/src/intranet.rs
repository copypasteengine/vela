//! One shared "intranet direct" policy for every connection mode.
//!
//! System-proxy mode has always bypassed local addresses through the OS bypass
//! list. TUN mode captures the whole machine, so the same user intent has to be
//! expressed three ways inside mihomo:
//!   1. `route-exclude-address` keeps private / link-local / multicast traffic
//!      on the physical interface at the OS routing layer;
//!   2. DNS policies send LAN-only and company-domain lookups to the resolver
//!      handed out by the current network (and keep real answers for LAN names);
//!   3. DIRECT rules run before user rules so split-horizon company domains that
//!      resolve to public addresses are still dialed locally.
//!
//! Everything is derived from the existing bypass preferences. No extra switch
//! or hand-written YAML is required; turning the automatic defaults off leaves
//! only the user's explicit entries, which is the escape hatch for full manual
//! control.

use crate::models::StoredState;
use crate::system_dns::SystemDnsInfo;
use crate::system_proxy::SystemProxyBypassPreferences;
use ipnet::{IpNet, Ipv4Net};
use serde_yaml::{Mapping, Value};
use std::net::IpAddr;

/// Address space that must never enter the TUN device. Includes LAN, loopback,
/// link-local, carrier-grade NAT (Tailscale and some corporate VPNs), multicast
/// (mDNS / SSDP / Wake-on-LAN) and IPv6 counterparts. The fake-IP pool is
/// deliberately absent; overlaps with a custom pool are filtered at build time.
pub const AUTO_BYPASS_ROUTES: &[&str] = &[
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "100.64.0.0/10",
    "224.0.0.0/4",
    "240.0.0.0/4",
    "::1/128",
    "fc00::/7",
    "fe80::/10",
    "ff00::/8",
];

/// Private-use DNS suffixes that should behave exactly like the OS resolver:
/// real addresses are returned (never a fake IP), the query goes to the system
/// resolver, and connections match DIRECT before any user rule.
pub const AUTO_REAL_DNS_SUFFIXES: &[&str] = &[
    "lan",
    "local",
    "localdomain",
    "home.arpa",
    "home",
    "internal",
    "intranet",
    "corp",
    "private",
    "localhost",
];

/// Reverse lookups for private ranges are usually served only by the local
/// resolver. They need the same DNS path but never a routing rule.
pub const AUTO_REVERSE_DNS_SUFFIXES: &[&str] = &["in-addr.arpa", "ip6.arpa"];

/// Connectivity-check names that break behind a synthetic address.
pub const AUTO_FAKE_IP_NOISE_FILTERS: &[&str] = &[
    "localhost.ptlogin2.qq.com",
    "+.msftconnecttest.com",
    "+.msftncsi.com",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntranetDomain {
    /// mihomo `nameserver-policy` key: `+.suffix` or an exact hostname.
    pub policy_key: String,
    /// Whether the synthetic pool must be skipped so apps receive real answers.
    pub real_address: bool,
    /// Optional DIRECT rule emitted ahead of user rules in TUN mode.
    pub rule: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntranetPlan {
    /// Extra CIDRs to exclude from TUN (automatic defaults + explicit entries).
    pub extra_routes: Vec<IpNet>,
    pub domains: Vec<IntranetDomain>,
    /// DIRECT rules in emission order (automatic, then explicit).
    pub rules: Vec<String>,
}

impl IntranetPlan {
    pub fn fake_ip_filters(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .domains
            .iter()
            .filter(|domain| domain.real_address)
            .map(|domain| domain.policy_key.clone())
            .collect();
        for noise in AUTO_FAKE_IP_NOISE_FILTERS {
            if !out.iter().any(|value| value == noise) {
                out.push((*noise).to_string());
            }
        }
        out
    }

    /// Merge automatic intranet DNS routes into a mihomo `dns` mapping without
    /// overwriting any explicit user policy. Explicit per-domain policies,
    /// hosts and fake-IP exceptions always win.
    pub fn apply_dns(&self, dns: &mut Mapping) {
        let filters = self.fake_ip_filters();
        if !filters.is_empty() {
            let key = Value::String("fake-ip-filter".into());
            let mut list = match dns.remove(&key) {
                Some(Value::Sequence(list)) => list,
                Some(other) => {
                    dns.insert(key.clone(), other);
                    Vec::new()
                }
                None => Vec::new(),
            };
            for filter in filters {
                let value = Value::String(filter);
                if !list.contains(&value) {
                    list.push(value);
                }
            }
            dns.insert(key, Value::Sequence(list));
        }
        for domain in &self.domains {
            for field in ["nameserver-policy", "proxy-server-nameserver-policy"] {
                ensure_system_policy(dns, field, &domain.policy_key);
            }
        }
    }
}

fn ensure_system_policy(dns: &mut Mapping, field: &str, key: &str) {
    let map_key = Value::String(field.into());
    let mut map = match dns.remove(&map_key) {
        Some(Value::Mapping(map)) => map,
        Some(other) => {
            dns.insert(map_key.clone(), other);
            Mapping::new()
        }
        None => Mapping::new(),
    };
    if !policy_is_explicit(&map, key) {
        map.insert(
            Value::String(key.into()),
            Value::Sequence(vec![Value::String("system".into())]),
        );
    }
    dns.insert(map_key, Value::Mapping(map));
}

fn policy_is_explicit(map: &Mapping, key: &str) -> bool {
    if map.contains_key(Value::String(key.into())) {
        return true;
    }
    // `+.example.com` covers the apex and every depth; an explicit `*.example.com`
    // or bare apex policy is the user's own decision for the same namespace.
    if let Some(suffix) = key.strip_prefix("+.") {
        for existing in [format!("*.{suffix}"), suffix.to_string()] {
            if map.contains_key(Value::String(existing)) {
                return true;
            }
        }
    }
    false
}

fn parse_net(raw: &str) -> Option<IpNet> {
    if let Ok(ip) = raw.trim().parse::<IpAddr>() {
        return Some(IpNet::from(ip));
    }
    raw.trim().parse::<IpNet>().ok().map(|net| net.trunc())
}

fn same_family_contains(outer: &IpNet, inner: &IpNet) -> bool {
    match (outer, inner) {
        (IpNet::V4(a), IpNet::V4(b)) => a.contains(&b.network()),
        (IpNet::V6(a), IpNet::V6(b)) => a.contains(&b.network()),
        _ => false,
    }
}

pub fn overlaps(a: &IpNet, b: &IpNet) -> bool {
    same_family_contains(a, b) || same_family_contains(b, a)
}

fn covered(nets: &[IpNet], candidate: &IpNet) -> bool {
    nets.iter()
        .any(|existing| same_family_contains(existing, candidate))
}

fn push_net(nets: &mut Vec<IpNet>, candidate: IpNet, skip_overlaps: Option<&IpNet>) {
    if let Some(fake) = skip_overlaps {
        if overlaps(&candidate, fake) {
            return;
        }
    }
    if !covered(nets, &candidate) {
        nets.push(candidate);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BypassEntry {
    Network(IpNet),
    /// `suffix = true` for `*.example.com` / `+.example.com` / `.example.com`.
    Domain {
        name: String,
        suffix: bool,
    },
    /// Accepted by the OS bypass syntax but has no DNS meaning (for example
    /// Windows' `<local>` token or malformed wildcard positions).
    Ignored,
}

/// Parse one entry from the shared bypass list. The system-proxy compilers keep
/// their own platform formatting; this classification only feeds TUN/DNS.
pub fn classify_bypass_entry(entry: &str) -> BypassEntry {
    let trimmed = entry.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("<local>") {
        return BypassEntry::Ignored;
    }
    if let Some(net) = parse_net(trimmed) {
        return BypassEntry::Network(net);
    }
    let lower = trimmed.trim_end_matches('.').to_ascii_lowercase();
    let (suffix, name) = if let Some(rest) = lower.strip_prefix("+.") {
        (true, rest)
    } else if let Some(rest) = lower.strip_prefix("*.") {
        (true, rest)
    } else if let Some(rest) = lower.strip_prefix('.') {
        (true, rest)
    } else {
        (false, lower.as_str())
    };
    if name.is_empty() || name.contains('*') {
        return BypassEntry::Ignored;
    }
    match crate::dns::domain_pattern(name, false) {
        Ok(name) => BypassEntry::Domain { name, suffix },
        Err(_) => BypassEntry::Ignored,
    }
}

fn suffix_covered(suffixes: &[String], candidate: &str) -> bool {
    suffixes
        .iter()
        .any(|suffix| candidate == suffix || candidate.ends_with(&format!(".{suffix}")))
}

fn push_domain(
    plan: &mut IntranetPlan,
    policy_key: String,
    real_address: bool,
    rule: Option<String>,
) {
    if plan
        .domains
        .iter()
        .any(|domain| domain.policy_key.eq_ignore_ascii_case(&policy_key))
    {
        return;
    }
    if let Some(rule) = rule {
        if !plan.rules.contains(&rule) {
            plan.rules.push(rule.clone());
        }
        plan.domains.push(IntranetDomain {
            policy_key,
            real_address,
            rule: Some(rule),
        });
    } else {
        plan.domains.push(IntranetDomain {
            policy_key,
            real_address,
            rule: None,
        });
    }
}

fn push_suffix(
    plan: &mut IntranetPlan,
    suffixes: &mut Vec<String>,
    suffix: &str,
    real_address: bool,
    with_rule: bool,
) {
    if suffix_covered(suffixes, suffix) {
        return;
    }
    suffixes.push(suffix.to_string());
    let rule = with_rule.then(|| format!("DOMAIN-SUFFIX,{suffix},DIRECT"));
    push_domain(plan, format!("+.{suffix}"), real_address, rule);
}

/// Build the complete shared intranet plan for the current device state.
///
/// `system` supplies the DNS servers / search domains observed on this machine.
/// `fake_ip` is only used to avoid emitting a route exclusion that would swallow
/// the synthetic pool of a custom fake-IP range.
pub fn build_plan(
    bypass: &SystemProxyBypassPreferences,
    system: &SystemDnsInfo,
    fake_ip: &Ipv4Net,
) -> IntranetPlan {
    let mut plan = IntranetPlan::default();
    let mut routes: Vec<IpNet> = Vec::new();
    let fake_net = IpNet::V4(*fake_ip);
    let mut suffixes: Vec<String> = Vec::new();

    if bypass.use_defaults {
        for raw in AUTO_BYPASS_ROUTES {
            if let Some(net) = parse_net(raw) {
                push_net(&mut routes, net, Some(&fake_net));
            }
        }
        // The machine's own resolvers must stay reachable outside the tunnel,
        // including corporate or ISP resolvers that live on public addresses.
        for server in &system.servers {
            if let Some(net) = parse_net(server) {
                push_net(&mut routes, net, Some(&fake_net));
            }
        }
        for suffix in AUTO_REAL_DNS_SUFFIXES {
            push_suffix(&mut plan, &mut suffixes, suffix, true, true);
        }
        for suffix in AUTO_REVERSE_DNS_SUFFIXES {
            push_suffix(&mut plan, &mut suffixes, suffix, true, false);
        }
        // Search / split-DNS domains advertised by DHCP or the active VPN are
        // private namespaces too. They stay in fake-IP so domain rules and
        // remote/local dial resolution remain exact for public-address answers,
        // but their lookup goes to the system resolver and their rule is DIRECT.
        for raw in &system.search_domains {
            if let Some(suffix) =
                crate::system_dns::SystemDnsInfo::from_parts(Vec::<String>::new(), [raw])
                    .search_domains
                    .into_iter()
                    .next()
            {
                push_suffix(&mut plan, &mut suffixes, &suffix, false, true);
            }
        }
    }

    for raw in &bypass.custom_entries {
        match classify_bypass_entry(raw) {
            BypassEntry::Network(net) => push_net(&mut routes, net, Some(&fake_net)),
            BypassEntry::Domain { name, suffix } => {
                if suffix {
                    push_suffix(&mut plan, &mut suffixes, &name, false, true);
                } else if !suffix_covered(&suffixes, &name) {
                    let rule = format!("DOMAIN,{name},DIRECT");
                    push_domain(&mut plan, name.clone(), false, Some(rule));
                }
            }
            BypassEntry::Ignored => {}
        }
    }
    plan.extra_routes = routes;
    plan
}

/// Merge user TUN exclusions with the shared plan. User entries are kept first
/// in their original order (stable UI/tests); automatic entries that overlap a
/// custom fake-IP pool are skipped because excluding them would break DNS.
pub fn merged_route_exclusions(
    user_routes: &[String],
    plan: &IntranetPlan,
    fake_ip: &Ipv4Net,
) -> Vec<String> {
    let fake_net = IpNet::V4(*fake_ip);
    let mut nets: Vec<IpNet> = Vec::new();
    for raw in user_routes {
        if let Some(net) = parse_net(raw) {
            if !nets.contains(&net) {
                nets.push(net);
            }
        }
    }
    for net in &plan.extra_routes {
        push_net(&mut nets, *net, Some(&fake_net));
    }
    nets.into_iter().map(|net| net.to_string()).collect()
}

/// The plan is device-local: it depends on the current network's DNS suffixes.
/// `StoredState` keeps the shared preferences; this helper is the single entry
/// point used by runtime and probe configuration builders.
pub fn plan_for(state: &StoredState, system: &SystemDnsInfo) -> IntranetPlan {
    build_plan(
        &state.system_proxy_bypass,
        system,
        &state.dns.effective_fake_ip_net(),
    )
}

/// True when an explicit bypass list contains at least one DNS-domain entry.
#[cfg(test)]
pub fn has_domain_entries(preferences: &SystemProxyBypassPreferences) -> bool {
    preferences
        .custom_entries
        .iter()
        .any(|entry| matches!(classify_bypass_entry(entry), BypassEntry::Domain { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake() -> Ipv4Net {
        "198.18.0.0/16".parse().unwrap()
    }

    #[test]
    fn defaults_bypass_lan_and_company_namespaces() {
        let prefs = SystemProxyBypassPreferences::default();
        let system =
            SystemDnsInfo::from_parts(["192.168.5.1", "203.0.113.53"], ["lan", "corp.example.com"]);
        let plan = build_plan(&prefs, &system, &fake());
        let routes: Vec<String> = plan.extra_routes.iter().map(ToString::to_string).collect();
        for expected in [
            "10.0.0.0/8",
            "172.16.0.0/12",
            "192.168.0.0/16",
            "127.0.0.0/8",
            "169.254.0.0/16",
            "100.64.0.0/10",
            "224.0.0.0/4",
            "240.0.0.0/4",
            "::1/128",
            "fc00::/7",
            "fe80::/10",
            "ff00::/8",
            "203.0.113.53/32",
        ] {
            assert!(routes.contains(&expected.to_string()), "missing {expected}");
        }
        assert!(
            !routes.contains(&"192.168.5.1/32".to_string()),
            "covered by LAN route"
        );
        let keys: Vec<&str> = plan.domains.iter().map(|d| d.policy_key.as_str()).collect();
        for expected in [
            "+.lan",
            "+.local",
            "+.home.arpa",
            "+.internal",
            "+.in-addr.arpa",
            "+.ip6.arpa",
            "+.corp.example.com",
        ] {
            assert!(keys.contains(&expected), "missing policy {expected}");
        }
        assert!(plan.fake_ip_filters().contains(&"+.local".to_string()));
        assert!(plan.fake_ip_filters().contains(&"+.lan".to_string()));
        assert!(!plan
            .fake_ip_filters()
            .contains(&"+.corp.example.com".to_string()));
        assert!(plan
            .rules
            .contains(&"DOMAIN-SUFFIX,local,DIRECT".to_string()));
        assert!(plan
            .rules
            .contains(&"DOMAIN-SUFFIX,corp.example.com,DIRECT".to_string()));
        assert!(!plan.rules.iter().any(|rule| rule.contains("in-addr.arpa")));
    }

    #[test]
    fn explicit_entries_extend_defaults_and_survive_disabling_defaults() {
        let prefs = SystemProxyBypassPreferences {
            use_defaults: true,
            custom_entries: vec![
                "*.corp.acme".into(),
                "+.vendor.example".into(),
                "nas.legacy.example".into(),
                ".dot.example".into(),
                "10.88.0.0/16".into(),
                "192.168.50.7".into(),
                "fd00:1234::/32".into(),
                "<local>".into(),
                "bad*mid.example".into(),
            ],
        };
        let system = SystemDnsInfo::from_parts(Vec::<String>::new(), Vec::<String>::new());
        let plan = build_plan(&prefs, &system, &fake());
        let routes: Vec<String> = plan.extra_routes.iter().map(ToString::to_string).collect();
        assert!(
            routes.contains(&"10.88.0.0/16".to_string())
                || routes.contains(&"10.0.0.0/8".to_string())
        );
        assert!(
            routes.contains(&"fd00:1234::/32".to_string())
                || routes.contains(&"fd00::/8".to_string())
                || routes.contains(&"fc00::/7".to_string())
        );
        let keys: Vec<&str> = plan.domains.iter().map(|d| d.policy_key.as_str()).collect();
        for expected in [
            "+.corp.acme",
            "+.vendor.example",
            "nas.legacy.example",
            "+.dot.example",
        ] {
            assert!(keys.contains(&expected), "missing {expected}");
        }
        for rule in [
            "DOMAIN-SUFFIX,corp.acme,DIRECT",
            "DOMAIN-SUFFIX,vendor.example,DIRECT",
            "DOMAIN,nas.legacy.example,DIRECT",
            "DOMAIN-SUFFIX,dot.example,DIRECT",
        ] {
            assert!(plan.rules.contains(&rule.to_string()), "missing {rule}");
        }
        assert!(!plan.rules.iter().any(|rule| rule.contains("bad")));

        let explicit_only = SystemProxyBypassPreferences {
            use_defaults: false,
            custom_entries: prefs.custom_entries.clone(),
        };
        let manual = build_plan(&explicit_only, &SystemDnsInfo::default(), &fake());
        let keys: Vec<&str> = manual
            .domains
            .iter()
            .map(|d| d.policy_key.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "+.corp.acme",
                "+.vendor.example",
                "nas.legacy.example",
                "+.dot.example"
            ],
            "auto namespaces are gone, explicit entries remain"
        );
        assert!(!keys.iter().any(|key| *key == "+.lan" || *key == "+.local"));
        assert!(!manual
            .rules
            .iter()
            .any(|rule| rule.contains("local") || rule.contains("lan")));
        let routes: Vec<String> = manual
            .extra_routes
            .iter()
            .map(ToString::to_string)
            .collect();
        assert!(routes.contains(&"10.88.0.0/16".to_string()));
        assert!(routes.contains(&"192.168.50.7/32".to_string()));
        assert!(!routes.contains(&"224.0.0.0/4".to_string()));
        assert!(!routes.contains(&"10.0.0.0/8".to_string()));
    }

    #[test]
    fn custom_fake_pool_is_never_route_excluded() {
        let prefs = SystemProxyBypassPreferences::default();
        let system = SystemDnsInfo::from_parts(["10.18.0.10"], ["lan"]);
        let fake: Ipv4Net = "10.18.0.0/16".parse().unwrap();
        let plan = build_plan(&prefs, &system, &fake);
        let routes: Vec<String> = plan.extra_routes.iter().map(ToString::to_string).collect();
        assert!(!routes.iter().any(|route| route == "10.0.0.0/8"
            || route == "10.18.0.0/16"
            || route == "10.18.0.10/32"));
        assert!(routes.contains(&"172.16.0.0/12".to_string()));
    }

    #[test]
    fn merging_keeps_user_order_and_drops_covered_automatic_routes() {
        let plan = IntranetPlan {
            extra_routes: vec![
                "10.0.0.0/8".parse().unwrap(),
                "192.168.0.0/16".parse().unwrap(),
                "203.0.113.9/32".parse().unwrap(),
            ],
            ..Default::default()
        };
        let merged = merged_route_exclusions(
            &["192.168.1.10/32".into(), "10.1.0.0/16".into()],
            &plan,
            &fake(),
        );
        assert_eq!(
            merged,
            [
                "192.168.1.10/32",
                "10.1.0.0/16",
                "10.0.0.0/8",
                "192.168.0.0/16",
                "203.0.113.9/32"
            ]
        );
        let manual =
            merged_route_exclusions(&["10.88.0.0/16".into()], &IntranetPlan::default(), &fake());
        assert_eq!(manual, ["10.88.0.0/16"]);
    }

    #[test]
    fn explicit_dns_policy_is_never_overwritten() {
        let mut dns = Mapping::new();
        let mut policy = Mapping::new();
        policy.insert(
            Value::String("+.corp.example".into()),
            Value::Sequence(vec![Value::String("10.0.0.53".into())]),
        );
        policy.insert(
            Value::String("+.vendor.example".into()),
            Value::Sequence(vec![Value::String("10.0.0.54".into())]),
        );
        dns.insert(
            Value::String("nameserver-policy".into()),
            Value::Mapping(policy),
        );
        let prefs = SystemProxyBypassPreferences {
            use_defaults: true,
            custom_entries: vec!["*.corp.example".into(), "*.vendor.example".into()],
        };
        let system = SystemDnsInfo::from_parts(Vec::<String>::new(), ["corp.example"]);
        let plan = build_plan(&prefs, &system, &fake());
        plan.apply_dns(&mut dns);
        let merged = dns["nameserver-policy"].as_mapping().unwrap();
        assert_eq!(merged["+.corp.example"][0].as_str(), Some("10.0.0.53"));
        assert_eq!(merged["+.vendor.example"][0].as_str(), Some("10.0.0.54"));
        assert_eq!(merged["+.lan"][0].as_str(), Some("system"));
        let filters: Vec<&str> = dns["fake-ip-filter"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(filters.contains(&"+.lan"));
        assert!(!filters.contains(&"+.corp.example"));
        assert!(has_domain_entries(&prefs));
    }
}
