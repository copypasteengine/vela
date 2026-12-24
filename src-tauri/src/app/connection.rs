use super::*;
use crate::sync_util::MutexExt;

impl AppInner {
    pub fn request_connection_cancel(&self) {
        self.connect_revision.fetch_add(1, Ordering::SeqCst);
        self.scan_resume_connection.store(false, Ordering::SeqCst);
    }

    pub(super) fn ensure_connect_current(&self, revision: u64) -> Result<()> {
        anyhow::ensure!(
            self.connect_revision.load(Ordering::SeqCst) == revision
                && !self.shutting_down.load(Ordering::SeqCst),
            "连接已取消"
        );
        Ok(())
    }

    async fn connect_stage<T>(
        &self,
        revision: u64,
        stage: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        self.ensure_connect_current(revision)?;
        tokio::select! {
            biased;
            _ = async {
                while self.ensure_connect_current(revision).is_ok() { sleep(Duration::from_millis(25)).await; }
            } => bail!("连接已取消"),
            result = stage => result,
        }
    }

    pub async fn connect(self: &Arc<Self>) -> Result<ActionResult> {
        let revision = self.connect_revision.load(Ordering::SeqCst);
        let _config = self.lock_config_after_background_scan().await?;
        self.connect_locked_at(revision).await
    }

    pub(super) async fn connect_locked_at(self: &Arc<Self>, revision: u64) -> Result<ActionResult> {
        self.ensure_connect_current(revision)?;
        anyhow::ensure!(!self.shutting_down.load(Ordering::SeqCst), "应用正在退出");
        let already_connected = {
            let mut connection = self.connection.lock().await;
            if connection.starting {
                bail!("正在连接，请稍候");
            }
            let already = connection.connected;
            if !already {
                connection.starting = true;
                connection.error = None;
                connection.warning = None;
            }
            already
        };
        if already_connected {
            return Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: Some("已连接".into()),
            });
        }
        self.invalidate_exit_check().await;
        let result = self.connect_inner(revision).await;
        match result {
            Ok(message) => Ok(ActionResult {
                snapshot: self.snapshot().await,
                message,
            }),
            Err(error) => {
                let cleanup_error = self.cleanup_runtime().await.err();
                {
                    let mut connection = self.connection.lock().await;
                    connection.starting = false;
                    connection.connected = false;
                    connection.started_at = None;
                    connection.proxy_port = None;
                    connection.core_pid = None;
                    connection.upload_bps = None;
                    connection.download_bps = None;
                    connection.traffic_checked_at = None;
                    connection.error = (self.connect_revision.load(Ordering::SeqCst) == revision)
                        .then(|| error.to_string());
                    connection.warning =
                        cleanup_error.map(|cleanup| format!("连接失败后清理未完成：{cleanup}"));
                }
                Err(error)
            }
        }
    }

    pub(super) async fn connect_inner(self: &Arc<Self>, revision: u64) -> Result<Option<String>> {
        if self.scan.lock().await.running {
            bail!("节点检测进行中，请等待检测完成后再连接");
        }
        let stale_core = self.local_core.lock_recover().take();
        if let Some(core) = stale_core {
            tokio::task::spawn_blocking(move || core.stop())
                .await
                .map_err(|error| anyhow!("停止旧内核失败：{error}"))??;
        }
        let state = self.effective_routing_state(&*self.data.read().await);
        validate_for_connect(&state)?;
        self.require_geo_ready(&state).await?;
        // A new connection may target a freshly reinstalled helper, so upload
        // the database once even when an earlier session already sent it.
        *self.geo_uploaded.lock_recover() = None;
        let core_path = self
            .core_path()
            .ok_or_else(|| anyhow!("找不到内置 Mihomo 内核"))?;
        if !core_path.is_file() {
            bail!("Mihomo 内核文件不存在，请重新安装 Vela");
        }
        let enable_tun = state.connection_mode == ConnectionMode::Tun;
        let network = self
            .connect_stage(revision, self.network_diagnostics())
            .await?;
        let locked_physical = if network.external_tun {
            self.locked_physical_outbound_interface().await
        } else {
            None
        };
        let coexistence_note =
            network.ensure_connect_safe_for(state.connection_mode, locked_physical.as_deref())?;
        let needs_iface_validation = state.default_outbound_interface.is_some()
            || state
                .rules
                .iter()
                .any(|rule| rule.enabled && state.effective_rule_interface(rule).is_some())
            || state
                .nodes
                .iter()
                .any(|node| {
                    state.node_available(node)
                        && (node.is_direct() || state.effective_node_interface(node).is_some())
                })
            || !state.direct_interface_overrides.is_empty()
            || !state.rule_interface_overrides.is_empty()
            || state.dns.fake_ip_range.is_some();
        if needs_iface_validation {
            let own_tun = self.own_tun_interface_names().await;
            let state_clone = state.clone();
            let own_tun_clone = own_tun.clone();
            tokio::task::spawn_blocking(move || {
                crate::tun::validate_network_invariants(&state_clone, &own_tun_clone)
            })
            .await
            .map_err(|error| anyhow!("校验网络配置失败：{error}"))??;
            if let Some(iface) = state.default_outbound_interface.as_deref() {
                let fake_ip_net = state.dns.effective_fake_ip_net();
                let active = tokio::task::spawn_blocking(move || {
                    crate::network_interfaces::active_interface_names(&own_tun, Some(fake_ip_net))
                })
                .await
                .map_err(|error| anyhow!("检查本地网卡状态失败：{error}"))?;
                anyhow::ensure!(
                    active.contains(iface),
                    "指定的默认出站网卡「{iface}」当前不在线或不存在，请检查网卡连接或在设置中切换为跟随系统"
                );
            }
        }
        let proxy_port = crate::core::runtime_proxy_port_for(
            state.allow_lan,
            &state.lan_listen_interfaces,
            state.ipv6_enabled,
            Some(state.dns.effective_fake_ip_net()),
            state.proxy_port,
        )?;
        if !enable_tun {
            self.prepare_geo_runtime(&state, false).await?;
        }
        let (mut doc, controller_port, controller_secret, exit_probe_port) =
            crate::config::build_runtime_document(&state, proxy_port, enable_tun, &self.runtime_dir)?;
        let controller = ControllerInfo {
            port: controller_port,
            secret: controller_secret,
        };
        let probe_routes = crate::core::ProbeRoute::allocate(
            &controller,
            &[proxy_port, controller.port, exit_probe_port],
            4,
        )?;
        crate::core::ProbeRoute::attach_value(&mut doc, &probe_routes)?;
        *self.runtime_probe_routes.lock_recover() = probe_routes;
        self.ensure_connect_current(revision)?;
        let data_dir = self.data_dir.clone();
        tokio::task::spawn_blocking(move || system_proxy::restore(&data_dir))
            .await
            .map_err(|error| anyhow!("恢复系统代理任务失败：{error}"))??;
        if enable_tun {
            let readiness = crate::core_readiness::CoreReadiness::attach_value(&mut doc)?;
            let yaml = serde_yaml::to_string(&doc)?;
            let helper_status = self
                .connect_stage(
                    revision,
                    helper::ensure_installed(&self.resource_dir, &core_path, &self.helper_token),
                )
                .await?;
            {
                let mut connection = self.connection.lock().await;
                connection.helper_installed = true;
                connection.helper_outdated = false;
                connection.helper_version = Some(helper_status.version.clone());
            }
            self.prepare_geo_runtime(&state, true).await?;
            self.ensure_connect_current(revision)?;
            // A helper Start request can outlive a dropped IPC future. Await
            // its acknowledgement before cleanup so cancellation cannot race
            // a late privileged start.
            let response = helper::request_async(
                self.helper_token.clone(),
                HelperCommand::Start { config: yaml },
                Duration::from_secs(20),
            )
            .await?;
            self.ensure_connect_current(revision)?;
            let status = response
                .status
                .ok_or_else(|| anyhow!("特权助手没有返回启动状态"))?;
            {
                let mut connection = self.connection.lock().await;
                connection.core_pid = status.pid;
            }
            self.connect_stage(revision, self.wait_for_core(proxy_port))
                .await?;
            self.connect_stage(revision, readiness.wait()).await?;
            *self.runtime_readiness.lock_recover() = Some(readiness);
        } else {
            let yaml = serde_yaml::to_string(&doc)?;
            let core = LocalCore::start(&core_path, &self.runtime_dir, &yaml)?;
            let readiness = core.readiness.clone();
            let pid = core.pid();
            self.connection.lock().await.core_pid = Some(pid);
            let slot = std::sync::Arc::new(std::sync::Mutex::new(Some(core)));
            let waiter = slot.clone();
            let state = Arc::clone(self);
            let mut wait_task = tokio::task::spawn_blocking(move || {
                let mut guard = waiter.lock_recover();
                guard
                    .as_mut()
                    .ok_or_else(|| anyhow!("本地内核已停止"))?
                    .wait_until_ready_cancellable(proxy_port, || {
                        state.shutting_down.load(Ordering::SeqCst)
                            || state.connect_revision.load(Ordering::SeqCst) != revision
                    })
            });
            let mut wait_completed = false;
            let wait_result = self
                .connect_stage(revision, async {
                    let result = (&mut wait_task).await;
                    wait_completed = true;
                    result.map_err(|error| anyhow!("等待本地内核失败：{error}"))?
                })
                .await;
            if let Err(error) = wait_result {
                if !wait_completed {
                    let _ = wait_task.await;
                }
                let core = slot.lock_recover().take();
                if let Some(core) = core {
                    let _ = tokio::task::spawn_blocking(move || core.stop()).await;
                }
                return Err(error);
            }
            if let Err(error) = self.connect_stage(revision, readiness.wait()).await {
                let core = slot.lock_recover().take();
                if let Some(core) = core {
                    let _ = tokio::task::spawn_blocking(move || core.stop()).await;
                }
                return Err(error);
            }
            let core = slot
                .lock_recover()
                .take()
                .ok_or_else(|| anyhow!("本地内核已停止"))?;
            *self.local_core.lock_recover() = Some(core);
            *self.runtime_readiness.lock_recover() = Some(readiness);
        }
        self.ensure_connect_current(revision)?;
        self.runtime_proxy_port.store(proxy_port, Ordering::SeqCst);
        self.runtime_exit_probe_port
            .store(exit_probe_port, Ordering::SeqCst);
        *self.runtime_controller.lock_recover() = Some(controller.clone());
        let proxy_services = if enable_tun {
            0
        } else {
            let data_dir = self.data_dir.clone();
            let bypass = state.system_proxy_bypass.clone();
            tokio::task::spawn_blocking(move || {
                system_proxy::apply_with_bypass(proxy_port, &bypass, &data_dir)
            })
            .await
            .map_err(|error| anyhow!("应用系统代理任务失败：{error}"))??
        };
        self.ensure_connect_current(revision)?;
        {
            let mut connection = self.connection.lock().await;
            connection.starting = false;
            connection.connected = true;
            connection.started_at = Some(Utc::now());
            connection.proxy_port = Some(proxy_port);
            connection.upload_bps = None;
            connection.download_bps = None;
            connection.traffic_checked_at = None;
            connection.error = None;
            connection.warning = network.warning_with_coexistence(coexistence_note.as_deref());
        }
        self.start_heartbeat();
        let session_id = self
            .connection
            .lock()
            .await
            .started_at
            .unwrap_or_else(Utc::now);
        self.start_controller_monitor(controller, session_id);
        let fallback_direct = state.fallback == DefaultFallback::Direct && !state.global_proxy;
        self.refresh_routing_warning().await;
        self.trigger_exit_check();
        Ok(Some(if state.direct_only {
            if enable_tun {
                "已连接，TUN 已接管；全部流量直连，规则未启用".into()
            } else {
                format!(
                    "已连接，系统代理已接管（{proxy_services} 个网络服务）；全部流量直连，规则未启用"
                )
            }
        } else if fallback_direct {
            if enable_tun {
                "已连接，TUN 已接管；仅命中规则的流量走代理，其余直连".into()
            } else {
                format!(
                    "已连接，系统代理已接管（{proxy_services} 个网络服务）；仅命中规则的流量走代理，其余直连"
                )
            }
        } else if enable_tun {
            "已连接，TUN 已接管系统流量".into()
        } else {
            format!("已连接，系统代理已接管（{proxy_services} 个网络服务）")
        }))
    }

    pub(super) async fn wait_for_core(&self, proxy_port: u16) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            // Database downloads can outlast the helper's watchdog timeout.
            // Keep the startup alive until the connected-session heartbeat takes over.
            if let Some(status) = helper::request_async(
                self.helper_token.clone(),
                HelperCommand::Heartbeat,
                Duration::from_millis(1200),
            )
            .await
            .ok()
            .and_then(|response| response.status)
            {
                if let Some(pid) = status.pid {
                    self.connection.lock().await.core_pid = Some(pid);
                }
                if !status.running {
                    let logs = helper::request_async(
                        self.helper_token.clone(),
                        HelperCommand::Logs { tail: Some(40) },
                        Duration::from_secs(3),
                    )
                    .await
                    .ok()
                    .and_then(|response| response.logs)
                    .unwrap_or_default()
                    .join("\n");
                    bail!(
                        "Mihomo 内核启动后退出：{}{}",
                        status.last_error.unwrap_or_default(),
                        if logs.is_empty() {
                            String::new()
                        } else {
                            format!("\n{logs}")
                        }
                    );
                }
            }
            if tokio::time::timeout(
                Duration::from_millis(250),
                tokio::net::TcpStream::connect(("127.0.0.1", proxy_port)),
            )
            .await
            .is_ok_and(|result| result.is_ok())
            {
                return Ok(());
            }
            if Instant::now() > deadline {
                let logs = helper::request_async(
                    self.helper_token.clone(),
                    HelperCommand::Logs { tail: Some(15) },
                    Duration::from_secs(3),
                )
                .await
                .ok()
                .and_then(|response| response.logs)
                .unwrap_or_default()
                .join("\n");
                if logs.contains("Can't find MMDB") && logs.contains("download") {
                    bail!(
                        "IP 归属地数据库下载尚未完成，请检查网络后重试，或暂时停用 IP 归属国规则"
                    );
                }
                bail!("TUN 内核启动超时，请查看助手日志：{logs}");
            }
            sleep(Duration::from_millis(180)).await;
        }
    }

    pub async fn disconnect(self: &Arc<Self>) -> Result<ActionResult> {
        self.request_connection_cancel();
        // Stop live probe lanes before shutting down their serving core. A user
        // disconnect must not turn cancelled probes into node failures.
        let _config = self.lock_config_after_scan(true).await?;
        self.scan_resume_connection.store(false, Ordering::SeqCst);
        self.disconnect_locked().await
    }

    // Caller holds config_apply so scan pauses, route changes and stale checks
    // cannot tear down a replacement session halfway through startup.
    pub(crate) async fn disconnect_locked(self: &Arc<Self>) -> Result<ActionResult> {
        let cleanup = self.cleanup_runtime().await;
        {
            let mut connection = self.connection.lock().await;
            let installed = connection.helper_installed;
            let outdated = connection.helper_outdated;
            let version = connection.helper_version.clone();
            *connection = ConnectionState {
                connected: false,
                starting: false,
                helper_installed: installed,
                helper_outdated: outdated,
                helper_version: version,
                core_pid: None,
                proxy_port: None,
                started_at: None,
                exit_geo: None,
                exit_checking: false,
                exit_error: None,
                upload_bps: None,
                download_bps: None,
                traffic_checked_at: None,
                error: cleanup
                    .as_ref()
                    .err()
                    .map(|error| format!("断开清理未完成：{error}")),
                warning: None,
                routing_warning: None,
            };
        }
        if let Err(error) = cleanup {
            return Err(anyhow!("断开未完全完成：{error}"));
        }
        let direct_inner = Arc::clone(self);
        tokio::spawn(async move {
            let _ = direct_inner.refresh_direct_exit().await;
        });
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("已断开，内核已退出，系统代理已恢复".into()),
        })
    }

    pub(super) async fn cleanup_runtime(&self) -> Result<()> {
        self.invalidate_exit_check().await;
        self.heartbeat_revision.fetch_add(1, Ordering::SeqCst);
        self.runtime_controller.lock_recover().take();
        self.runtime_readiness.lock_recover().take();
        self.runtime_probe_routes.lock_recover().clear();
        if let Some(monitor) = self.controller_monitor.lock_recover().take() {
            monitor.abort();
        }
        *self.kernel_status.lock_recover() = crate::models::KernelStatus::default();
        self.kernel_logs.lock_recover().clear();
        let proxy_port = self.runtime_proxy_port.swap(0, Ordering::SeqCst);
        self.runtime_exit_probe_port.store(0, Ordering::SeqCst);
        let mut errors = Vec::new();
        let data_dir = self.data_dir.clone();
        match tokio::task::spawn_blocking(move || system_proxy::restore(&data_dir)).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => errors.push(format!("恢复系统代理失败：{error}")),
            Err(error) => errors.push(format!("恢复系统代理任务失败：{error}")),
        }
        let local_core = self.local_core.lock_recover().take();
        if let Some(core) = local_core {
            match tokio::task::spawn_blocking(move || core.stop()).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => errors.push(format!("停止本地内核失败：{error}")),
                Err(error) => errors.push(format!("停止本地内核任务失败：{error}")),
            }
        }
        let stop_helper = match helper::status(&self.helper_token).await {
            Ok(status) => status.running,
            Err(error) => !helper::is_connect_error(&error),
        };
        if stop_helper {
            match helper::request_async(
                self.helper_token.clone(),
                HelperCommand::Stop,
                Duration::from_secs(8),
            )
            .await
            {
                Ok(response) => {
                    if response.status.is_some_and(|status| status.running) {
                        errors.push("特权助手没有停止 TUN 内核".into());
                    }
                }
                Err(error) if !helper::is_connect_error(&error) => {
                    errors.push(format!("停止 TUN 内核失败：{error}"));
                }
                Err(_) => {}
            }
        }
        if proxy_port != 0 {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !local_core::port_is_closed(proxy_port) && Instant::now() < deadline {
                sleep(Duration::from_millis(80)).await;
            }
            if !local_core::port_is_closed(proxy_port) {
                errors.push(format!("本地代理端口 {} 仍在监听", proxy_port));
            }
        }
        // Windows TUN answers every lookup with Fake-IP addresses. The helper
        // force-terminates mihomo, bypassing sing-tun's graceful cache flush,
        // so clear the Windows DNS Client cache explicitly after every
        // teardown. Otherwise browsers and other apps keep dialing 198.18.x.x
        // even though Vela is disconnected and the system proxy is restored.
        if !vela_runtime::flush_dns_cache() {
            errors.push("刷新 Windows DNS 缓存失败，请在命令提示符运行 ipconfig /flushdns".into());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            bail!("{}", errors.join("；"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn cancellation_interrupts_startup_wait_and_reaps_its_process() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_support::TestDir::new();
        let inner = crate::test_support::app(dir.path(), crate::test_support::config());
        let program = dir.path().join("stalled-core");
        std::fs::write(&program, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        // Exercise the same process owner and cancellable readiness wait as
        // connect_inner, without inspecting or changing the host's network.
        let core = LocalCore::start(
            &program,
            &inner.runtime_dir,
            "external-controller: 127.0.0.1:17900\nsecret: fixture-secret\nmixed-port: 0\n",
        )
        .unwrap();
        let pid = core.pid();
        *inner.local_core.lock().unwrap() = Some(core);
        inner.connection.lock().await.starting = true;
        let revision = inner.connect_revision.load(Ordering::SeqCst);
        let mut wait = std::pin::pin!(inner.connect_stage(revision, async {
            sleep(Duration::from_secs(30)).await;
            Ok(())
        }));
        assert!(matches!(
            futures_util::poll!(&mut wait),
            std::task::Poll::Pending
        ));
        inner.request_connection_cancel();
        assert!(
            tokio::time::timeout(Duration::from_secs(2), wait)
                .await
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("取消")
        );
        tokio::time::timeout(Duration::from_secs(5), inner.disconnect())
            .await
            .unwrap()
            .unwrap();
        assert!(inner.local_core.lock().unwrap().is_none());
        assert!(!inner.runtime_dir.join("local-core.pid").exists());
        assert!(
            !std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap()
                .success(),
            "cancelled core must have exited"
        );
        let connection = inner.connection.lock().await;
        assert!(!connection.starting && !connection.connected);
        assert!(connection.error.is_none());
    }
}
