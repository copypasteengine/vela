use anyhow::Result;
use serde::Serialize;
#[cfg(any(target_os = "macos", target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod unix;

#[cfg(any(target_os = "windows", test))]
#[path = "network_diagnostics/windows.rs"]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod windows;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkIssue {
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDiagnostics {
    pub checked_at: chrono::DateTime<chrono::Utc>,
    pub platform: String,
    pub issues: Vec<NetworkIssue>,
    pub outbound_interface: Option<String>,
    pub external_tun: bool,
    pub port_conflict: bool,
}

impl NetworkDiagnostics {
    pub fn ensure_probe_safe(&self) -> Result<()> {
        anyhow::ensure!(
            !self.external_tun,
            "检测到其他 VPN / TUN 正在接管路由，节点检测会被再次转发。请先关闭其他客户端的 TUN / VPN，再重新检测；可在设置 → 诊断查看详情"
        );
        Ok(())
    }

    pub fn ensure_connect_safe(&self) -> Result<()> {
        anyhow::ensure!(
            !self.external_tun,
            "检测到其他 VPN / TUN 正在接管路由，可能造成代理嵌套或出口变化。请先关闭其他客户端的 TUN / VPN，再连接；可在设置 → 诊断查看详情"
        );
        anyhow::ensure!(
            !self.port_conflict,
            "代理端口已被其他程序占用，请在设置 → 网络与资源更换端口，或在设置 → 诊断查看占用进程"
        );
        Ok(())
    }

    pub fn warning(&self) -> Option<String> {
        let messages = self
            .issues
            .iter()
            .filter(|issue| issue.level != "info")
            .map(|issue| issue.message.as_str())
            .collect::<Vec<_>>();
        (!messages.is_empty()).then(|| messages.join("；"))
    }
}

pub async fn inspect(
    own_core_pid: Option<u32>,
    own_tun_running: bool,
    own_tun_interfaces: &[String],
    proxy_port: u16,
    allow_lan: bool,
) -> Result<NetworkDiagnostics> {
    let mut report = NetworkDiagnostics {
        checked_at: chrono::Utc::now(),
        platform: std::env::consts::OS.into(),
        issues: Vec::new(),
        outbound_interface: None,
        external_tun: false,
        port_conflict: false,
    };
    #[cfg(target_os = "windows")]
    windows::inspect(
        &mut report,
        own_core_pid,
        own_tun_running,
        own_tun_interfaces,
        proxy_port,
        allow_lan,
    )
    .await?;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    unix::inspect(
        &mut report,
        own_core_pid,
        own_tun_running,
        own_tun_interfaces,
        proxy_port,
        allow_lan,
    )
    .await;
    let proxy_vars = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ]
    .into_iter()
    .filter(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()))
    .collect::<Vec<_>>();
    if !proxy_vars.is_empty() {
        report.issues.push(NetworkIssue {
            level: "warning".into(),
            message: format!(
                "检测到代理环境变量 {}，可能影响订阅或资源下载；节点检测与出口核验使用独立通道",
                proxy_vars.join("、")
            ),
        });
    }
    Ok(report)
}

pub(crate) async fn fingerprint() -> Result<Vec<String>> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        Ok(unix::routing_facts().await.fingerprint)
    }
    #[cfg(target_os = "windows")]
    {
        windows::fingerprint().await
    }
}

#[cfg(target_os = "windows")]
pub(crate) async fn inspect_windows_routes(own_tun_running: bool) -> Result<NetworkDiagnostics> {
    windows::inspect_routes(own_tun_running).await
}

#[cfg(target_os = "windows")]
pub(crate) async fn windows_native_interfaces(
    own_tun_interfaces: Vec<String>,
) -> Result<Vec<windows::native::NativeInterfaceDetails>> {
    windows::native_interfaces(own_tun_interfaces).await
}
