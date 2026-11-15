use anyhow::{Context, Result, anyhow, bail};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::time::{Instant, sleep};
use vela_ipc::{
    HELPER_ADDRESS, HELPER_VERSION, HelperCommand, HelperRequest, HelperResponse, HelperStatus,
};

pub fn helper_request(
    token: &str,
    command: HelperCommand,
    timeout: Duration,
) -> Result<HelperResponse> {
    let addr: SocketAddr = HELPER_ADDRESS.parse()?;
    let mut stream =
        TcpStream::connect_timeout(&addr, timeout).context("无法连接 Vela 特权助手")?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let request = HelperRequest {
        token: token.to_string(),
        command,
    };
    let payload = serde_json::to_vec(&request)?;
    anyhow::ensure!(
        payload.len() <= vela_ipc::MAX_HELPER_REQUEST_BYTES,
        "运行配置超过 TUN 助手的 8 MB 限制，请减少大型规则集或节点配置"
    );
    anyhow::ensure!(token.len() <= 256, "特权助手凭据无效");
    stream.write_all(&(token.len() as u16).to_be_bytes())?;
    stream.write_all(token.as_bytes())?;
    stream.write_all(&payload)?;
    stream.flush()?;
    stream.shutdown(Shutdown::Write)?;
    let mut data = Vec::new();
    stream.read_to_end(&mut data)?;
    let response: HelperResponse =
        serde_json::from_slice(&data).context("特权助手返回了无效响应")?;
    if !response.ok {
        bail!(response.error.unwrap_or_else(|| "特权助手操作失败".into()));
    }
    Ok(response)
}

pub async fn request_async(
    token: String,
    command: HelperCommand,
    timeout: Duration,
) -> Result<HelperResponse> {
    tokio::task::spawn_blocking(move || helper_request(&token, command, timeout))
        .await
        .map_err(|error| anyhow!("特权助手任务失败：{error}"))?
}

pub async fn status(token: &str) -> Result<HelperStatus> {
    let response = request_async(
        token.to_string(),
        HelperCommand::Status,
        Duration::from_millis(1200),
    )
    .await?;
    response
        .status
        .ok_or_else(|| anyhow!("特权助手没有返回状态"))
}

pub async fn ping(token: &str) -> Result<HelperStatus> {
    let response = request_async(
        token.to_string(),
        HelperCommand::Ping,
        Duration::from_millis(1200),
    )
    .await?;
    response
        .status
        .ok_or_else(|| anyhow!("特权助手没有返回状态"))
}

pub fn needs_update(status: &HelperStatus, expected_core: Option<&str>) -> bool {
    status.version != HELPER_VERSION
        || expected_core.is_some_and(|expected| status.core_version.as_deref() != Some(expected))
}

pub async fn ensure_installed(
    resource_dir: &Path,
    core: &Path,
    token: &str,
) -> Result<HelperStatus> {
    let expected_core = crate::core_manager::inspect_core(core)
        .ok_or_else(|| anyhow!("选中的 Mihomo 内核无法运行"))?;
    if let Ok(status) = ping(token).await {
        if !needs_update(&status, Some(&expected_core)) {
            return Ok(status);
        }
    }
    reinstall(resource_dir, core, token).await
}

pub async fn reinstall(resource_dir: &Path, core: &Path, token: &str) -> Result<HelperStatus> {
    let expected_core = crate::core_manager::inspect_core(core)
        .ok_or_else(|| anyhow!("选中的 Mihomo 内核无法运行"))?;
    install(resource_dir, core, token).await?;
    let status = wait_until_ready(token).await?;
    if needs_update(&status, Some(&expected_core)) {
        bail!("TUN 助手更新后版本仍不匹配，请重新安装助手");
    }
    Ok(status)
}

pub async fn install(resource_dir: &Path, selected_core: &Path, token: &str) -> Result<()> {
    let helper = find_helper_path(resource_dir)?;
    let core = if selected_core.is_file() {
        selected_core.to_path_buf()
    } else {
        find_core_in_resources(resource_dir)?
    };
    #[cfg(target_os = "macos")]
    run_macos_install(&helper, &core, token).await?;
    #[cfg(target_os = "windows")]
    run_windows_install(&helper, &core, token).await?;
    #[cfg(target_os = "linux")]
    run_linux_install(&helper, &core, token).await?;
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    bail!("当前系统暂不支持 TUN 特权助手");
    Ok(())
}

pub async fn uninstall(resource_dir: &Path) -> Result<()> {
    let helper = find_helper_path(resource_dir)?;
    #[cfg(target_os = "macos")]
    run_macos_uninstall(&helper).await?;
    #[cfg(target_os = "windows")]
    run_windows_uninstall(&helper).await?;
    #[cfg(target_os = "linux")]
    run_linux_uninstall(&helper).await?;
    Ok(())
}

async fn wait_until_ready(token: &str) -> Result<HelperStatus> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(status) = ping(token).await {
            return Ok(status);
        }
        if Instant::now() > deadline {
            bail!("特权助手安装后没有成功启动，请检查系统授权或安全软件拦截");
        }
        sleep(Duration::from_millis(350)).await;
    }
}

pub fn find_helper_path(resource_dir: &Path) -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "vela-helper.exe"
    } else {
        "vela-helper"
    };
    let candidates = [
        resource_dir.join("bin").join(name),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("bin")
            .join(name),
    ];
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| anyhow!("找不到内置特权助手，请重新安装 Vela"))
}

pub fn find_core_in_resources(resource_dir: &Path) -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "mihomo.exe"
    } else {
        "mihomo"
    };
    let candidates = [
        resource_dir.join("bin").join(name),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("bin")
            .join(name),
    ];
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| anyhow!("找不到内置 Mihomo 内核，请重新安装 Vela"))
}

struct TemporaryScript(PathBuf);
impl Drop for TemporaryScript {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn private_token_file(token: &str) -> Result<(PathBuf, TemporaryScript)> {
    let path =
        std::env::temp_dir().join(format!("vela-token-{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).context("无法创建安装凭据文件")?;
    use std::io::Write as _;
    file.write_all(token.as_bytes())?;
    file.sync_all()?;
    Ok((path.clone(), TemporaryScript(path)))
}

async fn write_private_script(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        options.mode(0o600);
    }
    let mut file = options.open(path).await?;
    use tokio::io::AsyncWriteExt as _;
    file.write_all(bytes).await?;
    file.sync_all().await?;
    Ok(())
}

fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn applescript_string(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(target_os = "macos")]
async fn run_macos_install(helper: &Path, core: &Path, token: &str) -> Result<()> {
    let (token_path, _token_file) = private_token_file(token)?;
    let script_path =
        std::env::temp_dir().join(format!("vela-install-{}.sh", uuid::Uuid::new_v4().simple()));
    let script = format!(
        "#!/bin/sh\nset -e\nexec {} --install --core {} --token-file {}\n",
        sh_quote(&helper.to_string_lossy()),
        sh_quote(&core.to_string_lossy()),
        sh_quote(&token_path.to_string_lossy())
    );
    let _script = TemporaryScript(script_path.clone());
    write_private_script(&script_path, script.as_bytes()).await?;
    let shell_command = format!("/bin/sh {}", sh_quote(&script_path.to_string_lossy()));
    let apple_script = format!(
        "do shell script {} with administrator privileges",
        applescript_string(&shell_command)
    );
    let output = run_authorized_command(&apple_script).await;
    let _ = tokio::fs::remove_file(&script_path).await;
    let output = output?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = format!("{stderr}{stdout}");
        if detail.to_ascii_lowercase().contains("cancel") {
            bail!("已取消管理员授权");
        }
        bail!("安装特权助手失败：{}", detail.trim());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
async fn run_authorized_command(script: &str) -> Result<std::process::Output> {
    let mut command = crate::process::command("/usr/bin/osascript");
    command.arg("-e").arg(script).kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(180), command.output()).await {
        Ok(result) => result.context("无法发起管理员授权"),
        Err(_) => bail!("管理员授权超时，请重新连接"),
    }
}

#[cfg(target_os = "macos")]
async fn run_macos_uninstall(helper: &Path) -> Result<()> {
    let script = format!("exec {} --uninstall\n", sh_quote(&helper.to_string_lossy()));
    let script_path = std::env::temp_dir().join(format!(
        "vela-uninstall-{}.sh",
        uuid::Uuid::new_v4().simple()
    ));
    let _script = TemporaryScript(script_path.clone());
    write_private_script(&script_path, script.as_bytes()).await?;
    let shell_command = format!("/bin/sh {}", sh_quote(&script_path.to_string_lossy()));
    let apple_script = format!(
        "do shell script {} with administrator privileges",
        applescript_string(&shell_command)
    );
    let output = run_authorized_command(&apple_script).await;
    let _ = tokio::fs::remove_file(&script_path).await;
    let output = output?;
    if !output.status.success() {
        bail!(
            "卸载特权助手失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(any(target_os = "windows", test))]
fn ps_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

// Windows PowerShell 5.1 reads BOM-less .ps1 files using the local ANSI
// code page. A UTF-8 BOM keeps Unicode account/install paths intact.
#[cfg(any(target_os = "windows", test))]
fn windows_script_bytes(script: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(3 + script.len());
    bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
    bytes.extend_from_slice(script.as_bytes());
    bytes
}

#[cfg(target_os = "windows")]
async fn run_windows_install(helper: &Path, core: &Path, token: &str) -> Result<()> {
    let (token_path, _token_file) = private_token_file(token)?;
    let script_path = std::env::temp_dir().join(format!(
        "vela-install-{}.ps1",
        uuid::Uuid::new_v4().simple()
    ));
    let script = format!(
        "$p = Start-Process -FilePath {} -ArgumentList @('--install','--core',{},'--token-file',{}) -Verb RunAs -Wait -PassThru\nif ($p.ExitCode -ne 0) {{ exit $p.ExitCode }}\n",
        ps_quote(&helper.to_string_lossy()),
        ps_quote(&format!("\"{}\"", core.display())),
        ps_quote(&token_path.to_string_lossy())
    );
    let _script = TemporaryScript(script_path.clone());
    tokio::fs::write(&script_path, windows_script_bytes(&script)).await?;
    let output = crate::process::command("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            script_path.to_string_lossy().as_ref(),
        ])
        .kill_on_drop(true)
        .output()
        .await;
    let _ = tokio::fs::remove_file(&script_path).await;
    let output = output.context("无法发起管理员授权")?;
    if !output.status.success() {
        bail!(
            "安装特权助手失败或用户取消了授权：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(target_os = "windows")]
async fn run_windows_uninstall(helper: &Path) -> Result<()> {
    let script = format!(
        "$p = Start-Process -FilePath {} -ArgumentList @('--uninstall') -Verb RunAs -Wait -PassThru\nif ($p.ExitCode -ne 0) {{ exit $p.ExitCode }}\n",
        ps_quote(&helper.to_string_lossy())
    );
    let script_path = std::env::temp_dir().join(format!(
        "vela-uninstall-{}.ps1",
        uuid::Uuid::new_v4().simple()
    ));
    let _script = TemporaryScript(script_path.clone());
    tokio::fs::write(&script_path, windows_script_bytes(&script)).await?;
    let output = crate::process::command("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            script_path.to_string_lossy().as_ref(),
        ])
        .kill_on_drop(true)
        .output()
        .await;
    let _ = tokio::fs::remove_file(&script_path).await;
    let output = output.context("无法发起卸载管理员授权")?;
    if !output.status.success() {
        bail!("卸载特权助手失败或用户取消了授权");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
async fn run_linux_install(helper: &Path, core: &Path, token: &str) -> Result<()> {
    let (token_path, _token_file) = private_token_file(token)?;
    let core = core.to_string_lossy().into_owned();
    let token_path = token_path.to_string_lossy().into_owned();
    run_linux_authorized(
        helper,
        &["--install", "--core", &core, "--token-file", &token_path],
    )
    .await
}

#[cfg(target_os = "linux")]
async fn run_linux_uninstall(helper: &Path) -> Result<()> {
    run_linux_authorized(helper, &["--uninstall"]).await
}

#[cfg(target_os = "linux")]
async fn run_linux_authorized(helper: &Path, arguments: &[&str]) -> Result<()> {
    let mut command = crate::process::command("pkexec");
    command.arg(helper).args(arguments).kill_on_drop(true);
    let output = match tokio::time::timeout(Duration::from_secs(180), command.output()).await {
        Ok(result) => {
            result.context("无法发起管理员授权，请确认系统已安装 pkexec 和 Polkit 授权代理")?
        }
        Err(_) => bail!("管理员授权超时，请重新操作"),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        if output.status.code() == Some(126) {
            bail!("已取消管理员授权");
        }
        bail!(
            "安装或卸载 TUN 特权助手失败：{}",
            if detail.is_empty() {
                "pkexec 没有返回详细错误".to_string()
            } else {
                detail
            }
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_scripts_preserve_unicode_spaces_and_single_quotes() {
        let path = r"C:\用户\O'Brien 目录\Vela helper.exe";
        assert_eq!(ps_quote(path), r"'C:\用户\O''Brien 目录\Vela helper.exe'");
        let script = format!("Write-Output {}\n", ps_quote(path));
        let bytes = windows_script_bytes(&script);
        assert_eq!(&bytes[..3], &[0xef, 0xbb, 0xbf]);
        assert_eq!(std::str::from_utf8(&bytes[3..]).unwrap(), script);
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_powershell_decodes_unicode_script_without_elevation() {
        let expected = r"C:\用户\O'Brien 目录\Vela helper.exe";
        let script = format!(
            "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)\nWrite-Output {}\n",
            ps_quote(expected)
        );
        let path = std::env::temp_dir().join(format!("vela-脚本测试-{}.ps1", uuid::Uuid::new_v4()));
        let _temporary = TemporaryScript(path.clone());
        tokio::fs::write(&path, windows_script_bytes(&script))
            .await
            .unwrap();
        let output = crate::process::command("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&path)
            .kill_on_drop(true)
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), expected);
    }

    fn current_status() -> HelperStatus {
        HelperStatus {
            version: HELPER_VERSION.into(),
            core_version: Some("Mihomo v1.19.33 darwin arm64".into()),
            ..HelperStatus::default()
        }
    }

    #[test]
    fn matching_helper_and_core_are_current() {
        let status = current_status();
        assert!(!needs_update(&status, status.core_version.as_deref()));
        assert!(!needs_update(&status, None));
    }

    #[test]
    fn changed_or_unreported_core_needs_sync() {
        let mut status = current_status();
        assert!(needs_update(&status, Some("Mihomo v1.19.34 darwin arm64")));
        status.core_version = None;
        assert!(needs_update(&status, Some("Mihomo v1.19.33 darwin arm64")));
    }

    #[test]
    fn old_helper_needs_update_even_with_matching_core() {
        let mut status = current_status();
        status.version = "outdated".into();
        assert!(needs_update(&status, status.core_version.as_deref()));
        assert!(needs_update(&status, None));
    }
}
