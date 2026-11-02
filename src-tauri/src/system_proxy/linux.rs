use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const BACKUP_FILE: &str = "system-proxy-backup-linux.json";
const PROXY_HOST: &str = "127.0.0.1";
const PROXY_SCHEMA: &str = "org.gnome.system.proxy";

const MANAGED_KEYS: [(&str, &str); 9] = [
    (PROXY_SCHEMA, "mode"),
    (PROXY_SCHEMA, "use-same-proxy"),
    ("org.gnome.system.proxy.http", "enabled"),
    ("org.gnome.system.proxy.http", "host"),
    ("org.gnome.system.proxy.http", "port"),
    ("org.gnome.system.proxy.https", "host"),
    ("org.gnome.system.proxy.https", "port"),
    ("org.gnome.system.proxy.socks", "host"),
    ("org.gnome.system.proxy.socks", "port"),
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
    settings: Vec<SettingValue>,
}

pub fn apply(port: u16, data_dir: &Path) -> Result<usize> {
    ensure_supported()?;
    restore(data_dir)?;
    let backup = LinuxProxyBackup {
        version: 1,
        applied_port: port,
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

    let result = enable_proxy(port).and_then(|_| verify_enabled(port));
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

pub fn restore(data_dir: &Path) -> Result<usize> {
    let path = backup_path(data_dir);
    if !path.exists() {
        return Ok(0);
    }
    let bytes = std::fs::read(&path)
        .with_context(|| format!("读取系统代理备份失败：{}", path.display()))?;
    let backup: LinuxProxyBackup =
        serde_json::from_slice(&bytes).context("解析 Linux 系统代理备份失败")?;
    restore_owned_values(&backup)?;
    std::fs::remove_file(&path)
        .with_context(|| format!("删除系统代理备份失败：{}", path.display()))?;
    Ok(1)
}

fn ensure_supported() -> Result<()> {
    let output = pinroute_runtime::background_command("gsettings")
        .args(["writable", PROXY_SCHEMA, "mode"])
        .output()
        .context("当前桌面环境没有提供 gsettings，无法设置系统代理")?;
    if !output.status.success()
        || !String::from_utf8_lossy(&output.stdout)
            .trim()
            .eq_ignore_ascii_case("true")
    {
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

fn enable_proxy(port: u16) -> Result<()> {
    set_value(PROXY_SCHEMA, "mode", "'manual'")?;
    set_value(PROXY_SCHEMA, "use-same-proxy", "false")?;
    set_value("org.gnome.system.proxy.http", "enabled", "true")?;
    for schema in [
        "org.gnome.system.proxy.http",
        "org.gnome.system.proxy.https",
        "org.gnome.system.proxy.socks",
    ] {
        set_value(schema, "host", &format!("'{PROXY_HOST}'"))?;
        set_value(schema, "port", &port.to_string())?;
    }
    Ok(())
}

fn verify_enabled(port: u16) -> Result<()> {
    if gsettings(&["get", PROXY_SCHEMA, "mode"])?.trim() != "'manual'" {
        bail!("Linux 系统代理没有切换到手动模式");
    }
    if gsettings(&["get", "org.gnome.system.proxy.http", "enabled"])?.trim() != "true" {
        bail!("HTTP 系统代理没有启用");
    }
    for schema in [
        "org.gnome.system.proxy.http",
        "org.gnome.system.proxy.https",
        "org.gnome.system.proxy.socks",
    ] {
        let host = gsettings(&["get", schema, "host"])?;
        if host.trim().trim_matches('\'') != PROXY_HOST {
            bail!("{schema} 没有指向 PinRoute");
        }
        let current_port = gsettings(&["get", schema, "port"])?;
        if current_port.trim().parse::<u16>().ok() != Some(port) {
            bail!("{schema} 代理端口不正确");
        }
    }
    Ok(())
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
    let owned = |schema: &str| {
        get(current, schema, "host").is_some_and(|v| v.trim_matches('\'') == PROXY_HOST)
            && get(current, schema, "port").and_then(|v| v.parse::<u16>().ok())
                == Some(backup.applied_port)
    };
    let untouched = |schema: &str| {
        ["host", "port"]
            .iter()
            .all(|key| get(current, schema, key) == get(&backup.settings, schema, key))
    };
    let global_owned = schemas
        .iter()
        .all(|schema| owned(schema) || untouched(schema));
    backup
        .settings
        .iter()
        .filter(|setting| {
            if setting.key == "host" || setting.key == "port" {
                return owned(&setting.schema);
            }
            let expected = match setting.key.as_str() {
                "mode" => "'manual'",
                "use-same-proxy" => "false",
                "enabled" => "true",
                _ => return false,
            };
            global_owned && get(current, &setting.schema, &setting.key).as_deref() == Some(expected)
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
    for setting in &settings {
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
    fn restoring_preserves_foreign_endpoints_and_global_mode() {
        let settings = MANAGED_KEYS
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
            settings,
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
    let output = pinroute_runtime::background_command("gsettings")
        .args(args)
        .output()
        .context("无法执行 gsettings")?;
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
