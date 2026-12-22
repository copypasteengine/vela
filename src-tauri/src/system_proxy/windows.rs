use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const BACKUP_FILE: &str = "system-proxy-backup-windows.json";
const PROXY_HOST: &str = "127.0.0.1";
const SETTINGS_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryValue {
    kind: String,
    data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WindowsProxyBackup {
    version: u32,
    applied_port: u16,
    #[serde(default)]
    applied_bypass: Option<String>,
    #[serde(flatten)]
    original: ProxySettings,
    // Persist each intended write before touching the registry. None denotes
    // a legacy backup, whose complete takeover values are still recognized.
    #[serde(default)]
    applied: Option<Vec<SettingKey>>,
    // Keep the complete recovery snapshot until every write is verified. This
    // also makes partial cleanup of another client's mixed endpoints retryable.
    #[serde(default)]
    restoring: Option<RestorePlan>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProxySettings {
    proxy_enable: Option<RegistryValue>,
    proxy_server: Option<RegistryValue>,
    #[serde(default)]
    proxy_override: Option<RegistryValue>,
    auto_config_url: Option<RegistryValue>,
    auto_detect: Option<RegistryValue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum SettingKey {
    ProxyEnable,
    ProxyServer,
    ProxyOverride,
    AutoConfigURL,
    AutoDetect,
}

const CORE_MANAGED_KEYS: [SettingKey; 4] = [
    SettingKey::ProxyServer,
    SettingKey::AutoConfigURL,
    SettingKey::AutoDetect,
    // Enable manual mode only after every endpoint has been updated.
    SettingKey::ProxyEnable,
];

const MANAGED_KEYS: [SettingKey; 5] = [
    SettingKey::ProxyServer,
    SettingKey::ProxyOverride,
    SettingKey::AutoConfigURL,
    SettingKey::AutoDetect,
    // Enable manual mode only after every endpoint has been updated.
    SettingKey::ProxyEnable,
];

impl SettingKey {
    fn name(self) -> &'static str {
        match self {
            Self::ProxyEnable => "ProxyEnable",
            Self::ProxyServer => "ProxyServer",
            Self::ProxyOverride => "ProxyOverride",
            Self::AutoConfigURL => "AutoConfigURL",
            Self::AutoDetect => "AutoDetect",
        }
    }

    fn value(self, settings: &ProxySettings) -> &Option<RegistryValue> {
        match self {
            Self::ProxyEnable => &settings.proxy_enable,
            Self::ProxyServer => &settings.proxy_server,
            Self::ProxyOverride => &settings.proxy_override,
            Self::AutoConfigURL => &settings.auto_config_url,
            Self::AutoDetect => &settings.auto_detect,
        }
    }

    fn set(self, settings: &mut ProxySettings, value: Option<RegistryValue>) {
        *match self {
            Self::ProxyEnable => &mut settings.proxy_enable,
            Self::ProxyServer => &mut settings.proxy_server,
            Self::ProxyOverride => &mut settings.proxy_override,
            Self::AutoConfigURL => &mut settings.auto_config_url,
            Self::AutoDetect => &mut settings.auto_detect,
        } = value;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RestorePlan {
    before: ProxySettings,
    after: ProxySettings,
    // Set when ProxyEnable was turned off before endpoints were rewritten.
    // A retry must accept that temporary state and restore `after` fully.
    #[serde(default)]
    disabled_first: bool,
}

#[allow(dead_code)]
pub fn apply(port: u16, data_dir: &Path) -> Result<usize> {
    apply_with_bypass(
        port,
        &super::bypass::SystemProxyBypassPreferences::default(),
        data_dir,
    )
}

pub fn apply_with_bypass(
    port: u16,
    bypass: &super::bypass::SystemProxyBypassPreferences,
    data_dir: &Path,
) -> Result<usize> {
    anyhow::ensure!(port != 0, "系统代理端口无效");
    restore(data_dir)?;
    let mut backup = WindowsProxyBackup {
        version: 3,
        applied_port: port,
        applied_bypass: bypass.windows_override(),
        original: sanitize_original_settings(
            query_settings()?,
            port,
            crate::local_core::port_is_closed,
        ),
        applied: Some(Vec::new()),
        restoring: None,
    };
    write_backup(data_dir, &backup)?;

    let result = apply_values(
        &mut backup,
        |backup| write_backup(data_dir, backup),
        restore_value,
    )
    .and_then(|_| verify_enabled(port));
    if let Err(error) = result {
        // Reload the durable journal: a failed journal write must not be
        // mistaken for a registry mutation that actually happened.
        return Err(match restore(data_dir) {
            Ok(_) => error,
            Err(restore_error) => anyhow!("{error}；恢复原代理设置失败：{restore_error}"),
        });
    }
    refresh_wininet();
    Ok(1)
}

pub fn update_bypass(
    port: u16,
    bypass: &super::bypass::SystemProxyBypassPreferences,
    data_dir: &Path,
) -> Result<usize> {
    anyhow::ensure!(port != 0, "系统代理端口无效");
    let path = backup_path(data_dir);
    let Ok(bytes) = std::fs::read(&path) else {
        return apply_with_bypass(port, bypass, data_dir);
    };
    let mut backup: WindowsProxyBackup =
        serde_json::from_slice(&bytes).context("解析 Windows 系统代理备份失败")?;
    if backup.applied_port != port {
        return apply_with_bypass(port, bypass, data_dir);
    }
    let next_override = bypass.windows_override();
    let prev_override = backup.applied_bypass.clone();
    backup.version = backup.version.max(3);
    backup.applied_bypass = next_override.clone();
    let applied = backup.applied.get_or_insert_with(Vec::new);
    if !applied.contains(&SettingKey::ProxyOverride) {
        applied.push(SettingKey::ProxyOverride);
    }
    write_backup(data_dir, &backup)?;
    let intended = intended_value_for(
        SettingKey::ProxyOverride,
        backup.applied_port,
        next_override.as_deref(),
    );
    if let Err(error) = restore_value(SettingKey::ProxyOverride.name(), intended.as_ref()) {
        backup.applied_bypass = prev_override;
        let _ = write_backup(data_dir, &backup);
        return Err(error);
    }
    refresh_wininet();
    Ok(1)
}

pub fn restore(data_dir: &Path) -> Result<usize> {
    let path = backup_path(data_dir);
    if !path.exists() {
        let cleaned = cleanup_orphaned_vela_proxy(
            query_settings,
            restore_value,
            crate::local_core::port_is_closed,
        )?;
        if cleaned {
            refresh_wininet();
        }
        return Ok(usize::from(cleaned));
    }
    let bytes = std::fs::read(&path)
        .with_context(|| format!("读取系统代理备份失败：{}", path.display()))?;
    let mut backup: WindowsProxyBackup =
        serde_json::from_slice(&bytes).context("解析 Windows 系统代理备份失败")?;
    anyhow::ensure!(
        matches!(backup.version, 1 | 2 | 3)
            && backup.applied_port != 0
            && (backup.version == 1 || backup.applied.is_some()),
        "Windows 系统代理备份版本或端口无效"
    );
    let restored = restore_owned_values(
        &mut backup,
        query_settings,
        |backup| write_backup(data_dir, backup),
        restore_value,
    )?;
    refresh_wininet();
    std::fs::remove_file(&path)
        .with_context(|| format!("删除系统代理备份失败：{}", path.display()))?;
    Ok(usize::from(restored))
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
    let output = vela_runtime::background_command("reg")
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
            "proxyoverride" => settings.proxy_override = value,
            "autoconfigurl" => settings.auto_config_url = value,
            "autodetect" => settings.auto_detect = value,
            _ => {}
        }
    }
    settings
}

fn intended_value(key: SettingKey, port: u16) -> Option<RegistryValue> {
    intended_value_for(key, port, None)
}

fn intended_value_for(
    key: SettingKey,
    port: u16,
    bypass: Option<&str>,
) -> Option<RegistryValue> {
    let (kind, data) = match key {
        SettingKey::ProxyEnable => ("REG_DWORD", "0x1".into()),
        SettingKey::ProxyServer => (
            "REG_SZ",
            format!("http={PROXY_HOST}:{port};https={PROXY_HOST}:{port};socks={PROXY_HOST}:{port}"),
        ),
        SettingKey::ProxyOverride => {
            return bypass.map(|value| RegistryValue {
                kind: "REG_SZ".into(),
                data: value.to_string(),
            });
        }
        SettingKey::AutoConfigURL => return None,
        SettingKey::AutoDetect => ("REG_DWORD", "0x0".into()),
    };
    Some(RegistryValue {
        kind: kind.into(),
        data,
    })
}

fn matches_intended(
    key: SettingKey,
    value: &Option<RegistryValue>,
    port: u16,
    bypass: Option<&str>,
) -> bool {
    match key {
        SettingKey::ProxyEnable => values_equal(value, &intended_value(key, port)),
        SettingKey::ProxyServer => value
            .as_ref()
            .is_some_and(|value| value.kind == "REG_SZ" && server_matches(&value.data, port)),
        SettingKey::ProxyOverride => {
            values_equal(value, &intended_value_for(key, port, bypass))
        }
        SettingKey::AutoConfigURL => value
            .as_ref()
            .is_none_or(|value| value.kind == "REG_SZ" && value.data.trim().is_empty()),
        SettingKey::AutoDetect => {
            value.is_none() || values_equal(value, &intended_value(key, port))
        }
    }
}

fn apply_values(
    backup: &mut WindowsProxyBackup,
    mut save: impl FnMut(&WindowsProxyBackup) -> Result<()>,
    mut set: impl FnMut(&str, Option<&RegistryValue>) -> Result<()>,
) -> Result<()> {
    for key in MANAGED_KEYS {
        backup.applied.get_or_insert_with(Vec::new).push(key);
        save(backup)?;
        set(
            key.name(),
            intended_value_for(key, backup.applied_port, backup.applied_bypass.as_deref())
                .as_ref(),
        )?;
    }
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

#[cfg(test)]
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

fn is_vela_signature_server(server: &str) -> Option<u16> {
    let mut schemes = std::collections::HashSet::new();
    let mut port: Option<u16> = None;
    for entry in server
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let (scheme, endpoint) = entry.split_once('=')?;
        let scheme = scheme.trim().to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https" | "socks") || !schemes.insert(scheme) {
            return None;
        }
        let port_str = endpoint.trim().strip_prefix(&format!("{PROXY_HOST}:"))?;
        if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let parsed = port_str.parse::<u16>().ok().filter(|p| *p != 0)?;
        if let Some(prev) = port {
            if prev != parsed {
                return None;
            }
        } else {
            port = Some(parsed);
        }
    }
    (schemes.len() == 3).then_some(port).flatten()
}

fn sanitize_original_settings(
    mut original: ProxySettings,
    target_port: u16,
    is_port_closed: impl Fn(u16) -> bool,
) -> ProxySettings {
    if let Some(stale_port) = original
        .proxy_server
        .as_ref()
        .filter(|value| value.kind == "REG_SZ")
        .and_then(|value| is_vela_signature_server(&value.data))
    {
        let enabled = original
            .proxy_enable
            .as_ref()
            .is_some_and(|value| parse_dword(&value.data) == Some(1));
        if !enabled || stale_port == target_port || is_port_closed(stale_port) {
            original.proxy_server = None;
            if enabled {
                original.proxy_enable = Some(RegistryValue {
                    kind: "REG_DWORD".into(),
                    data: "0x0".into(),
                });
            }
        }
    }
    original
}

fn cleanup_orphaned_vela_proxy(
    mut query: impl FnMut() -> Result<ProxySettings>,
    mut set: impl FnMut(&str, Option<&RegistryValue>) -> Result<()>,
    is_port_closed: impl Fn(u16) -> bool,
) -> Result<bool> {
    let current = query()?;
    let Some(port) = current
        .proxy_server
        .as_ref()
        .filter(|value| value.kind == "REG_SZ")
        .and_then(|value| is_vela_signature_server(&value.data))
    else {
        return Ok(false);
    };
    if !is_port_closed(port) {
        return Ok(false);
    }
    let was_enabled = current
        .proxy_enable
        .as_ref()
        .is_some_and(|value| parse_dword(&value.data) == Some(1));
    let disabled = RegistryValue {
        kind: "REG_DWORD".into(),
        data: "0x0".into(),
    };
    if was_enabled {
        set(SettingKey::ProxyEnable.name(), Some(&disabled))?;
    }
    set(SettingKey::ProxyServer.name(), None)?;
    let verified = query()?;
    anyhow::ensure!(
        verified.proxy_server.is_none(),
        "清理残留 Vela 系统代理失败：ProxyServer"
    );
    if was_enabled {
        anyhow::ensure!(
            verified
                .proxy_enable
                .as_ref()
                .is_none_or(|value| parse_dword(&value.data) != Some(1)),
            "清理残留 Vela 系统代理失败：ProxyEnable"
        );
    }
    Ok(true)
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

fn values_equal(left: &Option<RegistryValue>, right: &Option<RegistryValue>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) if left.kind == "REG_DWORD" && right.kind == "REG_DWORD" => {
            parse_dword(&left.data).is_some_and(|value| Some(value) == parse_dword(&right.data))
        }
        _ => left == right,
    }
}

fn recovery_compatible(plan: &RestorePlan, current: &ProxySettings) -> bool {
    MANAGED_KEYS.iter().all(|key| {
        values_equal(key.value(current), key.value(&plan.before))
            || values_equal(key.value(current), key.value(&plan.after))
            || (plan.disabled_first
                && *key == SettingKey::ProxyEnable
                && key
                    .value(current)
                    .as_ref()
                    .is_some_and(|value| parse_dword(&value.data) == Some(0)))
    })
}

fn restore_plan(backup: &WindowsProxyBackup, current: &ProxySettings) -> RestorePlan {
    let recorded = |key| {
        backup
            .applied
            .as_ref()
            .is_none_or(|keys| keys.contains(&key))
    };
    // Treat ProxyOverride independently so legacy v1/v2 backups or manual user bypass
    // edits never trigger third-party takeover mode and drop original AutoConfigURL/AutoDetect.
    let compatible = CORE_MANAGED_KEYS.iter().all(|key| {
        values_equal(key.value(current), key.value(&backup.original))
            || (recorded(*key)
                && matches_intended(
                    *key,
                    key.value(current),
                    backup.applied_port,
                    backup.applied_bypass.as_deref(),
                ))
    });
    let mut after = current.clone();
    if compatible {
        for key in CORE_MANAGED_KEYS.into_iter().filter(|key| recorded(*key)) {
            key.set(&mut after, key.value(&backup.original).clone());
        }
        if (backup.version >= 3 || backup.applied_bypass.is_some())
            && recorded(SettingKey::ProxyOverride)
            && (values_equal(
                &current.proxy_override,
                &backup.original.proxy_override,
            ) || matches_intended(
                SettingKey::ProxyOverride,
                &current.proxy_override,
                backup.applied_port,
                backup.applied_bypass.as_deref(),
            ))
        {
            after.proxy_override = backup.original.proxy_override.clone();
        }
    } else if let Some(server) = &current.proxy_server {
        // Another client/user took over. Leave its global settings alone, but
        // replace any remaining Vela endpoints before stopping our listener.
        let previous_enabled = backup
            .original
            .proxy_enable
            .as_ref()
            .is_some_and(|value| parse_dword(&value.data) == Some(1));
        let previous = backup
            .original
            .proxy_server
            .as_ref()
            .filter(|_| previous_enabled)
            .map(|value| value.data.as_str())
            .unwrap_or_default();
        if let Some(cleaned) = clean_taken_over_server(&server.data, previous, backup.applied_port)
        {
            if cleaned.is_empty() {
                after.proxy_server = None;
                after.proxy_enable = Some(RegistryValue {
                    kind: "REG_DWORD".into(),
                    data: "0x0".into(),
                });
                if (backup.version >= 3 || backup.applied_bypass.is_some())
                    && recorded(SettingKey::ProxyOverride)
                    && (values_equal(
                        &current.proxy_override,
                        &backup.original.proxy_override,
                    ) || matches_intended(
                        SettingKey::ProxyOverride,
                        &current.proxy_override,
                        backup.applied_port,
                        backup.applied_bypass.as_deref(),
                    ))
                {
                    after.proxy_override = backup.original.proxy_override.clone();
                }
            } else {
                after.proxy_server = Some(RegistryValue {
                    kind: "REG_SZ".into(),
                    data: cleaned,
                });
            }
        }
    }
    RestorePlan {
        before: current.clone(),
        after,
        disabled_first: false,
    }
}

fn restore_owned_values(
    backup: &mut WindowsProxyBackup,
    mut query: impl FnMut() -> Result<ProxySettings>,
    mut save: impl FnMut(&WindowsProxyBackup) -> Result<()>,
    mut set: impl FnMut(&str, Option<&RegistryValue>) -> Result<()>,
) -> Result<bool> {
    let current = query()?;
    let mut plan = backup
        .restoring
        .as_ref()
        .filter(|plan| recovery_compatible(plan, &current))
        .cloned()
        .unwrap_or_else(|| restore_plan(backup, &current));
    let current_enabled = current
        .proxy_enable
        .as_ref()
        .is_some_and(|value| parse_dword(&value.data) == Some(1));
    let endpoint_change = [
        SettingKey::ProxyServer,
        SettingKey::ProxyOverride,
        SettingKey::AutoConfigURL,
        SettingKey::AutoDetect,
    ]
    .iter()
    .any(|key| !values_equal(key.value(&current), key.value(&plan.after)));
    if current_enabled && endpoint_change {
        plan.disabled_first = true;
    }
    let disabled_first = plan.disabled_first && current_enabled;
    backup.restoring = Some(plan.clone());
    // This journal stays on disk after a failed write, failed verification, or
    // process interruption, including when some earlier fields are restored.
    save(backup)?;
    let mut restored = false;
    if disabled_first {
        // Disable before touching endpoints; the loop restores ProxyEnable
        // last because it is the final entry in MANAGED_KEYS.
        set(
            "ProxyEnable",
            intended_value(SettingKey::AutoDetect, 0).as_ref(),
        )?;
        restored = true;
    }
    for key in MANAGED_KEYS {
        if disabled_first && key == SettingKey::ProxyEnable {
            set(key.name(), key.value(&plan.after).as_ref())?;
            restored = true;
            continue;
        }
        if !values_equal(key.value(&current), key.value(&plan.after)) {
            set(key.name(), key.value(&plan.after).as_ref())?;
            restored = true;
        }
    }
    let verified = query()?;
    for key in MANAGED_KEYS {
        if !values_equal(key.value(&verified), key.value(&plan.after)) {
            bail!("Windows 系统代理设置没有完全恢复：{}", key.name());
        }
    }
    Ok(restored)
}

fn restore_value(name: &str, value: Option<&RegistryValue>) -> Result<()> {
    match value {
        Some(value) => set_raw(name, &value.kind, &value.data),
        None => delete_value(name),
    }
}

fn set_raw(name: &str, kind: &str, value: &str) -> Result<()> {
    let status = vela_runtime::background_command("reg")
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
    let status = vela_runtime::background_command("reg")
        .args(["delete", SETTINGS_KEY, "/v", name, "/f"])
        .status()
        .context("无法删除 Windows 系统代理设置")?;
    if !status.success() {
        let current = query_settings()?;
        let remaining = match name {
            "ProxyEnable" => current.proxy_enable,
            "ProxyServer" => current.proxy_server,
            "ProxyOverride" => current.proxy_override,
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

#[cfg(target_os = "windows")]
fn refresh_wininet() {
    #[link(name = "wininet")]
    unsafe extern "system" {
        fn InternetSetOptionW(
            h_internet: *mut std::ffi::c_void,
            dw_option: u32,
            lp_buffer: *const std::ffi::c_void,
            dw_buffer_length: u32,
        ) -> i32;
    }
    const INTERNET_OPTION_REFRESH: u32 = 37;
    const INTERNET_OPTION_SETTINGS_CHANGED: u32 = 39;
    unsafe {
        let _ = InternetSetOptionW(
            std::ptr::null_mut(),
            INTERNET_OPTION_SETTINGS_CHANGED,
            std::ptr::null(),
            0,
        );
        let _ = InternetSetOptionW(
            std::ptr::null_mut(),
            INTERNET_OPTION_REFRESH,
            std::ptr::null(),
            0,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn refresh_wininet() {}

#[cfg(test)]
mod tests {
    use super::*;

    use std::cell::RefCell;

    fn original_settings() -> ProxySettings {
        parse_settings(
            "ProxyEnable REG_DWORD 0x0\nProxyServer REG_SZ 192.0.2.1:8888\nAutoConfigURL REG_SZ https://pac.example/proxy.pac\nAutoDetect REG_DWORD 0x1",
        )
    }

    fn backup() -> WindowsProxyBackup {
        WindowsProxyBackup {
            version: 3,
            applied_port: 7890,
            applied_bypass: Some("localhost;127.*;*.local;<local>".into()),
            original: original_settings(),
            applied: Some(Vec::new()),
            restoring: None,
        }
    }

    fn set_memory(state: &RefCell<ProxySettings>, name: &str, value: Option<&RegistryValue>) {
        MANAGED_KEYS
            .into_iter()
            .find(|key| key.name() == name)
            .unwrap()
            .set(&mut state.borrow_mut(), value.cloned());
    }

    fn assert_settings_equal(left: &ProxySettings, right: &ProxySettings) {
        for key in MANAGED_KEYS {
            assert!(
                values_equal(key.value(left), key.value(right)),
                "{}: {left:?} != {right:?}",
                key.name()
            );
        }
    }

    fn fully_applied(backup: &mut WindowsProxyBackup) -> RefCell<ProxySettings> {
        let state = RefCell::new(backup.original.clone());
        apply_values(
            backup,
            |_| Ok(()),
            |name, value| {
                set_memory(&state, name, value);
                Ok(())
            },
        )
        .unwrap();
        state
    }

    #[test]
    fn recovers_every_interrupted_apply_without_enabling_the_previous_disabled_proxy() {
        for failure in 0..MANAGED_KEYS.len() {
            for failed_after_write in [false, true] {
                let mut backup = backup();
                let durable = RefCell::new(backup.clone());
                let state = RefCell::new(backup.original.clone());
                let mut writes = 0;
                assert!(
                    apply_values(
                        &mut backup,
                        |value| {
                            *durable.borrow_mut() = value.clone();
                            Ok(())
                        },
                        |name, value| {
                            let fail = writes == failure;
                            writes += 1;
                            if !fail || failed_after_write {
                                set_memory(&state, name, value);
                            }
                            anyhow::ensure!(!fail, "interrupted apply");
                            Ok(())
                        }
                    )
                    .is_err()
                );
                let mut reloaded = durable.into_inner();
                restore_owned_values(
                    &mut reloaded,
                    || Ok(state.borrow().clone()),
                    |_| Ok(()),
                    |name, value| {
                        set_memory(&state, name, value);
                        Ok(())
                    },
                )
                .unwrap();
                assert_settings_equal(&state.borrow(), &original_settings());
            }
        }
    }

    #[test]
    fn journal_failure_never_mutates_the_unrecorded_setting() {
        for failure in 0..MANAGED_KEYS.len() {
            let mut backup = backup();
            let durable = RefCell::new(backup.clone());
            let state = RefCell::new(backup.original.clone());
            let mut saves = 0;
            assert!(
                apply_values(
                    &mut backup,
                    |value| {
                        let fail = saves == failure;
                        saves += 1;
                        anyhow::ensure!(!fail, "journal unavailable");
                        *durable.borrow_mut() = value.clone();
                        Ok(())
                    },
                    |name, value| {
                        set_memory(&state, name, value);
                        Ok(())
                    }
                )
                .is_err()
            );
            let mut reloaded = durable.into_inner();
            restore_owned_values(
                &mut reloaded,
                || Ok(state.borrow().clone()),
                |_| Ok(()),
                |name, value| {
                    set_memory(&state, name, value);
                    Ok(())
                },
            )
            .unwrap();
            assert_settings_equal(&state.borrow(), &original_settings());
        }
    }

    #[test]
    fn recovery_is_retryable_after_each_partial_restore_including_legacy_backups() {
        for legacy in [false, true] {
            for failure in 0..MANAGED_KEYS.len() {
                let mut backup = backup();
                let state = fully_applied(&mut backup);
                if legacy {
                    backup.version = 1;
                    backup.applied = None;
                }
                let durable = RefCell::new(backup.clone());
                let mut writes = 0;
                assert!(
                    restore_owned_values(
                        &mut backup,
                        || Ok(state.borrow().clone()),
                        |value| {
                            *durable.borrow_mut() = value.clone();
                            Ok(())
                        },
                        |name, value| {
                            set_memory(&state, name, value);
                            let fail = writes == failure;
                            writes += 1;
                            anyhow::ensure!(!fail, "interrupted restore");
                            Ok(())
                        }
                    )
                    .is_err()
                );
                // Deserialize exactly the state that would survive a restart.
                let mut reloaded =
                    serde_json::from_slice(&serde_json::to_vec(&*durable.borrow()).unwrap())
                        .unwrap();
                restore_owned_values(
                    &mut reloaded,
                    || Ok(state.borrow().clone()),
                    |_| Ok(()),
                    |name, value| {
                        set_memory(&state, name, value);
                        Ok(())
                    },
                )
                .unwrap();
                assert_settings_equal(&state.borrow(), &original_settings());
            }
        }
    }

    #[test]
    fn restores_old_backups_interrupted_before_pac_and_auto_detect_recovery() {
        let mut backup = backup();
        let state = fully_applied(&mut backup);
        backup.version = 1;
        backup.applied = None;
        state.borrow_mut().proxy_enable = backup.original.proxy_enable.clone();
        state.borrow_mut().proxy_server = backup.original.proxy_server.clone();
        restore_owned_values(
            &mut backup,
            || Ok(state.borrow().clone()),
            |_| Ok(()),
            |name, value| {
                set_memory(&state, name, value);
                Ok(())
            },
        )
        .unwrap();
        assert_settings_equal(&state.borrow(), &original_settings());
    }

    #[test]
    fn optional_registry_normalization_does_not_prevent_restoring_original_pac() {
        let mut backup = backup();
        let state = fully_applied(&mut backup);
        state.borrow_mut().proxy_server.as_mut().unwrap().data = "127.0.0.1:7890".into();
        state.borrow_mut().auto_detect = None;
        state.borrow_mut().auto_config_url = Some(RegistryValue {
            kind: "REG_SZ".into(),
            data: String::new(),
        });
        restore_owned_values(
            &mut backup,
            || Ok(state.borrow().clone()),
            |_| Ok(()),
            |name, value| {
                set_memory(&state, name, value);
                Ok(())
            },
        )
        .unwrap();
        assert_settings_equal(&state.borrow(), &original_settings());
    }

    #[test]
    fn successful_command_without_the_expected_registry_change_keeps_recovery_retryable() {
        let mut backup = backup();
        let state = fully_applied(&mut backup);
        let durable = RefCell::new(backup.clone());
        assert!(
            restore_owned_values(
                &mut backup,
                || Ok(state.borrow().clone()),
                |value| {
                    *durable.borrow_mut() = value.clone();
                    Ok(())
                },
                |_, _| Ok(())
            )
            .is_err()
        );
        let mut reloaded = durable.into_inner();
        assert!(reloaded.restoring.is_some());
        restore_owned_values(
            &mut reloaded,
            || Ok(state.borrow().clone()),
            |_| Ok(()),
            |name, value| {
                set_memory(&state, name, value);
                Ok(())
            },
        )
        .unwrap();
        assert_settings_equal(&state.borrow(), &original_settings());
    }

    #[test]
    fn third_party_takeover_preserves_new_settings_and_partial_cleanup_is_retryable() {
        for mixed_endpoint in [false, true] {
            let mut backup = backup();
            let state = fully_applied(&mut backup);
            let foreign_pac = RegistryValue {
                kind: "REG_SZ".into(),
                data: "https://other.example/pac".into(),
            };
            state.borrow_mut().auto_config_url = Some(foreign_pac.clone());
            if mixed_endpoint {
                state.borrow_mut().proxy_server.as_mut().unwrap().data =
                    "http=127.0.0.1:7890;https=127.0.0.1:9090;socks=127.0.0.1:7890".into();
            }
            let durable = RefCell::new(backup.clone());
            assert!(
                restore_owned_values(
                    &mut backup,
                    || Ok(state.borrow().clone()),
                    |value| {
                        *durable.borrow_mut() = value.clone();
                        Ok(())
                    },
                    |name, value| {
                        set_memory(&state, name, value);
                        bail!("interrupted cleanup")
                    }
                )
                .is_err()
            );
            let mut reloaded = durable.into_inner();
            restore_owned_values(
                &mut reloaded,
                || Ok(state.borrow().clone()),
                |_| Ok(()),
                |name, value| {
                    set_memory(&state, name, value);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(state.borrow().auto_config_url, Some(foreign_pac));
            if mixed_endpoint {
                assert_eq!(
                    state.borrow().proxy_server.as_ref().unwrap().data,
                    "https=127.0.0.1:9090"
                );
                assert_eq!(
                    parse_dword(&state.borrow().proxy_enable.as_ref().unwrap().data),
                    Some(1)
                );
            } else {
                assert!(state.borrow().proxy_server.is_none());
                assert_eq!(
                    parse_dword(&state.borrow().proxy_enable.as_ref().unwrap().data),
                    Some(0)
                );
            }
        }
    }

    #[test]
    fn foreign_changes_after_interrupted_recovery_invalidate_the_old_plan() {
        let mut backup = backup();
        let state = fully_applied(&mut backup);
        assert!(
            restore_owned_values(
                &mut backup,
                || Ok(state.borrow().clone()),
                |_| Ok(()),
                |name, value| {
                    set_memory(&state, name, value);
                    bail!("interrupted restore")
                }
            )
            .is_err()
        );
        let foreign = parse_settings(
            "ProxyEnable REG_DWORD 0x1\nProxyServer REG_SZ 127.0.0.1:9090\nAutoConfigURL REG_SZ https://other.example/pac\nAutoDetect REG_DWORD 0x1",
        );
        *state.borrow_mut() = foreign.clone();
        restore_owned_values(
            &mut backup,
            || Ok(state.borrow().clone()),
            |_| Ok(()),
            |_, _| bail!("must preserve foreign settings"),
        )
        .unwrap();
        assert_settings_equal(&state.borrow(), &foreign);
    }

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
    fn partial_takeover_keeps_new_endpoints_and_removes_dead_vela_endpoints() {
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

    #[test]
    fn legacy_v2_backup_and_manual_bypass_edits_still_restore_original_pac() {
        let mut original = original_settings();
        original.proxy_override = Some(RegistryValue {
            kind: "REG_SZ".into(),
            data: "corp.local;<local>".into(),
        });
        let mut legacy_v2 = WindowsProxyBackup {
            version: 2,
            applied_port: 7890,
            applied_bypass: None,
            original: original.clone(),
            applied: Some(CORE_MANAGED_KEYS.to_vec()),
            restoring: None,
        };
        let state = RefCell::new(ProxySettings {
            proxy_enable: intended_value(SettingKey::ProxyEnable, 7890),
            proxy_server: intended_value(SettingKey::ProxyServer, 7890),
            proxy_override: Some(RegistryValue {
                kind: "REG_SZ".into(),
                data: "corp.local;extra.internal;<local>".into(),
            }),
            auto_config_url: None,
            auto_detect: intended_value(SettingKey::AutoDetect, 7890),
        });
        restore_owned_values(
            &mut legacy_v2,
            || Ok(state.borrow().clone()),
            |_| Ok(()),
            |name, value| {
                set_memory(&state, name, value);
                Ok(())
            },
        )
        .unwrap();
        let after = state.borrow();
        assert_eq!(after.auto_config_url, original.auto_config_url);
        assert_eq!(after.auto_detect, original.auto_detect);
        assert_eq!(after.proxy_server, original.proxy_server);
        assert_eq!(after.proxy_enable, original.proxy_enable);
        assert_eq!(
            after.proxy_override.as_ref().map(|v| v.data.as_str()),
            Some("corp.local;extra.internal;<local>")
        );
    }

    #[test]
    fn sanitizes_self_poisoned_original_settings_without_touching_third_party_proxies() {
        let dead_enabled = parse_settings(
            "ProxyEnable REG_DWORD 0x1\nProxyServer REG_SZ http=127.0.0.1:7890;https=127.0.0.1:7890;socks=127.0.0.1:7890",
        );
        let sanitized = sanitize_original_settings(dead_enabled, 7890, |_| false);
        assert!(sanitized.proxy_server.is_none());
        assert_eq!(
            parse_dword(&sanitized.proxy_enable.unwrap().data),
            Some(0)
        );

        let dead_disabled = parse_settings(
            "ProxyEnable REG_DWORD 0x0\nProxyServer REG_SZ http=127.0.0.1:7891;https=127.0.0.1:7891;socks=127.0.0.1:7891",
        );
        let sanitized = sanitize_original_settings(dead_disabled, 7890, |_| false);
        assert!(sanitized.proxy_server.is_none());
        assert_eq!(
            parse_dword(&sanitized.proxy_enable.unwrap().data),
            Some(0)
        );

        let live_other_port = parse_settings(
            "ProxyEnable REG_DWORD 0x1\nProxyServer REG_SZ http=127.0.0.1:9090;https=127.0.0.1:9090;socks=127.0.0.1:9090",
        );
        let kept = sanitize_original_settings(live_other_port, 7890, |_| false);
        assert!(kept.proxy_server.is_some());
        assert_eq!(parse_dword(&kept.proxy_enable.unwrap().data), Some(1));

        let closed_other_port = parse_settings(
            "ProxyEnable REG_DWORD 0x1\nProxyServer REG_SZ http=127.0.0.1:9090;https=127.0.0.1:9090;socks=127.0.0.1:9090",
        );
        let cleared = sanitize_original_settings(closed_other_port, 7890, |port| port == 9090);
        assert!(cleared.proxy_server.is_none());
        assert_eq!(parse_dword(&cleared.proxy_enable.unwrap().data), Some(0));

        let third_party = parse_settings(
            "ProxyEnable REG_DWORD 0x1\nProxyServer REG_SZ 127.0.0.1:7890",
        );
        let kept_third = sanitize_original_settings(third_party, 7890, |_| true);
        assert_eq!(
            kept_third.proxy_server.as_ref().map(|v| v.data.as_str()),
            Some("127.0.0.1:7890")
        );
    }

    #[test]
    fn cleans_orphaned_dead_vela_proxy_only_when_port_is_closed() {
        let orphan_enabled = RefCell::new(parse_settings(
            "ProxyEnable REG_DWORD 0x1\nProxyServer REG_SZ http=127.0.0.1:7890;https=127.0.0.1:7890;socks=127.0.0.1:7890",
        ));
        assert!(
            !cleanup_orphaned_vela_proxy(
                || Ok(orphan_enabled.borrow().clone()),
                |name, value| {
                    set_memory(&orphan_enabled, name, value);
                    Ok(())
                },
                |_| false,
            )
            .unwrap()
        );
        assert!(orphan_enabled.borrow().proxy_server.is_some());

        assert!(
            cleanup_orphaned_vela_proxy(
                || Ok(orphan_enabled.borrow().clone()),
                |name, value| {
                    set_memory(&orphan_enabled, name, value);
                    Ok(())
                },
                |port| port == 7890,
            )
            .unwrap()
        );
        assert!(orphan_enabled.borrow().proxy_server.is_none());
        assert_eq!(
            parse_dword(&orphan_enabled.borrow().proxy_enable.as_ref().unwrap().data),
            Some(0)
        );

        let orphan_disabled = RefCell::new(parse_settings(
            "ProxyEnable REG_DWORD 0x0\nProxyServer REG_SZ http=127.0.0.1:7890;https=127.0.0.1:7890;socks=127.0.0.1:7890",
        ));
        assert!(
            cleanup_orphaned_vela_proxy(
                || Ok(orphan_disabled.borrow().clone()),
                |name, value| {
                    set_memory(&orphan_disabled, name, value);
                    Ok(())
                },
                |port| port == 7890,
            )
            .unwrap()
        );
        assert!(orphan_disabled.borrow().proxy_server.is_none());

        let foreign = RefCell::new(parse_settings(
            "ProxyEnable REG_DWORD 0x1\nProxyServer REG_SZ 127.0.0.1:7890",
        ));
        assert!(
            !cleanup_orphaned_vela_proxy(
                || Ok(foreign.borrow().clone()),
                |name, value| {
                    set_memory(&foreign, name, value);
                    Ok(())
                },
                |_| true,
            )
            .unwrap()
        );
        assert!(foreign.borrow().proxy_server.is_some());
    }

    #[test]
    fn takeover_restore_clears_vela_proxy_override_when_endpoints_are_emptied() {
        let mut original = original_settings();
        original.auto_detect = Some(RegistryValue {
            kind: "REG_DWORD".into(),
            data: "0x0".into(),
        });
        original.proxy_override = Some(RegistryValue {
            kind: "REG_SZ".into(),
            data: "corp.local;<local>".into(),
        });
        let mut backup = WindowsProxyBackup {
            version: 3,
            applied_port: 7890,
            applied_bypass: Some("localhost;127.*;<local>".into()),
            original: original.clone(),
            applied: Some(MANAGED_KEYS.to_vec()),
            restoring: None,
        };
        let state = fully_applied(&mut backup);
        // Simulate Windows flipping AutoDetect on NIC toggle.
        state.borrow_mut().auto_detect = Some(RegistryValue {
            kind: "REG_DWORD".into(),
            data: "0x1".into(),
        });
        restore_owned_values(
            &mut backup,
            || Ok(state.borrow().clone()),
            |_| Ok(()),
            |name, value| {
                set_memory(&state, name, value);
                Ok(())
            },
        )
        .unwrap();
        let after = state.borrow();
        assert!(after.proxy_server.is_none());
        assert_eq!(parse_dword(&after.proxy_enable.as_ref().unwrap().data), Some(0));
        assert_eq!(after.proxy_override, original.proxy_override);
    }
}
