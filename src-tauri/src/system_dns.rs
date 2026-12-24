//! Read the DNS servers and search/routing domains that the operating system
//! currently hands to ordinary applications.
//!
//! TUN mode takes over port 53 for the whole machine, so mihomo can no longer
//! rely on the OS resolver for names that only the current LAN or corporate
//! VPN can resolve. The addresses and suffixes discovered here let Vela send
//! those names back to the system resolver without asking the user to copy
//! DHCP / VPN settings by hand.

use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemDnsInfo {
    /// Unicast resolvers currently configured for the machine.
    pub servers: Vec<String>,
    /// Search domains and split-DNS routing domains (without wildcard prefixes).
    pub search_domains: Vec<String>,
}

impl SystemDnsInfo {
    pub fn from_parts(
        servers: impl IntoIterator<Item = impl AsRef<str>>,
        search_domains: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Self {
        let mut info = Self::default();
        for server in servers {
            if let Some(clean) = clean_server(server.as_ref()) {
                if !info.servers.contains(&clean) {
                    info.servers.push(clean);
                }
            }
        }
        for suffix in search_domains {
            if let Some(clean) = clean_suffix(suffix.as_ref()) {
                if !info.search_domains.contains(&clean) {
                    info.search_domains.push(clean);
                }
            }
        }
        info
    }
}

fn looks_like_ip(value: &str) -> bool {
    value.parse::<std::net::IpAddr>().is_ok()
}

fn clean_server(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    // Link-local IPv6 scutil entries can carry a scope suffix (`fe80::1%en0`).
    let address = value.split('%').next().unwrap_or(value);
    if let Ok(ip) = address.parse::<std::net::IpAddr>() {
        if ip.is_unspecified() || ip.is_multicast() {
            return None;
        }
        return Some(ip.to_string());
    }
    // `nameserver[0] : 192.168.1.1` or bracketed forms occasionally include a port.
    if let Ok(address) = address.parse::<std::net::SocketAddr>() {
        if address.port() == 0 || address.ip().is_unspecified() || address.ip().is_multicast() {
            return None;
        }
        return Some(address.ip().to_string());
    }
    None
}

fn clean_suffix(raw: &str) -> Option<String> {
    let value = raw
        .trim()
        .trim_start_matches('~')
        .trim_matches('.')
        .to_ascii_lowercase();
    if value.is_empty() || value == "." || looks_like_ip(&value) {
        return None;
    }
    // Search domains are DNS names; reuse the strict canonical validator so a
    // malformed entry can never leak into generated mihomo configuration.
    crate::dns::domain_pattern(&value, false).ok()
}

/// Blocking on purpose: config generation is synchronous and only runs on
/// connect / explicit reload, not on the DNS hot path.
pub fn discover() -> SystemDnsInfo {
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = std::process::Command::new("/usr/sbin/scutil")
            .arg("--dns")
            .output()
        {
            if output.status.success() {
                let info = parse_scutil_dns(&String::from_utf8_lossy(&output.stdout));
                if !info.servers.is_empty() || !info.search_domains.is_empty() {
                    return info;
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let info = linux_dns();
        if !info.servers.is_empty() || !info.search_domains.is_empty() {
            return info;
        }
    }
    #[cfg(target_os = "windows")]
    {
        let info = windows_dns();
        if !info.servers.is_empty() || !info.search_domains.is_empty() {
            return info;
        }
    }
    // AD-joined machines on any platform often expose their primary suffix.
    if let Ok(domain) = std::env::var("USERDNSDOMAIN") {
        return SystemDnsInfo::from_parts(Vec::<String>::new(), [domain]);
    }
    SystemDnsInfo::default()
}

// The parser is pure text processing; keep it available to unit tests on every
// platform so Linux / Windows CI never compiles a test that references a
// macOS-only item.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_scutil_dns(text: &str) -> SystemDnsInfo {
    #[derive(Default)]
    struct Block {
        servers: Vec<String>,
        search: Vec<String>,
        domains: Vec<String>,
        mdns: bool,
    }
    fn flush(block: &mut Block, servers: &mut Vec<String>, search: &mut Vec<String>) {
        if !block.mdns {
            let has_resolvers = !block.servers.is_empty();
            for server in block.servers.drain(..) {
                if !servers.contains(&server) {
                    servers.push(server);
                }
            }
            for suffix in block.search.drain(..) {
                if !search.contains(&suffix) {
                    search.push(suffix);
                }
            }
            // Scoped resolvers with their own nameservers define split-DNS
            // namespaces (company VPN pushes `domain : corp.example.com`).
            if has_resolvers {
                for suffix in block.domains.drain(..) {
                    if !search.contains(&suffix) {
                        search.push(suffix);
                    }
                }
            }
        }
        block.servers.clear();
        block.search.clear();
        block.domains.clear();
        block.mdns = false;
    }
    let mut servers: Vec<String> = Vec::new();
    let mut search: Vec<String> = Vec::new();
    let mut current = Block::default();
    let mut in_block = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with("resolver #") {
            if in_block {
                flush(&mut current, &mut servers, &mut search);
            }
            in_block = true;
            continue;
        }
        if line.starts_with("DNS configuration") {
            if in_block {
                flush(&mut current, &mut servers, &mut search);
            }
            in_block = false;
            continue;
        }
        if !in_block || line.is_empty() {
            continue;
        }
        if line.starts_with("options") && line.contains("mdns") {
            current.mdns = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("nameserver[") {
            if let Some((_, value)) = rest.split_once(':') {
                if let Some(server) = clean_server(value) {
                    current.servers.push(server);
                }
            }
        } else if let Some(rest) = line.strip_prefix("search domain[") {
            if let Some((_, value)) = rest.split_once(':') {
                if let Some(suffix) = clean_suffix(value) {
                    current.search.push(suffix);
                }
            }
        } else if let Some(rest) = line.strip_prefix("domain") {
            if let Some((key, value)) = rest.split_once(':') {
                if key.trim().is_empty() {
                    if let Some(suffix) = clean_suffix(value) {
                        current.domains.push(suffix);
                    }
                }
            }
        }
    }
    if in_block {
        flush(&mut current, &mut servers, &mut search);
    }
    SystemDnsInfo::from_parts(servers, search)
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_resolv_conf(text: &str) -> SystemDnsInfo {
    let mut servers = Vec::new();
    let mut search = Vec::new();
    for raw in text.lines() {
        let line = raw.split(['#', ';']).next().unwrap_or(raw).trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("nameserver") => {
                if let Some(server) = parts.next() {
                    servers.push(server.to_string());
                }
            }
            Some("search") | Some("domain") => {
                search.extend(parts.map(str::to_string));
            }
            _ => {}
        }
    }
    SystemDnsInfo::from_parts(servers, search)
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_resolvectl_domains(text: &str) -> Vec<String> {
    let mut search = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        let Some((_, domains)) = line.split_once(':') else {
            continue;
        };
        // `resolvectl domain` prints routing domains prefixed with `~` and the
        // catch-all `~.`. The catch-all does not describe an intranet suffix.
        for token in domains.split_whitespace() {
            let value = token.trim_start_matches('~');
            if value.is_empty() || value == "." {
                continue;
            }
            search.push(value.to_string());
        }
    }
    SystemDnsInfo::from_parts(Vec::<String>::new(), search).search_domains
}

#[cfg(target_os = "linux")]
fn linux_dns() -> SystemDnsInfo {
    let mut servers = Vec::new();
    let mut search = Vec::new();
    if let Ok(text) = std::fs::read_to_string("/etc/resolv.conf") {
        let parsed = parse_resolv_conf(&text);
        servers.extend(parsed.servers);
        search.extend(parsed.search_domains);
    }
    if let Ok(output) = std::process::Command::new("resolvectl")
        .arg("domain")
        .output()
    {
        if output.status.success() {
            for suffix in parse_resolvectl_domains(&String::from_utf8_lossy(&output.stdout)) {
                if !search.contains(&suffix) {
                    search.push(suffix);
                }
            }
        }
    }
    SystemDnsInfo::from_parts(servers, search)
}

#[cfg(target_os = "windows")]
fn windows_dns() -> SystemDnsInfo {
    // Domain-joined machines expose their AD DNS suffix to every process.
    // Additional per-interface suffixes and servers can be entered explicitly
    // in the intranet list / advanced DNS policies; mihomo's "system" resolver
    // still performs the actual Windows lookup with the full OS configuration.
    let search = std::env::var("USERDNSDOMAIN").ok().into_iter();
    SystemDnsInfo::from_parts(Vec::<String>::new(), search)
}

/// Short-lived cache for the hot probe path (one config is built per node).
/// Manual refresh and the settings page call `discover()` directly.
pub fn discover_cached() -> SystemDnsInfo {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<Option<(std::time::Instant, SystemDnsInfo)>>,
    > = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((at, info)) = guard.as_ref() {
            if at.elapsed() < std::time::Duration::from_secs(3) {
                return info.clone();
            }
        }
    }
    let info = discover();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((std::time::Instant::now(), info.clone()));
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_macos_scutil_resolvers_search_domains_and_split_dns() {
        let sample = r#"
DNS configuration

resolver #1
  search domain[0] : lan
  search domain[1] : corp.example.com
  nameserver[0] : 192.168.5.1
  if_index : 11 (en0)
  flags    : Request A records
  reach    : 0x00020002 (Reachable,Directly Reachable Address)

resolver #2
  domain   : local
  options  : mdns
  timeout  : 5
  flags    : Request A records

resolver #3
  domain   : 254.169.in-addr.arpa
  options  : mdns
  flags    : Request A records

resolver #4
  domain   : office.example.com
  nameserver[0] : 10.20.0.53
  nameserver[1] : 10.20.0.54
  flags    : Scoped, Request A records

DNS configuration (for scoped queries)

resolver #1
  search domain[0] : lan
  nameserver[0] : 192.168.5.1
  flags    : Scoped, Request A records
"#;
        let parsed = parse_scutil_dns(sample);
        assert_eq!(parsed.servers, ["192.168.5.1", "10.20.0.53", "10.20.0.54"]);
        assert_eq!(
            parsed.search_domains,
            ["lan", "corp.example.com", "office.example.com"]
        );
    }

    #[test]
    fn parses_linux_resolv_conf_and_resolved_routing_domains() {
        let parsed = parse_resolv_conf(
            "# generated\nnameserver 10.0.0.2\nnameserver fe80::1%eth0\ndomain corp.example\nsearch lan office.example\noptions edns0\n",
        );
        assert_eq!(parsed.servers, ["10.0.0.2", "fe80::1"]);
        assert_eq!(
            parsed.search_domains,
            ["corp.example", "lan", "office.example"]
        );

        let domains = parse_resolvectl_domains(
            "Global: corp.example ~.\nLink 2 (enp0s1): lan ~office.example ~.\nLink 3 (tun0):\n",
        );
        assert_eq!(domains, ["corp.example", "lan", "office.example"]);
    }

    #[test]
    fn rejects_malformed_suffixes_and_non_unicast_servers() {
        let info = SystemDnsInfo::from_parts(
            ["0.0.0.0", "224.0.0.1", "not-an-ip", " 223.5.5.5 "],
            ["..", "~.", "bad domain", "10.0.0.1", "Corp.Example.COM."],
        );
        assert_eq!(info.servers, ["223.5.5.5"]);
        assert_eq!(info.search_domains, ["corp.example.com"]);
    }
}
