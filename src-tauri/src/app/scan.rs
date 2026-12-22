use super::*;

impl AppInner {
    pub async fn start_scan(self: &Arc<Self>, node_ids: Option<Vec<String>>) -> Result<()> {
        self.start_scan_mode(node_ids, false).await.map(|_| ())
    }

    pub(crate) async fn start_scan_mode(
        self: &Arc<Self>,
        node_ids: Option<Vec<String>>,
        background: bool,
    ) -> Result<bool> {
        let connect_revision = self.connect_revision.load(Ordering::SeqCst);
        let _config = if background {
            self.config_apply.lock().await
        } else {
            self.lock_config_after_background_scan().await?
        };
        anyhow::ensure!(!self.shutting_down.load(Ordering::SeqCst), "应用正在退出");
        {
            let scan = self.scan.lock().await;
            if scan.running {
                return Ok(false);
            }
        }
        self.scan_cancel.store(false, Ordering::SeqCst);
        if !background {
            *self.verification_retry_after.lock().await = None;
        }
        anyhow::ensure!(!self.shutting_down.load(Ordering::SeqCst), "应用正在退出");
        if self.core_path().is_none() {
            let mut scan = self.scan.lock().await;
            scan.message = Some("找不到内置 Mihomo 内核".into());
            return Ok(false);
        }
        let target_ids = {
            let data = self.data.read().await;
            match node_ids {
                Some(ids) => {
                    let requested = ids.into_iter().collect::<HashSet<_>>();
                    let existing = data
                        .nodes
                        .iter()
                        .filter(|node| {
                            requested.contains(&node.id)
                                && node.needs_geo_verification()
                                && data.node_available(node)
                        })
                        .map(|node| node.id.clone())
                        .collect::<Vec<_>>();
                    if existing.is_empty() {
                        bail!("没有找到需要核验的代理节点");
                    }
                    existing
                }
                None => data
                    .nodes
                    .iter()
                    .filter(|node| node.needs_geo_verification() && data.node_available(node))
                    .map(|node| node.id.clone())
                    .collect(),
            }
        };
        let total = target_ids.len();
        if total == 0 {
            return Ok(false);
        }
        let connected = {
            let connection = self.connection.lock().await;
            if connection.starting {
                bail!("正在建立连接，请稍后再检测节点");
            }
            connection.connected
        };
        let (connection_mode, direct_only) = {
            let data = self.data.read().await;
            (data.connection_mode, data.direct_only)
        };
        let resume_connection = connected
            && connection_mode == ConnectionMode::Tun
            && !direct_only
            && self.runtime_probe_routes.lock_recover().is_empty();
        // Scheduled and incremental checks must never interrupt a live TUN session.
        if background && resume_connection {
            return Ok(false);
        }
        let network = self.network_diagnostics().await?;
        let locked_physical = if network.external_tun {
            self.locked_physical_outbound_interface().await
        } else {
            None
        };
        network.ensure_probe_safe_for(locked_physical.as_deref())?;
        {
            let mut scan = self.scan.lock().await;
            if scan.running {
                return Ok(false);
            }
            *scan = ScanState {
                running: true,
                background,
                total,
                done: 0,
                failed: 0,
                current: None,
                started_at: Some(Utc::now()),
                finished_at: None,
                message: Some("正在启动探测内核".into()),
            };
            self.scan_resume_connection
                .store(resume_connection, Ordering::SeqCst);
        }
        if resume_connection {
            if let Err(error) = self.disconnect_locked().await {
                self.scan_resume_connection.store(false, Ordering::SeqCst);
                let mut scan = self.scan.lock().await;
                scan.running = false;
                scan.finished_at = Some(Utc::now());
                scan.message = Some(format!("暂停 TUN 连接失败：{error}"));
                return Err(error);
            }
            self.connection.lock().await.warning =
                Some("TUN 测速期间连接已自动暂停，完成后会自动恢复".into());
        }
        // Consume queued work before spawning: a fast setup failure may requeue
        // it immediately, so a caller must never remove it after startup.
        self.verification_queue
            .lock()
            .await
            .retain(|id| !target_ids.contains(id));
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            inner
                .run_scan(target_ids, background, connect_revision)
                .await;
        });
        Ok(true)
    }

    async fn run_scan(
        self: Arc<Self>,
        node_ids: Vec<String>,
        background: bool,
        connect_revision: u64,
    ) {
        let routing_before = crate::maintenance::verification_routing_key(&*self.data.read().await);
        let result = self.run_scan_inner(&node_ids, background).await;
        let cancelled = self.scan_cancel.load(Ordering::SeqCst)
            || result
                .as_ref()
                .is_err_and(|error| error.to_string() == "已取消");
        if cancelled && background {
            let started_at = self.scan.lock().await.started_at;
            let data = self.data.read().await;
            let mut queue = self.verification_queue.lock().await;
            for id in &node_ids {
                if data
                    .node(id)
                    .is_some_and(|node| data.node_available(node) && node.checked_at < started_at)
                    && !queue.contains(id)
                {
                    queue.push_front(id.clone());
                }
            }
        }
        if let Err(error) = &result {
            if !cancelled {
                // A failed probe setup is not evidence that every node failed.
                // Retain the queue and previous verification; back off instead
                // of quarantining healthy routes or immediately retrying a batch.
                *self.verification_retry_after.lock().await =
                    Some(Instant::now() + Duration::from_secs(15 * 60));
                let mut queue = self.verification_queue.lock().await;
                for id in &node_ids {
                    if !queue.contains(id) {
                        queue.push_back(id.clone());
                    }
                }
                self.record_network_event(&format!("后台核验暂缓：{error}"));
            }
        }
        let routing_changed = routing_before
            != crate::maintenance::verification_routing_key(&*self.data.read().await);
        let message = if cancelled {
            "检测已取消".into()
        } else {
            match result {
                Ok(message) => message,
                Err(error) => format!("检测失败：{error}"),
            }
        };
        // Keep finalization and optional resumption in the same operation as
        // releasing scan.running. A new scan/disconnect must not interleave.
        let _config = self.config_apply.lock().await;
        let resume_connection = self.scan_resume_connection.swap(false, Ordering::SeqCst)
            && self.ensure_connect_current(connect_revision).is_ok();
        {
            let mut scan = self.scan.lock().await;
            scan.running = false;
            scan.current = None;
            scan.finished_at = Some(Utc::now());
            scan.message = Some(message.clone());
        }
        let mut suffix = String::new();
        if resume_connection {
            let connected = self.connection.lock().await.connected;
            if !connected {
                match self.connect_locked_at(connect_revision).await {
                    Ok(_) => suffix = "；TUN 连接已自动恢复".into(),
                    Err(error) => suffix = format!("；恢复连接失败：{error}"),
                }
            }
        } else {
            let connected = self.connection.lock().await.connected;
            if connected && (!background || routing_changed) {
                let applied = if background {
                    self.reload_runtime_config().await
                } else {
                    self.apply_connection_changes_locked().await
                };
                match applied {
                    Ok(()) => {
                        self.clear_route_apply_warning().await;
                        self.refresh_routing_warning().await;
                        if background {
                            self.trigger_exit_check();
                        }
                        suffix = "；代理配置已自动应用".into();
                    }
                    Err(error) => {
                        self.connection.lock().await.warning =
                            Some(format!("节点已更新，但代理配置未应用：{error}"));
                        suffix = "；代理配置应用失败".into();
                    }
                }
            }
        }
        if !suffix.is_empty() {
            let mut scan = self.scan.lock().await;
            scan.message = Some(format!("{message}{suffix}"));
        }
        drop(_config);
        if !cancelled {
            self.maintenance_notify.notify_one();
        }
    }

    async fn run_scan_inner(
        self: &Arc<Self>,
        node_ids: &[String],
        background: bool,
    ) -> Result<String> {
        let core_path = self
            .core_path()
            .ok_or_else(|| anyhow!("找不到内置 Mihomo 内核"))?;
        let ports = ProbePorts::allocate()?;
        let mut state = self.data.read().await.clone();
        let requested = node_ids.iter().map(String::as_str).collect::<HashSet<_>>();
        state.nodes = crate::nodes::probe_nodes(&state, &requested)?;
        let network = tokio::select! {
            biased;
            _ = wait_for_scan_cancel(&self.scan_cancel) => bail!("已取消"),
            network = self.network_diagnostics() => network?,
        };
        let locked_physical = if network.external_tun {
            self.locked_physical_outbound_interface().await
        } else {
            None
        };
        network.ensure_probe_safe_for(locked_physical.as_deref())?;
        let probe_iface = locked_physical
            .clone()
            .or_else(|| state.default_outbound_interface.clone())
            .or_else(|| network.outbound_interface.clone());
        let config = build_probe_config_with_interface(
            &state,
            ports.proxy_port,
            ports.controller_port,
            &ports.secret,
            &self.runtime_dir,
            probe_iface.as_deref(),
        )?;
        let live_routes = if !state.direct_only && self.connection.lock().await.connected {
            self.runtime_probe_routes.lock_recover().clone()
        } else {
            // Direct-only sessions intentionally run without any outbound
            // proxies. Reusing their probe groups (which only contain REJECT)
            // would fail every probe and wipe verified node metadata.
            Vec::new()
        };
        let (probe, routes) = if live_routes.is_empty() {
            let (core, routes) = ProbeCore::start_parallel_cancellable(
                &core_path,
                &self.runtime_dir,
                &config,
                ports,
                node_ids.len().min(8),
                Some(&self.scan_cancel),
            )
            .await
            .context("启动节点探测内核失败")?;
            (Some(core), routes)
        } else {
            (None, live_routes)
        };
        let nodes = state
            .nodes
            .iter()
            .filter(|node| requested.contains(node.id.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        let concurrency = routes.len();
        self.scan.lock().await.message =
            Some(format!("正在通过内核并行核验出口（{concurrency} 路）"));
        let tasks = routes.into_iter().enumerate().map(|(lane, route)| {
            let nodes = &nodes;
            async move {
                let mut cancelled = false;
                for node in nodes.iter().skip(lane).step_by(concurrency) {
                    if self.scan_cancel.load(Ordering::SeqCst) { cancelled = true; break; }
                    self.scan.lock().await.current = Some(node.name.clone());
                    let result = tokio::select! {
                        biased;
                        _ = wait_for_scan_cancel(&self.scan_cancel) => { cancelled = true; break; }
                        result = async {
                            let _lane = route.lock_lane().await;
                            if background {
                                crate::geo::probe_node_incremental(&route, node).await
                            } else {
                                probe_node(&route, node).await
                            }
                        } => result,
                    };
                    // A cancellation or shutdown must not persist results from a
                    // probe whose serving core is about to be torn down.
                    if self.scan_cancel.load(Ordering::SeqCst) { cancelled = true; break; }
                    let succeeded = result.geo.is_some();
                    self.apply_probe_result(node, result, background).await;
                    let done = {
                        let mut scan = self.scan.lock().await;
                        scan.done += 1;
                        if !succeeded { scan.failed += 1; }
                        scan.done
                    };
                    if done % 32 == 0 { let _ = self.persist().await; }
                }
                cancelled
            }
        });
        let cancelled = futures_util::future::join_all(tasks)
            .await
            .into_iter()
            .any(|value| value);
        let failed = self.scan.lock().await.failed;
        if let Some(probe) = probe {
            probe.stop().await;
        }
        {
            let mut data = self.data.write().await;
            reconcile_scan_results(&mut data);
        }
        let _ = self.persist().await;
        if cancelled {
            bail!("已取消");
        }
        let total = nodes.len();
        Ok(format!(
            "检测完成：成功 {} 个，失败 {} 个",
            total.saturating_sub(failed),
            failed
        ))
    }

    pub(crate) async fn apply_probe_result(
        &self,
        node: &ManagedNode,
        result: crate::geo::ProbeResult,
        background: bool,
    ) {
        let old_geo = self
            .data
            .read()
            .await
            .nodes
            .iter()
            .find(|n| n.id == node.id)
            .and_then(|n| n.geo.clone());
        // Confirm location before treating a rotating IP as a routing fault.
        if old_geo.as_ref().is_some_and(|old| {
            result
                .geo
                .as_ref()
                .is_none_or(|new| !old.country_code.eq_ignore_ascii_case(&new.country_code))
        }) {
            if !self
                .quarantine_node(
                    &node.id,
                    if result.geo.is_some() {
                        "出口地区已变化"
                    } else {
                        "出口核验未通过"
                    },
                )
                .await
            {
                return;
            }
        }
        self.telemetry_store.record_sample(
            &node.id,
            crate::telemetry_store::SampleKind::Scan,
            result.geo.is_some(),
            result.latency_ms,
            result.error.as_deref(),
        );
        let mut data = self.data.write().await;
        if let Some(current) = data.nodes.iter_mut().find(|n| n.id == node.id) {
            if let Some(geo) = result.geo {
                apply_geo(current, Some(geo), result.latency_ms, Utc::now());
                current.probe_error = None;
            } else {
                current.probe_error = result.error;
                // A failed attempt has no current latency. Keep only the
                // historical location, with its own successful timestamp.
                current.latency_ms = None;
                if !background {
                    current.geo = None;
                }
                current.checked_at = Some(Utc::now());
            }
        }
        self.invalidate_catalogue();
    }

    pub async fn cancel_scan(&self) -> Result<()> {
        *self.verification_retry_after.lock().await =
            Some(Instant::now() + Duration::from_secs(15 * 60));
        self.scan_cancel.store(true, Ordering::SeqCst);
        self.scan.lock().await.message = Some("正在取消检测".into());
        Ok(())
    }

    pub(crate) async fn quarantine_node(&self, id: &str, reason: &str) -> bool {
        let _guard = self.config_apply.lock().await;
        self.quarantine_nodes_locked(&[id.to_owned()], reason).await
    }

    pub(super) async fn quarantine_nodes_locked(&self, ids: &[String], reason: &str) -> bool {
        let (names, mode) = {
            let mut data = self.data.write().await;
            let names = data
                .nodes
                .iter_mut()
                .filter(|n| ids.contains(&n.id) && n.probe_error.is_none())
                .map(|node| {
                    node.probe_error = Some(reason.into());
                    node.latency_ms = None;
                    node.name.clone()
                })
                .collect::<Vec<_>>();
            (names, data.default_exit_mode)
        };
        if names.is_empty() {
            return true;
        }
        self.record_network_event(&format!("暂停线路 {}：{reason}", names.join("、")));
        if self.connection.lock().await.connected {
            let protected = async {
                self.reload_runtime_config().await?;
                let controller = self
                    .runtime_controller
                    .lock_recover()
                    .clone()
                    .context("内核控制器未就绪")?;
                let client = mihomo_api::client()?;
                let response: mihomo_api::ConnectionsResponse = client
                    .get(format!("http://127.0.0.1:{}/connections", controller.port))
                    .bearer_auth(&controller.secret)
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                for connection in response
                    .connections
                    .iter()
                    .filter(|c| {
                        c.chains.iter().any(|name| {
                            names.contains(name)
                                || crate::config::unwrap_runtime_proxy_node_id(name)
                                    .is_some_and(|node_id| ids.iter().any(|id| id == node_id))
                        })
                    })
                    .filter(|c| restricted_connection(&c.chains, mode))
                {
                    mihomo_api::close_connection(&client, &controller, &connection.id).await?;
                }
                Ok::<_, anyhow::Error>(())
            }
            .await;
            if let Err(error) = protected {
                self.handle_connection_lost(&format!(
                    "无法隔离出口发生变化的节点，已断开以防跨地区：{error}"
                ))
                .await;
                return false;
            } else {
                self.refresh_routing_warning().await;
            }
        }
        let _ = self.persist().await;
        true
    }

    pub(super) async fn clear_route_apply_warning(&self) {
        let mut connection = self.connection.lock().await;
        if connection.warning.as_deref().is_some_and(|warning| {
            warning.starts_with("节点已更新，但代理配置")
                || warning.starts_with("配置应用与恢复均未确认")
                || warning.starts_with("网络变化：")
        }) {
            connection.warning = None;
        }
    }

    pub(crate) async fn refresh_routing_warning(&self) {
        let data = self.effective_routing_state(&*self.data.read().await);
        let region_blocked = |code: &str| {
            if data.region_pins.contains_key(&code.to_ascii_uppercase()) {
                crate::config::pinned_node_for_region(&data, code).is_none()
            } else {
                nodes_for_region(&data, code).is_empty()
            }
        };
        let paused = data.rule_pause_reasons();
        let needs_iface_check = data.default_outbound_interface.is_some()
            || data
                .nodes
                .iter()
                .any(|n| data.effective_node_interface(n).is_some())
            || data
                .rules
                .iter()
                .any(|rule| data.effective_rule_interface(rule).is_some())
            || (data.dns_enhanced && !data.dns.policy_outbounds.is_empty());
        let active_interfaces = if needs_iface_check {
            let own_tun = self.own_tun_interface_names().await;
            let fake_ip_net = data.dns.effective_fake_ip_net();
            tokio::task::spawn_blocking(move || {
                crate::network_interfaces::active_interface_names(&own_tun, Some(fake_ip_net))
            })
            .await
            .unwrap_or_default()
        } else {
            HashSet::new()
        };
        let mut connection = self.connection.lock().await;
        if !connection.connected {
            connection.routing_warning = None;
            return;
        }
        if let Some(iface) = data.default_outbound_interface.as_deref() {
            if !active_interfaces.contains(iface) {
                connection.routing_warning = Some(format!(
                    "默认出站网卡「{iface}」当前未检测到在线状态，流量暂不可用；接入网卡后将自动恢复，或在设置中切换网卡。"
                ));
                return;
            }
        }
        connection.routing_warning = if data.direct_only {
            None
        } else if data.default_exit_mode == DefaultExitMode::Auto
            && crate::config::nodes_for_auto(&data).is_empty()
        {
            Some("默认出口暂无启用的节点，相关请求已阻断。请导入或启用订阅。".into())
        } else if let Some(code) = data
            .selected_region
            .as_deref()
            .filter(|_| data.default_exit_mode == DefaultExitMode::Region)
            .filter(|code| region_blocked(code))
        {
            Some(
                if data.region_pins.contains_key(&code.to_ascii_uppercase()) {
                    format!(
                        "{code} 的固定节点暂不可用，相关请求已阻断。可在节点页核验或改为自动选择。"
                    )
                } else {
                    format!("{code} 暂无已核验节点，相关代理请求已阻断。可在节点页核验或更换地区。")
                },
            )
        } else {
            let mut blocked = 0usize;
            let mut offline_ifaces = std::collections::BTreeSet::new();
            let mut offline_nic_rules = 0usize;
            for rule in data.rules.iter().filter(|rule| {
                !paused.contains_key(&rule.id) && !data.global_proxy
            }) {
                let mut rule_blocked = false;
                let mut node_direct_iface: Option<&str> = None;
                match rule.target.kind {
                    TargetKind::Region => {
                        if rule.target.value.as_deref().is_some_and(&region_blocked) {
                            blocked += 1;
                            rule_blocked = true;
                        }
                    }
                    TargetKind::Node => {
                        let Some(node) = rule.target.value.as_deref().and_then(|id| data.node(id)) else {
                            blocked += 1;
                            continue;
                        };
                        if !data.node_available(node) {
                            blocked += 1;
                            rule_blocked = true;
                        } else if node.is_direct() {
                            node_direct_iface = data.effective_node_interface(node);
                        } else if node.probe_error.is_some() || node.geo.is_none() {
                            blocked += 1;
                            rule_blocked = true;
                        } else {
                            let (entry, _) =
                                crate::network_interfaces::resolve_entry_hop(node, &data);
                            node_direct_iface = data.effective_node_interface(entry);
                        }
                    }
                    _ => {}
                }
                if !rule_blocked {
                    if let Some(iface) = data.effective_rule_interface(rule).or(node_direct_iface) {
                        if !active_interfaces.contains(iface) {
                            offline_nic_rules += 1;
                            offline_ifaces.insert(iface.to_string());
                        }
                    }
                }
            }
            let mut offline_dns_ifaces = std::collections::BTreeSet::new();
            if data.dns_enhanced {
                for node_id in data.dns.policy_outbounds.values() {
                    if let Some(node) = data
                        .node(node_id)
                        .filter(|node| node.is_direct() && data.node_available(node))
                    {
                        if let Some(iface) = data.effective_node_interface(node) {
                            if !active_interfaces.contains(iface) {
                                offline_dns_ifaces.insert(iface.to_string());
                            }
                        }
                    }
                }
            }
            if blocked > 0 {
                Some(format!(
                    "{blocked} 条规则暂无可用节点，相关请求已阻断。可在规则页查看。"
                ))
            } else if offline_nic_rules > 0 {
                let list = offline_ifaces.into_iter().collect::<Vec<_>>().join("、");
                Some(format!(
                    "{offline_nic_rules} 条规则绑定的出站网卡（{list}）当前未检测到在线状态，可在规则页或节点页调整网卡绑定。"
                ))
            } else if !offline_dns_ifaces.is_empty() {
                let list = offline_dns_ifaces.into_iter().collect::<Vec<_>>().join("、");
                Some(format!(
                    "域名专用 DNS 绑定的直连网卡（{list}）当前未检测到在线状态，请在设置或节点页调整网卡绑定。"
                ))
            } else {
                None
            }
        };
    }

    pub async fn test_node_delays(
        self: &Arc<Self>,
        node_ids: Option<Vec<String>>,
    ) -> Result<ActionResult> {
        if self.shutting_down.load(Ordering::SeqCst) {
            bail!("应用正在退出");
        }
        if self.scan.lock().await.running {
            bail!("节点检测进行中，请等待检测完成后再测速");
        }
        if self
            .delay_test_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            bail!("正在测速，请等待当前测速完成");
        }
        struct DelayTestGuard<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for DelayTestGuard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _delay_guard = DelayTestGuard(&self.delay_test_running);

        let state = self.effective_routing_state(&*self.data.read().await);
        let wanted = node_ids.map(|ids| ids.into_iter().collect::<HashSet<_>>());
        let targets = state
            .nodes
            .iter()
            .filter(|node| state.node_available(node) && node.needs_geo_verification())
            .filter(|node| wanted.as_ref().is_none_or(|ids| ids.contains(&node.id)))
            .cloned()
            .collect::<Vec<_>>();
        if targets.is_empty() {
            return Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: Some("没有可测速的节点".into()),
            });
        }
        let (connected, connect_revision) = {
            let connection = self.connection.lock().await;
            if connection.starting {
                bail!("正在建立连接，请稍后再测速");
            }
            (
                connection.connected,
                self.connect_revision.load(Ordering::SeqCst),
            )
        };
        if connected && state.direct_only && state.connection_mode == ConnectionMode::Tun {
            bail!("全部直连（TUN）模式下暂不支持测速");
        }
        let live_controller = (connected && !state.direct_only)
            .then(|| self.runtime_controller.lock_recover().clone())
            .flatten();
        let using_live_controller = live_controller.is_some();
        let (controller, temp_core) = if let Some(controller) = live_controller {
            (controller, None)
        } else {
            let core_path = self
                .core_path()
                .ok_or_else(|| anyhow!("找不到内置 Mihomo 内核"))?;
            let ports = ProbePorts::allocate()?;
            let requested = targets
                .iter()
                .map(|node| node.id.as_str())
                .collect::<HashSet<_>>();
            let mut probe_state = state.clone();
            probe_state.nodes = crate::nodes::probe_nodes(&probe_state, &requested)?;
            let network = self.network_diagnostics().await?;
            let locked_physical = if network.external_tun {
                self.locked_physical_outbound_interface().await
            } else {
                None
            };
            network.ensure_probe_safe_for(locked_physical.as_deref())?;
            let probe_iface = locked_physical
                .clone()
                .or_else(|| probe_state.default_outbound_interface.clone())
                .or_else(|| network.outbound_interface.clone());
            let config = build_probe_config_with_interface(
                &probe_state,
                ports.proxy_port,
                ports.controller_port,
                &ports.secret,
                &self.runtime_dir,
                probe_iface.as_deref(),
            )?;
            let ctrl = ControllerInfo {
                port: ports.controller_port,
                secret: ports.secret.clone(),
            };
            let (core, _routes) = ProbeCore::start_parallel_cancellable(
                &core_path,
                &self.runtime_dir,
                &config,
                ports,
                1,
                Some(&self.shutting_down),
            )
            .await
            .context("启动测速内核失败")?;
            (ctrl, Some(core))
        };

        let check_url = state
            .routing_strategy
            .clone()
            .normalized()
            .unwrap_or_default()
            .health_check_url;
        let results = match mihomo_api::client() {
            Ok(client) => {
                use futures_util::stream::{self, StreamExt};
                stream::iter(targets.into_iter().map(|node| {
                    let client = client.clone();
                    let controller = controller.clone();
                    let check_url = check_url.clone();
                    async move {
                        let delay = mihomo_api::proxy_delay_with_url(
                            &client,
                            &controller,
                            &node.name,
                            &check_url,
                            5000,
                        )
                        .await;
                        (node.id, delay)
                    }
                }))
                .buffer_unordered(16)
                .collect::<Vec<_>>()
                .await
            }
            Err(error) => {
                if let Some(core) = temp_core {
                    core.stop().await;
                }
                return Err(error);
            }
        };
        if let Some(core) = temp_core {
            core.stop().await;
        }
        if self.shutting_down.load(Ordering::SeqCst) {
            bail!("应用正在退出");
        }
        if using_live_controller {
            let connection = self.connection.lock().await;
            if !connection.connected
                || self.connect_revision.load(Ordering::SeqCst) != connect_revision
            {
                bail!("连接状态已变更，请重新测速");
            }
        }

        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let updates = results
            .into_iter()
            .map(|(id, delay)| {
                let value = delay.ok();
                if value.is_some() {
                    succeeded += 1;
                } else {
                    failed += 1;
                }
                (id, value)
            })
            .collect::<HashMap<_, _>>();
        for (id, delay) in &updates {
            self.telemetry_store.record_sample(
                id,
                crate::telemetry_store::SampleKind::Delay,
                delay.is_some(),
                *delay,
                delay.is_none().then_some("timeout"),
            );
        }
        {
            let _config = self.config_apply.lock().await;
            let scan_running = self.scan.lock().await.running;
            let has_pending_preview = self.pending_subscription.lock().await.is_some()
                || self.pending_restore.lock().await.is_some();
            if !scan_running {
                {
                    let mut data = self.data.write().await;
                    for node in &mut data.nodes {
                        if let Some(delay) = updates.get(&node.id) {
                            node.latency_ms = *delay;
                        }
                    }
                }
                if !has_pending_preview {
                    self.persist().await?;
                }
            }
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(format!("测速完成：{succeeded} 个可用，{failed} 个超时或失败")),
        })
    }
    pub(crate) async fn reload_runtime_config(&self) -> Result<()> {
        let routes = self.runtime_probe_routes.lock_recover().clone();
        // Selection and reload share a gate. Preserve each private probe lane's
        // selected node even though the production core disables store-selected.
        let _selection = match routes.first() {
            Some(route) => Some(route.lock_selection().await),
            None => None,
        };
        let (state, controller, proxy_port) = {
            let mut state = self.effective_routing_state(&*self.data.read().await);
            state.block_unavailable_regions = true;
            let controller = self
                .runtime_controller
                .lock_recover()
                .clone()
                .ok_or_else(|| anyhow!("内核控制器尚未就绪"))?;
            let proxy_port = self.runtime_proxy_port.load(Ordering::SeqCst);
            if proxy_port == 0 {
                bail!("代理端口尚未就绪");
            }
            (state, controller, proxy_port)
        };
        let enable_tun = state.connection_mode == ConnectionMode::Tun;
        self.require_geo_ready(&state).await?;
        let (mut doc, _, _, _) = crate::config::build_runtime_document_with_controller(
            &state,
            proxy_port,
            enable_tun,
            controller.port,
            &controller.secret,
            self.runtime_exit_probe_port.load(Ordering::SeqCst),
            &self.runtime_dir,
        )?;
        crate::core::ProbeRoute::attach_value(&mut doc, &routes)?;
        if let Some(readiness) = self.runtime_readiness.lock_recover().as_ref() {
            readiness.preserve_value(&mut doc)?;
        }
        let yaml = serde_yaml::to_string(&doc)?;
        self.prepare_geo_runtime(&state, enable_tun).await?;
        let client = mihomo_api::client()?;
        self.invalidate_exit_check().await;
        let result = mihomo_api::reload_config(&client, &controller, &yaml).await;
        if let Err(error) = result.as_ref() {
            self.connection.lock().await.exit_error = Some(format!("路由更新失败：{error}"));
        }
        result
    }
}

pub(super) fn reconcile_scan_results(data: &mut StoredState) {
    data.normalize();
    if data.default_exit_mode == DefaultExitMode::Auto || data.selected_region.is_some() {
        return;
    }
    let mut fastest: BTreeMap<String, u32> = BTreeMap::new();
    for node in &data.nodes {
        if !node.needs_geo_verification()
            || !data.node_available(node)
            || node.probe_error.is_some()
        {
            continue;
        }
        let Some(geo) = node.geo.as_ref() else {
            continue;
        };
        let latency = node.latency_ms.unwrap_or(u32::MAX);
        let code = geo.country_code.to_ascii_uppercase();
        fastest
            .entry(code)
            .and_modify(|current| *current = (*current).min(latency))
            .or_insert(latency);
    }
    if let Some((code, _)) = fastest
        .into_iter()
        .min_by(|(left_code, left), (right_code, right)| {
            left.cmp(right).then_with(|| left_code.cmp(right_code))
        })
    {
        data.selected_region = Some(code);
    }
}

async fn wait_for_scan_cancel(flag: &std::sync::atomic::AtomicBool) {
    while !flag.load(Ordering::SeqCst) {
        sleep(Duration::from_millis(100)).await;
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn test_node_delays_updates_latency_without_fabricating_geo_or_clearing_errors() {
        let dir = crate::test_support::TestDir::new();
        let mut config = crate::test_support::config();
        let mut second = config.nodes[0].clone();
        second.id = "node-b".into();
        second.name = "Test-B".into();
        second.latency_ms = Some(99);
        second.geo = Some(serde_json::from_value(serde_json::json!({
            "ip": "203.0.113.5",
            "countryCode": "JP",
            "country": "JP",
            "source": "fixture",
            "checkedAt": chrono::Utc::now()
        })).unwrap());
        config.nodes[0].geo = None;
        config.nodes[0].probe_error = Some("previous geo failure".into());
        let first_id = config.nodes[0].id.clone();
        config.nodes.push(second);
        config.direct_only = false;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or_default();
                    let body = if first_line.contains("Test%2DB") {
                        "HTTP/1.1 504 Gateway Timeout\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}"
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 13\r\nConnection: close\r\n\r\n{\"delay\":123}"
                    };
                    let _ = socket.write_all(body.as_bytes()).await;
                });
            }
        });

        let app = crate::test_support::app(dir.path(), config);
        app.connection.lock().await.connected = true;
        *app.runtime_controller.lock_recover() = Some(ControllerInfo {
            port,
            secret: "test-secret".into(),
        });

        let result = app.test_node_delays(None).await.unwrap();
        assert_eq!(
            result.message.as_deref(),
            Some("测速完成：1 个可用，1 个超时或失败")
        );
        let data = app.data.read().await;
        let first = data.node(&first_id).unwrap();
        assert_eq!(first.latency_ms, Some(123));
        assert!(first.geo.is_none());
        assert_eq!(first.probe_error.as_deref(), Some("previous geo failure"));
        let second = data.node("node-b").unwrap();
        assert_eq!(second.latency_ms, None);
        assert!(second.geo.is_some());
        server.abort();
    }
}
