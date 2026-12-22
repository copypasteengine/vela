use super::*;
use crate::sync_util::MutexExt;
use std::{net::UdpSocket, time::SystemTime};

/// Observe local addresses and the OS-selected source address without sending
/// traffic. Two equal samples debounce address churn during a network switch.
pub(super) async fn fingerprint() -> Result<Vec<String>> {
    let mut addresses = tokio::task::spawn_blocking(|| -> Result<Vec<String>> {
        let mut collected = if_addrs::get_if_addrs()?
            .into_iter()
            .filter(|interface| !interface.is_loopback())
            .map(|interface| {
                let state = if interface.is_oper_up() { "up" } else { "down" };
                format!("{}:{}:{state}", interface.name, interface.ip())
            })
            .collect::<Vec<_>>();
        for (bind, target) in [("0.0.0.0:0", "192.0.2.1:9"), ("[::]:0", "[2001:db8::1]:9")] {
            if let Ok(socket) = UdpSocket::bind(bind) {
                // UDP connect only selects a route; no datagram is sent.
                if socket.connect(target).is_ok() {
                    if let Ok(local) = socket.local_addr() {
                        collected.push(format!("outbound:{}", local.ip()));
                    }
                }
            }
        }
        Ok(collected)
    })
    .await
    .map_err(|error| anyhow!("采集本地网络指纹失败：{error}"))??;
    // Missing diagnostics are an unknown sample, never an empty routing table.
    // Otherwise a slow Windows query can trigger a needless full core reload.
    addresses.extend(crate::network_diagnostics::fingerprint().await?);
    addresses.sort();
    addresses.dedup();
    Ok(addresses)
}

pub(super) struct NetworkWatch {
    last_tick: SystemTime,
    stable: Option<Vec<String>>,
    candidate: Option<Vec<String>>,
}

impl NetworkWatch {
    pub(super) fn new(now: SystemTime, initial: Option<Vec<String>>) -> Self {
        Self {
            last_tick: now,
            stable: initial,
            candidate: None,
        }
    }

    pub(super) fn observe(
        &mut self,
        now: SystemTime,
        current: Option<Vec<String>>,
    ) -> Option<&'static str> {
        let resumed = now
            .duration_since(self.last_tick)
            .is_ok_and(|gap| gap > Duration::from_secs(40));
        self.last_tick = now;
        if resumed {
            if let Some(current) = current {
                self.stable = Some(current);
            }
            self.candidate = None;
            return Some("检测到长时间暂停，正在检查连接");
        }
        let Some(current) = current else {
            self.candidate = None;
            return None;
        };
        if self.stable.is_none() {
            self.stable = Some(current);
            return None;
        }
        if self.stable.as_ref() == Some(&current) {
            self.candidate = None;
        } else if self.candidate.as_ref() == Some(&current) {
            self.stable = Some(current);
            self.candidate = None;
            return Some("网络接口、网关或 DNS 已变化，正在检查连接");
        } else {
            self.candidate = Some(current);
        }
        None
    }

    pub(super) fn settling(&self) -> bool {
        self.candidate.is_some()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Recovery {
    Refreshed,
    Restarted,
    Deferred,
    Cancelled,
}

impl AppInner {
    // Erase the future at the reconnect boundary: connect starts a new heartbeat.
    pub(super) fn recover_network_change(
        self: &Arc<Self>,
        expected_revision: u64,
        heartbeat: u64,
        reason: &'static str,
    ) -> futures_util::future::BoxFuture<'static, Result<Recovery>> {
        let inner = self.clone();
        Box::pin(async move {
            let _config = inner.config_apply.lock().await;
            if inner.ensure_connect_current(expected_revision).is_err()
                || inner.heartbeat_revision.load(Ordering::SeqCst) != heartbeat
                || !inner.connection.lock().await.connected
            {
                return Ok(Recovery::Cancelled);
            }
            // Download preparation may coexist with an active connection.
            // Actual core replacement holds this same configuration lock and
            // refuses connected sessions, so it cannot race this recovery.
            if inner.scan.lock().await.running {
                return Ok(Recovery::Deferred);
            }
            let system_mode =
                inner.data.read().await.connection_mode == ConnectionMode::SystemProxy;
            if system_mode {
                let port = inner.runtime_proxy_port.load(Ordering::SeqCst);
                let data_dir = inner.data_dir.clone();
                let ownership = tokio::task::spawn_blocking(move || {
                    system_proxy::verify_active(port, &data_dir)
                })
                .await??;
                if let Some(change) = ownership {
                    bail!("{change}；已取消自动恢复，保留当前系统代理设置");
                }
            }
            let network = inner.network_diagnostics().await?;
            let mode = inner.data.read().await.connection_mode;
            let locked_physical = if network.external_tun {
                inner.locked_physical_outbound_interface().await
            } else {
                None
            };
            network.ensure_connect_safe_for(mode, locked_physical.as_deref())?;
            inner.invalidate_lan_ipv4_cache();
            inner.ensure_connect_current(expected_revision)?;
            let pinned_missing = {
                let (pinned, fake_ip_net) = {
                    let data = inner.data.read().await;
                    (
                        data.default_outbound_interface.clone(),
                        data.dns.effective_fake_ip_net(),
                    )
                };
                if let Some(iface) = pinned {
                    let own_tun = inner.own_tun_interface_names().await;
                    let active = tokio::task::spawn_blocking(move || {
                        crate::network_interfaces::active_interface_names(
                            &own_tun,
                            Some(fake_ip_net),
                        )
                    })
                    .await
                    .unwrap_or_default();
                    (!active.contains(&iface)).then_some(iface)
                } else {
                    None
                }
            };
            if let Some(iface) = pinned_missing {
                inner.connection.lock().await.warning = Some(format!(
                    "网络变化：默认出站网卡「{iface}」当前不在线，等待恢复连接或在设置中切换网卡"
                ));
                inner.record_network_event(reason);
                inner.refresh_routing_warning().await;
                return Ok(Recovery::Refreshed);
            }
            let recovering_pinned_nic = inner.data.read().await.default_outbound_interface.is_some()
                || inner
                    .connection
                    .lock()
                    .await
                    .warning
                    .as_deref()
                    .is_some_and(|w| w.contains("默认出站网卡"));
            inner.connection.lock().await.warning = Some(format!("网络恢复：{reason}"));
            inner.record_network_event(reason);
            let refreshed = inner.refresh_network_runtime(expected_revision).await;
            inner.ensure_connect_current(expected_revision)?;
            if refreshed.is_ok() {
                if recovering_pinned_nic {
                    let controller = inner.runtime_controller.lock_recover().clone();
                    if let (Some(controller), Ok(client)) = (controller, mihomo_api::client()) {
                        let _ = mihomo_api::close_all_connections(&client, &controller).await;
                    }
                }
                inner.connection.lock().await.warning =
                    Some("网络变化后已重新加载配置并通过本地转发检查，正在核验实际出口".into());
                inner.refresh_routing_warning().await;
                inner.trigger_exit_check();
                return Ok(Recovery::Refreshed);
            }
            // One bounded restart, independent of public DNS/HTTP availability.
            // Cleanup failures must never be ignored before taking over again.
            inner.disconnect_locked().await?;
            inner.ensure_connect_current(expected_revision)?;
            inner
                .connect_locked_at(expected_revision)
                .await
                .context("网络变化后自动重建连接失败，请检查网络后手动连接")?;
            inner.connection.lock().await.warning =
                Some("网络变化后已自动重建连接，原有地区与固定节点设置已保留".into());
            inner.record_network_event("网络变化后已自动重建连接");
            Ok(Recovery::Restarted)
        })
    }

    pub(super) async fn refresh_network_runtime(&self, revision: u64) -> Result<()> {
        self.ensure_connect_current(revision)?;
        tokio::select! {
            biased;
            _ = async {
                while self.ensure_connect_current(revision).is_ok() { sleep(Duration::from_millis(25)).await; }
            } => bail!("连接已取消"),
            result = async {
                self.reload_runtime_config().await?;
                self.ensure_connect_current(revision)?;
                let readiness = self
                    .runtime_readiness
                    .lock_recover()
                    .clone()
                    .context("本地转发检查尚未就绪")?;
                readiness.wait().await
            } => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_changes_debounce_and_resume_is_detected_without_internet() {
        let start = SystemTime::now();
        let network = |name: &str| Some(vec![name.to_owned()]);
        let mut watch = NetworkWatch::new(start, network("home"));
        assert!(
            watch
                .observe(start + Duration::from_secs(10), network("offline"))
                .is_none()
        );
        assert!(watch.settling());
        assert!(
            watch
                .observe(start + Duration::from_secs(20), network("work"))
                .is_none()
        );
        assert!(
            watch
                .observe(start + Duration::from_secs(30), network("work"))
                .unwrap()
                .contains("接口")
        );
        assert!(!watch.settling());
        assert!(
            watch
                .observe(start + Duration::from_secs(40), None)
                .is_none()
        );
        assert!(
            watch
                .observe(start + Duration::from_secs(400), network("work"))
                .unwrap()
                .contains("暂停")
        );
        assert!(
            watch
                .observe(start + Duration::from_secs(410), network("work"))
                .is_none()
        );
        assert!(
            watch.observe(start, network("work")).is_none(),
            "clock correction must not cause a reconnect loop"
        );
    }

    #[tokio::test]
    async fn manual_cancel_interrupts_an_unresponsive_reload() {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sent, received) = tokio::sync::oneshot::channel();
        let fixture = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut byte = [0];
            socket.read_exact(&mut byte).await.unwrap();
            let _ = sent.send(());
            std::future::pending::<()>().await;
        });
        let dir = crate::test_support::TestDir::new();
        let mut data = StoredState::default();
        data.direct_only = true;
        let app = crate::test_support::app(dir.path(), data);
        *app.runtime_controller.lock().unwrap() = Some(mihomo_api::ControllerInfo {
            port,
            secret: "fixture".into(),
        });
        app.runtime_proxy_port.store(17899, Ordering::SeqCst);
        app.runtime_exit_probe_port.store(17900, Ordering::SeqCst);
        let worker = app.clone();
        let recovery = tokio::spawn(async move { worker.refresh_network_runtime(0).await });
        let began = tokio::time::timeout(Duration::from_secs(3), received).await;
        app.request_connection_cancel();
        let result = tokio::time::timeout(Duration::from_millis(500), recovery).await;
        fixture.abort();
        let _ = fixture.await;
        began.unwrap().unwrap();
        assert!(
            result
                .unwrap()
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("取消")
        );
        assert!(app.local_core.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn cancelled_or_replaced_sessions_never_restart() {
        let dir = crate::test_support::TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        app.connection.lock().await.connected = true;
        app.request_connection_cancel();
        assert_eq!(
            app.recover_network_change(0, 0, "fixture").await.unwrap(),
            Recovery::Cancelled
        );
        assert_eq!(
            app.recover_network_change(1, 42, "fixture").await.unwrap(),
            Recovery::Cancelled
        );
        assert!(app.runtime_controller.lock().unwrap().is_none());
        assert!(app.local_core.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn core_download_allows_recovery_while_active_scan_still_defers_it() {
        use tokio::io::AsyncReadExt;
        // Stop at the actual controller request, then cancel. This exercises
        // recovery without changing system proxy settings or starting a core.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sent, received) = tokio::sync::oneshot::channel();
        let fixture = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut byte = [0];
            socket.read_exact(&mut byte).await.unwrap();
            let _ = sent.send(());
            std::future::pending::<()>().await;
        });
        let dir = crate::test_support::TestDir::new();
        let app = crate::test_support::app(
            dir.path(),
            StoredState {
                direct_only: true,
                connection_mode: ConnectionMode::Tun,
                ..Default::default()
            },
        );
        app.connection.lock().await.connected = true;
        app.core_install_running.store(true, Ordering::SeqCst);
        *app.runtime_controller.lock().unwrap() = Some(mihomo_api::ControllerInfo {
            port,
            secret: "fixture".into(),
        });
        app.runtime_proxy_port.store(17899, Ordering::SeqCst);
        app.runtime_exit_probe_port.store(17900, Ordering::SeqCst);
        app.scan.lock().await.running = true;
        assert_eq!(
            app.recover_network_change(0, 0, "fixture").await.unwrap(),
            Recovery::Deferred
        );
        app.scan.lock().await.running = false;
        let recovery = tokio::spawn(app.recover_network_change(0, 0, "fixture"));
        let began = tokio::time::timeout(Duration::from_secs(3), received).await;
        app.request_connection_cancel();
        let result = tokio::time::timeout(Duration::from_millis(500), recovery).await;
        fixture.abort();
        let _ = fixture.await;
        began
            .expect("download deferred the controller reload")
            .unwrap();
        assert!(
            result
                .unwrap()
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("取消")
        );
        assert!(app.core_install_running.load(Ordering::SeqCst));
        assert!(app.config_apply.try_lock().is_ok());
        assert!(app.local_core.lock().unwrap().is_none());
    }

    #[tokio::test]
    #[ignore = "requires prepared Mihomo"]
    async fn local_forwarding_survives_refresh_and_transaction_rollback() {
        use crate::{
            core::{ProbeCore, ProbePorts},
            core_readiness::CoreReadiness,
            test_support::{self, TestDir},
        };
        let dir = TestDir::new();
        let mut data = StoredState::default();
        data.direct_only = true;
        let app = test_support::app(dir.path(), data.clone());
        let ports = ProbePorts::allocate().unwrap();
        let proxy = ports.proxy_port;
        let controller = mihomo_api::ControllerInfo {
            port: ports.controller_port,
            secret: ports.secret.clone(),
        };
        let exit = loop {
            let port = crate::core::allocate_local_port(proxy).unwrap();
            if port != controller.port {
                break port;
            }
        };
        let build = crate::config::build_runtime_config_with_controller(
            &data,
            proxy,
            false,
            controller.port,
            &controller.secret,
            exit,
            &app.runtime_dir,
        )
        .unwrap();
        let (readiness, yaml) = CoreReadiness::attach(&build.yaml).unwrap();
        let process = ProbeCore::start(&app.core_path().unwrap(), &app.runtime_dir, &yaml, ports)
            .await
            .unwrap();
        *app.runtime_controller.lock().unwrap() = Some(controller);
        *app.runtime_readiness.lock().unwrap() = Some(readiness.clone());
        app.runtime_proxy_port.store(proxy, Ordering::SeqCst);
        app.runtime_exit_probe_port.store(exit, Ordering::SeqCst);
        app.connection.lock().await.connected = true;
        let result = async {
            app.refresh_network_runtime(0).await?;
            readiness.wait().await?;
            // Force persistence to fail AFTER the new core config is applied.
            std::fs::create_dir(dir.path().join("state.json"))?;
            let error = app
                .transact_routing_data(|data| {
                    data.dns
                        .hosts
                        .insert("fixture.example".into(), vec!["192.0.2.1".into()]);
                    Ok(())
                })
                .await;
            anyhow::ensure!(error.is_err(), "save must fail");
            anyhow::ensure!(
                app.data.read().await.dns.hosts.is_empty(),
                "preferences must roll back"
            );
            readiness.wait().await?;
            app.request_connection_cancel();
            anyhow::ensure!(
                app.refresh_network_runtime(0).await.is_err(),
                "cancelled work must not reload"
            );
            Ok::<_, anyhow::Error>(())
        }
        .await;
        app.connection.lock().await.connected = false;
        process.stop().await;
        result.unwrap();
    }
}
