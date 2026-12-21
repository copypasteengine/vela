use super::{NetworkDiagnostics, NetworkIssue};
use std::{
    collections::{BTreeSet, HashSet},
    time::Duration,
};

async fn output(program: &str, args: &[&str]) -> Option<String> {
    let result = tokio::time::timeout(
        Duration::from_secs(4),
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
#[derive(Default)]
pub(super) struct Facts {
    pub fingerprint: Vec<String>,
    outbound: Option<String>,
    routed_virtual: BTreeSet<String>,
    dns: Vec<String>,
    inspected: bool,
}
fn virtual_interface(name: &str) -> bool {
    [
        "utun",
        "tun",
        "tap",
        "wg",
        "ppp",
        "ipsec",
        "tailscale",
        "vela",
    ]
    .iter()
    .any(|p| name.to_ascii_lowercase().starts_with(p))
}
fn broad_route(destination: &str) -> bool {
    matches!(
        destination,
        "default"
            | "0.0.0.0/0"
            | "0/1"
            | "0.0.0.0/1"
            | "128.0/1"
            | "128.0.0.0/1"
            | "::/0"
            | "::/1"
            | "8000::/1"
            | "0/2"
            | "64.0/2"
            | "128.0/2"
            | "192.0/2"
            | "0.0.0.0/2"
            | "64.0.0.0/2"
            | "128.0.0.0/2"
            | "192.0.0.0/2"
    )
}
fn mac_route(text: &str) -> (Option<String>, Vec<String>) {
    let mut interface = None;
    let mut facts = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        let value = value.trim();
        if key == "interface" {
            interface = Some(value.to_string());
        }
        if matches!(key, "gateway" | "interface" | "destination" | "mask") {
            facts.push(format!("{key}:{value}"));
        }
    }
    (interface, facts)
}
fn mac_default_interface(text: &str) -> Option<String> {
    let mut scoped_fallback = None;
    for line in text.lines() {
        let parts: Vec<_> = line.split_whitespace().collect();
        if parts.len() >= 4
            && parts[0] == "default"
            && parts[2].contains('U')
            && parts[2].contains('G')
        {
            let name = parts[3];
            if !virtual_interface(name) && !name.starts_with("lo") && !name.starts_with("link#") {
                if !parts[2].contains('I') {
                    return Some(name.to_owned());
                }
                if scoped_fallback.is_none() {
                    scoped_fallback = Some(name.to_owned());
                }
            }
        }
    }
    scoped_fallback
}
fn mac_virtual_routes(text: &str) -> BTreeSet<String> {
    let mut interfaces = BTreeSet::new();
    for line in text.lines() {
        let parts: Vec<_> = line.split_whitespace().collect();
        // macOS keeps interface-scoped (I) defaults for inactive utun links.
        // They do not capture traffic without an explicit interface scope.
        if parts.len() >= 4
            && broad_route(parts[0])
            && parts[2].contains('U')
            && !parts[2].contains('I')
        {
            if let Some(name) = parts.iter().skip(3).find(|name| virtual_interface(name)) {
                interfaces.insert((*name).to_owned());
            }
        }
    }
    interfaces
}
fn linux_route(text: &str) -> (Option<String>, Vec<String>) {
    let value: Vec<serde_json::Value> = serde_json::from_str(text).unwrap_or_default();
    let mut interface = None;
    let mut facts = Vec::new();
    for route in value {
        if let Some(name) = route["dev"].as_str() {
            interface = Some(name.into());
        }
        for key in ["dev", "gateway", "prefsrc", "table"] {
            if !route[key].is_null() {
                facts.push(format!("{key}:{}", route[key]));
            }
        }
    }
    (interface, facts)
}
fn linux_virtual_routes(text: &str, active: &HashSet<String>) -> BTreeSet<String> {
    let value: Vec<serde_json::Value> = serde_json::from_str(text).unwrap_or_default();
    let best_physical_default = value
        .iter()
        .filter(|route| {
            route["dst"].as_str() == Some("default")
                && route["dev"]
                    .as_str()
                    .is_some_and(|name| !virtual_interface(name))
        })
        .map(|route| route["metric"].as_u64().unwrap_or(0))
        .min()
        .unwrap_or(u64::MAX);
    value
        .iter()
        .filter_map(|route| {
            let name = route["dev"].as_str()?;
            let dest = route["dst"].as_str()?;
            let main_table = route["table"]
                .as_u64()
                .is_none_or(|table| table == 254)
                && route["table"].as_str().is_none_or(|table| table == "main");
            let metric = route["metric"].as_u64().unwrap_or(0);
            // A VPN may install a direct /32 bypass for the public probe
            // address, so its default route is also evidence it is active.
            let selected = active.contains(name)
                || (dest == "default" && main_table && metric <= best_physical_default);
            (selected && virtual_interface(name) && broad_route(dest))
                .then(|| name.to_owned())
        })
        .collect()
}

fn linux_default_interface(text: &str) -> Option<String> {
    let value: Vec<serde_json::Value> = serde_json::from_str(text).ok()?;
    value
        .iter()
        .filter(|route| {
            let main_table = route["table"]
                .as_u64()
                .is_none_or(|table| table == 254)
                && route["table"].as_str().is_none_or(|table| table == "main");
            route["dst"].as_str() == Some("default") && main_table
        })
        .filter_map(|route| {
            let name = route["dev"].as_str()?.to_owned();
            (!virtual_interface(&name)).then(|| {
                let metric = route["metric"].as_u64().unwrap_or(0);
                (name, metric)
            })
        })
        .min_by_key(|(_, metric)| *metric)
        .map(|(name, _)| name)
}
pub(super) async fn routing_facts() -> Facts {
    let mut facts = Facts::default();
    #[cfg(target_os = "macos")]
    {
        let (v4, v6, routes, dns) = tokio::join!(
            output("/sbin/route", &["-n", "get", "default"]),
            output("/sbin/route", &["-n", "get", "-inet6", "default"]),
            output("/usr/sbin/netstat", &["-rn"]),
            output("/usr/sbin/scutil", &["--dns"])
        );
        if let Some(v4) = v4 {
            let (interface, list) = mac_route(&v4);
            facts.outbound = interface.filter(|v| !virtual_interface(v));
            facts.fingerprint.extend(list);
            facts.inspected = true;
        }
        if let Some(v6) = v6 {
            facts.fingerprint.extend(mac_route(&v6).1);
            facts.inspected = true;
        }
        if let Some(routes) = routes {
            if facts.outbound.is_none() {
                facts.outbound = mac_default_interface(&routes);
            }
            facts.routed_virtual = mac_virtual_routes(&routes);
        }
        if let Some(dns) = dns {
            facts.dns = dns
                .lines()
                .map(str::trim)
                .filter(|l| {
                    l.starts_with("nameserver[")
                        || l.starts_with("domain ")
                        || l.starts_with("search domain[")
                })
                .map(str::to_owned)
                .collect();
        }
    }
    #[cfg(target_os = "linux")]
    {
        let (v4, v6, routes4, routes6, dns) = tokio::join!(
            output("ip", &["-j", "route", "get", "1.1.1.1"]),
            output("ip", &["-j", "-6", "route", "get", "2606:4700:4700::1111"]),
            output("ip", &["-j", "route", "show", "table", "all"]),
            output("ip", &["-j", "-6", "route", "show", "table", "all"]),
            output("resolvectl", &["dns"])
        );
        let mut active = HashSet::new();
        for text in [v4, v6].into_iter().flatten() {
            let (interface, list) = linux_route(&text);
            facts.fingerprint.extend(list);
            facts.inspected = true;
            if let Some(interface) = interface {
                if !virtual_interface(&interface) && facts.outbound.is_none() {
                    facts.outbound = Some(interface.clone());
                }
                active.insert(interface);
            }
        }
        if facts.outbound.is_none() {
            // The probe address may itself be routed into a VPN/TUN bypass.
            // Fall back to the physical adapter owning the main default route.
            facts.outbound = routes4
                .as_deref()
                .and_then(linux_default_interface)
                .or_else(|| routes6.as_deref().and_then(linux_default_interface));
        }
        for routes in [routes4, routes6].into_iter().flatten() {
            facts
                .routed_virtual
                .extend(linux_virtual_routes(&routes, &active));
        }
        if let Some(dns) = dns {
            facts.dns.extend(dns.lines().map(str::to_owned));
        }
        if let Ok(text) = tokio::fs::read_to_string("/etc/resolv.conf").await {
            facts.dns.extend(
                text.lines()
                    .map(str::trim)
                    .filter(|l| l.starts_with("nameserver ") || l.starts_with("search "))
                    .map(str::to_owned),
            );
        }
    }
    facts
        .fingerprint
        .extend(facts.dns.iter().map(|v| format!("dns:{v}")));
    facts
        .fingerprint
        .extend(facts.routed_virtual.iter().map(|v| format!("routed:{v}")));
    facts.fingerprint.sort();
    facts.fingerprint.dedup();
    facts
}
fn analyze_routes(
    report: &mut NetworkDiagnostics,
    facts: &Facts,
    own_tun: bool,
    own_interfaces: &HashSet<String>,
) {
    report.outbound_interface = facts.outbound.clone();
    if !facts.inspected {
        report.issues.push(NetworkIssue {
            level: "warning".into(),
            message:
                "无法读取系统路由（Linux 需要 iproute2）；接口变化仍会监测，请手动核对 VPN 接管情况"
                    .into(),
        });
    }
    for interface in &facts.routed_virtual {
        if own_interfaces.contains(interface) {
            continue;
        }
        let uncertain = own_tun && own_interfaces.is_empty();
        report.external_tun |= !uncertain;
        report.issues.push(NetworkIssue { level: if uncertain { "warning" } else { "error" }.into(), message: if uncertain {
            format!("虚拟接口 {interface} 存在大范围路由；本机 TUN 正在运行，但系统未提供足够权限确认接口归属，请核对其它 VPN 是否同时开启")
        } else { format!("虚拟接口 {interface} 正在接管大范围路由，请关闭对应 VPN / TUN 后重试") } });
    }
    let loopback = facts.dns.iter().any(|line| {
        line.split_whitespace()
            .any(|part| part.starts_with("127.") || part == "::1")
    });
    if loopback {
        report.issues.push(NetworkIssue { level: "warning".into(), message: "系统 DNS 使用本机回环解析器，请确认对应 DNS 服务仍在运行；这也可能是 systemd-resolved 的正常配置".into() });
    }
    if !facts.dns.is_empty() {
        report.issues.push(NetworkIssue {
            level: "info".into(),
            message: format!(
                "已读取 {} 项系统 DNS / 搜索域设置；网络指纹包含这些设置与默认网关",
                facts.dns.len()
            ),
        });
    }
}
pub async fn inspect(
    report: &mut NetworkDiagnostics,
    own_core: Option<u32>,
    own_tun: bool,
    own_tun_interfaces: &[String],
    port: u16,
    allow_lan: bool,
) {
    let tcp = format!("-iTCP:{port}");
    let udp = format!("-iUDP:{port}");
    let args = ["-nP", &tcp, "-sTCP:LISTEN", &udp, "-Fpcn"];
    let (facts, sockets, processes) = tokio::join!(
        routing_facts(),
        output("lsof", &args),
        output("ps", &["-axo", "pid=,comm="])
    );
    let mut own_interfaces = HashSet::new();
    if own_tun {
        #[cfg(target_os = "macos")]
        {
            own_interfaces.extend(own_tun_interfaces.iter().cloned());
        }
        #[cfg(target_os = "linux")]
        {
            own_interfaces.insert("vela0".into());
            own_interfaces.extend(own_tun_interfaces.iter().cloned());
        }
    }
    analyze_routes(report, &facts, own_tun, &own_interfaces);
    if let Some(text) = sockets {
        let mut pid = None;
        let mut name = "未知进程";
        let mut owners = HashSet::new();
        for line in text.lines() {
            if let Some(value) = line.strip_prefix('p') {
                pid = value.parse::<u32>().ok();
            }
            if let Some(value) = line.strip_prefix('c') {
                name = value;
            }
            if let Some(address) = line.strip_prefix('n') {
                // lsof also reports connected client sockets whose remote
                // port happens to match (-iUDP matches both ends).
                if address.contains("->") {
                    continue;
                }
                if allow_lan
                    || address.starts_with('*')
                    || address.starts_with("127.0.0.1:")
                    || address.starts_with("[::1]:")
                    || address.starts_with("[::]:")
                {
                    if let Some(pid) = pid.filter(|p| Some(*p) != own_core) {
                        if owners.insert(pid) {
                            report.port_conflict = true;
                            report.issues.push(NetworkIssue {
                                level: "error".into(),
                                message: format!("代理端口 {port} 被 {name}（PID {pid}）占用"),
                            });
                        }
                    }
                }
            }
        }
    }
    // lsof cannot see listeners owned by root or another user. When Vela is
    // not the listener, prove availability by binding both protocols.
    if own_core.is_none()
        && !report.port_conflict
        && crate::core::runtime_proxy_port(allow_lan, port).is_err()
    {
        report.port_conflict = true;
        report.issues.push(NetworkIssue {
            level: "error".into(),
            message: format!("代理端口 {port} 无法绑定，请更换端口或检查占用进程"),
        });
    }
    if let Some(text) = processes {
        for line in text.lines() {
            let Some((pid, command)) = line.trim().split_once(char::is_whitespace) else {
                continue;
            };
            if pid.parse::<u32>().ok() == own_core {
                continue;
            }
            let name = command
                .trim()
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if [
                "mihomo",
                "clash",
                "clash-meta",
                "sing-box",
                "xray",
                "v2ray",
                "warp-svc",
            ]
            .contains(&name.as_str())
            {
                report.issues.push(NetworkIssue { level: "warning".into(), message: format!("其他代理进程正在运行：{name}（PID {pid}），请确认系统代理和 TUN 没有重复接管") });
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn report() -> NetworkDiagnostics {
        NetworkDiagnostics {
            checked_at: chrono::Utc::now(),
            platform: "fixture".into(),
            issues: vec![],
            outbound_interface: None,
            external_tun: false,
            port_conflict: false,
        }
    }
    #[test]
    fn scoped_macos_defaults_do_not_capture_unscoped_traffic() {
        let idle = "default fe80::%utun0 UGcIg utun0\ndefault fe80::%utun1 UGcIg utun1";
        assert!(mac_virtual_routes(idle).is_empty());
        let active = format!("{idle}\ndefault link#21 UCSg utun6\n128.0/1 link#21 UCS utun6");
        assert_eq!(
            mac_virtual_routes(&active),
            BTreeSet::from(["utun6".into()])
        );
    }
    #[test]
    fn ignores_idle_utun_and_inactive_linux_policy_tables_but_detects_split_default_routes() {
        assert!(mac_virtual_routes("10.0.0.0/8 10.1.1.1 UGSc utun3").is_empty());
        assert_eq!(
            mac_virtual_routes("0/1 10.1.1.1 UGSc utun3\n128.0/1 10.1.1.1 UGSc utun3"),
            BTreeSet::from(["utun3".into()])
        );
        let routes = r#"[{"dst":"default","dev":"tun0","table":100}]"#;
        assert!(linux_virtual_routes(routes, &HashSet::from(["eth0".into()])).is_empty());
        assert_eq!(
            linux_virtual_routes(routes, &HashSet::from(["tun0".into()])),
            BTreeSet::from(["tun0".into()])
        );
        let main_defaults = r#"[{"dst":"default","dev":"tun0","metric":50},{"dst":"default","dev":"eth0","metric":100},{"dst":"1.1.1.1","dev":"eth0","metric":100}]"#;
        assert_eq!(
            linux_virtual_routes(main_defaults, &HashSet::from(["eth0".into()])),
            BTreeSet::from(["tun0".into()])
        );
        assert_eq!(linux_default_interface(main_defaults), Some("eth0".into()));
        let facts = Facts {
            inspected: true,
            routed_virtual: BTreeSet::from(["utun3".into()]),
            ..Default::default()
        };
        let mut own = report();
        analyze_routes(&mut own, &facts, true, &HashSet::from(["utun3".into()]));
        assert!(!own.external_tun);
        let mut foreign = report();
        analyze_routes(&mut foreign, &facts, false, &HashSet::new());
        assert!(foreign.external_tun);
    }
    #[test]
    fn unchanged_interface_ip_does_not_hide_changed_gateway() {
        let a = mac_route("gateway: 192.168.1.1\ninterface: en0").1;
        let b = mac_route("gateway: 192.168.1.254\ninterface: en0").1;
        assert_ne!(a, b);
        let a =
            linux_route(r#"[{"dev":"eth0","gateway":"192.168.1.1","prefsrc":"192.168.1.2"}]"#).1;
        let b =
            linux_route(r#"[{"dev":"eth0","gateway":"192.168.1.254","prefsrc":"192.168.1.2"}]"#).1;
        assert_ne!(a, b);
    }
}
