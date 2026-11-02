use anyhow::{Context, Result};
#[cfg(not(target_os = "windows"))]
use std::path::PathBuf;

const AUTOSTART_ARG: &str = "--autostart";
#[cfg(target_os = "macos")]
const LABEL: &str = "app.pinroute.client";

pub fn launched_by_autostart() -> bool {
    std::env::args_os().any(|arg| arg == AUTOSTART_ARG)
}

pub fn is_autostart_enabled() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos_plist_path().is_ok_and(|path| path.is_file())
    }
    #[cfg(target_os = "windows")]
    {
        pinroute_runtime::background_command("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "PinRoute",
            ])
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux_desktop_path().is_ok_and(|path| path.is_file())
    }
}

pub fn set_autostart(enabled: bool) -> Result<()> {
    let executable = std::env::current_exe().context("无法确定 PinRoute 可执行文件路径")?;
    #[cfg(target_os = "macos")]
    {
        set_macos_autostart(&executable, enabled)
    }
    #[cfg(target_os = "windows")]
    {
        set_windows_autostart(&executable, enabled)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let executable = if enabled {
            linux_autostart_executable(&executable, std::env::var_os("APPIMAGE"))?
        } else {
            executable
        };
        set_linux_autostart(&executable, enabled)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", unix)))]
    {
        let _ = (executable, enabled);
        anyhow::bail!("当前系统暂不支持登录时自动启动")
    }
}

#[cfg(any(target_os = "linux", test))]
fn linux_autostart_executable(
    current: &std::path::Path,
    appimage: Option<std::ffi::OsString>,
) -> Result<std::path::PathBuf> {
    let Some(appimage) = appimage else {
        return Ok(current.to_owned());
    };
    let path = std::path::PathBuf::from(appimage);
    anyhow::ensure!(
        path.is_absolute() && path.is_file(),
        "AppImage 原始文件不存在，请重新启动应用后设置自动启动"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        anyhow::ensure!(
            std::fs::metadata(&path)?.permissions().mode() & 0o111 != 0,
            "AppImage 原始文件不可执行"
        );
    }
    Ok(path)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn appimage_autostart_survives_unmount_and_rejects_missing_originals() {
        let dir = crate::test_support::TestDir::new();
        let original = dir.path().join("PinRoute app.AppImage");
        std::fs::write(&original, "#!/bin/sh\nprintf 'restarted'\n").unwrap();
        std::fs::set_permissions(&original, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mount = dir.path().join(".mount_pinroute/usr/bin");
        std::fs::create_dir_all(&mount).unwrap();
        let current = mount.join("pinroute");
        std::fs::write(&current, "fixture").unwrap();
        let target = linux_autostart_executable(&current, Some(original.clone().into())).unwrap();
        std::fs::remove_dir_all(dir.path().join(".mount_pinroute")).unwrap();
        let restarted = std::process::Command::new(&target)
            .arg("--autostart")
            .output()
            .unwrap();
        assert!(restarted.status.success());
        assert_eq!(restarted.stdout, b"restarted");
        assert_eq!(
            linux_autostart_executable(&original, None).unwrap(),
            original
        );
        std::fs::remove_file(original).unwrap();
        assert!(linux_autostart_executable(&current, Some(target.into())).is_err());
    }
}

pub fn refresh_autostart_path() -> Result<()> {
    let legacy_enabled = {
        #[cfg(target_os = "macos")]
        {
            macos_legacy_plist_path().is_ok_and(|path| path.is_file())
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    };
    if is_autostart_enabled() || legacy_enabled {
        set_autostart(true)?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_plist_path() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("无法确定用户目录")?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{LABEL}.plist")))
}

#[cfg(target_os = "macos")]
fn macos_legacy_plist_path() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("无法确定用户目录")?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join("app.pinroute.desktop.plist"))
}

#[cfg(target_os = "macos")]
fn set_macos_autostart(executable: &std::path::Path, enabled: bool) -> Result<()> {
    let path = macos_plist_path()?;
    if let Ok(legacy) = macos_legacy_plist_path() {
        let _ = std::fs::remove_file(legacy);
    }
    if !enabled {
        if let Err(error) = std::fs::remove_file(&path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error).context("删除登录启动配置失败");
            }
        }
        return Ok(());
    }
    let parent = path.parent().context("登录启动配置路径无效")?;
    std::fs::create_dir_all(parent)?;
    let executable = xml_escape(&executable.to_string_lossy());
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{executable}</string>
    <string>{AUTOSTART_ARG}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <false/>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
</dict>
</plist>
"#
    );
    let temp = path.with_extension(format!("plist.{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, plist)?;
    crate::storage::restrict_file(&temp)?;
    std::fs::rename(&temp, &path).context("写入登录启动配置失败")?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(target_os = "windows")]
fn set_windows_autostart(executable: &std::path::Path, enabled: bool) -> Result<()> {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let status = if enabled {
        pinroute_runtime::background_command("reg")
            .args([
                "add",
                key,
                "/v",
                "PinRoute",
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\" {AUTOSTART_ARG}", executable.display()),
                "/f",
            ])
            .status()?
    } else {
        pinroute_runtime::background_command("reg")
            .args(["delete", key, "/v", "PinRoute", "/f"])
            .status()?
    };
    if !status.success() && enabled {
        anyhow::bail!("写入 Windows 登录启动项失败");
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_desktop_path() -> Result<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .context("无法确定用户配置目录")?;
    Ok(config.join("autostart").join("pinroute.desktop"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn set_linux_autostart(executable: &std::path::Path, enabled: bool) -> Result<()> {
    let path = linux_desktop_path()?;
    if !enabled {
        if let Err(error) = std::fs::remove_file(&path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error).context("删除 Linux 自动启动配置失败");
            }
        }
        return Ok(());
    }
    let parent = path.parent().context("自动启动配置路径无效")?;
    std::fs::create_dir_all(parent)?;
    let executable = executable
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('%', "%%");
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=PinRoute\nExec=\"{executable}\" {AUTOSTART_ARG}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    );
    std::fs::write(&path, entry)?;
    Ok(())
}
