use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const BACKUP_FILE: &str = "system-proxy-backup-windows.json";
const PROXY_HOST: &str = "127.0.0.1";
const SETTINGS_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryValue {
    kind: String,
    data: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WindowsProxyBackup {
    version: u32,
    applied_port: u16,
    proxy_enable: Option<RegistryValue>,
    proxy_server: Option<RegistryValue>,
    auto_config_url: Option<RegistryValue>,
    auto_detect: Option<RegistryValue>,
}

#[derive(Default)]
struct ProxySettings {
    proxy_enable: Option<RegistryValue>,
    proxy_server: Option<RegistryValue>,
    auto_config_url: Option<RegistryValue>,
    auto_detect: Option<RegistryValue>,
}

pub fn apply(port: u16, data_dir: &Path) -> Result<usize> {
    restore(data_dir)?;
    let current = query_settings()?;
    let backup = WindowsProxyBackup {
        version: 1,
        applied_port: port,
        proxy_enable: current.proxy_enable,
        proxy_server: current.proxy_server,
        auto_config_url: current.auto_config_url,
        auto_detect: current.auto_detect,
    };
    write_backup(data_dir, &backup)?;

    let result = enable_proxy(port).and_then(|_| verify_enabled(port));
    if let Err(error) = result {
        let restore_result = restore_values(&backup);
        if restore_result.is_ok() {
            let _ = std::fs::remove_file(backup_path(data_dir));
        }
        return Err(match restore_result {
            Ok(()) => error,
            Err(restore_error) => anyhow!("{error}；恢复原代理设置失败：{restore_error}"),
        });
    }
    refresh_wininet();
    Ok(1)
}

pub fn restore(data_dir: &Path) -> Result<usize> {
    let path = backup_path(data_dir);
    if !path.exists() {
        return Ok(0);
    }
    let bytes = std::fs::read(&path)
        .with_context(|| format!("读取系统代理备份失败：{}", path.display()))?;
    let backup: WindowsProxyBackup =
        serde_json::from_slice(&bytes).context("解析 Windows 系统代理备份失败")?;
    let current = query_settings()?;
    // Another client/user may have taken over since we connected. Restoring an
    // old snapshot in that case would overwrite their newer settings.
    if !settings_match(
        backup.applied_port,
        current.proxy_enable.as_ref(),
        current.proxy_server.as_ref(),
        current.auto_config_url.as_ref(),
        current.auto_detect.as_ref(),
    ) {
        // A client can replace only HTTPS while HTTP/SOCKS still point at us.
        // Preserve its new endpoints, but remove our remaining endpoints before
        // stopping the core so those protocols are not left on a dead port.
        if let Some(current) = current.proxy_server {
            let previous_enabled = backup
                .proxy_enable
                .as_ref()
                .is_some_and(|value| parse_dword(&value.data) == Some(1));
            let previous = backup
                .proxy_server
                .as_ref()
                .filter(|_| previous_enabled)
                .map(|value| value.data.as_str())
                .unwrap_or_default();
            if let Some(cleaned) =
                clean_taken_over_server(&current.data, previous, backup.applied_port)
            {
                if cleaned.is_empty() {
                    delete_value("ProxyServer")?;
                    set_dword("ProxyEnable", 0)?;
                } else {
                    set_string("ProxyServer", &cleaned)?;
                }
                refresh_wininet();
            }
        }
        std::fs::remove_file(&path)?;
        return Ok(0);
    }
    restore_values(&backup)?;
    verify_restored(&backup)?;
    refresh_wininet();
    std::fs::remove_file(&path)
        .with_context(|| format!("删除系统代理备份失败：{}", path.display()))?;
    Ok(1)
}

fn backup_path(data_dir: &Path) -> PathBuf {
    data_dir.join(BACKUP_FILE)
}

fn write_backup(data_dir: &Path, backup: &WindowsProxyBackup) -> Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let path = backup_path(data_dir);
    let temp = data_dir.join(format!("{BACKUP_FILE}.{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&temp, serde_json::to_vec_pretty(backup)?)?;
    crate::storage::restrict_file(&temp)?;
    std::fs::rename(temp, path)?;
    Ok(())
}

fn query_settings() -> Result<ProxySettings> {
    let output = pinroute_runtime::background_command("reg")
        .args(["query", SETTINGS_KEY])
        .output()
        .context("无法读取 Windows 系统代理设置")?;
    // Read the key once. A failed registry command is not an absent value and
    // must never be reported as proof that another client changed the proxy.
    anyhow::ensure!(output.status.success(), "读取 Windows 系统代理设置失败");
    Ok(parse_settings(&String::from_utf8_lossy(&output.stdout)))
}

fn parse_settings(stdout: &str) -> ProxySettings {
    let mut settings = ProxySettings::default();
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        let Some(name) = parts.next() else { continue };
        let Some(kind) = parts.next() else {
            continue;
        };
        if !kind.starts_with("REG_") {
            continue;
        }
        let data = parts.collect::<Vec<_>>().join(" ");
        let value = Some(RegistryValue {
            kind: kind.to_string(),
            data,
        });
        match name.to_ascii_lowercase().as_str() {
            "proxyenable" => settings.proxy_enable = value,
            "proxyserver" => settings.proxy_server = value,
            "autoconfigurl" => settings.auto_config_url = value,
            "autodetect" => settings.auto_detect = value,
            _ => {}
        }
    }
    settings
}

fn enable_proxy(port: u16) -> Result<()> {
    set_dword("ProxyEnable", 1)?;
    set_string(
        "ProxyServer",
        &format!("http={PROXY_HOST}:{port};https={PROXY_HOST}:{port};socks={PROXY_HOST}:{port}"),
    )?;
    set_dword("AutoDetect", 0)?;
    delete_value("AutoConfigURL")?;
    Ok(())
}

pub fn verify_enabled(port: u16) -> Result<()> {
    if let Some(change) = active_change(port)? {
        bail!("{change}");
    }
    Ok(())
}

pub fn active_change(port: u16) -> Result<Option<String>> {
    let current = query_settings()?;
    let changes = settings_changes(
        port,
        current.proxy_enable.as_ref(),
        current.proxy_server.as_ref(),
        current.auto_config_url.as_ref(),
        current.auto_detect.as_ref(),
    );
    Ok((!changes.is_empty()).then(|| format!(
        "Windows 系统代理设置发生变化：{}。请检查 Windows 代理设置和其他客户端的接管状态后重新连接",
        changes.join("；")
    )))
}

fn settings_match(
    port: u16,
    enabled: Option<&RegistryValue>,
    server: Option<&RegistryValue>,
    pac: Option<&RegistryValue>,
    auto_detect: Option<&RegistryValue>,
) -> bool {
    settings_changes(port, enabled, server, pac, auto_detect).is_empty()
}

fn settings_changes(
    port: u16,
    enabled: Option<&RegistryValue>,
    server: Option<&RegistryValue>,
    pac: Option<&RegistryValue>,
    auto_detect: Option<&RegistryValue>,
) -> Vec<&'static str> {
    let mut changes = Vec::new();
    if !enabled.is_some_and(|value| parse_dword(&value.data) == Some(1)) {
        changes.push("ProxyEnable：手动代理已关闭或无法识别");
    }
    if !server.is_some_and(|value| server_matches(&value.data, port)) {
        changes.push("ProxyServer：HTTP / HTTPS / SOCKS 地址已变化");
    }
    if pac.is_some_and(|value| !value.data.trim().is_empty()) {
        changes.push("AutoConfigURL：出现了非空 PAC 地址");
    }
    // AutoDetect is optional. Its absence does not establish that automatic
    // discovery is enabled; an empty PAC address is inactive too.
    if auto_detect.is_some_and(|value| parse_dword(&value.data) != Some(0)) {
        changes.push("AutoDetect：自动发现被开启或状态无效");
    }
    changes
}

fn server_matches(server: &str, port: u16) -> bool {
    let expected = format!("{PROXY_HOST}:{port}");
    let server = server.trim();
    if server == expected {
        return true;
    }
    let mut schemes = std::collections::HashSet::new();
    for entry in server
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let Some((scheme, endpoint)) = entry.split_once('=') else {
            return false;
        };
        let scheme = scheme.trim().to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https" | "socks")
            || endpoint.trim() != expected
            || !schemes.insert(scheme)
        {
            return false;
        }
    }
    schemes.len() == 3
}

fn clean_taken_over_server(current: &str, previous: &str, port: u16) -> Option<String> {
    fn entries(server: &str) -> Vec<(String, String)> {
        if !server.contains('=') {
            return if server.trim().is_empty() {
                vec![]
            } else {
                ["http", "https", "socks"]
                    .into_iter()
                    .map(|scheme| (scheme.into(), server.trim().into()))
                    .collect()
            };
        }
        server
            .split(';')
            .filter_map(|entry| entry.split_once('='))
            .map(|(scheme, endpoint)| {
                (
                    scheme.trim().to_ascii_lowercase(),
                    endpoint.trim().to_string(),
                )
            })
            .collect()
    }
    let expected = format!("{PROXY_HOST}:{port}");
    let previous = entries(previous);
    let mut changed = false;
    let cleaned = entries(current)
        .into_iter()
        .filter_map(|(scheme, endpoint)| {
            if endpoint != expected {
                return Some((scheme, endpoint));
            }
            changed = true;
            previous
                .iter()
                .find(|(old_scheme, old_endpoint)| {
                    *old_scheme == scheme && *old_endpoint != expected
                })
                .cloned()
        })
        .map(|(scheme, endpoint)| format!("{scheme}={endpoint}"))
        .collect::<Vec<_>>()
        .join(";");
    changed.then_some(cleaned)
}

fn restore_values(backup: &WindowsProxyBackup) -> Result<()> {
    restore_value("ProxyEnable", backup.proxy_enable.as_ref())?;
    restore_value("ProxyServer", backup.proxy_server.as_ref())?;
    restore_value("AutoConfigURL", backup.auto_config_url.as_ref())?;
    restore_value("AutoDetect", backup.auto_detect.as_ref())?;
    Ok(())
}

fn verify_restored(backup: &WindowsProxyBackup) -> Result<()> {
    let current = query_settings()?;
    for (name, expected, current) in [
        (
            "ProxyEnable",
            backup.proxy_enable.as_ref(),
            current.proxy_enable.as_ref(),
        ),
        (
            "ProxyServer",
            backup.proxy_server.as_ref(),
            current.proxy_server.as_ref(),
        ),
        (
            "AutoConfigURL",
            backup.auto_config_url.as_ref(),
            current.auto_config_url.as_ref(),
        ),
        (
            "AutoDetect",
            backup.auto_detect.as_ref(),
            current.auto_detect.as_ref(),
        ),
    ] {
        let matches = match (expected, current) {
            (Some(expected), Some(current)) => {
                expected.kind == current.kind && expected.data == current.data
            }
            (None, None) => true,
            _ => false,
        };
        if !matches {
            bail!("Windows 系统代理设置没有完全恢复：{name}");
        }
    }
    Ok(())
}

fn restore_value(name: &str, value: Option<&RegistryValue>) -> Result<()> {
    match value {
        Some(value) => set_raw(name, &value.kind, &value.data),
        None => delete_value(name),
    }
}

fn set_dword(name: &str, value: u32) -> Result<()> {
    set_raw(name, "REG_DWORD", &format!("0x{value:x}"))
}

fn set_string(name: &str, value: &str) -> Result<()> {
    set_raw(name, "REG_SZ", value)
}

fn set_raw(name: &str, kind: &str, value: &str) -> Result<()> {
    let status = pinroute_runtime::background_command("reg")
        .args([
            "add",
            SETTINGS_KEY,
            "/v",
            name,
            "/t",
            kind,
            "/d",
            value,
            "/f",
        ])
        .status()
        .context("无法写入 Windows 系统代理设置")?;
    if !status.success() {
        bail!("写入 Windows 系统代理设置失败：{name}");
    }
    Ok(())
}

fn delete_value(name: &str) -> Result<()> {
    let status = pinroute_runtime::background_command("reg")
        .args(["delete", SETTINGS_KEY, "/v", name, "/f"])
        .status()
        .context("无法删除 Windows 系统代理设置")?;
    if !status.success() {
        let current = query_settings()?;
        let remaining = match name {
            "ProxyEnable" => current.proxy_enable,
            "ProxyServer" => current.proxy_server,
            "AutoConfigURL" => current.auto_config_url,
            "AutoDetect" => current.auto_detect,
            _ => bail!("未知的 Windows 系统代理设置：{name}"),
        };
        anyhow::ensure!(remaining.is_none(), "删除 Windows 系统代理设置失败：{name}");
    }
    Ok(())
}

fn parse_dword(value: &str) -> Option<u32> {
    value
        .trim()
        .strip_prefix("0x")
        .and_then(|value| u32::from_str_radix(value, 16).ok())
        .or_else(|| value.trim().parse().ok())
}

fn refresh_wininet() {
    const SCRIPT: &str = r#"
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PinRouteWinInet {
    [DllImport("wininet.dll", SetLastError = true)]
    public static extern bool InternetSetOption(IntPtr hInternet, int option, IntPtr buffer, int length);
}
'@
[PinRouteWinInet]::InternetSetOption([IntPtr]::Zero, 39, [IntPtr]::Zero, 0) | Out-Null
[PinRouteWinInet]::InternetSetOption([IntPtr]::Zero, 37, [IntPtr]::Zero, 0) | Out-Null
"#;
    let _ = pinroute_runtime::background_command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_proxy_snapshot_with_optional_values_and_mixed_case_names() {
        let settings = parse_settings(
            "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\r\n\
                 pRoXyEnAbLe    REG_DWORD    0x1\r\n\
                 ProxyServer    REG_SZ    http=127.0.0.1:7890;https=127.0.0.1:7890;socks=127.0.0.1:7890\r\n\
                 AutoConfigURL    REG_SZ    \r\n\
                 OtherValue    REG_SZ    unrelated\r\n\
             HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Connections\r\n",
        );
        assert_eq!(settings.proxy_enable.as_ref().unwrap().data, "0x1");
        assert!(server_matches(
            &settings.proxy_server.as_ref().unwrap().data,
            7890
        ));
        assert_eq!(settings.auto_config_url.as_ref().unwrap().data, "");
        assert!(settings.auto_detect.is_none());
        assert!(settings_match(
            7890,
            settings.proxy_enable.as_ref(),
            settings.proxy_server.as_ref(),
            settings.auto_config_url.as_ref(),
            settings.auto_detect.as_ref(),
        ));
    }

    #[test]
    fn parses_registry_dword() {
        assert_eq!(parse_dword("0x1"), Some(1));
        assert_eq!(parse_dword("0"), Some(0));
        assert_eq!(parse_dword("bad"), None);
    }

    #[test]
    fn verifies_every_proxy_protocol_and_the_exact_port() {
        assert!(server_matches(
            "http=127.0.0.1:7890;https=127.0.0.1:7890;socks=127.0.0.1:7890",
            7890
        ));
        assert!(server_matches("127.0.0.1:7890", 7890));
        assert!(!server_matches("127.0.0.1:78901", 7890));
        assert!(!server_matches(
            "http=127.0.0.1:7890;https=127.0.0.1:9090;socks=127.0.0.1:7890",
            7890
        ));
        assert!(!server_matches("http=127.0.0.1:7890", 7890));
        assert!(!server_matches(
            "http=127.0.0.1:7890;http=127.0.0.1:7890;socks=127.0.0.1:7890",
            7890
        ));
    }

    #[test]
    fn disabled_proxy_or_reenabled_pac_means_we_no_longer_own_the_settings() {
        let dword = |data: &str| RegistryValue {
            kind: "REG_DWORD".into(),
            data: data.into(),
        };
        let server = RegistryValue {
            kind: "REG_SZ".into(),
            data: "127.0.0.1:7890".into(),
        };
        let on = dword("0x1");
        let off = dword("0x0");
        assert!(settings_match(
            7890,
            Some(&on),
            Some(&server),
            None,
            Some(&off)
        ));
        assert!(!settings_match(
            7890,
            Some(&off),
            Some(&server),
            None,
            Some(&off)
        ));
        assert!(!settings_match(
            7890,
            Some(&on),
            Some(&server),
            Some(&server),
            Some(&off)
        ));
        assert!(!settings_match(
            7890,
            Some(&on),
            Some(&server),
            None,
            Some(&on)
        ));
    }

    #[test]
    fn empty_pac_value_does_not_mean_auto_config_is_active() {
        let on = RegistryValue {
            kind: "REG_DWORD".into(),
            data: "0x1".into(),
        };
        let off = RegistryValue {
            kind: "REG_DWORD".into(),
            data: "0x0".into(),
        };
        let server = RegistryValue {
            kind: "REG_SZ".into(),
            data: "127.0.0.1:7890".into(),
        };
        for value in ["", " ", "\t"] {
            let pac = RegistryValue {
                kind: "REG_SZ".into(),
                data: value.into(),
            };
            assert!(
                settings_match(7890, Some(&on), Some(&server), Some(&pac), Some(&off)),
                "an empty PAC address must not disconnect a valid manual proxy"
            );
        }
    }

    #[test]
    fn missing_auto_detect_value_does_not_disconnect_an_unchanged_manual_proxy() {
        let on = RegistryValue {
            kind: "REG_DWORD".into(),
            data: "0x1".into(),
        };
        let server = RegistryValue {
            kind: "REG_SZ".into(),
            data: "http=127.0.0.1:7890;https=127.0.0.1:7890;socks=127.0.0.1:7890".into(),
        };
        // User capture: only AutoDetect disappeared after connection;
        // ProxyEnable, all three endpoints, and the absence of PAC were stable.
        assert!(settings_match(7890, Some(&on), Some(&server), None, None));
    }

    #[test]
    fn partial_takeover_keeps_new_endpoints_and_removes_dead_pinroute_endpoints() {
        let current = "http=127.0.0.1:7890;https=127.0.0.1:9090;socks=127.0.0.1:7890";
        assert_eq!(
            clean_taken_over_server(current, "", 7890).as_deref(),
            Some("https=127.0.0.1:9090")
        );
        assert_eq!(
            clean_taken_over_server(current, "192.0.2.1:8080", 7890).as_deref(),
            Some("http=192.0.2.1:8080;https=127.0.0.1:9090;socks=192.0.2.1:8080")
        );
        assert_eq!(
            clean_taken_over_server("127.0.0.1:9090", "192.0.2.1:8080", 7890),
            None
        );
        assert_eq!(
            clean_taken_over_server("127.0.0.1:7890", "", 7890).as_deref(),
            Some("")
        );
    }
}
