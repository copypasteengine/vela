use super::{NetworkDiagnostics, NetworkIssue};
use anyhow::{Context, Result};
use serde::Deserialize;

#[cfg(target_os = "windows")]
#[path = "windows_native.rs"]
pub(crate) mod native;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct WindowsNetwork {
    processes: Vec<Process>,
    adapters: Vec<Adapter>,
    routes: Vec<Route>,
    proxy_enabled: bool,
    proxy_server: String,
    pac_enabled: bool,
    auto_detect: bool,
    port_owners: Vec<u32>,
    proxy_port: u16,
}

#[derive(Deserialize)]
struct Process {
    name: String,
    pid: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Adapter {
    name: String,
    description: String,
    physical: bool,
    index: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Route {
    prefix: String,
    interface_index: u32,
    metric: u64,
}

// Return facts only. No command lines, PAC URLs, environment values, or changes
// to other programs. -IncludeHidden also finds service-owned Wintun adapters.
const SNAPSHOT_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$interfaces = @(Get-NetIPInterface)
$routes = @(Get-NetRoute -PolicyStore ActiveStore | Where-Object {
    $prefixLength = [int]($_.DestinationPrefix.Split('/')[-1])
    $prefixLength -le 2 -or ($_.AddressFamily -eq 'IPv6' -and $prefixLength -le 3)
} | ForEach-Object {
    $route = $_
    $ipInterface = $interfaces | Where-Object { $_.InterfaceIndex -eq $route.InterfaceIndex -and $_.AddressFamily -eq $route.AddressFamily } | Select-Object -First 1
    if ($null -ne $ipInterface) {
        @{ prefix = [string]$route.DestinationPrefix; interfaceIndex = [long]$route.InterfaceIndex; metric = [long]$route.RouteMetric + [long]$ipInterface.InterfaceMetric }
    }
})
$adapters = @(Get-NetAdapter -IncludeHidden | Where-Object { $_.Status -eq 'Up' } | ForEach-Object {
    @{ name = [string]$_.Name; description = [string]$_.InterfaceDescription; physical = [bool]$_.HardwareInterface; index = [long]$_.ifIndex }
})
$settings = Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
$processes = @(Get-Process | ForEach-Object { @{ name = [string]$_.ProcessName; pid = [long]$_.Id } })
$tcpOwners = @(Get-NetTCPConnection -State Listen -LocalPort $velaPort -ErrorAction SilentlyContinue | Where-Object { $_.LocalPort -eq $velaPort -and (($_.LocalAddress -in @('0.0.0.0','127.0.0.1','::')) -or ($velaAllowLan -and $_.LocalAddress -notlike '*:*')) } | ForEach-Object { [long]$_.OwningProcess })
$udpOwners = @(Get-NetUDPEndpoint -LocalPort $velaPort -ErrorAction SilentlyContinue | Where-Object { $_.LocalPort -eq $velaPort -and (($_.LocalAddress -in @('0.0.0.0','127.0.0.1','::')) -or ($velaAllowLan -and $_.LocalAddress -notlike '*:*')) } | ForEach-Object { [long]$_.OwningProcess })
@{ processes = $processes; adapters = $adapters; routes = $routes; proxyEnabled = [bool]$settings.ProxyEnable; proxyServer = [string]$settings.ProxyServer; pacEnabled = -not [string]::IsNullOrWhiteSpace($settings.AutoConfigURL); autoDetect = [bool]$settings.AutoDetect; portOwners = @($tcpOwners + $udpOwners | Select-Object -Unique); proxyPort = $velaPort } | ConvertTo-Json -Depth 5 -Compress
"#;

pub async fn inspect(
    report: &mut NetworkDiagnostics,
    own_core_pid: Option<u32>,
    own_tun_running: bool,
    _own_tun_interfaces: &[String],
    proxy_port: u16,
    allow_lan: bool,
) -> Result<()> {
    let allow_lan = if allow_lan { "$true" } else { "$false" };
    let script =
        format!("$velaPort = {proxy_port}\n$velaAllowLan = {allow_lan}\n{SNAPSHOT_SCRIPT}");
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        crate::process::command("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("Windows 网络冲突检查超时，请在设置 → 诊断重试")?
    .context("无法执行 Windows 网络冲突检查")?;
    anyhow::ensure!(
        output.status.success(),
        "无法读取 Windows 进程或路由，请在设置 → 诊断重试：{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let facts = serde_json::from_slice::<WindowsNetwork>(&output.stdout)
        .context("无法解析 Windows 网络冲突检查结果")?;
    analyze(report, facts, own_core_pid, own_tun_running);
    Ok(())
}

fn is_proxy_process(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.trim_end_matches(".exe");
    matches!(
        name,
        "clash"
            | "clash-meta"
            | "mihomo"
            | "verge-mihomo"
            | "clash-verge"
            | "clash for windows"
            | "clash-nyanpasu"
            | "clash-win64"
            | "clash-meta-alpha"
            | "sing-box"
            | "singbox"
            | "v2rayn"
            | "v2ray"
            | "xray"
            | "nekoray"
            | "nekobox"
            | "hiddify"
            | "flclash"
            | "stash"
            | "warp-svc"
    )
}

// Only broad routes participate in takeover detection: IPv4 /0-/2 and
// IPv6 /0-/3 (including global unicast 2000::/3). Split each family at the
// smallest supported prefix, then apply Windows' longest-prefix/metric order.
// This excludes standby defaults without missing split-default VPN routes.
fn routed_interfaces(facts: &WindowsNetwork) -> std::collections::HashSet<u32> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    let routes = facts
        .routes
        .iter()
        .filter_map(|route| {
            let prefix = route.prefix.parse::<ipnet::IpNet>().ok()?;
            let broad = match prefix {
                ipnet::IpNet::V4(net) => net.prefix_len() <= 2,
                ipnet::IpNet::V6(net) => net.prefix_len() <= 3,
            };
            (broad
                && facts
                    .adapters
                    .iter()
                    .any(|adapter| adapter.index == route.interface_index))
            .then_some((route, prefix))
        })
        .collect::<Vec<_>>();
    let samples = (0..4)
        .map(|i| IpAddr::V4(Ipv4Addr::from((i as u32) << 30)))
        .chain((0..8).map(|i| IpAddr::V6(Ipv6Addr::from((i as u128) << 125))));
    let mut winners = std::collections::HashSet::new();
    for sample in samples {
        let matching = routes
            .iter()
            .filter(|(_, prefix)| prefix.contains(&sample))
            .collect::<Vec<_>>();
        let Some(best_prefix) = matching.iter().map(|(_, prefix)| prefix.prefix_len()).max() else {
            continue;
        };
        let best_metric = matching
            .iter()
            .filter(|(_, prefix)| prefix.prefix_len() == best_prefix)
            .map(|(route, _)| route.metric)
            .min()
            .unwrap();
        for (route, prefix) in matching {
            if prefix.prefix_len() == best_prefix && route.metric == best_metric {
                winners.insert(route.interface_index);
            }
        }
    }
    winners
}

fn is_own_tun_name(name: &str, own_tun_interfaces: &[String]) -> bool {
    let own_name = name.trim();
    own_tun_interfaces
        .iter()
        .any(|item| item.trim().eq_ignore_ascii_case(own_name))
        || own_name.eq_ignore_ascii_case("Vela")
        || (own_name
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("vela"))
            && own_name
                .get(4..)
                .and_then(|rest| rest.strip_prefix(' '))
                .is_some_and(|suffix| {
                    !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
                }))
}

fn is_virtual_proxy_adapter(adapter: &Adapter) -> bool {
    if adapter.physical {
        return false;
    }
    let identity = format!("{} {}", adapter.name, adapter.description).to_ascii_lowercase();
    let hyperv = adapter
        .description
        .to_ascii_lowercase()
        .contains("hyper-v virtual ethernet adapter");
    if hyperv {
        return ["wireguard", "wintun", "clash", "mihomo", "singbox", "sing-box", "vpn", "hiddify", "warp", "pinroute", "vela"]
            .iter()
            .any(|token| identity.contains(token));
    }
    [
        "tun",
        "tap",
        "wireguard",
        "clash",
        "mihomo",
        "singbox",
        "sing-box",
        "vpn",
        "meta",
        "hiddify",
        "warp",
        "pinroute", // Detect a still-running old client as a separate VPN.
        "vela",
    ]
    .iter()
    .any(|token| identity.contains(token))
}

pub(super) fn select_outbound_interface(
    facts: &WindowsNetwork,
    own_tun_interfaces: &[String],
) -> Option<String> {
    let pick = |physical_only: bool| {
        ["0.0.0.0/0", "::/0"].into_iter().find_map(|prefix| {
            facts
                .adapters
                .iter()
                .filter(|adapter| {
                    if physical_only {
                        adapter.physical
                    } else {
                        !is_virtual_proxy_adapter(adapter)
                            && !is_own_tun_name(&adapter.name, own_tun_interfaces)
                    }
                })
                .filter_map(|adapter| {
                    facts
                        .routes
                        .iter()
                        .filter(|route| {
                            route.interface_index == adapter.index && route.prefix == prefix
                        })
                        .map(|route| route.metric)
                        .min()
                        .map(|metric| (adapter, metric))
                })
                .min_by_key(|(_, metric)| *metric)
                .map(|(adapter, _)| adapter.name.clone())
        })
    };
    pick(true).or_else(|| pick(false))
}

fn analyze(
    report: &mut NetworkDiagnostics,
    facts: WindowsNetwork,
    own_core_pid: Option<u32>,
    own_tun_running: bool,
) {
    for pid in facts
        .port_owners
        .iter()
        .filter(|pid| Some(**pid) != own_core_pid)
    {
        report.port_conflict = true;
        let name = facts
            .processes
            .iter()
            .find(|process| process.pid == *pid)
            .map(|process| process.name.as_str())
            .unwrap_or("未知进程");
        report.issues.push(NetworkIssue {
            level: "error".into(),
            message: format!(
                "代理端口 {} 被 {name}（PID {pid}）占用，请退出占用程序或更换 Vela 的代理端口",
                facts.proxy_port
            ),
        });
    }
    for process in facts
        .processes
        .iter()
        .filter(|process| Some(process.pid) != own_core_pid && is_proxy_process(&process.name))
    {
        report.issues.push(NetworkIssue {
            level: "warning".into(),
            message: format!(
                "其他代理进程正在运行：{}（PID {}），请关闭其系统代理和 TUN 接管，避免争抢设置",
                process.name, process.pid
            ),
        });
    }
    let effective_routes = routed_interfaces(&facts);
    for adapter in &facts.adapters {
        let own = own_tun_running && is_own_tun_name(&adapter.name, &[]);
        let virtual_proxy = is_virtual_proxy_adapter(adapter);
        if !own && effective_routes.contains(&adapter.index) && virtual_proxy {
            report.external_tun = true;
            report.issues.push(NetworkIssue {
                level: "error".into(),
                message: format!(
                    "虚拟网卡「{}」正在接管默认路由（{}），请关闭对应客户端的 TUN / VPN 后重试",
                    adapter.name, adapter.description
                ),
            });
        }
    }
    report.outbound_interface = select_outbound_interface(&facts, &[]);
    if facts.proxy_enabled {
        report.issues.push(NetworkIssue {
            level: "info".into(),
            message: format!("Windows 系统代理：{}", facts.proxy_server),
        });
    }
    if facts.pac_enabled || facts.auto_detect {
        report.issues.push(NetworkIssue { level: "warning".into(), message: "Windows 启用了 PAC 或自动发现代理，可能来自其他客户端；Vela 连接时会暂时关闭并在断开时恢复".into() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report() -> NetworkDiagnostics {
        NetworkDiagnostics {
            checked_at: chrono::Utc::now(),
            platform: "windows".into(),
            issues: vec![],
            outbound_interface: None,
            external_tun: false,
            port_conflict: false,
        }
    }

    #[test]
    fn flags_foreign_tun_and_proxy_process_but_excludes_own_core() {
        let facts = serde_json::from_value(serde_json::json!({
            "processes": [{"name":"mihomo","pid":100}, {"name":"verge-mihomo","pid":200}],
            "adapters": [
                {"name":"Ethernet","description":"Intel Ethernet","physical":true,"index":1},
                {"name":"Meta","description":"Mihomo Tunnel","physical":false,"index":2}
            ],
            "routes": [
                {"prefix":"0.0.0.0/0","interfaceIndex":1,"metric":25},
                {"prefix":"0.0.0.0/0","interfaceIndex":2,"metric":0}
            ]
        }))
        .unwrap();
        let mut report = report();
        analyze(&mut report, facts, Some(100), false);
        assert!(report.external_tun);
        assert!(report.ensure_probe_safe().is_err());
        assert!(report.ensure_connect_safe().is_err());
        assert_eq!(report.outbound_interface.as_deref(), Some("Ethernet"));
        assert!(!report.warning().unwrap().contains("PID 100"));
        assert!(report.warning().unwrap().contains("PID 200"));
    }

    #[test]
    fn own_tun_and_installed_but_unrouted_adapters_do_not_block() {
        let facts = serde_json::from_value(serde_json::json!({
            "processes": [{"name":"mihomo","pid":100}],
            "adapters": [
                {"name":"Vela","description":"Wintun","physical":false,"index":1},
                {"name":"Clash","description":"Wintun","physical":false,"index":2},
                {"name":"Wi-Fi","description":"WiFi","physical":true,"index":3}
            ],
            "routes": [
                {"prefix":"0.0.0.0/0","interfaceIndex":1,"metric":0},
                {"prefix":"0.0.0.0/0","interfaceIndex":3,"metric":10}
            ]
        }))
        .unwrap();
        let mut report = report();
        analyze(&mut report, facts, Some(100), true);
        assert!(!report.external_tun);
        report.ensure_probe_safe().unwrap();
        assert!(report.issues.is_empty());
    }

    fn analyze_routes(routes: serde_json::Value) -> NetworkDiagnostics {
        let facts = serde_json::from_value(serde_json::json!({
            "adapters": [
                {"name":"Ethernet","description":"Intel Ethernet","physical":true,"index":1},
                {"name":"WireGuard","description":"VPN tunnel","physical":false,"index":2}
            ],
            "routes": routes
        }))
        .unwrap();
        let mut report = report();
        analyze(&mut report, facts, None, false);
        report
    }

    #[test]
    fn standby_default_route_does_not_block_a_faster_physical_default() {
        let report = analyze_routes(serde_json::json!([
            {"prefix":"0.0.0.0/0","interfaceIndex":1,"metric":10},
            {"prefix":"0.0.0.0/0","interfaceIndex":2,"metric":1000}
        ]));
        assert!(!report.external_tun);
        report.ensure_connect_safe().unwrap();
        assert_eq!(report.outbound_interface.as_deref(), Some("Ethernet"));
    }

    #[test]
    fn split_default_routes_win_regardless_of_a_higher_metric() {
        for prefix in ["0.0.0.0/1", "128.0.0.0/1", "64.0.0.0/2"] {
            let report = analyze_routes(serde_json::json!([
                {"prefix":"0.0.0.0/0","interfaceIndex":1,"metric":10},
                {"prefix":prefix,"interfaceIndex":2,"metric":1000}
            ]));
            assert!(report.external_tun, "{prefix}");
        }
    }

    #[test]
    fn equal_cost_default_can_route_traffic_through_the_vpn() {
        let report = analyze_routes(serde_json::json!([
            {"prefix":"0.0.0.0/0","interfaceIndex":1,"metric":10},
            {"prefix":"0.0.0.0/0","interfaceIndex":2,"metric":10}
        ]));
        assert!(report.external_tun);
    }

    #[test]
    fn address_families_are_compared_independently_and_ipv6_takeover_is_detected() {
        for prefix in ["::/0", "8000::/1", "2000::/3"] {
            let report = analyze_routes(serde_json::json!([
                {"prefix":"0.0.0.0/0","interfaceIndex":1,"metric":10},
                {"prefix":prefix,"interfaceIndex":2,"metric":1000}
            ]));
            assert!(report.external_tun, "{prefix}");
        }
        let report = analyze_routes(serde_json::json!([
            {"prefix":"::/0","interfaceIndex":1,"metric":10},
            {"prefix":"::/0","interfaceIndex":2,"metric":1000}
        ]));
        assert!(!report.external_tun);
    }

    #[test]
    fn fully_shadowed_default_and_specific_private_routes_do_not_block() {
        let report = analyze_routes(serde_json::json!([
            {"prefix":"0.0.0.0/0","interfaceIndex":2,"metric":0},
            {"prefix":"0.0.0.0/1","interfaceIndex":1,"metric":1000},
            {"prefix":"128.0.0.0/1","interfaceIndex":1,"metric":1000},
            {"prefix":"10.0.0.0/8","interfaceIndex":2,"metric":0},
            {"prefix":"invalid","interfaceIndex":2,"metric":0}
        ]));
        assert!(!report.external_tun);
    }

    #[test]
    fn identifies_foreign_port_owner_without_blocking_isolated_scan_ports() {
        let facts = serde_json::from_value(serde_json::json!({
            "processes": [{"name":"another-proxy","pid":200}], "portOwners": [200], "proxyPort": 7890
        })).unwrap();
        let mut report = report();
        analyze(&mut report, facts, None, false);
        assert!(report.ensure_connect_safe().is_err());
        report.ensure_probe_safe().unwrap();
        assert!(
            report
                .warning()
                .unwrap()
                .contains("another-proxy（PID 200）")
        );
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn reads_windows_network_facts_without_changing_system_settings() {
        let mut report = report();
        inspect(&mut report, None, false, &[], 7890, false)
            .await
            .unwrap();
        // A successful parse verifies PowerShell's empty/single/multiple arrays
        // and numeric/bool shapes on the Windows release runner.
        assert_eq!(report.platform, "windows");
    }
}

// A timed-out native call cannot be forcibly terminated. Keep its permit in
// the worker so a stuck driver cannot accumulate more workers every minute.
#[cfg(target_os = "windows")]
static NATIVE_QUERY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

#[cfg(target_os = "windows")]
async fn native_query<T: Send + 'static>(
    collect: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::time::timeout(std::time::Duration::from_secs(5), async move {
        let permit = NATIVE_QUERY
            .acquire()
            .await
            .context("无法调度 Windows 原生网络检查")?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            collect()
        })
        .await
        .context("Windows 原生网络检查任务失败")?
    })
    .await
    .context("Windows 原生网络信息读取超时")?
}

// Heartbeat checks only need route takeover detection. Avoid invoking the
// full process/port/registry diagnostic on an otherwise idle connection.
#[cfg(target_os = "windows")]
pub(super) async fn inspect_routes(own_tun_running: bool) -> Result<NetworkDiagnostics> {
    let facts = native_query(native::routing_snapshot).await?.facts;
    let mut report = NetworkDiagnostics {
        checked_at: chrono::Utc::now(),
        platform: "windows".into(),
        issues: Vec::new(),
        outbound_interface: None,
        external_tun: false,
        port_conflict: false,
    };
    analyze(&mut report, facts, None, own_tun_running);
    Ok(report)
}

#[cfg(target_os = "windows")]
pub(super) async fn fingerprint() -> Result<Vec<String>> {
    native_query(native::fingerprint)
        .await
        .context("无法读取 Windows 路由与 DNS 状态")
}

#[cfg(target_os = "windows")]
pub(crate) async fn native_interfaces(
    own_tun_interfaces: Vec<String>,
) -> Result<Vec<native::NativeInterfaceDetails>> {
    native_query(move || native::native_interfaces(&own_tun_interfaces))
        .await
        .context("无法读取 Windows 网卡列表")
}
