use super::{NetworkDiagnostics, NetworkIssue};
use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct WindowsNetwork {
    processes: Vec<Process>,
    adapters: Vec<Adapter>,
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
    routed: bool,
    metric: u64,
}

// Return facts only. No command lines, PAC URLs, environment values, or changes
// to other programs. -IncludeHidden also finds service-owned Wintun adapters.
const SNAPSHOT_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$routes = @(Get-NetRoute -AddressFamily IPv4 -PolicyStore ActiveStore | Where-Object { $_.DestinationPrefix -in @('0.0.0.0/0', '0.0.0.0/1', '128.0.0.0/1', '0.0.0.0/2', '64.0.0.0/2', '128.0.0.0/2', '192.0.0.0/2') })
$interfaces = @(Get-NetIPInterface -AddressFamily IPv4)
$adapters = @(Get-NetAdapter -IncludeHidden | Where-Object { $_.Status -eq 'Up' } | ForEach-Object {
    $adapterIndex = $_.ifIndex
    $route = $routes | Where-Object { $_.InterfaceIndex -eq $adapterIndex } | Sort-Object RouteMetric | Select-Object -First 1
    $ipInterface = $interfaces | Where-Object { $_.InterfaceIndex -eq $adapterIndex } | Select-Object -First 1
    @{ name = [string]$_.Name; description = [string]$_.InterfaceDescription; physical = [bool]$_.HardwareInterface; routed = [bool]($null -ne $route); metric = [long]$route.RouteMetric + [long]$ipInterface.InterfaceMetric }
})
$settings = Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings'
$processes = @(Get-Process | ForEach-Object { @{ name = [string]$_.ProcessName; pid = [long]$_.Id } })
$tcpOwners = @(Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue | Where-Object { $_.LocalPort -eq $velaPort -and (($_.LocalAddress -in @('0.0.0.0','127.0.0.1','::')) -or ($velaAllowLan -and $_.LocalAddress -notlike '*:*')) } | ForEach-Object { [long]$_.OwningProcess })
$udpOwners = @(Get-NetUDPEndpoint -ErrorAction SilentlyContinue | Where-Object { $_.LocalPort -eq $velaPort -and (($_.LocalAddress -in @('0.0.0.0','127.0.0.1','::')) -or ($velaAllowLan -and $_.LocalAddress -notlike '*:*')) } | ForEach-Object { [long]$_.OwningProcess })
@{ processes = $processes; adapters = $adapters; proxyEnabled = [bool]$settings.ProxyEnable; proxyServer = [string]$settings.ProxyServer; pacEnabled = -not [string]::IsNullOrWhiteSpace($settings.AutoConfigURL); autoDetect = [bool]$settings.AutoDetect; portOwners = @($tcpOwners + $udpOwners | Select-Object -Unique); proxyPort = $velaPort } | ConvertTo-Json -Depth 5 -Compress
"#;

pub async fn inspect(
    report: &mut NetworkDiagnostics,
    own_core_pid: Option<u32>,
    own_tun_running: bool,
    proxy_port: u16,
    allow_lan: bool,
) -> Result<()> {
    let allow_lan = if allow_lan { "$true" } else { "$false" };
    let script =
        format!("$velaPort = {proxy_port}\n$velaAllowLan = {allow_lan}\n{SNAPSHOT_SCRIPT}");
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(12),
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
    for adapter in &facts.adapters {
        let own = own_tun_running && adapter.name.eq_ignore_ascii_case("Vela");
        let identity = format!("{} {}", adapter.name, adapter.description).to_ascii_lowercase();
        let virtual_proxy = !adapter.physical
            && [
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
            .any(|token| identity.contains(token));
        if !own && adapter.routed && virtual_proxy {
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
    report.outbound_interface = facts
        .adapters
        .iter()
        .filter(|adapter| adapter.physical && adapter.routed)
        .min_by_key(|adapter| adapter.metric)
        .map(|adapter| adapter.name.clone());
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
                {"name":"Ethernet","description":"Intel Ethernet","physical":true,"routed":true,"metric":25},
                {"name":"Meta","description":"Mihomo Tunnel","physical":false,"routed":true,"metric":0}
            ]
        })).unwrap();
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
                {"name":"Vela","description":"Wintun","physical":false,"routed":true,"metric":0},
                {"name":"Clash","description":"Wintun","physical":false,"routed":false,"metric":0},
                {"name":"Wi-Fi","description":"WiFi","physical":true,"routed":true,"metric":10}
            ]
        })).unwrap();
        let mut report = report();
        analyze(&mut report, facts, Some(100), true);
        assert!(!report.external_tun);
        report.ensure_probe_safe().unwrap();
        assert!(report.issues.is_empty());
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
        inspect(&mut report, None, false, 7890, false)
            .await
            .unwrap();
        // A successful parse verifies PowerShell's empty/single/multiple arrays
        // and numeric/bool shapes on the Windows release runner.
        assert_eq!(report.platform, "windows");
    }
}

pub(super) async fn fingerprint() -> Vec<String> {
    let script = "$ErrorActionPreference='Stop'; $r=@(Get-NetRoute -PolicyStore ActiveStore | Where-Object { $_.DestinationPrefix -in @('0.0.0.0/0','::/0','0.0.0.0/1','128.0.0.0/1') } | ForEach-Object { '{0}|{1}|{2}|{3}' -f $_.DestinationPrefix,$_.NextHop,$_.InterfaceIndex,$_.RouteMetric }); $d=@(Get-DnsClientServerAddress | Where-Object { $_.ServerAddresses.Count -gt 0 } | ForEach-Object { '{0}|{1}' -f $_.InterfaceIndex,($_.ServerAddresses -join ',') }); @($r+$d) | ConvertTo-Json -Compress";
    let result = tokio::time::timeout(std::time::Duration::from_secs(5), crate::process::command("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", script]).kill_on_drop(true).output()).await;
    match result { Ok(Ok(output)) if output.status.success() => serde_json::from_slice::<Vec<String>>(&output.stdout).unwrap_or_default(), _ => Vec::new() }
}
