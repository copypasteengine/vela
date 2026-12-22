use crate::sync_util::MutexExt;
use anyhow::{Context, Result, anyhow, bail};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Child;
use tokio::time::sleep;

pub struct ProbeCore {
    child: Child,
    #[cfg(test)]
    pub proxy_port: u16,
    #[cfg(test)]
    controller_port: u16,
    #[cfg(test)]
    secret: String,
    log_path: PathBuf,
    config_path: PathBuf,
    work_dir: PathBuf,
    #[cfg(test)]
    api: reqwest::Client,
    log_pumps: Vec<tokio::task::JoinHandle<()>>,
}

struct ProbeFilesGuard {
    work_dir: PathBuf,
    keep: bool,
}

impl Drop for ProbeFilesGuard {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.work_dir);
        }
    }
}

pub struct ProbePorts {
    pub proxy_port: u16,
    pub controller_port: u16,
    pub secret: String,
}

#[cfg(test)]
mod validation_tests {
    use super::*;

    #[test]
    fn reservations_hold_tcp_and_udp_and_skip_excluded_ports() {
        let excluded = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let excluded_port = excluded.local_addr().unwrap().port();
        drop(excluded);
        let mut first = true;
        let reservation = reserve_port_with(&[excluded_port], |port| {
            let port = if std::mem::take(&mut first) {
                excluded_port
            } else {
                port
            };
            std::net::TcpListener::bind(("127.0.0.1", port))
        })
        .unwrap();
        let port = reservation.0.local_addr().unwrap().port();
        assert_ne!(port, excluded_port);
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_err());
        assert!(std::net::UdpSocket::bind(("127.0.0.1", port)).is_err());
        drop(reservation);
        check_proxy_port("127.0.0.1", port).unwrap();
        let routes = ProbeRoute::allocate(
            &crate::mihomo_api::ControllerInfo {
                port: excluded_port,
                secret: "fixture".into(),
            },
            &[excluded_port],
            4,
        )
        .unwrap();
        let ports: std::collections::HashSet<_> = routes.iter().map(|r| r.proxy_port).collect();
        assert_eq!(ports.len(), 4);
        for port in ports {
            assert_ne!(port, excluded_port);
            check_proxy_port("127.0.0.1", port).unwrap();
        }
    }

    #[test]
    fn ephemeral_ports_skip_udp_only_occupancy() {
        let occupied = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let blocked = occupied.local_addr().unwrap().port();
        let mut first = true;
        let port = free_port_with(|suggested| {
            let candidate = if first {
                assert_eq!(suggested, 0);
                blocked
            } else {
                // Repeating bind(0) can keep returning Windows UDP exclusions.
                assert_ne!(
                    suggested, 0,
                    "must move to an explicit candidate after a UDP failure"
                );
                suggested
            };
            first = false;
            std::net::TcpListener::bind(("127.0.0.1", candidate))
        })
        .unwrap();
        assert_ne!(port, blocked);
        check_proxy_port("127.0.0.1", port).unwrap();
    }

    #[test]
    fn ephemeral_ports_retry_tcp_conflicts_and_access_denials() {
        use std::io::{Error, ErrorKind};
        let mut attempts = 0;
        let port = free_port_with(|candidate| {
            attempts += 1;
            match attempts {
                1 => Err(Error::from(ErrorKind::PermissionDenied)),
                2 => Err(Error::from(ErrorKind::AddrInUse)),
                _ => std::net::TcpListener::bind(("127.0.0.1", candidate)),
            }
        })
        .unwrap();
        assert!(attempts >= 3);
        check_proxy_port("127.0.0.1", port).unwrap();
    }

    #[test]
    fn ephemeral_port_retries_are_bounded_and_preserve_the_os_error() {
        let mut attempts = 0;
        let error = free_port_with(|_| {
            attempts += 1;
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        })
        .unwrap_err();
        assert_eq!(attempts, 64);
        assert!(error.to_string().contains("无法分配 TCP/UDP"));
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn ephemeral_ports_do_not_retry_unrelated_socket_errors() {
        let mut attempts = 0;
        let error = free_port_with(|_| {
            attempts += 1;
            Err(std::io::Error::from(std::io::ErrorKind::OutOfMemory))
        })
        .unwrap_err();
        assert_eq!(attempts, 1);
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::OutOfMemory
        );
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core"]
    async fn cancelling_startup_stops_the_core_and_removes_probe_files() {
        let dir = crate::test_support::TestDir::new();
        let binary = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        let ports = ProbePorts::allocate().unwrap();
        let controller = ports.controller_port;
        // Keep startup from becoming ready even after the controller appears.
        let _blocked_udp = std::net::UdpSocket::bind(("127.0.0.1", ports.proxy_port)).unwrap();
        let yaml = crate::config::build_probe_config(
            &crate::test_support::config(),
            ports.proxy_port,
            controller,
            &ports.secret,
            dir.path(),
        )
        .unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let start = ProbeCore::start_cancellable(&binary, dir.path(), &yaml, ports, Some(&cancel));
        tokio::pin!(start);
        tokio::select! {
            result = &mut start => panic!("blocked listener must keep startup pending: {}", result.err().map(|e|e.to_string()).unwrap_or_default()),
            ready = tokio::time::timeout(Duration::from_secs(8), async {
                while tokio::net::TcpStream::connect(("127.0.0.1", controller)).await.is_err() {
                    sleep(Duration::from_millis(20)).await;
                }
            }) => ready.unwrap(),
        }
        cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        let result = tokio::time::timeout(Duration::from_secs(3), &mut start)
            .await
            .unwrap();
        assert!(result.is_err_and(|error| error.to_string() == "已取消"));
        assert!(
            tokio::net::TcpStream::connect(("127.0.0.1", controller))
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core"]
    async fn concurrent_probe_cores_have_separate_cache_and_selection_state() {
        let directory = crate::test_support::TestDir::new();
        // A corrupt parent cache must not prevent either isolated probe starting.
        let marker = b"existing runtime cache must remain untouched";
        std::fs::write(directory.path().join("cache.db"), marker).unwrap();
        let core = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        let state = crate::test_support::config();
        let start = || async {
            let ports = ProbePorts::allocate().unwrap();
            let yaml = crate::config::build_probe_config(
                &state,
                ports.proxy_port,
                ports.controller_port,
                &ports.secret,
                directory.path(),
            )
            .unwrap();
            ProbeCore::start(&core, directory.path(), &yaml, ports)
                .await
                .unwrap()
        };
        let (first, second) = tokio::join!(start(), start());
        assert_ne!(first.work_dir, second.work_dir);
        first.select_global(&state.nodes[0].name).await.unwrap();
        second.select_global("DIRECT").await.unwrap();
        for (probe, expected) in [(&first, state.nodes[0].name.as_str()), (&second, "DIRECT")] {
            let response: serde_json::Value = probe
                .api
                .get(format!(
                    "http://127.0.0.1:{}/proxies/GLOBAL",
                    probe.controller_port
                ))
                .bearer_auth(&probe.secret)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(response["now"].as_str(), Some(expected));
        }
        let first_dir = first.work_dir.clone();
        let second_dir = second.work_dir.clone();
        first.stop().await;
        second.stop().await;
        assert!(!first_dir.exists() && !second_dir.exists());
        assert_eq!(
            std::fs::read(directory.path().join("cache.db")).unwrap(),
            marker
        );
    }

    #[tokio::test]
    async fn probe_route_does_not_reuse_keepalive_tunnel_across_node_switches() {
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let active_node = Arc::new(Mutex::new(String::from("US-Node")));
        let ctrl_node = active_node.clone();
        let ctrl_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ctrl_port = ctrl_listener.local_addr().unwrap().port();
        let ctrl_task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = ctrl_listener.accept().await else {
                    break;
                };
                let ctrl_node = ctrl_node.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut byte = [0u8; 1024];
                    loop {
                        let Ok(n) = socket.read(&mut byte).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&byte[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..pos]);
                            let len = head
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    k.eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                                .unwrap_or(0);
                            if buf.len() >= pos + 4 + len {
                                if let Ok(v) = serde_json::from_slice::<serde_json::Value>(
                                    &buf[pos + 4..pos + 4 + len],
                                ) {
                                    if let Some(name) = v.get("name").and_then(|n| n.as_str()) {
                                        *ctrl_node.lock().unwrap() = name.to_string();
                                    }
                                }
                                let _ = socket
                                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                    .await;
                                return;
                            }
                        }
                    }
                });
            }
        });

        // Emulate Mihomo: a pooled keep-alive connection keeps the exit node
        // selected at dial time even after PUT /proxies/{group} switches nodes.
        let proxy_node = active_node.clone();
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy_task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = proxy_listener.accept().await else {
                    break;
                };
                let bound_node = proxy_node.lock().unwrap().clone();
                tokio::spawn(async move {
                    loop {
                        let mut head = Vec::new();
                        while !head.ends_with(b"\r\n\r\n") {
                            let Ok(b) = socket.read_u8().await else {
                                return;
                            };
                            head.push(b);
                            if head.len() > 8192 {
                                return;
                            }
                        }
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                            bound_node.len(),
                            bound_node
                        );
                        if socket.write_all(response.as_bytes()).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });

        let route = ProbeRoute {
            proxy_port,
            controller_port: ctrl_port,
            secret: "fixture".into(),
            api: crate::mihomo_api::client().unwrap(),
            group: "PIN-PROBE-0".into(),
            selected: Default::default(),
            selection_gate: Default::default(),
            lane_gate: Default::default(),
        };

        route.select_global("US-Node").await.unwrap();
        let first = route
            .proxied_client()
            .unwrap()
            .get("http://lookup.example/geo")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(first, "US-Node");

        route.select_global("JP-Node").await.unwrap();
        let second = route
            .proxied_client()
            .unwrap()
            .get("http://lookup.example/geo")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(
            second, "JP-Node",
            "second probe must open a fresh proxy tunnel instead of reusing US-Node's keep-alive connection"
        );

        ctrl_task.abort();
        proxy_task.abort();
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core"]
    async fn rejects_invalid_node_credentials_before_they_can_poison_a_running_config() {
        let binary_name = if cfg!(windows) {
            "mihomo.exe"
        } else {
            "mihomo"
        };
        let core = std::env::var_os("VELA_TEST_CORE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/bin")
                    .join(binary_name)
            });
        let directory =
            std::env::temp_dir().join(format!("vela-validate-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        crate::storage::restrict_dir(&directory).unwrap();
        let input = serde_json::json!({
            "name": "validation-node", "protocol": "shadowsocks", "server": "127.0.0.1",
            "port": 443, "cipher": "aes-128-gcm", "password": "test-password",
        });
        let make_yaml = |input| {
            let parsed =
                crate::manual::parsed_from_manual(serde_json::from_value(input).unwrap()).unwrap();
            let state = crate::models::StoredState {
                nodes: vec![crate::nodes::build_manual_node(parsed, &[], None)],
                ..crate::models::StoredState::default()
            };
            crate::config::build_probe_config(
                &state,
                17899,
                17900,
                "test-controller-secret",
                &directory,
            )
            .unwrap()
        };
        validate_config(&core, &directory, &make_yaml(input.clone()))
            .await
            .unwrap();
        let mut invalid = input;
        invalid["cipher"] = "2022-blake3-aes-128-gcm".into();
        invalid["password"] = "short-key".into();
        let result = validate_config(&core, &directory, &make_yaml(invalid)).await;
        let leftovers = std::fs::read_dir(&directory)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("validate-"))
            .count();
        std::fs::remove_dir_all(directory).unwrap();
        assert_eq!(leftovers, 0);
        assert!(result.unwrap_err().to_string().contains("节点配置无效"));
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core"]
    async fn manual_and_share_link_transports_are_accepted_by_mihomo() {
        let core = std::env::var_os("VELA_TEST_CORE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/bin")
                    .join(crate::core_manager::binary_name())
            });
        let directory =
            std::env::temp_dir().join(format!("vela-transports-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        crate::storage::restrict_dir(&directory).unwrap();
        let mut nodes = Vec::new();
        for protocol in [
            "shadowsocks",
            "trojan",
            "vmess",
            "vless",
            "hysteria2",
            "tuic",
        ] {
            let networks: &[&str] = if matches!(protocol, "vmess" | "vless") {
                &["tcp", "ws", "grpc", "h2", "http"]
            } else {
                &["tcp"]
            };
            for network in networks {
                let input = serde_json::json!({
                    "name": format!("manual-{protocol}-{network}"),
                    "protocol": protocol,
                    "server": "127.0.0.1",
                    "port": 443,
                    "password": "test-password",
                    "uuid": "bb584f40-c0fb-4f5f-ae37-785d8e180a6c",
                    "cipher": if protocol == "vmess" { "auto" } else { "aes-128-gcm" },
                    "tls": true,
                    "sni": "audit.example",
                    "network": network,
                    "host": "audit.example",
                    "path": "/audit"
                });
                let parsed =
                    crate::manual::parsed_from_manual(serde_json::from_value(input).unwrap())
                        .unwrap();
                nodes.push(crate::nodes::build_manual_node(parsed, &nodes, None));
            }
        }
        let vmess = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            r#"{"ps":"link-vmess-h2","add":"127.0.0.1","port":443,"id":"bb584f40-c0fb-4f5f-ae37-785d8e180a6c","net":"h2","host":"audit.example","path":"/audit","tls":"tls","sni":"audit.example"}"#,
        );
        let links = format!(
            "vmess://{vmess}\nvless://bb584f40-c0fb-4f5f-ae37-785d8e180a6c@127.0.0.1:443?type=h2&path=/audit&host=audit.example&security=tls&sni=audit.example#link-vless-h2\ntrojan://test-password@127.0.0.1:443?sni=audit.example#link-trojan"
        );
        let links = format!(
            "{links}\nvless://bb584f40-c0fb-4f5f-ae37-785d8e180a6c@127.0.0.1:443?security=tls&type=xhttp&host=cdn.example&path=%2Fgateway&mode=packet-up#link-xhttp\nvless://bb584f40-c0fb-4f5f-ae37-785d8e180a6c@127.0.0.1:443?type=tcp&headerType=http&host=cdn.example&path=%2Fgateway#link-http-header\nvless://bb584f40-c0fb-4f5f-ae37-785d8e180a6c@127.0.0.1:443?type=httpupgrade&host=cdn.example&path=%2Fgateway#link-upgrade\nhysteria2://alice:secret@127.0.0.1:443#link-hy2-userpass"
        );
        for parsed in crate::subscription::parse_share_links(&links).unwrap() {
            nodes.push(crate::nodes::build_manual_node(parsed, &nodes, None));
        }
        let state = crate::models::StoredState {
            nodes,
            ..crate::models::StoredState::default()
        };
        let yaml =
            crate::config::build_probe_config(&state, 17899, 17900, "test-secret", &directory)
                .unwrap();
        let result = validate_config(&core, &directory, &yaml).await;
        std::fs::remove_dir_all(directory).unwrap();
        result.unwrap();
    }
}

struct ValidationFile(PathBuf);

impl Drop for ValidationFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub async fn validate_config(core_path: &Path, runtime_dir: &Path, yaml: &str) -> Result<()> {
    tokio::fs::create_dir_all(runtime_dir).await?;
    let file = ValidationFile(runtime_dir.join(format!("validate-{}.yaml", uuid::Uuid::new_v4())));
    crate::storage::write_private_async(&file.0, yaml.as_bytes()).await?;
    let output = tokio::time::timeout(
        Duration::from_secs(15),
        crate::process::command(core_path)
            .args(["-t", "-d"])
            .arg(runtime_dir)
            .arg("-f")
            .arg(&file.0)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("节点配置校验超时，请重试")?
    .context("无法启动内核校验节点配置")?;
    if !output.status.success() {
        let logs = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        );
        let detail = logs
            .lines()
            .filter(|line| line.contains("error") || line.contains("failed"))
            .filter(|line| !line.starts_with("configuration file "))
            .map(|line| {
                line.split_once(" msg=")
                    .and_then(|(_, message)| serde_json::from_str::<String>(message).ok())
                    .unwrap_or_else(|| line.trim().to_string())
            })
            .take(3)
            .collect::<Vec<_>>()
            .join("\n");
        bail!(
            "节点配置无效：{}",
            if detail.is_empty() {
                "内核未接受该配置"
            } else {
                &detail
            }
        );
    }
    Ok(())
}

impl ProbePorts {
    pub fn allocate() -> Result<Self> {
        let proxy_port = free_port()?;
        let controller_port = free_port_excluding(proxy_port)?;
        Ok(Self {
            proxy_port,
            controller_port,
            secret: uuid::Uuid::new_v4().simple().to_string(),
        })
    }
}

impl ProbeCore {
    #[cfg(test)]
    pub async fn start(
        core_path: &Path,
        runtime_dir: &Path,
        yaml: &str,
        ports: ProbePorts,
    ) -> Result<Self> {
        Self::start_cancellable(core_path, runtime_dir, yaml, ports, None).await
    }

    async fn start_cancellable(
        core_path: &Path,
        runtime_dir: &Path,
        yaml: &str,
        ports: ProbePorts,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<Self> {
        anyhow::ensure!(
            !cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::SeqCst)),
            "已取消"
        );
        let (readiness, yaml) = crate::core_readiness::CoreReadiness::attach(yaml)?;
        tokio::fs::create_dir_all(runtime_dir).await?;
        let ProbePorts {
            proxy_port: _proxy_port,
            controller_port: _controller_port,
            secret: _secret,
        } = ports;
        let work_dir = runtime_dir.join(format!("probe-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir(&work_dir).await?;
        crate::storage::restrict_dir(&work_dir)?;
        let config_path = work_dir.join("config.yaml");
        let log_path = work_dir.join("probe.log");
        let mut files = ProbeFilesGuard {
            work_dir: work_dir.clone(),
            keep: false,
        };
        crate::storage::write_private_async(&config_path, yaml.as_bytes()).await?;
        let log =
            vela_runtime::logs::RotatingLog::open(&log_path, vela_runtime::logs::PROBE_POLICY)?;
        let mut child = crate::process::command(core_path)
            .arg("-d")
            .arg(&work_dir)
            .arg("-f")
            .arg(&config_path)
            .current_dir(&work_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("无法启动 Mihomo 内核：{}", core_path.display()))?;

        let log = std::sync::Arc::new(std::sync::Mutex::new(log));
        let mut log_pumps = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            log_pumps.push(pump_probe_log(stdout, log.clone()));
        }
        if let Some(stderr) = child.stderr.take() {
            log_pumps.push(pump_probe_log(stderr, log));
        }
        #[cfg(test)]
        let api = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(6))
            .build()?;
        let probe = Self {
            child,
            #[cfg(test)]
            proxy_port: _proxy_port,
            #[cfg(test)]
            controller_port: _controller_port,
            #[cfg(test)]
            secret: _secret,
            log_path,
            config_path,
            work_dir,
            #[cfg(test)]
            api,
            log_pumps,
        };
        let ready = tokio::select! {
            biased;
            _ = wait_for_cancel(cancel) => {
                // Await actual child termination before releasing scan.running
                // or removing its files, including on Windows.
                probe.stop().await;
                bail!("已取消");
            }
            ready = readiness.wait() => ready,
        };
        match ready {
            Ok(()) => {
                files.keep = true;
                Ok(probe)
            }
            Err(error) => {
                // Terminate the child and drain log pumps before reading the
                // log or removing the work directory (required on Windows,
                // where open handles otherwise block cleanup).
                let log_path = probe.log_path.clone();
                probe.stop().await;
                let logs = tokio::fs::read_to_string(&log_path)
                    .await
                    .unwrap_or_default();
                let detail = logs
                    .lines()
                    .rev()
                    .take(8)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                Err(anyhow!(
                    "{error}{}",
                    if detail.is_empty() {
                        String::new()
                    } else {
                        format!("\n{detail}")
                    }
                ))
            }
        }
    }

    #[cfg(test)]
    pub async fn test_log(&self) -> String {
        tokio::fs::read_to_string(&self.log_path)
            .await
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub fn route(&self) -> ProbeRoute {
        ProbeRoute {
            proxy_port: self.proxy_port,
            controller_port: self.controller_port,
            secret: self.secret.clone(),
            api: self.api.clone(),
            group: "GLOBAL".into(),
            selected: Default::default(),
            selection_gate: Default::default(),
            lane_gate: Default::default(),
        }
    }
    #[cfg(test)]
    pub fn proxied_client(&self) -> Result<reqwest::Client> {
        self.route().proxied_client()
    }
    #[cfg(test)]
    pub async fn select_global(&self, name: &str) -> Result<()> {
        self.route().select_global(name).await
    }

    /// Independent Mihomo listeners and select groups keep parallel probes from
    /// changing one another's route. One core owns DNS, chains and all protocols.
    #[cfg(test)]
    pub async fn start_parallel(
        core_path: &Path,
        runtime_dir: &Path,
        yaml: &str,
        ports: ProbePorts,
        concurrency: usize,
    ) -> Result<(Self, Vec<ProbeRoute>)> {
        Self::start_parallel_cancellable(core_path, runtime_dir, yaml, ports, concurrency, None)
            .await
    }

    pub async fn start_parallel_cancellable(
        core_path: &Path,
        runtime_dir: &Path,
        yaml: &str,
        ports: ProbePorts,
        concurrency: usize,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<(Self, Vec<ProbeRoute>)> {
        let routes = ProbeRoute::allocate(
            &crate::mihomo_api::ControllerInfo {
                port: ports.controller_port,
                secret: ports.secret.clone(),
            },
            &[ports.proxy_port, ports.controller_port],
            concurrency,
        )?;
        let yaml = ProbeRoute::attach(yaml, &routes)?;
        let core = Self::start_cancellable(core_path, runtime_dir, &yaml, ports, cancel).await?;
        Ok((core, routes))
    }

    pub async fn stop(mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        for pump in self.log_pumps.drain(..) {
            let _ = pump.await;
        }
        let _ = tokio::fs::remove_file(&self.config_path).await;
        let _ = tokio::fs::remove_file(&self.log_path).await;
        let _ = tokio::fs::remove_dir_all(&self.work_dir).await;
    }
}

impl Drop for ProbeCore {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        for pump in &self.log_pumps {
            pump.abort();
        }
    }
}

fn pump_probe_log(
    mut input: impl tokio::io::AsyncRead + Unpin + Send + 'static,
    log: std::sync::Arc<std::sync::Mutex<vela_runtime::logs::RotatingLog>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut bytes = [0; 8192];
        while let Ok(count) = input.read(&mut bytes).await {
            if count == 0 {
                break;
            }
            if let Ok(mut log) = log.lock() {
                let _ = log.append(&bytes[..count]);
            }
        }
    })
}

fn free_port() -> Result<u16> {
    free_port_with(|port| std::net::TcpListener::bind(("127.0.0.1", port)))
}

fn free_port_with(
    candidate: impl FnMut(u16) -> std::io::Result<std::net::TcpListener>,
) -> Result<u16> {
    let (tcp, _udp) = reserve_port_with(&[], candidate)?;
    Ok(tcp.local_addr()?.port())
}

fn reserve_port_with(
    excluded: &[u16],
    mut candidate: impl FnMut(u16) -> std::io::Result<std::net::TcpListener>,
) -> Result<(std::net::TcpListener, std::net::UdpSocket)> {
    let mut last_error = None;
    let mut attempted = std::collections::HashSet::new();
    for attempt in 0..64 {
        // Windows bind(0) may repeatedly pick a TCP port from a UDP exclusion
        // range. After the first attempt, try distinct unprivileged ports
        // across the range instead of relying on that allocator again.
        let suggested = if attempt == 0 {
            0
        } else {
            loop {
                let port = rand::random_range(1024..=u16::MAX);
                if attempted.insert(port) {
                    break port;
                }
            }
        };
        // Hold TCP while checking UDP: a Mihomo mixed/probe listener needs both.
        let tcp = match candidate(suggested) {
            Ok(tcp) => tcp,
            Err(error) if retryable_port_error(&error) => {
                last_error = Some(error);
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        let port = tcp.local_addr()?.port();
        attempted.insert(port);
        if excluded.contains(&port) {
            last_error = Some(std::io::Error::from(std::io::ErrorKind::AddrInUse));
            continue;
        }
        match std::net::UdpSocket::bind(("127.0.0.1", port)) {
            Ok(udp) => return Ok((tcp, udp)),
            Err(error) if retryable_port_error(&error) => last_error = Some(error),
            Err(error) => return Err(error.into()),
        }
    }
    Err(anyhow::Error::from(last_error.unwrap())).context("无法分配 TCP/UDP 均可用的本地端口")
}

fn retryable_port_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied
    )
}

async fn wait_for_cancel(cancel: Option<&std::sync::atomic::AtomicBool>) {
    let Some(cancel) = cancel else {
        return std::future::pending().await;
    };
    while !cancel.load(std::sync::atomic::Ordering::SeqCst) {
        sleep(Duration::from_millis(20)).await;
    }
}

pub const MAX_LAN_LISTEN_INTERFACES: usize = 32;

pub fn normalize_lan_listen_interfaces(items: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for item in items {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub fn validate_lan_listen_interfaces(items: &[String], own_tun: &[String]) -> Result<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in items {
        anyhow::ensure!(
            !raw.chars().any(char::is_control),
            "局域网监听网卡名称不能包含控制字符"
        );
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        anyhow::ensure!(trimmed.len() <= 128, "局域网监听网卡名称过长");
        anyhow::ensure!(
            !crate::network_interfaces::is_own_tun_interface(trimmed, own_tun),
            "局域网监听网卡不能指向应用自身的 TUN 接口"
        );
        if seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    anyhow::ensure!(
        out.len() <= MAX_LAN_LISTEN_INTERFACES,
        "局域网监听网卡最多 {MAX_LAN_LISTEN_INTERFACES} 块"
    );
    Ok(out)
}

pub fn normalize_lan_allowed_ips(items: &[String]) -> Result<Vec<String>> {
    anyhow::ensure!(items.len() <= 64, "局域网允许来源网段最多 64 条");
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in items {
        anyhow::ensure!(
            !raw.chars().any(char::is_control),
            "允许来源网段不能包含控制字符"
        );
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let net: ipnet::IpNet = if let Ok(ip) = trimmed.parse::<std::net::IpAddr>() {
            ipnet::IpNet::from(ip)
        } else {
            trimmed
                .parse()
                .with_context(|| format!("允许来源网段格式无效：{trimmed}（示例：192.168.1.0/24）"))?
        };
        let canonical = net.trunc().to_string();
        if seen.insert(canonical.clone()) {
            out.push(canonical);
        }
    }
    Ok(out)
}

pub fn resolve_lan_bind_ips(
    listen_interfaces: &[String],
    ipv6_enabled: bool,
    own_tun: &[String],
    fake_ip_net: Option<ipnet::Ipv4Net>,
) -> Vec<String> {
    let selected: std::collections::HashSet<&str> = listen_interfaces
        .iter()
        .map(|item| item.trim())
        .filter(|item| !item.is_empty())
        .collect();
    if selected.is_empty() {
        return Vec::new();
    }
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut ips = std::collections::BTreeSet::new();
    for iface in interfaces {
        if !iface.is_oper_up()
            || iface.is_loopback()
            || crate::network_interfaces::is_hard_excluded_interface(&iface.name, own_tun)
            || !selected.contains(iface.name.as_str())
        {
            continue;
        }
        match iface.ip() {
            std::net::IpAddr::V4(v4) => {
                if !v4.is_loopback()
                    && !v4.is_unspecified()
                    && !v4.is_link_local()
                    && !v4.is_multicast()
                    && !is_fake_ip_benchmark(v4, fake_ip_net)
                {
                    ips.insert(v4.to_string());
                }
            }
            std::net::IpAddr::V6(v6) if ipv6_enabled => {
                if !v6.is_loopback()
                    && !v6.is_unspecified()
                    && !v6.is_multicast()
                    && !crate::network_interfaces::is_link_local_v6(v6)
                {
                    ips.insert(v6.to_string());
                }
            }
            _ => {}
        }
    }
    ips.into_iter().collect()
}

pub fn runtime_proxy_port(allow_lan: bool, port: u16) -> Result<u16> {
    runtime_proxy_port_for(allow_lan, &[], false, None, port)
}

pub fn runtime_proxy_port_for(
    allow_lan: bool,
    listen_interfaces: &[String],
    ipv6_enabled: bool,
    fake_ip_net: Option<ipnet::Ipv4Net>,
    port: u16,
) -> Result<u16> {
    anyhow::ensure!(port != 0, "代理端口需为 1–65535 的整数");
    if !allow_lan {
        check_proxy_port("127.0.0.1", port)?;
        return Ok(port);
    }
    if listen_interfaces.is_empty() {
        check_proxy_port("0.0.0.0", port)?;
        return Ok(port);
    }
    check_proxy_port("127.0.0.1", port)?;
    for ip in resolve_lan_bind_ips(listen_interfaces, ipv6_enabled, &[], fake_ip_net) {
        check_proxy_port(&ip, port)?;
    }
    Ok(port)
}

pub fn check_proxy_port(host: &str, port: u16) -> Result<()> {
    let explain = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::AddrInUse => {
            anyhow!("代理端口 {port} 已被占用，请在设置 → 网络与资源中选择其他端口")
        }
        std::io::ErrorKind::PermissionDenied => {
            anyhow!("当前系统不允许使用端口 {port}，请选择其他端口")
        }
        _ => anyhow!("代理端口 {port} 不可用：{error}"),
    };
    let _tcp = std::net::TcpListener::bind((host, port)).map_err(explain)?;
    let _udp = std::net::UdpSocket::bind((host, port)).map_err(explain)?;
    Ok(())
}

pub fn allocate_local_port(excluded: u16) -> Result<u16> {
    free_port_excluding(excluded)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanAddress {
    pub interface: String,
    pub display_name: Option<String>,
    pub ip: String,
    pub preferred: bool,
    pub is_virtual: bool,
    pub listening: bool,
}

fn udp_default_ipv4() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:80").ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then(|| address.to_string())
}

#[cfg(test)]
pub fn lan_ipv4() -> Option<String> {
    lan_addresses().into_iter().next().map(|entry| entry.ip)
}

pub fn lan_ipv4_for(fake_ip_net: Option<ipnet::Ipv4Net>) -> Option<String> {
    lan_addresses_for(fake_ip_net)
        .into_iter()
        .next()
        .map(|entry| entry.ip)
}

pub fn lan_ipv4_for_selection(
    fake_ip_net: Option<ipnet::Ipv4Net>,
    listen_interfaces: &[String],
    default_outbound_interface: Option<&str>,
) -> Option<String> {
    select_lan_ipv4(
        lan_addresses_for(fake_ip_net),
        listen_interfaces,
        default_outbound_interface,
        || resolve_lan_bind_ips(listen_interfaces, false, &[], fake_ip_net),
    )
}

fn select_lan_ipv4(
    entries: Vec<LanAddress>,
    listen_interfaces: &[String],
    default_outbound_interface: Option<&str>,
    virtual_fallback: impl FnOnce() -> Vec<String>,
) -> Option<String> {
    let selected: std::collections::HashSet<&str> = listen_interfaces
        .iter()
        .map(|item| item.trim())
        .filter(|item| !item.is_empty())
        .collect();
    let mut matching: Vec<LanAddress> = if selected.is_empty() {
        entries
    } else {
        entries
            .into_iter()
            .filter(|entry| selected.contains(entry.interface.as_str()))
            .collect()
    };
    if let Some(default_iface) = default_outbound_interface
        .map(str::trim)
        .filter(|item| !item.is_empty())
    {
        matching.sort_by_key(|entry| {
            (
                entry.is_virtual,
                entry.interface != default_iface,
                !entry.preferred,
            )
        });
    }
    if let Some(ip) = matching.into_iter().next().map(|entry| entry.ip) {
        return Some(ip);
    }
    if !selected.is_empty() {
        let mut fallback_ips: Vec<String> = virtual_fallback()
            .into_iter()
            .filter(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok())
            .collect();
        fallback_ips.sort();
        fallback_ips.dedup();
        if let Some(ip) = fallback_ips.into_iter().next() {
            return Some(ip);
        }
    }
    None
}

pub fn lan_addresses_from_interfaces(
    interfaces: &[crate::network_interfaces::NetworkInterfaceView],
    listen_interfaces: &[String],
    default_outbound_interface: Option<&str>,
    allow_lan: bool,
) -> Vec<LanAddress> {
    let selected: std::collections::HashSet<&str> = listen_interfaces
        .iter()
        .map(|item| item.trim())
        .filter(|item| !item.is_empty())
        .collect();
    let restrict_listening = allow_lan && !selected.is_empty();
    let default_iface = default_outbound_interface
        .map(str::trim)
        .filter(|item| !item.is_empty());
    let mut seen = std::collections::HashSet::new();
    let mut rows: Vec<(bool, bool, bool, bool, bool, bool, String, String, Option<String>)> =
        Vec::new();
    for iface in interfaces {
        if !iface.usable {
            continue;
        }
        let listening = allow_lan && (selected.is_empty() || selected.contains(iface.name.as_str()));
        let matches_default = default_iface == Some(iface.name.as_str());
        for ip in &iface.ipv4 {
            let Ok(v4) = ip.parse::<std::net::Ipv4Addr>() else {
                continue;
            };
            if v4.is_loopback() || v4.is_unspecified() || v4.is_link_local() {
                continue;
            }
            if !seen.insert(ip.clone()) {
                continue;
            }
            rows.push((
                restrict_listening && listening,
                !iface.is_virtual,
                matches_default,
                iface.is_default,
                iface.has_gateway,
                v4.is_private(),
                iface.name.clone(),
                ip.clone(),
                iface.display_name.clone(),
            ));
        }
    }
    rows.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.3.cmp(&a.3))
            .then_with(|| b.4.cmp(&a.4))
            .then_with(|| b.5.cmp(&a.5))
            .then_with(|| a.6.cmp(&b.6))
            .then_with(|| a.7.cmp(&b.7))
    });
    let preferred_index = rows
        .iter()
        .position(|row| {
            let is_virtual = !row.1;
            let listening = allow_lan && (selected.is_empty() || selected.contains(row.6.as_str()));
            !is_virtual && (!allow_lan || listening)
        })
        .or_else(|| (!rows.is_empty()).then_some(0));
    rows.into_iter()
        .enumerate()
        .map(|(index, (_, is_physical, _, _, _, _, interface, ip, display_name))| {
            let listening =
                allow_lan && (selected.is_empty() || selected.contains(interface.as_str()));
            LanAddress {
                interface,
                display_name,
                ip,
                preferred: preferred_index == Some(index),
                is_virtual: !is_physical,
                listening,
            }
        })
        .collect()
}

fn is_fake_ip_benchmark(v4: std::net::Ipv4Addr, fake_ip_net: Option<ipnet::Ipv4Net>) -> bool {
    let [a, b, _, _] = v4.octets();
    // RFC 2544 (198.18.0.0/15) is reserved for benchmark tests and used by Clash/Mihomo TUN Fake-IP.
    (a == 198 && (b == 18 || b == 19)) || fake_ip_net.is_some_and(|net| net.contains(&v4))
}

fn is_indexed_prefix(lower: &str, prefix: &str) -> bool {
    lower == prefix
        || lower
            .strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn is_virtual_lan_interface(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if is_indexed_prefix(&lower, "lo") || is_indexed_prefix(&lower, "ap") {
        return true;
    }
    const VIRTUAL_PREFIXES: &[&str] = &[
        "utun",
        "tun",
        "tap",
        "wg",
        "tailscale",
        "feth",
        "awdl",
        "llw",
        "anpi",
        "bridge",
        "br-",
        "docker",
        "veth",
        "virbr",
        "vmnet",
        "vboxnet",
        "podman",
        "cni",
        "flannel",
        "zt",
        "ham",
        "npf",
        "wintun",
        "vela",
    ];
    if VIRTUAL_PREFIXES
        .iter()
        .any(|prefix| lower == *prefix || lower.starts_with(prefix))
    {
        return true;
    }
    const VIRTUAL_CONTAINS: &[&str] = &[
        "vethernet",
        "hyper-v",
        "wsl",
        "loopback",
        "vmware",
        "virtualbox",
        "teredo",
        "isatap",
    ];
    VIRTUAL_CONTAINS.iter().any(|token| lower.contains(token))
}

fn lan_interface_priority(name: &str, v4: std::net::Ipv4Addr) -> u8 {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let is_physical_name = lower.starts_with("en")
        || lower.starts_with("eth")
        || lower.starts_with("wlan")
        || lower.starts_with("wl")
        || lower.contains("wi-fi")
        || lower.contains("wifi")
        || lower.contains("ethernet")
        || lower.contains("local area connection")
        || trimmed.contains("以太网")
        || trimmed.contains("本地连接")
        || trimmed.contains("无线网络");
    let is_rfc1918 = v4.is_private();
    match (is_physical_name, is_rfc1918) {
        (true, true) => 0,
        (false, true) => 1,
        (true, false) => 2,
        (false, false) => 3,
    }
}

#[cfg(test)]
pub fn lan_addresses() -> Vec<LanAddress> {
    lan_addresses_for(None)
}

pub fn lan_addresses_for(fake_ip_net: Option<ipnet::Ipv4Net>) -> Vec<LanAddress> {
    let preferred_ip = udp_default_ipv4();
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return preferred_ip
            .into_iter()
            .filter(|ip| {
                ip.parse::<std::net::Ipv4Addr>()
                    .map(|v4| !is_fake_ip_benchmark(v4, fake_ip_net))
                    .unwrap_or(true)
            })
            .map(|ip| LanAddress {
                interface: "default".into(),
                display_name: None,
                ip,
                preferred: true,
                is_virtual: false,
                listening: true,
            })
            .collect();
    };
    let mut seen = std::collections::HashSet::new();
    let mut candidates: Vec<(u8, String, String)> = Vec::new();
    for iface in interfaces {
        let std::net::IpAddr::V4(v4) = iface.ip() else {
            continue;
        };
        if !iface.is_oper_up()
            || v4.is_loopback()
            || v4.is_unspecified()
            || v4.is_link_local()
            || is_fake_ip_benchmark(v4, fake_ip_net)
            || is_virtual_lan_interface(&iface.name)
        {
            continue;
        }
        let ip = v4.to_string();
        if !seen.insert(ip.clone()) {
            continue;
        }
        let priority = lan_interface_priority(&iface.name, v4);
        candidates.push((priority, iface.name, ip));
    }
    let has_preferred_candidate = preferred_ip
        .as_deref()
        .is_some_and(|pref| candidates.iter().any(|(_, _, ip)| ip == pref));
    candidates.sort_by(|a, b| {
        let a_pref = has_preferred_candidate && preferred_ip.as_deref() == Some(a.2.as_str());
        let b_pref = has_preferred_candidate && preferred_ip.as_deref() == Some(b.2.as_str());
        b_pref
            .cmp(&a_pref)
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let mut out: Vec<LanAddress> = candidates
        .into_iter()
        .enumerate()
        .map(|(index, (_, interface, ip))| LanAddress {
            interface,
            display_name: None,
            ip,
            preferred: index == 0,
            is_virtual: false,
            listening: true,
        })
        .collect();
    if out.is_empty() {
        if let Some(ip) = preferred_ip {
            if ip
                .parse::<std::net::Ipv4Addr>()
                .map(|v4| !is_fake_ip_benchmark(v4, fake_ip_net))
                .unwrap_or(true)
            {
                out.push(LanAddress {
                    interface: "default".into(),
                    display_name: None,
                    ip,
                    preferred: true,
                    is_virtual: false,
                    listening: true,
                });
            }
        }
    }
    out
}

#[allow(dead_code)]
pub fn check_lan_expansion(port: u16) -> Result<()> {
    check_lan_expansion_for(port, None, None)
}

pub fn check_lan_expansion_for(
    port: u16,
    listen_ips: Option<&[String]>,
    fake_ip_net: Option<ipnet::Ipv4Net>,
) -> Result<()> {
    if let Some(ips) = listen_ips {
        let mut checked = std::collections::HashSet::new();
        for ip in ips {
            let trimmed = ip.trim();
            if trimmed.is_empty() || trimmed == "127.0.0.1" || trimmed == "::1" {
                continue;
            }
            if checked.insert(trimmed.to_string()) {
                check_proxy_port(trimmed, port)?;
            }
        }
        return Ok(());
    }
    let interfaces = if_addrs::get_if_addrs().context("无法检查局域网接口，请稍后重试")?;
    let mut checked = std::collections::HashSet::new();
    for interface in interfaces {
        if !interface.is_oper_up() {
            continue;
        }
        if let std::net::IpAddr::V4(address) = interface.ip() {
            if !address.is_loopback()
                && !address.is_unspecified()
                && !address.is_link_local()
                && !is_fake_ip_benchmark(address, fake_ip_net)
                && checked.insert(address)
            {
                check_proxy_port(&address.to_string(), port)?;
            }
        }
    }
    Ok(())
}

#[allow(dead_code)]
pub async fn verify_proxy_listener(port: u16, allow_lan: bool) -> Result<()> {
    verify_proxy_listener_for(port, allow_lan, None).await
}

#[allow(dead_code)]
pub async fn verify_proxy_listener_for(
    port: u16,
    allow_lan: bool,
    fake_ip_net: Option<ipnet::Ipv4Net>,
) -> Result<()> {
    let mut expected = vec!["127.0.0.1".to_owned()];
    if allow_lan {
        if let Some(address) = lan_ipv4_for(fake_ip_net) {
            expected.push(address);
        }
    }
    verify_proxy_listeners(port, &expected, &[]).await
}

pub(crate) fn ip_allowed_by_lan_acl(ip: &str, lan_allowed_ips: &[String]) -> bool {
    if lan_allowed_ips.is_empty() {
        return true;
    }
    let Ok(addr) = ip.trim().parse::<std::net::IpAddr>() else {
        return true;
    };
    if addr.is_loopback() {
        return true;
    }
    lan_allowed_ips.iter().any(|entry| {
        let trimmed = entry.trim();
        let net = trimmed
            .parse::<ipnet::IpNet>()
            .or_else(|_| trimmed.parse::<std::net::IpAddr>().map(ipnet::IpNet::from));
        net.is_ok_and(|n| n.contains(&addr))
    })
}

pub async fn verify_proxy_listeners(
    port: u16,
    expected_hosts: &[String],
    forbidden_hosts: &[String],
) -> Result<()> {
    verify_proxy_listeners_with_acl(port, expected_hosts, forbidden_hosts, &[]).await
}

pub async fn verify_proxy_listeners_with_acl(
    port: u16,
    expected_hosts: &[String],
    forbidden_hosts: &[String],
    lan_allowed_ips: &[String],
) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut expected = Vec::new();
    if !expected_hosts.iter().any(|h| h == "127.0.0.1") {
        expected.push("127.0.0.1".to_owned());
    }
    for host in expected_hosts {
        let trimmed = host.trim();
        if !trimmed.is_empty() && !expected.iter().any(|h| h == trimmed) {
            expected.push(trimmed.to_owned());
        }
    }
    for host in expected {
        let require_socks = ip_allowed_by_lan_acl(&host, lan_allowed_ips);
        let mut ready = false;
        for _ in 0..12 {
            let check = async {
                let mut stream = tokio::net::TcpStream::connect((host.as_str(), port)).await?;
                if !require_socks {
                    // Host LAN IP is intentionally excluded from lan-allowed-ips:
                    // Mihomo rejects its SOCKS5 handshake by ACL, so confirm TCP listen only.
                    return Ok::<_, std::io::Error>(true);
                }
                stream.write_all(&[5, 1, 0]).await?;
                let mut response = [0; 2];
                stream.read_exact(&mut response).await?;
                Ok::<_, std::io::Error>(response == [5, 0])
            };
            if matches!(
                tokio::time::timeout(Duration::from_millis(350), check).await,
                Ok(Ok(true))
            ) {
                ready = true;
                break;
            }
            sleep(Duration::from_millis(80)).await;
        }
        anyhow::ensure!(ready, "代理监听未在 {host}:{port} 生效，原设置已保留");
    }
    for host in forbidden_hosts {
        let trimmed = host.trim();
        if trimmed.is_empty() || trimmed == "127.0.0.1" || trimmed == "::1" {
            continue;
        }
        let mut closed = false;
        for _ in 0..6 {
            let connected = tokio::time::timeout(
                Duration::from_millis(200),
                tokio::net::TcpStream::connect((trimmed, port)),
            )
            .await;
            if !matches!(connected, Ok(Ok(_))) {
                closed = true;
                break;
            }
            sleep(Duration::from_millis(80)).await;
        }
        anyhow::ensure!(
            closed,
            "局域网监听地址 {trimmed}:{port} 尚未关闭，需要重启内核以释放端口"
        );
    }
    Ok(())
}

fn free_port_excluding(excluded: u16) -> Result<u16> {
    let (tcp, _udp) = reserve_port_with(&[excluded], |port| {
        std::net::TcpListener::bind(("127.0.0.1", port))
    })?;
    Ok(tcp.local_addr()?.port())
}

pub fn find_core_path(resource_dir: &Path) -> Option<PathBuf> {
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
    candidates.into_iter().find(|path| path.is_file())
}

#[derive(Clone)]
pub struct ProbeRoute {
    proxy_port: u16,
    controller_port: u16,
    secret: String,
    api: reqwest::Client,
    group: String,
    selected: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    selection_gate: std::sync::Arc<tokio::sync::Mutex<()>>,
    lane_gate: std::sync::Arc<tokio::sync::Mutex<()>>,
}
impl ProbeRoute {
    pub fn allocate(
        controller: &crate::mihomo_api::ControllerInfo,
        excluded: &[u16],
        concurrency: usize,
    ) -> Result<Vec<Self>> {
        let mut reservations = Vec::new();
        let mut routes = Vec::new();
        let selection_gate = std::sync::Arc::new(tokio::sync::Mutex::new(()));
        for _ in 0..concurrency.clamp(1, 8) {
            let socket = reserve_port_with(excluded, |port| {
                std::net::TcpListener::bind(("127.0.0.1", port))
            })?;
            routes.push(Self {
                proxy_port: socket.0.local_addr()?.port(),
                controller_port: controller.port,
                secret: controller.secret.clone(),
                api: crate::mihomo_api::client()?,
                group: format!("PIN-PROBE-{}", uuid::Uuid::new_v4().simple()),
                selected: Default::default(),
                selection_gate: selection_gate.clone(),
                lane_gate: Default::default(),
            });
            reservations.push(socket);
        }
        Ok(routes)
    }

    pub fn attach_value(document: &mut serde_yaml::Value, routes: &[Self]) -> Result<()> {
        let mut names = document["proxies"]
            .as_sequence()
            .context("探测配置缺少节点")?
            .iter()
            .map(|n| n["name"].clone())
            .collect::<Vec<_>>();
        if names.is_empty() {
            names.push("REJECT".into());
        }
        let mut groups = document["proxy-groups"]
            .as_sequence()
            .cloned()
            .unwrap_or_default();
        let mut listeners = document["listeners"]
            .as_sequence()
            .cloned()
            .unwrap_or_default();
        for route in routes {
            let mut lane_names = names.clone();
            if let Some(selected) = route.selected.lock_recover().as_deref() {
                if let Some(index) = lane_names
                    .iter()
                    .position(|name| name.as_str() == Some(selected))
                {
                    let selected = lane_names.remove(index);
                    lane_names.insert(0, selected);
                }
            }
            groups.push(serde_yaml::to_value(
                json!({"name":route.group,"type":"select","proxies":lane_names}),
            )?);
            listeners.push(serde_yaml::to_value(json!({"name":route.group,"type":"mixed","listen":"127.0.0.1","port":route.proxy_port,"proxy":route.group}))?);
        }
        document["proxy-groups"] = serde_yaml::Value::Sequence(groups);
        document["listeners"] = serde_yaml::Value::Sequence(listeners);
        // Explicit listener proxies bypass user routing, including direct rules.
        // The ordinary mixed port retains its original mode and rules.
        Ok(())
    }

    pub fn attach(yaml: &str, routes: &[Self]) -> Result<String> {
        let mut document: serde_yaml::Value = serde_yaml::from_str(yaml)?;
        Self::attach_value(&mut document, routes)?;
        Ok(serde_yaml::to_string(&document)?)
    }

    /// Serialize all four probe lanes without reserving sockets or running a core.
    pub(crate) fn capacity_config(yaml: &str) -> Result<String> {
        let api = crate::mihomo_api::client()?;
        let routes = (0..4)
            .map(|i| Self {
                proxy_port: 65530 + i,
                controller_port: 47802,
                secret: String::new(),
                api: api.clone(),
                group: format!("PIN-PROBE-{i:032x}"),
                selected: Default::default(),
                selection_gate: Default::default(),
                lane_gate: Default::default(),
            })
            .collect::<Vec<_>>();
        Self::attach(yaml, &routes)
    }

    pub fn proxy_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.proxy_port)
    }

    pub fn proxy_port(&self) -> u16 {
        self.proxy_port
    }

    pub fn controller_info(&self) -> crate::mihomo_api::ControllerInfo {
        crate::mihomo_api::ControllerInfo {
            port: self.controller_port,
            secret: self.secret.clone(),
        }
    }

    pub fn proxied_client(&self) -> Result<reqwest::Client> {
        // Never reuse a reqwest Client or idle connection pool across node switches:
        // Mihomo's PUT /proxies/{group} only affects new connections, so a pooled
        // HTTP/2 or keep-alive CONNECT tunnel would keep exiting through an earlier
        // node and misattribute its IP/country to subsequent nodes on this lane.
        let proxy = reqwest::Proxy::all(self.proxy_url())?;
        Ok(reqwest::Client::builder()
            .no_proxy()
            .proxy(proxy)
            .pool_max_idle_per_host(0)
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(10))
            .user_agent("Vela/0.1")
            .build()?)
    }

    pub async fn select_global(&self, node_name: &str) -> Result<()> {
        let _selection = self.lock_selection().await;
        let response = self
            .api
            .put(format!(
                "http://127.0.0.1:{}/proxies/{}",
                self.controller_port,
                utf8_percent_encode(&self.group, NON_ALPHANUMERIC)
            ))
            .bearer_auth(&self.secret)
            .json(&json!({ "name": node_name }))
            .send()
            .await
            .context("切换探测节点失败")?;
        if !response.status().is_success() {
            bail!(
                "切换探测节点失败：HTTP {} {}",
                response.status(),
                response.text().await.unwrap_or_default()
            );
        }
        *self.selected.lock_recover() = Some(node_name.to_owned());
        Ok(())
    }

    pub async fn lock_selection(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.selection_gate.lock().await
    }

    pub async fn lock_lane(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.lane_gate.lock().await
    }

    pub async fn delay(&self, node_name: &str) -> Result<u32> {
        let encoded = utf8_percent_encode(node_name, NON_ALPHANUMERIC).to_string();
        let url = format!(
            "http://127.0.0.1:{}/proxies/{encoded}/delay?timeout=6000&url={}",
            self.controller_port,
            utf8_percent_encode("https://www.gstatic.com/generate_204", NON_ALPHANUMERIC)
        );
        let response = self
            .api
            .get(url)
            .bearer_auth(&self.secret)
            .timeout(Duration::from_millis(8000))
            .send()
            .await
            .context("延迟检测请求失败")?;
        if !response.status().is_success() {
            bail!("延迟检测失败：HTTP {}", response.status());
        }
        let value: serde_json::Value = response.json().await?;
        value
            .get("delay")
            .and_then(serde_json::Value::as_u64)
            .filter(|&delay| delay > 0)
            .map(|value| value as u32)
            .ok_or_else(|| anyhow!("节点没有返回延迟数据"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn lan_filters_exclude_tun_and_fake_ip_and_rank_physical_lan_first() {
        assert!(is_fake_ip_benchmark(Ipv4Addr::new(198, 18, 0, 1), None));
        assert!(is_fake_ip_benchmark(Ipv4Addr::new(198, 19, 255, 254), None));
        assert!(!is_fake_ip_benchmark(Ipv4Addr::new(192, 168, 5, 122), None));

        assert!(is_virtual_lan_interface("utun6"));
        assert!(is_virtual_lan_interface("tun0"));
        assert!(is_virtual_lan_interface("docker0"));
        assert!(is_virtual_lan_interface("awdl0"));
        assert!(is_virtual_lan_interface("lo"));
        assert!(is_virtual_lan_interface("lo0"));
        assert!(is_virtual_lan_interface("ap0"));
        assert!(is_virtual_lan_interface("vEthernet (WSL)"));
        assert!(is_virtual_lan_interface("vEthernet (Default Switch)"));
        assert!(!is_virtual_lan_interface("en0"));
        assert!(!is_virtual_lan_interface("eth0"));
        assert!(!is_virtual_lan_interface("Wi-Fi"));
        assert!(!is_virtual_lan_interface("Local Area Connection"));
        assert!(!is_virtual_lan_interface("以太网"));

        assert_eq!(
            lan_interface_priority("以太网", Ipv4Addr::new(192, 168, 1, 10)),
            0
        );
        assert_eq!(
            lan_interface_priority("Local Area Connection", Ipv4Addr::new(10, 0, 0, 5)),
            0
        );
        assert!(
            lan_interface_priority("en0", Ipv4Addr::new(192, 168, 5, 122))
                < lan_interface_priority("custom0", Ipv4Addr::new(10, 0, 0, 2))
        );
        for entry in lan_addresses() {
            assert!(!is_virtual_lan_interface(&entry.interface));
            if let Ok(ip) = entry.ip.parse::<Ipv4Addr>() {
                assert!(!is_fake_ip_benchmark(ip, None));
            }
        }
    }

    #[test]
    fn lan_addresses_from_interfaces_ranks_listening_physical_default_and_normalizes_cidrs() {
        use crate::network_interfaces::NetworkInterfaceView;
        let views = vec![
            NetworkInterfaceView {
                name: "docker0".into(),
                display_name: None,
                ipv4: vec!["172.17.0.1".into()],
                ipv6: vec![],
                is_default: false,
                has_gateway: false,
                is_physical: false,
                is_virtual: true,
                usable: true,
            },
            NetworkInterfaceView {
                name: "en0".into(),
                display_name: Some("Wi-Fi".into()),
                ipv4: vec!["192.168.5.10".into()],
                ipv6: vec![],
                is_default: true,
                has_gateway: true,
                is_physical: true,
                is_virtual: false,
                usable: true,
            },
            NetworkInterfaceView {
                name: "en5".into(),
                display_name: Some("USB Ethernet".into()),
                ipv4: vec!["172.16.25.162".into()],
                ipv6: vec![],
                is_default: false,
                has_gateway: true,
                is_physical: true,
                is_virtual: false,
                usable: true,
            },
        ];
        let all = lan_addresses_from_interfaces(&views, &[], Some("en5"), true);
        assert_eq!(all.iter().map(|a| a.interface.as_str()).collect::<Vec<_>>(), vec!["en5", "en0", "docker0"]);
        assert!(all[0].preferred && all[0].listening && !all[0].is_virtual);
        assert!(all[2].is_virtual && all[2].listening);

        let scoped = lan_addresses_from_interfaces(&views, &["en0".into()], Some("en5"), true);
        assert_eq!(scoped[0].interface, "en0");
        assert!(scoped[0].listening && scoped[0].preferred);
        assert!(!scoped[1].listening);
        assert!(!scoped[2].listening);

        let normalized = normalize_lan_allowed_ips(&[
            " 192.168.1.50 ".into(),
            "192.168.1.5/24".into(),
            "192.168.1.9/24".into(),
            "fd00::1".into(),
        ])
        .unwrap();
        assert_eq!(
            normalized,
            vec!["192.168.1.50/32", "192.168.1.0/24", "fd00::1/128"]
        );
        assert!(normalize_lan_allowed_ips(&["not-a-cidr".into()]).is_err());
    }

    #[test]
    fn select_lan_ipv4_prefers_explicit_and_default_nics_and_falls_back_to_virtual_bind_ips() {
        let entries = vec![
            LanAddress {
                interface: "en0".into(),
                display_name: Some("Wi-Fi".into()),
                ip: "192.168.5.10".into(),
                preferred: true,
                is_virtual: false,
                listening: true,
            },
            LanAddress {
                interface: "en5".into(),
                display_name: Some("Ethernet".into()),
                ip: "172.16.25.162".into(),
                preferred: false,
                is_virtual: false,
                listening: true,
            },
        ];
        // All-NIC mode respects default_outbound_interface.
        assert_eq!(
            select_lan_ipv4(entries.clone(), &[], Some("en5"), || vec!["10.99.0.1".into()]),
            Some("172.16.25.162".into())
        );
        // Explicit physical NIC picks only that NIC.
        assert_eq!(
            select_lan_ipv4(entries.clone(), &["en0".into()], Some("en5"), || vec!["10.99.0.1".into()]),
            Some("192.168.5.10".into())
        );
        // Explicit virtual NIC (absent from physical lan_addresses_for) falls back to resolve_lan_bind_ips IPv4.
        assert_eq!(
            select_lan_ipv4(
                entries.clone(),
                &["docker0".into()],
                Some("en5"),
                || vec!["fd00::1".into(), "172.17.0.1".into()],
            ),
            Some("172.17.0.1".into())
        );
        // Offline explicit NIC returns None instead of falling back to another physical NIC.
        assert_eq!(
            select_lan_ipv4(entries, &["missing0".into()], Some("en5"), Vec::new),
            None
        );
    }

    #[test]
    fn ip_allowed_by_lan_acl_respects_loopback_and_cidrs() {
        let acl = vec!["203.0.113.0/24".into(), "192.168.5.88".into()];
        assert!(ip_allowed_by_lan_acl("127.0.0.1", &acl));
        assert!(ip_allowed_by_lan_acl("::1", &acl));
        assert!(ip_allowed_by_lan_acl("203.0.113.42", &acl));
        assert!(ip_allowed_by_lan_acl("192.168.5.88", &acl));
        assert!(!ip_allowed_by_lan_acl("192.168.5.122", &acl));
        assert!(ip_allowed_by_lan_acl("192.168.5.122", &[]));
    }

    #[test]
    fn validate_lan_listen_interfaces_and_allowed_ips_reject_control_chars_tun_and_excess() {
        assert!(validate_lan_listen_interfaces(&["en0\n".into()], &[]).is_err());
        assert!(validate_lan_listen_interfaces(&["vela0".into()], &[]).is_err());
        assert!(validate_lan_listen_interfaces(&["utun9".into()], &["utun9".into()]).is_err());
        let too_many: Vec<String> = (0..=MAX_LAN_LISTEN_INTERFACES)
            .map(|i| format!("eth{i}"))
            .collect();
        assert!(validate_lan_listen_interfaces(&too_many, &[]).is_err());
        assert_eq!(
            validate_lan_listen_interfaces(&[" en0 ".into(), "en0".into(), "".into()], &[]).unwrap(),
            vec!["en0"]
        );
        assert!(normalize_lan_allowed_ips(&["192.168.1.0/24\n".into()]).is_err());
    }
}
