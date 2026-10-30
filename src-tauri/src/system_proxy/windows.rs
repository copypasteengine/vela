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

pub fn apply(port: u16, data_dir: &Path) -> Result<usize> {
    restore(data_dir)?;
    let backup = WindowsProxyBackup {
        version: 1,
        applied_port: port,
        proxy_enable: query_value("ProxyEnable")?,
        proxy_server: query_value("ProxyServer")?,
        auto_config_url: query_value("AutoConfigURL")?,
        auto_detect: query_value("AutoDetect")?,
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

fn query_value(name: &str) -> Result<Option<RegistryValue>> {
    let output = pinroute_runtime::background_command("reg")
        .args(["query", SETTINGS_KEY, "/v", name])
        .output()
        .context("无法读取 Windows 系统代理设置")?;
    if !output.status.success() {
        return Ok(None);
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some(name) {
            continue;
        }
        let Some(kind) = parts.next() else {
            continue;
        };
        if !kind.starts_with("REG_") {
            continue;
        }
        let data = parts.collect::<Vec<_>>().join(" ");
        return Ok(Some(RegistryValue {
            kind: kind.to_string(),
            data,
        }));
    }
    Ok(None)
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

fn verify_enabled(port: u16) -> Result<()> {
    let enabled =
        query_value("ProxyEnable")?.is_some_and(|value| parse_dword(&value.data).unwrap_or(0) != 0);
    if !enabled {
        bail!("Windows 系统代理没有正确启用");
    }
    let server = query_value("ProxyServer")?.map(|value| value.data);
    let expected = format!("{PROXY_HOST}:{port}");
    if !server.is_some_and(|value| value.contains(&expected)) {
        bail!("Windows 系统代理没有指向 PinRoute");
    }
    if query_value("AutoConfigURL")?.is_some() {
        bail!("Windows 自动代理配置没有被关闭");
    }
    Ok(())
}

fn restore_values(backup: &WindowsProxyBackup) -> Result<()> {
    restore_value("ProxyEnable", backup.proxy_enable.as_ref())?;
    restore_value("ProxyServer", backup.proxy_server.as_ref())?;
    restore_value("AutoConfigURL", backup.auto_config_url.as_ref())?;
    restore_value("AutoDetect", backup.auto_detect.as_ref())?;
    Ok(())
}

fn verify_restored(backup: &WindowsProxyBackup) -> Result<()> {
    for (name, expected) in [
        ("ProxyEnable", backup.proxy_enable.as_ref()),
        ("ProxyServer", backup.proxy_server.as_ref()),
        ("AutoConfigURL", backup.auto_config_url.as_ref()),
        ("AutoDetect", backup.auto_detect.as_ref()),
    ] {
        let current = query_value(name)?;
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
    if !status.success() && query_value(name)?.is_some() {
        bail!("删除 Windows 系统代理设置失败：{name}");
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
    fn parses_registry_dword() {
        assert_eq!(parse_dword("0x1"), Some(1));
        assert_eq!(parse_dword("0"), Some(0));
        assert_eq!(parse_dword("bad"), None);
    }
}
