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
    #[cfg(test)]
    pub fn ensure_probe_safe(&self) -> Result<()> {
        self.ensure_probe_safe_for(None).map(|_| ())
    }

    pub fn ensure_probe_safe_for(
        &self,
        locked_physical_iface: Option<&str>,
    ) -> Result<Option<String>> {
        if self.external_tun {
            if let Some(iface) = locked_physical_iface
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                return Ok(Some(format!(
                    "检测到其他 VPN / TUN 正在运行，已通过锁定的物理网卡「{iface}」执行节点检测"
                )));
            }
            anyhow::bail!(
                "检测到其他 VPN / TUN 正在接管路由，节点检测会被再次转发。请先关闭其他客户端的 TUN / VPN（或在设置中锁定在线物理出站网卡），再重新检测；可在设置 → 诊断查看详情"
            );
        }
        Ok(None)
    }

    #[cfg(test)]
    pub fn ensure_connect_safe(&self) -> Result<()> {
        self.ensure_connect_safe_for(crate::models::ConnectionMode::SystemProxy, None)
            .map(|_| ())
    }

    pub fn ensure_connect_safe_for(
        &self,
        mode: crate::models::ConnectionMode,
        locked_physical_iface: Option<&str>,
    ) -> Result<Option<String>> {
        anyhow::ensure!(
            !self.port_conflict,
            "代理端口已被其他程序占用，请在设置 → 网络与资源更换端口，或在设置 → 诊断查看占用进程"
        );
        if self.external_tun {
            if mode == crate::models::ConnectionMode::SystemProxy {
                if let Some(iface) = locked_physical_iface
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    return Ok(Some(format!(
                        "检测到其他 VPN / TUN 正在运行；因已锁定在线物理网卡「{iface}」（系统代理模式），代理流量将直接从该网卡出站，不会经过外部 VPN"
                    )));
                }
                anyhow::bail!(
                    "检测到其他 VPN / TUN 正在接管路由，可能造成代理嵌套或出口变化。请先关闭其他客户端的 TUN / VPN，或在设置中锁定在线物理出站网卡后以系统代理模式连接；可在设置 → 诊断查看详情"
                );
            }
            anyhow::bail!(
                "检测到其他 VPN / TUN 正在接管路由，TUN 模式不支持与其他 VPN / TUN 同时开启。请先关闭其他客户端的 TUN / VPN，或切换至系统代理模式并锁定在线物理出站网卡；可在设置 → 诊断查看详情"
            );
        }
        Ok(None)
    }

    #[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
    pub fn warning(&self) -> Option<String> {
        self.warning_with_coexistence(None)
    }

    pub fn warning_with_coexistence(&self, coexistence_note: Option<&str>) -> Option<String> {
        let mut messages: Vec<&str> = Vec::new();
        if let Some(note) = coexistence_note
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            messages.push(note);
        }
        for issue in &self.issues {
            if issue.level == "info" {
                continue;
            }
            if coexistence_note.is_some()
                && issue.level == "error"
                && (issue.message.contains("VPN / TUN")
                    || issue.message.contains("TUN / VPN")
                    || ((issue.message.contains("虚拟接口") || issue.message.contains("虚拟网卡"))
                        && issue.message.contains("接管")))
            {
                continue;
            }
            messages.push(issue.message.as_str());
        }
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
    let proxy_vars = collect_proxy_env_vars(proxy_port);
    if !proxy_vars.is_empty() {
        report.issues.push(NetworkIssue {
            level: "info".into(),
            message: format!(
                "检测到代理环境变量 {}（Vela 内部下载与核验均绕过环境变量，仅可能影响本机命令行工具）",
                proxy_vars.join("、")
            ),
        });
    }
    Ok(report)
}

fn points_to_own_proxy_port(value: &str, own_proxy_port: u16) -> bool {
    if own_proxy_port == 0 {
        return false;
    }
    let mut trimmed = value.trim();
    for prefix in ["http://", "https://", "socks5://", "socks5h://", "socks://"] {
        if let Some(rest) = trimmed
            .get(..prefix.len())
            .filter(|head| head.eq_ignore_ascii_case(prefix))
            .map(|_| &trimmed[prefix.len()..])
        {
            trimmed = rest;
            break;
        }
    }
    let authority = trimmed.split('/').next().unwrap_or_default();
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, rest)| rest)
        .unwrap_or(authority);
    let port_suffix = format!(":{own_proxy_port}");
    let Some(host) = host_port.strip_suffix(&port_suffix) else {
        return false;
    };
    host == "127.0.0.1"
        || host.eq_ignore_ascii_case("localhost")
        || host == "[::1]"
        || host == "::1"
}

fn detect_proxy_env_vars(
    vars: &[(&str, String)],
    own_proxy_port: u16,
    case_insensitive: bool,
) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for (key, value) in vars {
        let trimmed = value.trim();
        if trimmed.is_empty() || points_to_own_proxy_port(trimmed, own_proxy_port) {
            continue;
        }
        let dedup_key = if case_insensitive {
            key.to_ascii_lowercase()
        } else {
            (*key).to_string()
        };
        if seen.insert(dedup_key) {
            result.push((*key).to_string());
        }
    }
    result
}

fn collect_proxy_env_vars(own_proxy_port: u16) -> Vec<String> {
    const KEYS: [&str; 6] = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ];
    let vars = KEYS
        .into_iter()
        .filter_map(|key| {
            std::env::var_os(key).map(|value| (key, value.to_string_lossy().into_owned()))
        })
        .collect::<Vec<_>>();
    detect_proxy_env_vars(&vars, own_proxy_port, cfg!(target_os = "windows"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_env_detection_ignores_self_loopback_and_deduplicates_case() {
        let vars = vec![
            ("HTTP_PROXY", "http://127.0.0.1:7890".into()),
            ("http_proxy", "http://127.0.0.1:7890/".into()),
            ("HTTPS_PROXY", "https://localhost:7890".into()),
            ("ALL_PROXY", "socks5h://[::1]:7890".into()),
        ];
        assert!(detect_proxy_env_vars(&vars, 7890, true).is_empty());

        let external = vec![
            ("HTTP_PROXY", "http://10.0.0.2:8080".into()),
            ("http_proxy", "http://10.0.0.2:8080".into()),
            ("HTTPS_PROXY", " ".into()),
            ("ALL_PROXY", "socks5://192.168.1.5:1080".into()),
        ];
        assert_eq!(
            detect_proxy_env_vars(&external, 7890, true),
            vec!["HTTP_PROXY", "ALL_PROXY"]
        );
        assert_eq!(
            detect_proxy_env_vars(&external, 7890, false),
            vec!["HTTP_PROXY", "http_proxy", "ALL_PROXY"]
        );

        let report = NetworkDiagnostics {
            checked_at: chrono::Utc::now(),
            platform: "windows".into(),
            issues: vec![NetworkIssue {
                level: "info".into(),
                message: "检测到代理环境变量 HTTP_PROXY（Vela 内部下载与核验均绕过环境变量，仅可能影响本机命令行工具）".into(),
            }],
            outbound_interface: None,
            external_tun: false,
            port_conflict: false,
        };
        assert!(report.warning().is_none());
    }

    #[test]
    fn external_tun_relaxed_only_for_system_proxy_or_probe_with_locked_physical_nic() {
        use crate::models::ConnectionMode;
        let report = NetworkDiagnostics {
            checked_at: chrono::Utc::now(),
            platform: "macos".into(),
            issues: vec![
                NetworkIssue {
                    level: "error".into(),
                    message: "虚拟接口 utun4 正在接管大范围路由，请关闭对应 VPN / TUN 后重试".into(),
                },
                NetworkIssue {
                    level: "warning".into(),
                    message: "其他代理进程正在运行：Clash（PID 99）".into(),
                },
            ],
            outbound_interface: Some("utun4".into()),
            external_tun: true,
            port_conflict: false,
        };
        // Unlocked SystemProxy hard-blocks.
        assert!(report.ensure_connect_safe_for(ConnectionMode::SystemProxy, None).is_err());
        // TUN mode ALWAYS hard-blocks even with a locked physical NIC.
        assert!(report.ensure_connect_safe_for(ConnectionMode::Tun, Some("en0")).is_err());
        // SystemProxy with locked online physical NIC succeeds with coexistence warning & strips VPN error.
        let note = report
            .ensure_connect_safe_for(ConnectionMode::SystemProxy, Some("en0"))
            .unwrap()
            .expect("coexistence warning required");
        assert!(note.contains("en0"));
        let combined = report.warning_with_coexistence(Some(&note)).unwrap();
        assert!(combined.contains("en0"));
        assert!(combined.contains("Clash"));
        assert!(!combined.contains("请关闭对应 VPN / TUN"));

        // Port conflict still hard-blocks even in SystemProxy + locked physical NIC.
        let mut conflicted = report.clone();
        conflicted.port_conflict = true;
        assert!(conflicted.ensure_connect_safe_for(ConnectionMode::SystemProxy, Some("en0")).is_err());

        // Probe safety mirrors locked physical requirement.
        assert!(report.ensure_probe_safe_for(None).is_err());
        let probe_note = report.ensure_probe_safe_for(Some("en0")).unwrap();
        assert!(probe_note.unwrap().contains("en0"));
    }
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
