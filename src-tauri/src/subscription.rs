use crate::models::{MatchType, RuleTarget, SubscriptionUsage};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use serde_yaml::Value;

mod clash;
mod fetch;
mod filter;
mod share_links;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod audit_additional;

#[cfg(test)]
#[allow(unused_imports)]
use clash::map_imported_target;
#[cfg(test)]
pub use clash::parse_subscription;
pub use clash::parse_subscription_bundle;
pub(crate) use clash::{decoded_clash, validate_clash_mapping};
#[cfg(test)]
#[allow(unused_imports)]
use fetch::parse_subscription_userinfo;
#[cfg(test)]
pub use fetch::fetch_subscription;
pub use fetch::{fetch_subscription_with_mode, read_subscription_bundle};
pub use filter::{filter_proxies, validate_node_filter};
#[cfg(test)]
pub use share_links::parse_share_link;
pub use share_links::{NodeShareExport, export_node_share_link, parse_share_links};

const MAX_IMPORTED_RULES: usize = 20_000;

#[derive(Debug, Clone)]
pub struct ParsedProxy {
    pub name: String,
    pub protocol: String,
    pub server: String,
    pub port: u16,
    pub proxy: Value,
}

impl ParsedProxy {
    pub fn fingerprint(&self) -> String {
        if self.protocol.eq_ignore_ascii_case("direct") {
            let iface = self
                .proxy["interface-name"]
                .as_str()
                .unwrap_or_default()
                .trim();
            return format!("direct|{}|{}", iface, self.name);
        }
        format!(
            "{}|{}|{}|{}",
            self.protocol, self.server, self.port, self.name
        )
    }

    pub fn fallback_label(&self) -> &str {
        if !self.server.is_empty() {
            &self.server
        } else {
            self.proxy["interface-name"]
                .as_str()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .unwrap_or(&self.protocol)
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedSubscription {
    pub resources: std::collections::BTreeMap<String, crate::rule_resources::Resource>,
    pub proxies: Vec<ParsedProxy>,
    pub rules: Vec<ParsedSubscriptionRule>,
    pub mapped_direct_rules: usize,
    pub mapped_reject_rules: usize,
    pub mapped_default_rules: usize,
    pub skipped_unsupported: usize,
    pub skipped_catch_all: usize,
    pub duplicate_rules: usize,
    pub diagnostics: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedSubscriptionRule {
    pub match_type: MatchType,
    pub value: String,
    pub target: RuleTarget,
    pub no_resolve: bool,
}

pub const USER_AGENT: &str = "clash.meta/1.19.33";

#[derive(Debug)]
pub struct FetchedSubscription {
    pub content: String,
    pub host: String,
    pub usage: Option<SubscriptionUsage>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub not_modified: bool,
}

fn decode_base64_text(value: &str) -> Option<String> {
    let compact: String = value.chars().filter(|ch| !ch.is_whitespace()).collect();
    let compact = compact.trim_end_matches('=');
    for engine in [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD] {
        if let Ok(bytes) = engine.decode(compact) {
            if let Ok(text) = String::from_utf8(bytes) {
                return Some(text);
            }
        }
    }
    None
}
