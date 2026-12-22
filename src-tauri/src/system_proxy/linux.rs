use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const BACKUP_FILE: &str = "system-proxy-backup-linux.json";
const PROXY_HOST: &str = "127.0.0.1";
const PROXY_SCHEMA: &str = "org.gnome.system.proxy";

const LEGACY_MANAGED_KEYS: [(&str, &str); 9] = [
    ("org.gnome.system.proxy.http", "host"),
    ("org.gnome.system.proxy.http", "port"),
    ("org.gnome.system.proxy.https", "host"),
    ("org.gnome.system.proxy.https", "port"),
    ("org.gnome.system.proxy.socks", "host"),
    ("org.gnome.system.proxy.socks", "port"),
    ("org.gnome.system.proxy.http", "enabled"),
    (PROXY_SCHEMA, "use-same-proxy"),
    // Enable the global manual mode only after endpoints are in place.
    (PROXY_SCHEMA, "mode"),
];

const MANAGED_KEYS: [(&str, &str); 10] = [
    ("org.gnome.system.proxy.http", "host"),
    ("org.gnome.system.proxy.http", "port"),
    ("org.gnome.system.proxy.https", "host"),
    ("org.gnome.system.proxy.https", "port"),
    ("org.gnome.system.proxy.socks", "host"),
    ("org.gnome.system.proxy.socks", "port"),
    ("org.gnome.system.proxy.http", "enabled"),
    (PROXY_SCHEMA, "use-same-proxy"),
    (PROXY_SCHEMA, "ignore-hosts"),
    // Enable the global manual mode only after endpoints are in place.
    (PROXY_SCHEMA, "mode"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingValue {
    schema: String,
    key: String,
    value: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LinuxProxyBackup {
    version: u32,
    applied_port: u16,
    #[serde(default)]
    applied_ignore_hosts: Option<String>,
    settings: Vec<SettingValue>,
    // Write-ahead record: persist each intended value before invoking gsettings.
    // None keeps recovery compatible with backups made by older versions.
    #[serde(default)]
    applied: Option<Vec<SettingValue>>,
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
    ensure_supported()?;
    restore(data_dir)?;
    let ignore_hosts = bypass.linux_ignore_hosts_gvariant();
    let mut backup = LinuxProxyBackup {
        version: 3,
        applied_port: port,
        applied_ignore_hosts: Some(ignore_hosts),
        applied: Some(Vec::new()),
        settings: MANAGED_KEYS
            .iter()
            .map(|(schema, key)| {
                Ok(SettingValue {
                    schema: (*schema).to_string(),
                    key: (*key).to_string(),
                    value: gsettings(&["get", schema, key])?.trim().to_string(),
                })
            })
            .collect::<Result<Vec<_>>>()?,
    };
    write_backup(data_dir, &backup)?;

    let result = enable_proxy(&mut backup, data_dir).and_then(|_| verify_enabled(port));
    if let Err(error) = result {
        let restore_result = restore_owned_values(&backup);
        if restore_result.is_ok() {
            let _ = std::fs::remove_file(backup_path(data_dir));
        }
        return Err(match restore_result {
            Ok(()) => error,
            Err(restore_error) => anyhow::anyhow!("{error}；恢复原代理设置失败：{restore_error}"),
        });
    }
    Ok(1)
}

pub fn update_bypass(
    port: u16,
    bypass: &super::bypass::SystemProxyBypassPreferences,
    data_dir: &Path,
) -> Result<usize> {
    ensure_supported()?;
    let path = backup_path(data_dir);
    let Ok(bytes) = std::fs::read(&path) else {
        return apply_with_bypass(port, bypass, data_dir);
    };
    let mut backup: LinuxProxyBackup =
        serde_json::from_slice(&bytes).context("解析 Linux 系统代理备份失败")?;
    if backup.applied_port != port || backup.version < 3 {
        return apply_with_bypass(port, bypass, data_dir);
    }
    let ignore_hosts = bypass.linux_ignore_hosts_gvariant();
    let previous = backup.applied_ignore_hosts.clone();
    let previous_applied = backup.applied.clone();
    backup.applied_ignore_hosts = Some(ignore_hosts.clone());
    let applied = backup.applied.get_or_insert_with(Vec::new);
    if let Some(entry) = applied
        .iter_mut()
        .find(|v| v.schema == PROXY_SCHEMA && v.key == "ignore-hosts")
    {
        entry.value = ignore_hosts.clone();
    } else {
        applied.push(SettingValue {
            schema: PROXY_SCHEMA.into(),
            key: "ignore-hosts".into(),
            value: ignore_hosts.clone(),
        });
    }
    write_backup(data_dir, &backup)?;
    if let Err(error) = set_value(PROXY_SCHEMA, "ignore-hosts", &ignore_hosts) {
        backup.applied_ignore_hosts = previous;
        backup.applied = previous_applied;
        let _ = write_backup(data_dir, &backup);
        return Err(error);
    }
    Ok(1)
}

pub fn restore(data_dir: &Path) -> Result<usize> {
    let path = backup_path(data_dir);
    if !path.exists() {
        return Ok(0);
    }
    let bytes = std::fs::read(&path)
        .with_context(|| format!("读取系统代理备份失败：{}", path.display()))?;
    let backup: LinuxProxyBackup =
        serde_json::from_slice(&bytes).context("解析 Linux 系统代理备份失败")?;
    anyhow::ensure!(
        matches!(backup.version, 1 | 2 | 3) && backup.applied_port != 0,
        "Linux 系统代理备份版本或端口无效"
    );
    let expected_keys: &[(&str, &str)] = if backup.version >= 3 {
        &MANAGED_KEYS
    } else {
        &LEGACY_MANAGED_KEYS
    };
    let keys = backup
        .settings
        .iter()
        .map(|v| (v.schema.as_str(), v.key.as_str()))
        .collect::<std::collections::HashSet<_>>();
    anyhow::ensure!(
        keys.len() == expected_keys.len()
            && backup.settings.len() == expected_keys.len()
            && expected_keys.iter().all(|key| keys.contains(key)),
        "Linux 系统代理备份字段不完整"
    );
    if let Some(applied) = &backup.applied {
        anyhow::ensure!(
            applied
                .iter()
                .all(|v| keys.contains(&(v.schema.as_str(), v.key.as_str()))
                    && v.value
                        == expected_value_with_bypass(
                            &v.key,
                            backup.applied_port,
                            backup.applied_ignore_hosts.as_deref(),
                        )),
            "Linux 系统代理写入记录无效"
        );
    }
    restore_owned_values(&backup)?;
    std::fs::remove_file(&path)
        .with_context(|| format!("删除系统代理备份失败：{}", path.display()))?;
    Ok(1)
}

pub fn cleanup_stale(data_dir: &Path) -> Result<usize> {
    let restored = restore(data_dir)?;
    if restored > 0 || backup_path(data_dir).exists() {
        return Ok(restored);
    }
    let read = |schema: &str, key: &str| gsettings(&["get", schema, key]).ok().map(|s| s.trim().to_string());
    let Some(mode) = read(PROXY_SCHEMA, "mode") else {
        return Ok(0);
    };
    let mut ports = Vec::new();
    let mut hosts = Vec::new();
    for proto in ["http", "https", "socks"] {
        let schema = format!("{PROXY_SCHEMA}.{proto}");
        let Some(host) = read(&schema, "host") else {
            return Ok(0);
        };
        let Some(port) = read(&schema, "port") else {
            return Ok(0);
        };
        hosts.push(host);
        ports.push(port);
    }
    if orphaned_linux_vela_port(&mode, &hosts, &ports, crate::local_core::port_is_closed).is_some() {
        set_value(PROXY_SCHEMA, "mode", "'none'")?;
        return Ok(1);
    }
    Ok(0)
}

fn orphaned_linux_vela_port(
    mode: &str,
    hosts: &[String],
    ports: &[String],
    is_port_closed: impl Fn(u16) -> bool,
) -> Option<u16> {
    if mode.trim() != "'manual'" || hosts.len() != 3 || ports.len() != 3 {
        return None;
    }
    let expected_host = format!("'{PROXY_HOST}'");
    if !hosts.iter().all(|h| h.trim() == expected_host) {
        return None;
    }
    let port = ports[0].trim().parse::<u16>().ok().filter(|p| *p != 0)?;
    if !ports.iter().all(|p| p.trim().parse::<u16>().ok() == Some(port)) {
        return None;
    }
    is_port_closed(port).then_some(port)
}

fn ensure_supported() -> Result<()> {
    let output = gsettings(&["writable", PROXY_SCHEMA, "mode"])
        .context("当前桌面环境没有提供 gsettings，无法设置系统代理")?;
    if !output.trim().eq_ignore_ascii_case("true") {
        bail!("当前桌面环境的系统代理不可写；请使用 GNOME，或切换到 TUN 模式");
    }
    Ok(())
}

fn backup_path(data_dir: &Path) -> PathBuf {
    data_dir.join(BACKUP_FILE)
}

fn write_backup(data_dir: &Path, backup: &LinuxProxyBackup) -> Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let path = backup_path(data_dir);
    let temp = data_dir.join(format!("{BACKUP_FILE}.{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&temp, serde_json::to_vec_pretty(backup)?)?;
    crate::storage::restrict_file(&temp)?;
    std::fs::rename(temp, path)?;
    Ok(())
}

fn expected_value(key: &str, port: u16) -> String {
    expected_value_with_bypass(key, port, None)
}

fn expected_value_with_bypass(key: &str, port: u16, ignore_hosts: Option<&str>) -> String {
    match key {
        "mode" => "'manual'".into(),
        "use-same-proxy" => "false".into(),
        "ignore-hosts" => ignore_hosts.unwrap_or("@as []").into(),
        "enabled" => "true".into(),
        "host" => format!("'{PROXY_HOST}'"),
        "port" => port.to_string(),
        _ => unreachable!("only managed keys have an expected value"),
    }
}

fn enable_proxy(backup: &mut LinuxProxyBackup, data_dir: &Path) -> Result<()> {
    apply_values(backup, |backup| write_backup(data_dir, backup), set_value)
}

fn apply_values(
    backup: &mut LinuxProxyBackup,
    mut save: impl FnMut(&LinuxProxyBackup) -> Result<()>,
    mut set: impl FnMut(&str, &str, &str) -> Result<()>,
) -> Result<()> {
    let keys: &[(&str, &str)] = if backup.version >= 3 {
        &MANAGED_KEYS
    } else {
        &LEGACY_MANAGED_KEYS
    };
    for &(schema, key) in keys {
        let value = expected_value_with_bypass(
            key,
            backup.applied_port,
            backup.applied_ignore_hosts.as_deref(),
        );
        backup
            .applied
            .get_or_insert_with(Vec::new)
            .push(SettingValue {
                schema: schema.into(),
                key: key.into(),
                value: value.clone(),
            });
        save(backup)?;
        set(schema, key, &value)?;
    }
    Ok(())
}

fn verify_enabled(port: u16) -> Result<()> {
    if let Some(change) = active_change(port)? {
        bail!("{change}");
    }
    Ok(())
}

pub fn active_change(port: u16) -> Result<Option<String>> {
    let settings = LEGACY_MANAGED_KEYS
        .iter()
        .map(|(schema, key)| {
            Ok(SettingValue {
                schema: (*schema).into(),
                key: (*key).into(),
                value: gsettings(&["get", schema, key])?.trim().into(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(settings_change(&settings, port))
}

fn settings_change(settings: &[SettingValue], port: u16) -> Option<String> {
    for (schema, key) in LEGACY_MANAGED_KEYS {
        if !settings
            .iter()
            .any(|v| v.schema == schema && v.key == key && v.value == expected_value(key, port))
        {
            return Some(format!("Linux 系统代理已改变：{schema}.{key}"));
        }
    }
    None
}

fn restore_plan(backup: &LinuxProxyBackup, current: &[SettingValue]) -> Vec<SettingValue> {
    let get = |values: &[SettingValue], schema: &str, key: &str| {
        values
            .iter()
            .find(|v| v.schema == schema && v.key == key)
            .map(|v| v.value.clone())
    };
    let schemas = [
        "org.gnome.system.proxy.http",
        "org.gnome.system.proxy.https",
        "org.gnome.system.proxy.socks",
    ];
    let expected = |schema: &str, key: &str| match &backup.applied {
        Some(applied) => get(applied, schema, key),
        None => Some(expected_value(key, backup.applied_port)),
    };
    // A partially applied or partially restored endpoint is still ours when
    // each field is either its original value or a value we intended to write.
    let compatible = |schema: &str| {
        ["host", "port"].iter().all(|key| {
            let value = get(current, schema, key);
            value == get(&backup.settings, schema, key)
                || expected(schema, key).is_some_and(|ours| value.as_deref() == Some(&ours))
        })
    };
    let global_owned = schemas.iter().all(|schema| compatible(schema));
    backup
        .settings
        .iter()
        .filter(|setting| {
            if setting.key == "host" || setting.key == "port" {
                return compatible(&setting.schema)
                    && expected(&setting.schema, &setting.key).is_some_and(|ours| {
                        get(current, &setting.schema, &setting.key).as_deref() == Some(&ours)
                    });
            }
            global_owned
                && expected(&setting.schema, &setting.key).is_some_and(|ours| {
                    get(current, &setting.schema, &setting.key).as_deref() == Some(&ours)
                })
        })
        .cloned()
        .collect()
}

fn restore_owned_values(backup: &LinuxProxyBackup) -> Result<()> {
    let current = backup
        .settings
        .iter()
        .map(|setting| {
            Ok(SettingValue {
                schema: setting.schema.clone(),
                key: setting.key.clone(),
                value: gsettings(&["get", &setting.schema, &setting.key])?
                    .trim()
                    .to_string(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let settings = restore_plan(backup, &current);
    if settings
        .iter()
        .any(|setting| setting.schema == PROXY_SCHEMA && setting.key == "mode")
    {
        // Disable manual mode before changing endpoints; enabling it again is
        // the last step below so stale hosts are never briefly active.
        set_value(PROXY_SCHEMA, "mode", "'none'")?;
    }
    let mut ordered = settings
        .iter()
        .filter(|setting| setting.schema != PROXY_SCHEMA)
        .collect::<Vec<_>>();
    ordered.extend(
        settings
            .iter()
            .filter(|setting| setting.schema == PROXY_SCHEMA),
    );
    for setting in ordered {
        set_value(&setting.schema, &setting.key, &setting.value)?;
    }
    for setting in &settings {
        let current = gsettings(&["get", setting.schema.as_str(), setting.key.as_str()])?;
        if current.trim() != setting.value {
            bail!(
                "Linux 系统代理设置没有完全恢复：{}.{}",
                setting.schema,
                setting.key
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_each_changed_proxy_key_and_missing_values() {
        let original = LEGACY_MANAGED_KEYS
            .iter()
            .map(|(schema, key)| SettingValue {
                schema: (*schema).into(),
                key: (*key).into(),
                value: expected_value(key, 7890),
            })
            .collect::<Vec<_>>();
        assert_eq!(settings_change(&original, 7890), None);
        for index in 0..original.len() {
            let mut current = original.clone();
            current[index].value = "changed".into();
            assert!(settings_change(&current, 7890).is_some());
            current.remove(index);
            assert!(settings_change(&current, 7890).is_some());
        }
    }

    #[test]
    fn restoring_preserves_foreign_endpoints_and_global_mode() {
        let settings = LEGACY_MANAGED_KEYS
            .iter()
            .map(|(schema, key)| SettingValue {
                schema: (*schema).into(),
                key: (*key).into(),
                value: match *key {
                    "mode" => "'none'".into(),
                    "host" => "''".into(),
                    "port" => "0".into(),
                    _ => "false".into(),
                },
            })
            .collect::<Vec<_>>();
        let backup = LinuxProxyBackup {
            version: 1,
            applied_port: 7890,
            applied_ignore_hosts: None,
            settings,
            applied: None,
        };
        let mut current = backup.settings.clone();
        for setting in &mut current {
            setting.value = match setting.key.as_str() {
                "mode" => "'manual'".into(),
                "host" => "'127.0.0.1'".into(),
                "port" => "7890".into(),
                "enabled" => "true".into(),
                _ => "false".into(),
            };
        }
        assert_eq!(restore_plan(&backup, &current).len(), 9);
        current
            .iter_mut()
            .find(|v| v.schema.ends_with(".https") && v.key == "host")
            .unwrap()
            .value = "'other-proxy'".into();
        let plan = restore_plan(&backup, &current);
        assert_eq!(plan.len(), 4);
        assert!(
            plan.iter()
                .all(|v| v.schema.ends_with(".http") || v.schema.ends_with(".socks"))
        );
        assert!(plan.iter().all(|v| v.key == "host" || v.key == "port"));
    }
}

fn set_value(schema: &str, key: &str, value: &str) -> Result<()> {
    gsettings(&["set", schema, key, value])?;
    Ok(())
}

fn gsettings(args: &[&str]) -> Result<String> {
    #[cfg(test)]
    if std::env::var_os("VELA_GSETTINGS_FIXTURE").is_some() {
        eprintln!("gsettings {}", args.join(" "));
    }
    let mut command = vela_runtime::background_command("gsettings");
    command.args(args);
    let output = vela_runtime::probe::command_output(command, std::time::Duration::from_secs(8))
        .with_context(|| format!("无法执行 gsettings {}", args.join(" ")))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        bail!(
            "Linux 系统代理设置失败：{}",
            if error.is_empty() { stdout } else { error }
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(test)]
mod audit_additional {
    use super::*;
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires dbus-run-session, dconf and GNOME proxy schemas"]
    fn native_gsettings_roundtrip_in_an_isolated_session() {
        let dir = crate::test_support::TestDir::new();
        if std::env::var_os("VELA_GSETTINGS_FIXTURE").is_none() {
            use std::os::unix::process::CommandExt;
            use std::process::Stdio;
            use std::time::{Duration, Instant};
            let profile = dir.path().join("dconf-profile");
            // dconf embeds this name in a D-Bus object path. Hyphens are
            // invalid there and can leave older GLib versions waiting forever.
            std::fs::write(&profile, "user-db:vela_audit\n").unwrap();
            std::fs::create_dir(dir.path().join("config")).unwrap();
            let runtime = dir.path().join("runtime");
            std::fs::create_dir(&runtime).unwrap();
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
            // Activated D-Bus services can outlive the test process and inherit
            // its output handles. Files avoid waiting forever for pipe EOF.
            let log_path = dir.path().join("gsettings-session.log");
            let log = std::fs::File::create(&log_path).unwrap();
            let mut child = vela_runtime::background_command("dbus-run-session")
                .arg("--").arg(std::env::current_exe().unwrap())
                .args(["--exact", "system_proxy::linux::audit_additional::native_gsettings_roundtrip_in_an_isolated_session", "--ignored", "--nocapture"])
                .env("VELA_GSETTINGS_FIXTURE", "1")
                .env("XDG_CONFIG_HOME", dir.path().join("config"))
                .env("XDG_RUNTIME_DIR", runtime)
                .env("DCONF_PROFILE", profile).env("GSETTINGS_BACKEND", "dconf")
                .stdin(Stdio::null()).stdout(log.try_clone().unwrap()).stderr(log)
                .process_group(0).spawn().unwrap();
            let deadline = Instant::now() + Duration::from_secs(120);
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break Some(status);
                }
                if Instant::now() >= deadline {
                    break None;
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            // Also reap an activated service retaining the temporary session.
            let _ = vela_runtime::background_command("kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .status();
            let _ = child.kill();
            let _ = child.wait();
            let output = std::fs::read_to_string(log_path).unwrap();
            assert!(
                status.is_some_and(|status| status.success()),
                "native gsettings test failed or exceeded 120 seconds:\n{output}"
            );
            return;
        }
        let original = MANAGED_KEYS
            .iter()
            .map(|(schema, key)| SettingValue {
                schema: (*schema).into(),
                key: (*key).into(),
                value: match *key {
                    "mode" => "'auto'".into(),
                    "host" => "'old.proxy'".into(),
                    "port" => "8080".into(),
                    "use-same-proxy" => "true".into(),
                    "ignore-hosts" => "['localhost', '127.0.0.0/8']".into(),
                    _ => "false".into(),
                },
            })
            .collect::<Vec<_>>();
        for value in &original {
            set_value(&value.schema, &value.key, &value.value).unwrap();
        }
        apply(17890, dir.path()).unwrap();
        verify_enabled(17890).unwrap();
        restore(dir.path()).unwrap();
        for fail_at in 0..MANAGED_KEYS.len() {
            let mut backup = LinuxProxyBackup {
                version: 3,
                applied_port: 17890,
                applied_ignore_hosts: Some("['localhost', '*.corp.internal']".into()),
                settings: original.clone(),
                applied: Some(Vec::new()),
            };
            let mut writes = 0;
            assert!(
                apply_values(
                    &mut backup,
                    |b| write_backup(dir.path(), b),
                    |schema, key, value| {
                        if writes == fail_at {
                            bail!("injected gsettings failure");
                        }
                        writes += 1;
                        set_value(schema, key, value)
                    }
                )
                .is_err()
            );
            restore(dir.path()).unwrap();
            assert!(!backup_path(dir.path()).exists());
            for value in &original {
                assert_eq!(
                    gsettings(&["get", &value.schema, &value.key])
                        .unwrap()
                        .trim(),
                    value.value
                );
            }
        }
    }

    #[test]
    fn every_partial_write_and_interrupted_restore_recovers_from_the_durable_journal() {
        use std::cell::RefCell;
        for fail_at in 0..=MANAGED_KEYS.len() {
            let dir = crate::test_support::TestDir::new();
            let original = MANAGED_KEYS
                .iter()
                .map(|(schema, key)| SettingValue {
                    schema: (*schema).into(),
                    key: (*key).into(),
                    value: match *key {
                        "mode" => "'auto'".into(),
                        "host" => "'old.proxy'".into(),
                        "port" => "8080".into(),
                        "use-same-proxy" => "true".into(),
                        "ignore-hosts" => "['localhost', '127.0.0.0/8']".into(),
                        _ => "false".into(),
                    },
                })
                .collect::<Vec<_>>();
            let current = RefCell::new(original.clone());
            let mut backup = LinuxProxyBackup {
                version: 3,
                applied_port: 7890,
                applied_ignore_hosts: Some("['localhost', '*.corp.internal']".into()),
                settings: original.clone(),
                applied: Some(Vec::new()),
            };
            let mut writes = 0;
            let result = apply_values(
                &mut backup,
                |b| write_backup(dir.path(), b),
                |schema, key, value| {
                    if writes == fail_at {
                        bail!("injected write failure");
                    }
                    writes += 1;
                    current
                        .borrow_mut()
                        .iter_mut()
                        .find(|s| s.schema == schema && s.key == key)
                        .unwrap()
                        .value = value.into();
                    Ok(())
                },
            );
            assert_eq!(result.is_ok(), fail_at == MANAGED_KEYS.len());
            let durable: LinuxProxyBackup =
                serde_json::from_slice(&std::fs::read(backup_path(dir.path())).unwrap()).unwrap();
            let current = current.into_inner();
            let plan = restore_plan(&durable, &current);
            for interruption in 0..=plan.len() {
                let mut retry_state = current.clone();
                let apply = |state: &mut Vec<SettingValue>, item: &SettingValue| {
                    state
                        .iter_mut()
                        .find(|s| s.schema == item.schema && s.key == item.key)
                        .unwrap()
                        .value = item.value.clone();
                };
                for item in plan.iter().take(interruption) {
                    apply(&mut retry_state, item);
                }
                for item in restore_plan(&durable, &retry_state) {
                    apply(&mut retry_state, &item);
                }
                for (restored, old) in retry_state.iter().zip(&original) {
                    assert_eq!(
                        restored.value, old.value,
                        "write {fail_at}, restore {interruption}, {}.{}",
                        old.schema, old.key
                    );
                }
            }
        }
    }

    #[test]
    fn audit_partial_apply_must_restore_original_endpoint_and_mode() {
        let settings = LEGACY_MANAGED_KEYS
            .iter()
            .map(|(schema, key)| SettingValue {
                schema: (*schema).into(),
                key: (*key).into(),
                value: match *key {
                    "mode" => "'auto'".into(),
                    "host" => "'old.proxy'".into(),
                    "port" => "8080".into(),
                    _ => "false".into(),
                },
            })
            .collect::<Vec<_>>();
        let backup = LinuxProxyBackup {
            version: 1,
            applied_port: 7890,
            applied_ignore_hosts: None,
            settings: settings.clone(),
            applied: None,
        };
        let mut current = settings.clone();
        // gsettings succeeded until setting HTTP host; the following port write failed.
        for value in &mut current {
            if value.key == "mode" {
                value.value = "'manual'".into();
            }
            if value.schema.ends_with(".http") && value.key == "enabled" {
                value.value = "true".into();
            }
            if value.schema.ends_with(".http") && value.key == "host" {
                value.value = "'127.0.0.1'".into();
            }
        }
        for restored in restore_plan(&backup, &current) {
            let slot = current
                .iter_mut()
                .find(|v| v.schema == restored.schema && v.key == restored.key)
                .unwrap();
            *slot = restored;
        }
        for original in settings {
            let actual = current
                .iter()
                .find(|v| v.schema == original.schema && v.key == original.key)
                .unwrap();
            assert_eq!(
                actual.value, original.value,
                "{}.{} remains changed after rollback",
                original.schema, original.key
            );
        }
    }

    #[test]
    fn orphaned_linux_vela_port_requires_closed_matching_signature() {
        let hosts = vec!["'127.0.0.1'".into(); 3];
        let ports = vec!["7890".into(); 3];
        assert_eq!(orphaned_linux_vela_port("'manual'", &hosts, &ports, |_| true), Some(7890));
        assert_eq!(orphaned_linux_vela_port("'manual'", &hosts, &ports, |_| false), None);
        assert_eq!(orphaned_linux_vela_port("'auto'", &hosts, &ports, |_| true), None);
        let other_hosts = vec!["'10.0.0.2'".into(), "'127.0.0.1'".into(), "'127.0.0.1'".into()];
        assert_eq!(orphaned_linux_vela_port("'manual'", &other_hosts, &ports, |_| true), None);
        let mixed_ports = vec!["7890".into(), "7891".into(), "7890".into()];
        assert_eq!(orphaned_linux_vela_port("'manual'", &hosts, &mixed_ports, |_| true), None);
    }
}
