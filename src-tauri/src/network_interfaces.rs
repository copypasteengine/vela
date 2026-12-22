use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkInterfaceView {
    pub name: String,
    pub display_name: Option<String>,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub is_default: bool,
    pub has_gateway: bool,
    pub is_physical: bool,
    pub is_virtual: bool,
    pub usable: bool,
}

#[derive(Default)]
struct InterfaceAccum {
    index: Option<u32>,
    ipv4: BTreeSet<String>,
    ipv6: BTreeSet<String>,
}

pub fn is_link_local_v6(ip: Ipv6Addr) -> bool {
    let segs = ip.segments();
    (segs[0] & 0xffc0) == 0xfe80
}

pub fn is_fake_ip_v4(ip: Ipv4Addr, fake_ip_net: Option<ipnet::Ipv4Net>) -> bool {
    let [a, b, _, _] = ip.octets();
    (a == 198 && (b == 18 || b == 19)) || fake_ip_net.is_some_and(|net| net.contains(&ip))
}

fn is_indexed_prefix(lower: &str, prefix: &str) -> bool {
    lower == prefix
        || lower
            .strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

pub fn is_own_tun_interface(name: &str, own_tun_interfaces: &[String]) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    own_tun_interfaces
        .iter()
        .any(|item| item.trim().eq_ignore_ascii_case(trimmed))
        || trimmed.eq_ignore_ascii_case("Vela")
        || trimmed.eq_ignore_ascii_case("vela0")
        || (trimmed
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("vela"))
            && trimmed
                .get(4..)
                .and_then(|rest| rest.strip_prefix(' '))
                .is_some_and(|suffix| {
                    !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
                }))
}

pub fn is_hard_excluded_interface(name: &str, own_tun_interfaces: &[String]) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() || is_own_tun_interface(trimmed, own_tun_interfaces) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if is_indexed_prefix(&lower, "lo") || is_indexed_prefix(&lower, "ap") {
        return true;
    }
    const EXCLUDED_PREFIXES: &[&str] = &["awdl", "llw", "anpi", "feth", "wintun", "npf"];
    if EXCLUDED_PREFIXES
        .iter()
        .any(|prefix| lower == *prefix || lower.starts_with(prefix))
    {
        return true;
    }
    const EXCLUDED_CONTAINS: &[&str] = &["loopback", "teredo", "isatap", "wi-fi direct virtual"];
    EXCLUDED_CONTAINS.iter().any(|token| lower.contains(token))
}

pub fn is_virtual_interface_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if is_indexed_prefix(&lower, "lo") || is_indexed_prefix(&lower, "ap") {
        return true;
    }
    const VIRTUAL_PREFIXES: &[&str] = &[
        "utun",
        "tun",
        "tap",
        "wg",
        "tailscale",
        "ppp",
        "ipsec",
        "feth",
        "awdl",
        "llw",
        "anpi",
        "bridge",
        "br-",
        "docker",
        "veth",
        "virbr",
        "vmnet",
        "vboxnet",
        "podman",
        "cni",
        "flannel",
        "zt",
        "ham",
        "npf",
        "wintun",
        "vela",
    ];
    if VIRTUAL_PREFIXES
        .iter()
        .any(|prefix| lower == *prefix || lower.starts_with(prefix))
    {
        return true;
    }
    const VIRTUAL_CONTAINS: &[&str] = &[
        "vethernet",
        "hyper-v",
        "wsl",
        "loopback",
        "vmware",
        "virtualbox",
        "teredo",
        "isatap",
    ];
    VIRTUAL_CONTAINS.iter().any(|token| lower.contains(token))
}

fn is_usable_ipv4(ip: Ipv4Addr, fake_ip_net: Option<ipnet::Ipv4Net>) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !is_fake_ip_v4(ip, fake_ip_net)
}

fn is_usable_ipv6(ip: Ipv6Addr) -> bool {
    !ip.is_loopback() && !ip.is_unspecified() && !is_link_local_v6(ip) && !ip.is_multicast()
}

pub fn active_interface_names(
    own_tun_interfaces: &[String],
    fake_ip_net: Option<ipnet::Ipv4Net>,
) -> HashSet<String> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return HashSet::new();
    };
    ifaces
        .into_iter()
        .filter(|iface| {
            iface.is_oper_up()
                && !iface.is_loopback()
                && !is_hard_excluded_interface(&iface.name, own_tun_interfaces)
        })
        .filter(|iface| match iface.ip() {
            IpAddr::V4(v4) => is_usable_ipv4(v4, fake_ip_net),
            IpAddr::V6(v6) => is_usable_ipv6(v6),
        })
        .map(|iface| iface.name)
        .collect()
}

pub fn active_interface_ipv4_nets(
    own_tun_interfaces: &[String],
    fake_ip_net: Option<ipnet::Ipv4Net>,
) -> Vec<(String, ipnet::Ipv4Net)> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    collect_ipv4_nets(&ifaces, own_tun_interfaces, fake_ip_net)
}

fn collect_ipv4_nets(
    ifaces: &[if_addrs::Interface],
    own_tun_interfaces: &[String],
    fake_ip_net: Option<ipnet::Ipv4Net>,
) -> Vec<(String, ipnet::Ipv4Net)> {
    let mut nets = Vec::new();
    for iface in ifaces {
        if !iface.is_oper_up()
            || iface.is_loopback()
            || is_hard_excluded_interface(&iface.name, own_tun_interfaces)
        {
            continue;
        }
        if let if_addrs::IfAddr::V4(ref v4) = iface.addr {
            if !is_usable_ipv4(v4.ip, fake_ip_net) {
                continue;
            }
            if let Ok(net) = ipnet::Ipv4Net::new(v4.ip, v4.prefixlen) {
                nets.push((iface.name.clone(), net.trunc()));
            }
        }
    }
    nets
}

#[derive(Default)]
struct OsRouteFacts {
    default_interface: Option<String>,
    gateway_interfaces: HashSet<String>,
    display_names: HashMap<String, String>,
    physical_flags: HashMap<String, bool>,
    excluded_descriptions: HashSet<String>,
}

#[cfg(target_os = "macos")]
async fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        crate::process::command(program)
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    (result.status.success() && result.stdout.len() <= 1024 * 1024)
        .then(|| String::from_utf8_lossy(&result.stdout).into_owned())
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_service_devices(output: &str) -> HashMap<String, (String, bool)> {
    let mut devices = HashMap::new();
    let mut pending: Option<String> = None;
    for line in output.lines().map(str::trim) {
        if line.starts_with("(Hardware Port:") {
            let hardware_port = line
                .split_once("Hardware Port: ")
                .and_then(|(_, value)| value.split(',').next())
                .unwrap_or_default()
                .trim();
            let device = line
                .split_once("Device: ")
                .and_then(|(_, value)| value.strip_suffix(')'))
                .unwrap_or_default()
                .trim();
            if let Some(service) = pending.take() {
                if !device.is_empty() && !hardware_port.starts_with("com.") {
                    let virtual_port = is_virtual_interface_name(device)
                        || hardware_port.eq_ignore_ascii_case("Thunderbolt Bridge");
                    devices.insert(device.to_string(), (service, virtual_port));
                }
            }
        } else if let Some(rest) = line.strip_prefix('(') {
            if let Some((index, name)) = rest.split_once(") ") {
                if !index.contains('*') {
                    pending = Some(name.trim().to_string());
                } else {
                    pending = None;
                }
            }
        }
    }
    devices
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_routes(
    v4_text: &str,
    v6_text: &str,
    own_tun_interfaces: &[String],
) -> (Option<String>, HashSet<String>) {
    let mut gateway_interfaces = HashSet::new();
    let mut unscoped_default: Option<String> = None;
    let mut scoped_default: Option<String> = None;
    for text in [v4_text, v6_text] {
        for line in text.lines() {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() >= 4
                && parts[0] == "default"
                && parts[2].contains('U')
                && parts[2].contains('G')
            {
                let name = parts[3];
                if name.starts_with("lo")
                    || name.starts_with("link#")
                    || is_own_tun_interface(name, own_tun_interfaces)
                {
                    continue;
                }
                gateway_interfaces.insert(name.to_owned());
                if !is_virtual_interface_name(name) {
                    if !parts[2].contains('I') {
                        if unscoped_default.is_none() {
                            unscoped_default = Some(name.to_owned());
                        }
                    } else if scoped_default.is_none() {
                        scoped_default = Some(name.to_owned());
                    }
                }
            }
        }
    }
    (unscoped_default.or(scoped_default), gateway_interfaces)
}

#[cfg(any(target_os = "linux", test))]
fn parse_linux_routes_json(text: &str, own_tun_interfaces: &[String]) -> Vec<(String, u64)> {
    let Ok(value) = serde_json::from_str::<Vec<serde_json::Value>>(text) else {
        return Vec::new();
    };
    value
        .into_iter()
        .filter(|route| {
            let main_table = route["table"]
                .as_u64()
                .is_none_or(|table| table == 254)
                && route["table"].as_str().is_none_or(|table| table == "main");
            route["dst"].as_str() == Some("default") && main_table
        })
        .filter_map(|route| {
            let name = route["dev"].as_str()?.trim().to_owned();
            if name.is_empty()
                || name.starts_with("lo")
                || is_own_tun_interface(&name, own_tun_interfaces)
            {
                return None;
            }
            let metric = route["metric"].as_u64().unwrap_or(0);
            Some((name, metric))
        })
        .collect()
}

#[cfg(any(target_os = "linux", test))]
fn parse_linux_proc_net_route(text: &str, own_tun_interfaces: &[String]) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let cols: Vec<_> = line.split_whitespace().collect();
        if cols.len() < 8 {
            continue;
        }
        let iface = cols[0].trim();
        if iface.is_empty()
            || iface.starts_with("lo")
            || is_own_tun_interface(iface, own_tun_interfaces)
        {
            continue;
        }
        let dest = cols[1];
        let mask = cols[7];
        let flags = u32::from_str_radix(cols[3], 16).unwrap_or(0);
        if dest == "00000000" && mask == "00000000" && (flags & 0x3) == 0x3 {
            let metric = cols[6].parse::<u64>().unwrap_or(0);
            out.push((iface.to_owned(), metric));
        }
    }
    out
}

#[cfg(target_os = "macos")]
async fn collect_os_facts(own_tun_interfaces: &[String]) -> OsRouteFacts {
    let mut facts = OsRouteFacts::default();
    let (route_default, v4, v6, services) = tokio::join!(
        command_output("/sbin/route", &["-n", "get", "default"]),
        command_output("/usr/sbin/netstat", &["-rn", "-f", "inet"]),
        command_output("/usr/sbin/netstat", &["-rn", "-f", "inet6"]),
        command_output("/usr/sbin/networksetup", &["-listnetworkserviceorder"])
    );
    let direct_default = route_default.as_deref().and_then(|text| {
        text.lines().find_map(|line| {
            let (k, v) = line.trim().split_once(':')?;
            (k == "interface")
                .then(|| v.trim().to_string())
                .filter(|name| {
                    !name.is_empty()
                        && !is_virtual_interface_name(name)
                        && !is_own_tun_interface(name, own_tun_interfaces)
                })
        })
    });
    let (netstat_default, gateways) = parse_macos_routes(
        v4.as_deref().unwrap_or_default(),
        v6.as_deref().unwrap_or_default(),
        own_tun_interfaces,
    );
    facts.default_interface = direct_default.or(netstat_default);
    facts.gateway_interfaces = gateways;
    if let Some(services) = services {
        for (device, (service, is_virtual_port)) in parse_macos_service_devices(&services) {
            facts.display_names.insert(device.clone(), service);
            if is_virtual_port {
                facts.physical_flags.insert(device, false);
            }
        }
    }
    facts
}

#[cfg(target_os = "windows")]
async fn collect_os_facts(own_tun_interfaces: &[String]) -> OsRouteFacts {
    let mut facts = OsRouteFacts::default();
    if let Ok(native) =
        crate::network_diagnostics::windows_native_interfaces(own_tun_interfaces.to_vec()).await
    {
        for item in native {
            let desc_lower = item.description.to_ascii_lowercase();
            if desc_lower.contains("wi-fi direct virtual adapter")
                || desc_lower.contains("loopback")
                || desc_lower.contains("teredo")
                || desc_lower.contains("isatap")
                || desc_lower.contains("wintun")
            {
                facts.excluded_descriptions.insert(item.name.clone());
            }
            if !item.description.trim().is_empty() {
                facts
                    .display_names
                    .insert(item.name.clone(), item.description.trim().to_string());
            }
            facts.physical_flags.insert(item.name.clone(), item.physical);
            if item.has_gateway {
                facts.gateway_interfaces.insert(item.name.clone());
            }
            if item.is_default && facts.default_interface.is_none() {
                facts.default_interface = Some(item.name);
            }
        }
    }
    facts
}

#[cfg(target_os = "linux")]
async fn collect_os_facts(own_tun_interfaces: &[String]) -> OsRouteFacts {
    let mut facts = OsRouteFacts::default();
    let run = |args: Vec<&'static str>| async move {
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            crate::process::command("ip")
                .args(&args)
                .kill_on_drop(true)
                .output(),
        )
        .await
        .ok()?
        .ok()?;
        result
            .status
            .success()
            .then(|| String::from_utf8_lossy(&result.stdout).into_owned())
    };
    let (v4_json, v6_json) = tokio::join!(
        run(vec!["-j", "route", "show", "table", "main"]),
        run(vec!["-j", "-6", "route", "show", "table", "main"])
    );
    let mut defaults = Vec::new();
    if let Some(v4) = v4_json.as_deref() {
        defaults.extend(parse_linux_routes_json(v4, own_tun_interfaces));
    }
    if let Some(v6) = v6_json.as_deref() {
        defaults.extend(parse_linux_routes_json(v6, own_tun_interfaces));
    }
    if defaults.is_empty() {
        if let Ok(proc_routes) = tokio::fs::read_to_string("/proc/net/route").await {
            defaults.extend(parse_linux_proc_net_route(&proc_routes, own_tun_interfaces));
        }
    }
    for (dev, _) in &defaults {
        facts.gateway_interfaces.insert(dev.clone());
    }
    defaults.sort_by_key(|(dev, metric)| (is_virtual_interface_name(dev), *metric, dev.clone()));
    facts.default_interface = defaults.into_iter().map(|(dev, _)| dev).next();
    if let Ok(flags) = tokio::task::spawn_blocking(|| {
        let mut map = HashMap::new();
        if let Ok(entries) = std::fs::read_dir("/sys/class/net") {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    map.insert(name.to_owned(), entry.path().join("device").exists());
                }
            }
        }
        map
    })
    .await
    {
        facts.physical_flags = flags;
    }
    facts
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
async fn collect_os_facts(_own_tun_interfaces: &[String]) -> OsRouteFacts {
    OsRouteFacts::default()
}

pub async fn list_network_interfaces(
    own_tun_interfaces: &[String],
    fake_ip_net: Option<ipnet::Ipv4Net>,
) -> Result<Vec<NetworkInterfaceView>> {
    let raw_ifaces = tokio::task::spawn_blocking(if_addrs::get_if_addrs)
        .await
        .map_err(|error| anyhow::anyhow!("采集网卡信息失败：{error}"))??;
    let os_facts = collect_os_facts(own_tun_interfaces).await;
    Ok(assemble_interfaces(
        raw_ifaces,
        os_facts,
        own_tun_interfaces,
        fake_ip_net,
    ))
}

fn assemble_interfaces(
    raw_ifaces: Vec<if_addrs::Interface>,
    os_facts: OsRouteFacts,
    own_tun_interfaces: &[String],
    fake_ip_net: Option<ipnet::Ipv4Net>,
) -> Vec<NetworkInterfaceView> {
    let mut grouped: BTreeMap<String, InterfaceAccum> = BTreeMap::new();
    for iface in raw_ifaces {
        if !iface.is_oper_up()
            || iface.is_loopback()
            || is_hard_excluded_interface(&iface.name, own_tun_interfaces)
            || os_facts.excluded_descriptions.contains(&iface.name)
        {
            continue;
        }
        let ip = iface.ip();
        let index = iface.index;
        let entry = grouped.entry(iface.name).or_default();
        if entry.index.is_none() {
            entry.index = index;
        }
        match ip {
            IpAddr::V4(v4) if is_usable_ipv4(v4, fake_ip_net) => {
                entry.ipv4.insert(v4.to_string());
            }
            IpAddr::V6(v6) if is_usable_ipv6(v6) => {
                entry.ipv6.insert(v6.to_string());
            }
            _ => {}
        }
    }

    let mut list: Vec<NetworkInterfaceView> = grouped
        .into_iter()
        .filter_map(|(name, accum)| {
            if accum.ipv4.is_empty() && accum.ipv6.is_empty() {
                return None;
            }
            let virtual_by_name = is_virtual_interface_name(&name);
            let is_physical = if let Some(&flag) = os_facts.physical_flags.get(&name) {
                flag && !virtual_by_name
            } else {
                !virtual_by_name
            };
            let is_virtual = !is_physical;
            let has_gateway = os_facts.gateway_interfaces.contains(&name);
            let is_default = os_facts.default_interface.as_deref() == Some(name.as_str());
            let display_name = os_facts
                .display_names
                .get(&name)
                .filter(|label| !label.trim().is_empty() && label.trim() != name)
                .cloned();
            Some(NetworkInterfaceView {
                name,
                display_name,
                ipv4: accum.ipv4.into_iter().collect(),
                ipv6: accum.ipv6.into_iter().collect(),
                is_default,
                has_gateway,
                is_physical,
                is_virtual,
                usable: true,
            })
        })
        .collect();

    list.sort_by(|a, b| {
        b.usable
            .cmp(&a.usable)
            .then_with(|| b.is_default.cmp(&a.is_default))
            .then_with(|| (b.is_physical && b.has_gateway).cmp(&(a.is_physical && a.has_gateway)))
            .then_with(|| b.is_physical.cmp(&a.is_physical))
            .then_with(|| b.has_gateway.cmp(&a.has_gateway))
            .then_with(|| a.name.cmp(&b.name))
    });
    list
}

pub fn interface_bind_ips_from(
    ifaces: &[if_addrs::Interface],
    name: &str,
) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
    let target = name.trim();
    if target.is_empty() {
        return (None, None);
    }
    let mut ipv4 = None;
    let mut ipv6 = None;
    for iface in ifaces {
        if !iface.is_oper_up() || iface.is_loopback() || iface.name != target {
            continue;
        }
        match iface.ip() {
            IpAddr::V4(v4) if ipv4.is_none() && is_usable_ipv4(v4, None) => {
                ipv4 = Some(v4);
            }
            IpAddr::V6(v6) if ipv6.is_none() && is_usable_ipv6(v6) => {
                ipv6 = Some(v6);
            }
            _ => {}
        }
    }
    (ipv4, ipv6)
}

pub async fn interface_bind_ips(name: &str) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
    let target = name.to_owned();
    tokio::task::spawn_blocking(move || {
        let Ok(ifaces) = if_addrs::get_if_addrs() else {
            return (None, None);
        };
        interface_bind_ips_from(&ifaces, &target)
    })
    .await
    .unwrap_or((None, None))
}

pub fn resolve_locked_physical_interface(
    configured: Option<&str>,
    interfaces: &[NetworkInterfaceView],
    own_tun: &[String],
) -> Option<String> {
    let trimmed = configured
        .filter(|raw| !raw.chars().any(char::is_control))
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 128)?;
    interfaces
        .iter()
        .find(|info| {
            info.name == trimmed
                && info.usable
                && info.is_physical
                && !info.is_virtual
                && !is_own_tun_interface(&info.name, own_tun)
                && (!info.ipv4.is_empty() || !info.ipv6.is_empty())
        })
        .map(|info| info.name.clone())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundInterfaceResolution {
    pub interface: Option<String>,
    pub source: &'static str,
}

pub(crate) fn is_loopback_node(node: &crate::models::ManagedNode) -> bool {
    let server = node.server.trim_start_matches('[').trim_end_matches(']');
    server.eq_ignore_ascii_case("localhost")
        || server
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

pub(crate) fn loopback_interface_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "lo0"
    } else {
        "lo"
    }
}

pub(crate) fn resolve_entry_hop<'a>(
    node: &'a crate::models::ManagedNode,
    state: &'a crate::models::StoredState,
) -> (&'a crate::models::ManagedNode, bool) {
    let mut entry = node;
    let mut walked = false;
    let mut visited = HashSet::from([node.name.as_str()]);
    while let Some(dialer) = entry.proxy["dialer-proxy"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != "DIRECT")
    {
        let Some(next) = state
            .nodes
            .iter()
            .find(|candidate| candidate.name == dialer && state.node_available(candidate))
        else {
            break;
        };
        if !visited.insert(next.name.as_str()) {
            break;
        }
        entry = next;
        walked = true;
    }
    (entry, walked)
}

pub fn resolve_outbound_interface(
    node: Option<&crate::models::ManagedNode>,
    is_direct_builtin: bool,
    is_reject: bool,
    state: &crate::models::StoredState,
    os_outbound: Option<&str>,
    enable_tun: bool,
) -> OutboundInterfaceResolution {
    if is_reject {
        return OutboundInterfaceResolution {
            interface: None,
            source: "none",
        };
    }
    let global = state
        .default_outbound_interface
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let os_default = os_outbound.map(str::trim).filter(|value| !value.is_empty());
    let has_bound_context = enable_tun || global.is_some();

    if let Some(node) = node {
        if node.is_direct() {
            if let Some(iface) = state.effective_node_interface(node) {
                return OutboundInterfaceResolution {
                    interface: Some(iface.to_string()),
                    source: "node",
                };
            }
            if let Some(global) = global {
                return OutboundInterfaceResolution {
                    interface: Some(global.to_string()),
                    source: "global",
                };
            }
            return OutboundInterfaceResolution {
                interface: os_default.map(str::to_string),
                source: if os_default.is_some() {
                    "os_default"
                } else {
                    "none"
                },
            };
        }

        let (entry, walked) = resolve_entry_hop(node, state);

        if let Some(iface) = state.effective_node_interface(entry) {
            return OutboundInterfaceResolution {
                interface: Some(iface.to_string()),
                source: if walked { "chain_entry" } else { "node" },
            };
        }
        if has_bound_context
            && cfg!(any(target_os = "macos", target_os = "linux"))
            && is_loopback_node(entry)
        {
            return OutboundInterfaceResolution {
                interface: Some(loopback_interface_name().to_string()),
                source: "loopback",
            };
        }
        if let Some(global) = global {
            return OutboundInterfaceResolution {
                interface: Some(global.to_string()),
                source: "global",
            };
        }
        return OutboundInterfaceResolution {
            interface: os_default.map(str::to_string),
            source: if os_default.is_some() {
                "os_default"
            } else {
                "none"
            },
        };
    }

    if is_direct_builtin {
        if let Some(global) = global {
            return OutboundInterfaceResolution {
                interface: Some(global.to_string()),
                source: "global",
            };
        }
        return OutboundInterfaceResolution {
            interface: os_default.map(str::to_string),
            source: if os_default.is_some() {
                "os_default"
            } else {
                "none"
            },
        };
    }

    OutboundInterfaceResolution {
        interface: None,
        source: "none",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_macos_service_order_and_routes() {
        let services = "\
An asterisk (*) denotes that a network service is disabled.
(1) USB 10/100/1000 LAN
(Hardware Port: USB 10/100/1000 LAN, Device: en5)

(2) Thunderbolt Bridge
(Hardware Port: Thunderbolt Bridge, Device: bridge0)

(*) Disabled Ethernet
(Hardware Port: Disabled, Device: en8)

(3) Wi-Fi
(Hardware Port: Wi-Fi, Device: en0)
";
        let map = parse_macos_service_devices(services);
        assert_eq!(map.get("en5"), Some(&("USB 10/100/1000 LAN".into(), false)));
        assert_eq!(map.get("bridge0"), Some(&("Thunderbolt Bridge".into(), true)));
        assert_eq!(map.get("en0"), Some(&("Wi-Fi".into(), false)));
        assert!(!map.contains_key("en8"));

        let v4 = "\
Destination        Gateway            Flags               Netif Expire
default            fe80::1            UGScIg              utun4
default            172.16.25.254      UGScIg              en5
default            192.168.5.1        UGScg               en0
";
        let (default_iface, gateways) = parse_macos_routes(v4, "", &["utun4".into()]);
        assert_eq!(default_iface.as_deref(), Some("en0"));
        assert!(gateways.contains("en0"));
        assert!(gateways.contains("en5"));
        assert!(!gateways.contains("utun4"));
    }

    #[test]
    fn parses_linux_json_and_proc_net_route() {
        let json = r#"[
            {"dst":"default","dev":"utun0","metric":0,"table":"main"},
            {"dst":"default","dev":"wlan0","metric":600,"table":"main"},
            {"dst":"default","dev":"eth0","metric":100,"table":254}
        ]"#;
        let parsed = parse_linux_routes_json(json, &["utun0".into()]);
        assert_eq!(parsed.len(), 2);
        assert!(parsed.contains(&("eth0".into(), 100)));

        let proc_table = "\
Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT
eth0\t00000000\t010010AC\t0003\t0\t0\t100\t00000000\t0\t0\t0
wlan0\t00000000\t010110AC\t0003\t0\t0\t600\t00000000\t0\t0\t0
";
        let parsed_proc = parse_linux_proc_net_route(proc_table, &[]);
        assert_eq!(parsed_proc, vec![("eth0".into(), 100), ("wlan0".into(), 600)]);
    }

    #[test]
    fn excludes_own_tun_loopback_link_local_and_fake_ip_and_sorts_cleanly() {
        use if_addrs::{IfAddr, IfOperStatus, Ifv4Addr, Ifv6Addr, Interface};
        let make_v4 = |name: &str, ip: [u8; 4], up: bool| Interface {
            name: name.into(),
            addr: IfAddr::V4(Ifv4Addr {
                ip: Ipv4Addr::from(ip),
                netmask: Ipv4Addr::new(255, 255, 255, 0),
                prefixlen: 24,
                broadcast: None,
            }),
            index: None,
            oper_status: if up { IfOperStatus::Up } else { IfOperStatus::Down },
            #[cfg(windows)]
            adapter_name: String::new(),
        };
        let make_v6 = |name: &str, ip: Ipv6Addr| Interface {
            name: name.into(),
            addr: IfAddr::V6(Ifv6Addr {
                ip,
                netmask: Ipv6Addr::UNSPECIFIED,
                prefixlen: 64,
                broadcast: None,
            }),
            index: None,
            oper_status: IfOperStatus::Up,
            #[cfg(windows)]
            adapter_name: String::new(),
        };
        let raw = vec![
            make_v4("lo0", [127, 0, 0, 1], true),
            make_v4("Vela", [198, 18, 0, 1], true),
            make_v4("en5", [172, 16, 25, 162], true),
            make_v4("en0", [192, 168, 5, 10], true),
            make_v4("eth_down", [10, 0, 0, 5], false),
            make_v4("apipa", [169, 254, 1, 2], true),
            make_v6("awdl0", "fe80::1".parse().unwrap()),
            make_v6("linkonly", "febf::1".parse().unwrap()),
            make_v4("fake19", [198, 19, 0, 10], true),
            make_v4("vEthernet (Default Switch)", [172, 28, 128, 1], true),
        ];
        let mut facts = OsRouteFacts::default();
        facts.default_interface = Some("en0".into());
        facts.gateway_interfaces.insert("en0".into());
        facts.display_names.insert("en0".into(), "Wi-Fi".into());
        let custom_fake = "198.19.0.0/16".parse().ok();
        let views = assemble_interfaces(raw, facts, &["utun5".into()], custom_fake);
        let names: Vec<_> = views.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, vec!["en0", "en5", "vEthernet (Default Switch)"]);
        assert!(views[0].is_default && views[0].is_physical && views[0].has_gateway);
        assert_eq!(views[0].display_name.as_deref(), Some("Wi-Fi"));
        assert!(!views[1].is_default && views[1].is_physical && !views[1].has_gateway);
        assert!(views[2].is_virtual && !views[2].is_physical);
    }

    #[test]
    fn collect_ipv4_nets_includes_virtual_nics_for_fake_ip_overlap_checks() {
        use if_addrs::{IfAddr, IfOperStatus, Ifv4Addr, Interface};
        let make_v4 = |name: &str, ip: [u8; 4], prefixlen: u8, up: bool| Interface {
            name: name.into(),
            addr: IfAddr::V4(Ifv4Addr {
                ip: Ipv4Addr::from(ip),
                netmask: Ipv4Addr::new(255, 255, 0, 0),
                prefixlen,
                broadcast: None,
            }),
            index: None,
            oper_status: if up { IfOperStatus::Up } else { IfOperStatus::Down },
            #[cfg(windows)]
            adapter_name: String::new(),
        };
        let raw = vec![
            make_v4("lo0", [127, 0, 0, 1], 8, true),
            make_v4("Vela", [198, 18, 0, 1], 16, true),
            make_v4("utun9", [100, 64, 1, 5], 10, true),
            make_v4("tailscale0", [100, 64, 1, 5], 10, true),
            make_v4("docker0", [172, 17, 0, 1], 16, true),
            make_v4("vEthernet (WSL)", [172, 28, 128, 1], 20, true),
            make_v4("apipa", [169, 254, 1, 2], 16, true),
            make_v4("en0", [192, 168, 5, 10], 24, true),
        ];
        let nets = collect_ipv4_nets(&raw, &["utun9".into()], None);
        let names: Vec<_> = nets.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["tailscale0", "docker0", "vEthernet (WSL)", "en0"]);
        assert!(nets.contains(&("tailscale0".into(), "100.64.0.0/10".parse().unwrap())));
        assert!(nets.contains(&("docker0".into(), "172.17.0.0/16".parse().unwrap())));
        assert!(nets.contains(&("vEthernet (WSL)".into(), "172.28.128.0/20".parse().unwrap())));
    }

    #[test]
    fn resolve_locked_physical_interface_requires_online_physical_non_tun_nic() {
        let make = |name: &str, physical: bool, usable: bool, ipv4: Vec<&str>| NetworkInterfaceView {
            name: name.into(),
            display_name: None,
            ipv4: ipv4.into_iter().map(String::from).collect(),
            ipv6: Vec::new(),
            is_default: false,
            has_gateway: true,
            is_physical: physical,
            is_virtual: !physical,
            usable,
        };
        let list = vec![
            make("en0", true, true, vec!["192.168.1.10"]),
            make("en5", true, false, vec!["172.16.25.10"]),
            make("utun9", false, true, vec!["10.8.0.2"]),
            make("vela0", true, true, vec!["198.18.0.1"]),
            make("en9", true, true, vec![]),
        ];
        let own_tun = vec!["vela0".into()];
        assert_eq!(
            resolve_locked_physical_interface(Some("en0"), &list, &own_tun).as_deref(),
            Some("en0")
        );
        assert_eq!(resolve_locked_physical_interface(None, &list, &own_tun), None);
        assert_eq!(resolve_locked_physical_interface(Some("en5"), &list, &own_tun), None);
        assert_eq!(resolve_locked_physical_interface(Some("utun9"), &list, &own_tun), None);
        assert_eq!(resolve_locked_physical_interface(Some("vela0"), &list, &own_tun), None);
        assert_eq!(resolve_locked_physical_interface(Some("en9"), &list, &own_tun), None);
        assert_eq!(resolve_locked_physical_interface(Some("missing"), &list, &own_tun), None);
        assert_eq!(resolve_locked_physical_interface(Some("en0\n"), &list, &own_tun), None);
    }
}
