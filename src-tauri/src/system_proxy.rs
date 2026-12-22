pub mod bypass;
pub use bypass::SystemProxyBypassPreferences;

use anyhow::Result;
#[cfg(target_os = "macos")]
use anyhow::{Context, anyhow, bail};
#[cfg(target_os = "macos")]
use serde::{Deserialize, Serialize};
use std::path::Path;

#[cfg(any(target_os = "linux", test))]
#[path = "system_proxy/linux.rs"]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod linux;
#[cfg(any(target_os = "windows", test))]
#[path = "system_proxy/windows.rs"]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod windows;

// None means unchanged, Some describes an observed change, Err means unreadable.
pub fn verify_active(port: u16, data_dir: &Path) -> Result<Option<String>> {
    #[cfg(target_os = "windows")]
    {
        let _ = data_dir;
        return windows::active_change(port);
    }
    #[cfg(target_os = "linux")]
    {
        let _ = data_dir;
        return linux::active_change(port);
    }
    #[cfg(target_os = "macos")]
    {
        // Verify only the services this session captured. A network adapter
        // plugged in while connected has no proxy yet and must not look like
        // a third-party takeover.
        let path = data_dir.join(BACKUP_FILE);
        let Ok(bytes) = std::fs::read(&path) else {
            return Ok(None);
        };
        let backup: ProxyBackup = serde_json::from_slice(&bytes).context("解析系统代理备份失败")?;
        let existing = existing_services()?;
        for service in &backup.services {
            if !existing.contains(&service.name) {
                continue;
            }
            if let Some(change) = service_change(&capture_service(&service.name)?, port) {
                return Ok(Some(change));
            }
        }
        Ok(None)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (port, data_dir);
        Ok(None)
    }
}

#[cfg(target_os = "macos")]
fn service_change(current: &ServiceBackup, port: u16) -> Option<String> {
    for (label, setting) in [
        ("HTTP", &current.web),
        ("HTTPS", &current.secure_web),
        ("SOCKS", &current.socks),
    ] {
        if !setting.enabled || !proxy_owned(setting, port) {
            return Some(format!("{} 的 {label} 系统代理已改变", current.name));
        }
    }
    current
        .auto
        .enabled
        .then(|| format!("{} 已启用自动代理 PAC", current.name))
}

#[cfg(target_os = "macos")]
const BACKUP_FILE: &str = "system-proxy-backup.json";
#[cfg(target_os = "macos")]
const PROXY_HOST: &str = "127.0.0.1";

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProxyBackup {
    version: u32,
    applied_port: u16,
    services: Vec<ServiceBackup>,
    #[serde(default)]
    applied_bypass: Option<Vec<String>>,
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServiceBackup {
    name: String,
    web: ProxySetting,
    secure_web: ProxySetting,
    socks: ProxySetting,
    auto: AutoProxySetting,
    #[serde(default)]
    bypass: Option<Vec<String>>,
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProxySetting {
    enabled: bool,
    server: String,
    port: u16,
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AutoProxySetting {
    enabled: bool,
    url: String,
}

#[allow(dead_code)]
pub fn apply(port: u16, data_dir: &Path) -> Result<usize> {
    apply_with_bypass(port, &SystemProxyBypassPreferences::default(), data_dir)
}

pub fn apply_with_bypass(
    port: u16,
    bypass: &SystemProxyBypassPreferences,
    data_dir: &Path,
) -> Result<usize> {
    let bypass = bypass.clone().normalized()?;
    #[cfg(target_os = "macos")]
    {
        let backup_path = data_dir.join(BACKUP_FILE);
        if backup_path.exists() {
            restore(data_dir)?;
        }
        let services = network_services()?;
        if services.is_empty() {
            bail!("没有找到可配置的 macOS 网络服务");
        }
        let domains = bypass.macos_domains();
        let backup = ProxyBackup {
            version: 2,
            applied_port: port,
            services: services
                .iter()
                .map(|service| capture_service(service))
                .collect::<Result<Vec<_>>>()?,
            applied_bypass: Some(domains.clone()),
        };
        write_backup(data_dir, &backup)?;
        if let Err(error) =
            enable_services(&services, port, &domains).and_then(|_| verify_enabled(&backup, port))
        {
            let restore_result = restore_backup(&backup);
            if restore_result.is_ok() {
                let _ = std::fs::remove_file(&backup_path);
            }
            return Err(match restore_result {
                Ok(()) => error,
                Err(restore_error) => anyhow!("{error}；恢复原代理设置失败：{restore_error}"),
            });
        }
        Ok(services.len())
    }
    #[cfg(target_os = "windows")]
    {
        windows::apply_with_bypass(port, &bypass, data_dir)
    }
    #[cfg(target_os = "linux")]
    {
        linux::apply_with_bypass(port, &bypass, data_dir)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (port, bypass, data_dir);
        anyhow::bail!("当前平台暂不支持系统代理接管，请改用 TUN 模式")
    }
}

pub fn update_bypass(
    port: u16,
    bypass: &SystemProxyBypassPreferences,
    data_dir: &Path,
) -> Result<usize> {
    let bypass = bypass.clone().normalized()?;
    #[cfg(target_os = "macos")]
    {
        let backup_path = data_dir.join(BACKUP_FILE);
        let Ok(bytes) = std::fs::read(&backup_path) else {
            return apply_with_bypass(port, &bypass, data_dir);
        };
        let mut backup: ProxyBackup =
            serde_json::from_slice(&bytes).context("解析系统代理备份失败")?;
        if backup.applied_port != port {
            return apply_with_bypass(port, &bypass, data_dir);
        }
        let existing = existing_services()?;
        let domains = bypass.macos_domains();
        let previous_applied = backup.applied_bypass.clone();
        backup.applied_bypass = Some(domains.clone());
        write_backup(data_dir, &backup)?;
        let mut updated = 0usize;
        for service in &backup.services {
            if !existing.contains(&service.name) {
                continue;
            }
            if let Err(error) = set_bypass_domains(&service.name, &domains) {
                if let Some(prev) = previous_applied.as_ref() {
                    backup.applied_bypass = Some(prev.clone());
                    let _ = write_backup(data_dir, &backup);
                }
                return Err(error);
            }
            updated += 1;
        }
        Ok(updated)
    }
    #[cfg(target_os = "windows")]
    {
        windows::update_bypass(port, &bypass, data_dir)
    }
    #[cfg(target_os = "linux")]
    {
        linux::update_bypass(port, &bypass, data_dir)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (port, bypass, data_dir);
        anyhow::bail!("当前平台暂不支持系统代理接管，请改用 TUN 模式")
    }
}

pub fn cleanup_stale(data_dir: &Path) -> Result<usize> {
    let restored = restore(data_dir)?;
    if restored > 0 {
        return Ok(restored);
    }
    #[cfg(target_os = "macos")]
    {
        if data_dir.join(BACKUP_FILE).exists() {
            return Ok(0);
        }
        let mut cleaned = 0usize;
        let Ok(services) = network_services() else {
            return Ok(0);
        };
        for service in services {
            let Ok(current) = capture_service(&service) else {
                continue;
            };
            if orphaned_macos_vela_port(&current, crate::local_core::port_is_closed).is_some() {
                for state_cmd in ["-setwebproxystate", "-setsecurewebproxystate", "-setsocksfirewallproxystate"] {
                    networksetup(&[state_cmd, &service, "off"])?;
                }
                cleaned += 1;
            }
        }
        Ok(cleaned)
    }
    #[cfg(target_os = "linux")]
    {
        linux::cleanup_stale(data_dir)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Ok(0)
    }
}

#[cfg(target_os = "macos")]
fn orphaned_macos_vela_port(
    service: &ServiceBackup,
    is_port_closed: impl Fn(u16) -> bool,
) -> Option<u16> {
    let settings = [&service.web, &service.secure_web, &service.socks];
    let port = settings[0].port;
    if port == 0 {
        return None;
    }
    let signature_match = settings
        .iter()
        .all(|s| s.enabled && s.server == PROXY_HOST && s.port == port);
    (signature_match && is_port_closed(port)).then_some(port)
}

pub fn restore(data_dir: &Path) -> Result<usize> {
    #[cfg(target_os = "macos")]
    {
        let path = data_dir.join(BACKUP_FILE);
        if !path.exists() {
            return Ok(0);
        }
        let bytes = std::fs::read(&path)
            .with_context(|| format!("读取系统代理备份失败：{}", path.display()))?;
        let backup: ProxyBackup = serde_json::from_slice(&bytes).context("解析系统代理备份失败")?;
        restore_backup(&backup)?;
        verify_no_vela_proxy(&backup)?;
        std::fs::remove_file(&path)
            .with_context(|| format!("删除系统代理备份失败：{}", path.display()))?;
        Ok(backup.services.len())
    }
    #[cfg(target_os = "windows")]
    {
        windows::restore(data_dir)
    }
    #[cfg(target_os = "linux")]
    {
        linux::restore(data_dir)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = data_dir;
        Ok(0)
    }
}

#[cfg(target_os = "macos")]
fn write_backup(data_dir: &Path, backup: &ProxyBackup) -> Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let path = data_dir.join(BACKUP_FILE);
    let temp = data_dir.join(format!("{BACKUP_FILE}.{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&temp, serde_json::to_vec_pretty(backup)?)?;
    crate::storage::restrict_file(&temp)?;
    std::fs::rename(temp, path)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn network_services() -> Result<Vec<String>> {
    let output = networksetup(&["-listnetworkserviceorder"])?;
    Ok(parse_network_services(&output))
}

#[cfg(target_os = "macos")]
fn parse_network_services(output: &str) -> Vec<String> {
    let mut services = Vec::new();
    let mut pending = None;
    for line in output.lines().map(str::trim) {
        if line.starts_with("(Hardware Port:") {
            let hardware_port = line
                .split_once("Hardware Port: ")
                .and_then(|(_, value)| value.split(',').next())
                .unwrap_or_default();
            let device = line
                .split_once("Device: ")
                .and_then(|(_, value)| value.strip_suffix(')'))
                .unwrap_or_default()
                .trim();
            if !device.is_empty() && !hardware_port.starts_with("com.") {
                if let Some(service) = pending.take() {
                    services.push(service);
                }
            } else {
                pending = None;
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
    services
}

#[cfg(target_os = "macos")]
fn capture_service(service: &str) -> Result<ServiceBackup> {
    Ok(ServiceBackup {
        name: service.to_string(),
        web: get_proxy(service, "-getwebproxy")?,
        secure_web: get_proxy(service, "-getsecurewebproxy")?,
        socks: get_proxy(service, "-getsocksfirewallproxy")?,
        auto: get_auto_proxy(service)?,
        bypass: Some(get_bypass_domains(service)?),
    })
}

#[cfg(target_os = "macos")]
fn get_bypass_domains(service: &str) -> Result<Vec<String>> {
    let output = networksetup(&["-getproxybypassdomains", service])?;
    Ok(parse_bypass_domains(&output))
}

#[cfg(target_os = "macos")]
fn parse_bypass_domains(output: &str) -> Vec<String> {
    let trimmed = output.trim();
    if trimmed.is_empty() || trimmed.starts_with("There aren't any bypass domains") {
        return Vec::new();
    }
    trimmed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(target_os = "macos")]
fn set_bypass_domains(service: &str, domains: &[String]) -> Result<()> {
    let mut args = Vec::with_capacity(domains.len() + 2);
    args.push("-setproxybypassdomains");
    args.push(service);
    if domains.is_empty() {
        args.push("Empty");
    } else {
        for domain in domains {
            args.push(domain.as_str());
        }
    }
    networksetup(&args)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn get_proxy(service: &str, command: &str) -> Result<ProxySetting> {
    let output = networksetup(&[command, service])?;
    Ok(parse_proxy_setting(&output))
}

#[cfg(target_os = "macos")]
fn parse_proxy_setting(output: &str) -> ProxySetting {
    let mut setting = ProxySetting::default();
    for line in output.lines() {
        if let Some(value) = line.strip_prefix("Enabled:") {
            setting.enabled = value.trim().eq_ignore_ascii_case("yes");
        } else if let Some(value) = line.strip_prefix("Server:") {
            setting.server = value.trim().to_string();
        } else if let Some(value) = line.strip_prefix("Port:") {
            setting.port = value.trim().parse().unwrap_or(0);
        }
    }
    setting
}

#[cfg(target_os = "macos")]
fn get_auto_proxy(service: &str) -> Result<AutoProxySetting> {
    let output = networksetup(&["-getautoproxyurl", service])?;
    Ok(parse_auto_proxy(&output))
}

#[cfg(target_os = "macos")]
fn parse_auto_proxy(output: &str) -> AutoProxySetting {
    let mut setting = AutoProxySetting {
        enabled: output
            .lines()
            .find_map(|line| line.strip_prefix("Enabled:"))
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("yes")),
        url: String::new(),
    };
    if let Some(url) = output
        .lines()
        .find_map(|line| line.strip_prefix("URL:"))
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "(null)")
    {
        setting.url = url.to_string();
    }
    setting
}

#[cfg(target_os = "macos")]
fn enable_services(services: &[String], port: u16, bypass_domains: &[String]) -> Result<()> {
    let port = port.to_string();
    for service in services {
        networksetup(&["-setwebproxy", service, PROXY_HOST, &port])?;
        networksetup(&["-setwebproxystate", service, "on"])?;
        networksetup(&["-setsecurewebproxy", service, PROXY_HOST, &port])?;
        networksetup(&["-setsecurewebproxystate", service, "on"])?;
        networksetup(&["-setsocksfirewallproxy", service, PROXY_HOST, &port])?;
        networksetup(&["-setsocksfirewallproxystate", service, "on"])?;
        networksetup(&["-setautoproxystate", service, "off"])?;
        set_bypass_domains(service, bypass_domains)?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn verify_enabled(backup: &ProxyBackup, port: u16) -> Result<()> {
    for service in &backup.services {
        for (command, label) in [
            ("-getwebproxy", "HTTP"),
            ("-getsecurewebproxy", "HTTPS"),
            ("-getsocksfirewallproxy", "SOCKS"),
        ] {
            let current = get_proxy(&service.name, command)?;
            if !current.enabled || current.server != PROXY_HOST || current.port != port {
                bail!("{} 的 {} 代理没有正确启用", service.name, label);
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn restore_backup(backup: &ProxyBackup) -> Result<()> {
    let services = existing_services()?;
    let mut errors = Vec::new();
    for service in &backup.services {
        if !services.contains(&service.name) {
            continue;
        }
        if let Err(error) = capture_service(&service.name).and_then(|current| {
            restore_service(
                service,
                &current,
                backup.applied_port,
                backup.applied_bypass.as_deref(),
            )
        }) {
            errors.push(error.to_string());
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        bail!("{}", errors.join("；"))
    }
}

#[cfg(target_os = "macos")]
fn restore_service(
    service: &ServiceBackup,
    current: &ServiceBackup,
    port: u16,
    applied_bypass: Option<&[String]>,
) -> Result<()> {
    if proxy_owned(&current.web, port) {
        restore_proxy(
            &service.name,
            &service.web,
            "-setwebproxy",
            "-setwebproxystate",
        )?;
    }
    if proxy_owned(&current.secure_web, port) {
        restore_proxy(
            &service.name,
            &service.secure_web,
            "-setsecurewebproxy",
            "-setsecurewebproxystate",
        )?;
    }
    if proxy_owned(&current.socks, port) {
        restore_proxy(
            &service.name,
            &service.socks,
            "-setsocksfirewallproxy",
            "-setsocksfirewallproxystate",
        )?;
    }
    // PAC was disabled, but its URL was never changed. Preserve later edits
    // and avoid enabling an old PAC over another client's manual proxy.
    if let Some(original_bypass) = &service.bypass {
        let owns_any = proxy_owned(&current.web, port)
            || proxy_owned(&current.secure_web, port)
            || proxy_owned(&current.socks, port);
        let bypass_owned = applied_bypass
            .is_none_or(|applied| current.bypass.as_deref() == Some(applied));
        if owns_any && bypass_owned {
            set_bypass_domains(&service.name, original_bypass)?;
        }
    }
    if restore_auto_allowed(service, current, port) {
        if !service.auto.url.is_empty() {
            networksetup(&["-setautoproxyurl", &service.name, &service.auto.url])?;
        }
        networksetup(&[
            "-setautoproxystate",
            &service.name,
            if service.auto.enabled { "on" } else { "off" },
        ])?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn proxy_owned(setting: &ProxySetting, port: u16) -> bool {
    setting.enabled && setting.server == PROXY_HOST && setting.port == port
}

#[cfg(target_os = "macos")]
fn restore_auto_allowed(previous: &ServiceBackup, current: &ServiceBackup, port: u16) -> bool {
    !current.auto.enabled
        && current.auto.url == previous.auto.url
        && [
            (&previous.web, &current.web),
            (&previous.secure_web, &current.secure_web),
            (&previous.socks, &current.socks),
        ]
        .iter()
        .all(|(old, now)| proxy_owned(now, port) || old == now)
}

#[cfg(target_os = "macos")]
fn existing_services() -> Result<std::collections::HashSet<String>> {
    Ok(networksetup(&["-listallnetworkservices"])?
        .lines()
        .skip(1)
        .map(|line| line.trim().trim_start_matches('*').to_string())
        .collect())
}

#[cfg(target_os = "macos")]
fn restore_proxy(service: &str, setting: &ProxySetting, set: &str, state: &str) -> Result<()> {
    let port = setting.port.to_string();
    if !setting.enabled {
        // Disable before changing the endpoint, and disable again afterwards:
        // macOS -setwebproxy / -setsecurewebproxy / -setsocksfirewallproxy
        // implicitly turn the proxy back on when setting server/port.
        networksetup(&[state, service, "off"])?;
        networksetup(&[set, service, &setting.server, &port])?;
        networksetup(&[state, service, "off"])?;
        return Ok(());
    }
    networksetup(&[set, service, &setting.server, &port])?;
    networksetup(&[state, service, "on"])?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn verify_no_vela_proxy(backup: &ProxyBackup) -> Result<()> {
    let services = existing_services()?;
    for service in &backup.services {
        if !services.contains(&service.name) {
            continue;
        }
        for (command, label, original) in [
            ("-getwebproxy", "HTTP", &service.web),
            ("-getsecurewebproxy", "HTTPS", &service.secure_web),
            ("-getsocksfirewallproxy", "SOCKS", &service.socks),
        ] {
            let current = get_proxy(&service.name, command)?;
            if current.enabled
                && current.server == PROXY_HOST
                && current.port == backup.applied_port
            {
                bail!("{} 的 {} 代理仍指向 Vela", service.name, label);
            }
            if !original.enabled
                && current.enabled
                && current.server == original.server
                && current.port == original.port
            {
                bail!("{} 的 {} 代理未按原状态关闭", service.name, label);
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn networksetup(args: &[&str]) -> Result<String> {
    let mut command = vela_runtime::background_command("/usr/sbin/networksetup");
    command.args(args);
    let output = vela_runtime::probe::command_output(command, std::time::Duration::from_secs(3))
        .context("无法执行 networksetup")?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        bail!(
            "macOS 网络设置失败：{}",
            if error.is_empty() { stdout } else { error }
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn detects_disabled_changed_and_pac_proxies_without_treating_read_errors_as_changes() {
        let proxy = ProxySetting {
            enabled: true,
            server: PROXY_HOST.into(),
            port: 7890,
        };
        let original = ServiceBackup {
            name: "Wi-Fi".into(),
            web: proxy.clone(),
            secure_web: proxy.clone(),
            socks: proxy,
            auto: Default::default(),
            bypass: None,
        };
        assert_eq!(service_change(&original, 7890), None);
        for protocol in 0..3 {
            let mut current = original.clone();
            match protocol {
                0 => &mut current.web,
                1 => &mut current.secure_web,
                _ => &mut current.socks,
            }
            .enabled = false;
            assert!(service_change(&current, 7890).is_some());
            let setting = match protocol {
                0 => &mut current.web,
                1 => &mut current.secure_web,
                _ => &mut current.socks,
            };
            setting.enabled = true;
            setting.port = 9999;
            assert!(service_change(&current, 7890).is_some());
        }
        let mut current = original;
        current.auto.enabled = true;
        assert!(service_change(&current, 7890).unwrap().contains("PAC"));
    }

    #[test]
    fn foreign_proxy_changes_do_not_reenable_a_previous_pac() {
        let previous = ServiceBackup {
            name: "Wi-Fi".into(),
            web: Default::default(),
            secure_web: Default::default(),
            socks: Default::default(),
            auto: AutoProxySetting {
                enabled: true,
                url: "https://example.com/proxy.pac".into(),
            },
            bypass: None,
        };
        let owned = ProxySetting {
            enabled: true,
            server: PROXY_HOST.into(),
            port: 7890,
        };
        let mut current = ServiceBackup {
            web: owned.clone(),
            secure_web: owned.clone(),
            socks: owned,
            ..previous.clone()
        };
        current.auto.enabled = false;
        assert!(restore_auto_allowed(&previous, &current, 7890));
        current.web.enabled = false;
        assert!(!proxy_owned(&current.web, 7890));
        assert!(!restore_auto_allowed(&previous, &current, 7890));
        current.web.enabled = true;
        current.web.server = "other-client".into();
        assert!(!proxy_owned(&current.web, 7890));
        assert!(!restore_auto_allowed(&previous, &current, 7890));
        current.web = previous.web.clone();
        current.auto.url = "https://new.example/proxy.pac".into();
        assert!(!restore_auto_allowed(&previous, &current, 7890));
    }

    #[test]
    fn parses_enabled_proxy() {
        let setting = parse_proxy_setting("Enabled: Yes\nServer: 127.0.0.1\nPort: 7890\n");
        assert!(setting.enabled);
        assert_eq!(setting.server, "127.0.0.1");
        assert_eq!(setting.port, 7890);
    }

    #[test]
    fn parses_hardware_services_only() {
        let services = parse_network_services(
            "An asterisk (*) denotes that a network service is disabled.\n\
             (1) USB LAN\n(Hardware Port: USB LAN, Device: en5)\n\n\
             (2) Shadowrocket\n(Hardware Port: com.example.proxy, Device: )\n\n\
             (3) Wi-Fi\n(Hardware Port: Wi-Fi, Device: en0)\n",
        );
        assert_eq!(services, vec!["USB LAN", "Wi-Fi"]);
    }

    #[test]
    fn parses_auto_proxy() {
        let setting = parse_auto_proxy("URL: http://example.com/proxy.pac\nEnabled: Yes\n");
        assert!(setting.enabled);
        assert_eq!(setting.url, "http://example.com/proxy.pac");
    }

    #[test]
    fn orphaned_macos_vela_port_requires_closed_matching_signature() {
        let vela = ProxySetting {
            enabled: true,
            server: "127.0.0.1".into(),
            port: 7890,
        };
        let service = ServiceBackup {
            name: "Wi-Fi".into(),
            web: vela.clone(),
            secure_web: vela.clone(),
            socks: vela.clone(),
            auto: AutoProxySetting::default(),
            bypass: None,
        };
        assert_eq!(orphaned_macos_vela_port(&service, |_| true), Some(7890));
        // Running port must NEVER be cleaned up.
        assert_eq!(orphaned_macos_vela_port(&service, |_| false), None);
        // Third-party or partial proxy must NEVER be cleaned up.
        let mut third_party = service.clone();
        third_party.web.server = "proxy.corp.local".into();
        assert_eq!(orphaned_macos_vela_port(&third_party, |_| true), None);
        let mut partial = service;
        partial.socks.enabled = false;
        assert_eq!(orphaned_macos_vela_port(&partial, |_| true), None);
    }
}
