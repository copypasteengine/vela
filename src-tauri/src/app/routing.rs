use super::*;
use crate::sync_util::MutexExt;

fn needs_capacity_recheck(previous: &StoredState, next: &StoredState) -> bool {
    if previous.connection_mode != next.connection_mode
        || previous.direct_only != next.direct_only
        || previous.dns != next.dns
        || previous.tun != next.tun
        || previous.allow_lan != next.allow_lan
        || previous.lan_listen_interfaces != next.lan_listen_interfaces
        || previous.lan_allowed_ips != next.lan_allowed_ips
        || previous.default_outbound_interface != next.default_outbound_interface
        || previous.direct_interface_overrides != next.direct_interface_overrides
        || previous.rule_interface_overrides != next.rule_interface_overrides
        || previous.routing_strategy != next.routing_strategy
        || previous.system_proxy_bypass != next.system_proxy_bypass
    {
        return true;
    }
    if previous.nodes.len() != next.nodes.len()
        || !previous.nodes.iter().zip(&next.nodes).all(|(a, b)| {
            a.id == b.id
                && a.name == b.name
                && previous.node_available(a) == next.node_available(b)
        })
    {
        return true;
    }
    if !previous
        .subscriptions
        .iter()
        .map(|source| (&source.id, source.enabled))
        .eq(next
            .subscriptions
            .iter()
            .map(|source| (&source.id, source.enabled)))
    {
        return true;
    }
    if previous.rules.len() != next.rules.len()
        || serde_json::to_vec(&previous.rules).ok() != serde_json::to_vec(&next.rules).ok()
    {
        return true;
    }
    previous.rule_resources.len() != next.rule_resources.len()
        || !previous
            .rule_resources
            .iter()
            .zip(next.rule_resources.iter())
            .all(|((k1, r1), (k2, r2))| {
                k1 == k2
                    && r1.name == r2.name
                    && r1.behavior == r2.behavior
                    && r1.url == r2.url
                    && r1.updated_at == r2.updated_at
                    && r1.payload == r2.payload
            })
}

fn needs_core_config_validation(previous: &StoredState, next: &StoredState) -> bool {
    if previous.connection_mode != next.connection_mode
        || previous.allow_lan != next.allow_lan
        || previous.lan_listen_interfaces != next.lan_listen_interfaces
        || previous.lan_allowed_ips != next.lan_allowed_ips
        || previous.dns_enhanced != next.dns_enhanced
        || previous.ipv6_enabled != next.ipv6_enabled
        || previous.default_outbound_interface != next.default_outbound_interface
        || previous.direct_interface_overrides != next.direct_interface_overrides
        || previous.rule_interface_overrides != next.rule_interface_overrides
        || previous.dns != next.dns
        || previous.tun != next.tun
        // The shared intranet list now feeds TUN route exclusions and DNS
        // policies, so a live edit changes the kernel document.
        || previous.system_proxy_bypass != next.system_proxy_bypass
        || previous.routing_strategy != next.routing_strategy
        || previous.geoip.enabled != next.geoip.enabled
        || previous.geoip_unavailable != next.geoip_unavailable
        || (previous.direct_only && !next.direct_only)
    {
        return true;
    }
    if previous.nodes.len() != next.nodes.len()
        || !previous
            .nodes
            .iter()
            .zip(&next.nodes)
            .all(|(a, b)| {
                a.id == b.id
                    && a.name == b.name
                    && previous.node_available(a) == next.node_available(b)
            })
        || crate::nodes::verification_signatures(&previous.nodes)
            != crate::nodes::verification_signatures(&next.nodes)
    {
        return true;
    }
    if !previous
        .subscriptions
        .iter()
        .map(|source| (&source.id, source.enabled))
        .eq(next
            .subscriptions
            .iter()
            .map(|source| (&source.id, source.enabled)))
    {
        return true;
    }
    if previous.rules.len() != next.rules.len()
        || serde_json::to_vec(&previous.rules).ok() != serde_json::to_vec(&next.rules).ok()
    {
        return true;
    }
    previous.rule_resources.len() != next.rule_resources.len()
        || !previous
            .rule_resources
            .iter()
            .zip(next.rule_resources.iter())
            .all(|((k1, r1), (k2, r2))| {
                k1 == k2
                    && r1.name == r2.name
                    && r1.behavior == r2.behavior
                    && r1.url == r2.url
                    && r1.updated_at == r2.updated_at
                    && r1.payload == r2.payload
            })
}

pub(super) fn prepare_routing_change(
    current: &StoredState,
    connected: bool,
    change: impl FnOnce(&mut StoredState) -> Result<()>,
) -> Result<StoredState> {
    let mut next = current.clone();
    change(&mut next)?;
    crate::nodes::invalidate_changed_verification(&current.nodes, &mut next.nodes);
    next.normalize();
    crate::tun::validate_network_invariants(&next, &[])?;
    crate::rule_resources::validate_all(&next.rule_resources)?;
    crate::nodes::validate_dependencies(&next.nodes)?;
    if connected {
        validate_for_connect(&next).map_err(|error| {
            anyhow!("无法应用此更改：{error}；请先调整规则或默认地区，或断开连接后再试")
        })?;
    }
    Ok(next)
}

impl AppInner {
    pub async fn use_node_exit(self: &Arc<Self>, node_id: String) -> Result<ActionResult> {
        // Pin and select together so a failed runtime update cannot leave half a selection.
        self.transact_routing_data(|data| {
            crate::nodes::probe_nodes(data, &HashSet::from([node_id.as_str()]))?;
            let node = data
                .node(&node_id)
                .ok_or_else(|| anyhow!("节点已不存在，请重新选择节点"))?;
            anyhow::ensure!(
                !node.is_direct(),
                "直连网卡节点不参与代理地区与默认代理出口选择，请在规则中单独指定"
            );
            anyhow::ensure!(data.node_available(node), "此节点的来源已停用");
            anyhow::ensure!(node.probe_error.is_none(), "节点核验失败，请重新核验后使用");
            let code = node
                .geo
                .as_ref()
                .ok_or_else(|| anyhow!("请等待节点完成出口核验"))?
                .country_code
                .to_ascii_uppercase();
            anyhow::ensure!(
                code.len() == 2 && code.bytes().all(|ch| ch.is_ascii_alphabetic()),
                "节点尚未获得有效的出口地区"
            );
            data.region_pins.insert(code.clone(), node_id.clone());
            data.selected_region = Some(code);
            data.default_exit_mode = DefaultExitMode::Region;
            data.direct_only = false;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("已将节点设为默认出口；该地区的规则也会使用此节点".into()),
        })
    }

    // Publish a settings change only after the running core accepts the complete candidate.
    pub(crate) async fn transact_routing_data(
        self: &Arc<Self>,
        change: impl FnOnce(&mut StoredState) -> Result<()>,
    ) -> Result<()> {
        let _guard = self.lock_config_after_background_scan().await?;
        self.transact_routing_data_locked(change).await
    }

    // A user choosing a verified region or connecting must not be held hostage
    // by a continuously draining background queue. Release the config lock while
    // the scan finalizes, then reacquire it before changing the running session.
    pub(crate) async fn lock_config_after_background_scan(
        &self,
    ) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        self.lock_config_after_scan(false).await
    }

    pub(super) async fn lock_config_after_scan(
        &self,
        cancel_foreground: bool,
    ) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        loop {
            let guard = self.config_apply.lock().await;
            if cancel_foreground {
                self.scan_resume_connection.store(false, Ordering::SeqCst);
            }
            let scan = self.scan.lock().await;
            if !scan.running || (!scan.background && !cancel_foreground) {
                return Ok(guard);
            }
            self.scan_cancel.store(true, Ordering::SeqCst);
            drop(scan);
            drop(guard);
            tokio::time::timeout(Duration::from_secs(20), async {
                while self.scan.lock().await.running {
                    sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .context("后台核验尚未停止，请稍后重试")?;
        }
    }

    pub(crate) async fn transact_routing_data_locked(
        self: &Arc<Self>,
        change: impl FnOnce(&mut StoredState) -> Result<()>,
    ) -> Result<()> {
        self.ensure_not_scanning().await?;
        let connected = {
            let connection = self.connection.lock().await;
            if connection.starting {
                bail!("正在连接，请稍候");
            }
            connection.connected
        };
        let mut previous = self.effective_routing_state(&*self.data.read().await);
        previous.block_unavailable_regions = connected;
        let next = prepare_routing_change(&previous, false, change)?;
        anyhow::ensure!(
            !(connected
                && previous.connection_mode == ConnectionMode::Tun
                && previous.tun != next.tun),
            "请先断开 TUN 连接，再保存 MTU 或排除网段；重新连接后生效"
        );
        anyhow::ensure!(
            !(connected
                && previous.connection_mode == ConnectionMode::Tun
                && previous.dns.effective_fake_ip_range() != next.dns.effective_fake_ip_range()),
            "请先断开 TUN 连接，再修改虚拟地址段（Fake-IP）；重新连接后生效"
        );
        anyhow::ensure!(
            !(connected
                && previous.connection_mode == ConnectionMode::Tun
                && previous.default_outbound_interface != next.default_outbound_interface),
            "请先断开 TUN 连接，再切换默认出站网卡；重新连接后生效"
        );
        let mut next = self.effective_routing_state(&next);
        if connected {
            // Live routing edits still validate any changed or newly enabled
            // exit/rule, while letting unrelated pre-existing broken rules stay
            // safely blocked (REJECT) so switching default exit or unpinning works.
            crate::config::validate_live_routing_change(&previous, &next)
                .context("无法应用更改，请先调整默认地区或断开连接")?;
        }
        next.block_unavailable_regions = connected;
        if needs_capacity_recheck(&previous, &next) {
            self.check_capacity(&next).await?;
        }
        self.require_geo_ready(&next).await?;
        // Metadata and fresh verification timestamps do not require a core reload.
        if crate::backup::full_config_hash(&previous) == crate::backup::full_config_hash(&next)
            && crate::nodes::verification_signatures(&previous.nodes)
                == crate::nodes::verification_signatures(&next.nodes)
        {
            *self.data.write().await = next;
            if let Err(error) = self.persist().await {
                *self.data.write().await = previous;
                return Err(error);
            }
            return Ok(());
        }
        let mut old_runtime = None;
        let mut close_after_apply = None;
        let close_revision = self.connect_revision.load(Ordering::SeqCst);
        let lan_changed = previous.allow_lan != next.allow_lan
            || previous.lan_listen_interfaces != next.lan_listen_interfaces
            || previous.lan_allowed_ips != next.lan_allowed_ips;
        if connected {
            let controller = self
                .runtime_controller
                .lock_recover()
                .clone()
                .ok_or_else(|| anyhow!("内核控制器未就绪"))?;
            let port = self.runtime_proxy_port.load(Ordering::SeqCst);
            let own_tun = if lan_changed {
                self.own_tun_interface_names().await
            } else {
                Vec::new()
            };
            let prev_lan_ips = if lan_changed && previous.allow_lan {
                if previous.lan_listen_interfaces.is_empty() {
                    crate::core::lan_addresses_for(Some(previous.dns.effective_fake_ip_net()))
                        .into_iter()
                        .map(|entry| entry.ip)
                        .collect::<Vec<_>>()
                } else {
                    crate::core::resolve_lan_bind_ips(
                        &previous.lan_listen_interfaces,
                        previous.ipv6_enabled,
                        &own_tun,
                        Some(previous.dns.effective_fake_ip_net()),
                    )
                }
            } else {
                Vec::new()
            };
            let next_lan_ips = if lan_changed && next.allow_lan {
                if next.lan_listen_interfaces.is_empty() {
                    crate::core::lan_addresses_for(Some(next.dns.effective_fake_ip_net()))
                        .into_iter()
                        .map(|entry| entry.ip)
                        .collect::<Vec<_>>()
                } else {
                    crate::core::resolve_lan_bind_ips(
                        &next.lan_listen_interfaces,
                        next.ipv6_enabled,
                        &own_tun,
                        Some(next.dns.effective_fake_ip_net()),
                    )
                }
            } else {
                Vec::new()
            };
            let forbidden_lan_hosts = if lan_changed && previous.allow_lan {
                if !next.allow_lan {
                    prev_lan_ips.clone()
                } else if !next.lan_listen_interfaces.is_empty() {
                    prev_lan_ips
                        .iter()
                        .filter(|ip| !next_lan_ips.contains(*ip))
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            let expected_lan_hosts = if lan_changed {
                let mut hosts = vec!["127.0.0.1".to_string()];
                if next.allow_lan {
                    if next.lan_listen_interfaces.is_empty() {
                        if let Some(ip) =
                            crate::core::lan_ipv4_for(Some(next.dns.effective_fake_ip_net()))
                        {
                            hosts.push(ip);
                        }
                    } else {
                        for ip in &next_lan_ips {
                            if ip.parse::<std::net::Ipv4Addr>().is_ok() {
                                hosts.push(ip.clone());
                            }
                        }
                    }
                }
                hosts
            } else {
                Vec::new()
            };
            let needs_lan_restart = lan_changed
                && previous.allow_lan
                && (!next.allow_lan
                    || (previous.lan_listen_interfaces.is_empty()
                        && !next.lan_listen_interfaces.is_empty())
                    || !forbidden_lan_hosts.is_empty());
            if lan_changed && next.allow_lan && !needs_lan_restart {
                let expand_ips = if next.lan_listen_interfaces.is_empty() {
                    None
                } else {
                    Some(next_lan_ips.as_slice())
                };
                if !previous.allow_lan
                    || (next.lan_listen_interfaces.is_empty()
                        && !previous.lan_listen_interfaces.is_empty())
                    || next_lan_ips.iter().any(|ip| !prev_lan_ips.contains(ip))
                {
                    crate::core::check_lan_expansion_for(
                        port,
                        expand_ips,
                        Some(next.dns.effective_fake_ip_net()),
                    )?;
                }
            }
            let tun = next.connection_mode == ConnectionMode::Tun;
            self.prepare_geo_runtime(&next, tun).await?;
            let exit_probe_port = self.runtime_exit_probe_port.load(Ordering::SeqCst);
            let (mut candidate_doc, _, _, _) =
                crate::config::build_runtime_document_with_controller(
                    &next,
                    port,
                    tun,
                    controller.port,
                    &controller.secret,
                    exit_probe_port,
                    &self.runtime_dir,
                )?;
            let (mut old_doc, _, _, _) =
                crate::config::build_runtime_document_with_controller(
                    &previous,
                    port,
                    tun,
                    controller.port,
                    &controller.secret,
                    exit_probe_port,
                    &self.runtime_dir,
                )?;
            let routes = self.runtime_probe_routes.lock_recover().clone();
            crate::core::ProbeRoute::attach_value(&mut candidate_doc, &routes)?;
            crate::core::ProbeRoute::attach_value(&mut old_doc, &routes)?;
            if let Some(readiness) = self.runtime_readiness.lock_recover().as_ref() {
                readiness.preserve_value(&mut candidate_doc)?;
                readiness.preserve_value(&mut old_doc)?;
            }
            let candidate_yaml = serde_yaml::to_string(&candidate_doc)?;
            let old_yaml = serde_yaml::to_string(&old_doc)?;
            if needs_core_config_validation(&previous, &next) {
                let core = self.core_path().ok_or_else(|| anyhow!("内核未就绪"))?;
                crate::core::validate_config(&core, &self.runtime_dir, &candidate_yaml).await?;
            }
            if needs_lan_restart {
                return Box::pin(self.apply_lan_restart_locked(
                    previous,
                    next,
                    close_revision,
                    expected_lan_hosts,
                    forbidden_lan_hosts,
                ))
                .await;
            }
            let client = mihomo_api::client()?;
            if next.close_connections_on_switch {
                let groups = crate::connection_actions::affected_groups(&previous, &next);
                if !groups.is_empty() {
                    let raw = mihomo_api::connections(&client, &controller)
                        .await
                        .context("无法预览受影响连接，尚未切换出口")?;
                    let ids = raw
                        .connections
                        .into_iter()
                        .filter(|item| {
                            item.chains.iter().any(|name| groups.contains(name))
                                && !item.metadata.inbound_name.starts_with("PIN-PROBE-")
                                && item.metadata.inbound_name != "vela-exit-check"
                        })
                        .map(|item| item.id)
                        .collect::<Vec<_>>();
                    anyhow::ensure!(
                        ids.len() <= 1000,
                        "受影响连接超过 1000 条，请先在连接页分批结束，或关闭切换时结束连接"
                    );
                    close_after_apply = Some((controller.clone(), ids));
                }
            }
            let apply = async {
                mihomo_api::reload_config(&client, &controller, &candidate_yaml).await?;
                if lan_changed {
                    crate::core::verify_proxy_listeners_with_acl(
                        port,
                        &expected_lan_hosts,
                        &forbidden_lan_hosts,
                        &next.lan_allowed_ips,
                    )
                    .await?;
                }
                Ok::<(), anyhow::Error>(())
            }
            .await;
            if let Err(error) = apply {
                return match mihomo_api::reload_config(&client, &controller, &old_yaml).await {
                    Ok(()) => Err(error.context("应用失败，已恢复原内核配置")),
                    Err(rollback) => {
                        self.handle_connection_lost(&format!(
                            "配置应用失败且回滚失败，已停止连接：{rollback}"
                        ))
                        .await;
                        Err(error
                            .context(format!("配置应用失败且回滚失败，已停止连接：{rollback}")))
                    }
                };
            }
            old_runtime = Some((client, controller, old_yaml));
        }
        let fake_ip_changed =
            previous.dns.effective_fake_ip_range() != next.dns.effective_fake_ip_range();
        let default_interface_changed =
            previous.default_outbound_interface != next.default_outbound_interface;
        *self.data.write().await = next;
        if let Err(error) = self.persist().await {
            *self.data.write().await = previous;
            if let Some((client, controller, old)) = old_runtime {
                if let Err(rollback) = mihomo_api::reload_config(&client, &controller, &old).await {
                    self.handle_connection_lost(&format!(
                        "配置保存失败且内核回滚失败，已停止连接：{rollback}"
                    ))
                    .await;
                    return Err(error.context(format!(
                        "配置保存失败且内核回滚失败，已停止连接：{rollback}"
                    )));
                }
            }
            return Err(error);
        }
        if let Some((controller, ids)) = close_after_apply {
            match self
                .close_connection_ids(&controller, ids, close_revision)
                .await
            {
                Ok(result) if result.failed == 0 => {}
                Ok(result) => {
                    self.connection.lock().await.warning = Some(format!(
                        "出口已切换，{} 条旧连接未能结束，请在连接页重试",
                        result.failed
                    ))
                }
                Err(error) => {
                    self.connection.lock().await.warning =
                        Some(format!("出口已切换，结束旧连接失败：{error}"))
                }
            }
        }
        if fake_ip_changed || lan_changed || default_interface_changed {
            self.invalidate_lan_ipv4_cache();
        }
        if !connected && fake_ip_changed {
            let _ = std::fs::remove_file(self.runtime_dir.join("cache.db"));
        }
        if connected {
            if fake_ip_changed {
                let controller = self.runtime_controller.lock_recover().clone();
                if let Some(controller) = controller {
                    if let Ok(client) = mihomo_api::client() {
                        let _ = mihomo_api::flush_fakeip_cache(&client, &controller).await;
                    }
                }
            }
            self.invalidate_exit_check().await;
            self.clear_route_apply_warning().await;
            self.refresh_routing_warning().await;
            self.trigger_exit_check();
        }
        Ok(())
    }
}

impl AppInner {
    async fn apply_lan_restart_locked(
        self: &Arc<Self>,
        previous: StoredState,
        next: StoredState,
        close_revision: u64,
        expected_lan_hosts: Vec<String>,
        forbidden_lan_hosts: Vec<String>,
    ) -> Result<()> {
        // Mihomo v1.19.33 permanently leaks LAN sockets when hot-reloading
        // away from wildcard 0.0.0.0 or removing per-NIC listeners. Restart cleanly.
        let next_lan_allowed_ips = next.lan_allowed_ips.clone();
        *self.data.write().await = next;
        if let Err(error) = self.persist().await {
            *self.data.write().await = previous;
            return Err(error);
        }
        if let Err(error) = self.disconnect_locked().await {
            *self.data.write().await = previous;
            let _ = self.persist().await;
            let _ = self.connect_locked_at(close_revision).await;
            return Err(anyhow!("更新局域网监听失败，未能重启内核：{error}"));
        }
        if let Err(error) = self.connect_locked_at(close_revision).await {
            *self.data.write().await = previous;
            let _ = self.persist().await;
            self.ensure_connect_current(close_revision)?;
            return match self.connect_locked_at(close_revision).await {
                Ok(_) => Err(anyhow!("更新局域网监听失败，已恢复原连接：{error}")),
                Err(rollback) => Err(anyhow!(
                    "更新局域网监听失败且恢复原连接失败：{error}；{rollback}"
                )),
            };
        }
        let active_port = self.runtime_proxy_port.load(Ordering::SeqCst);
        if active_port != 0 {
            if let Err(error) = crate::core::verify_proxy_listeners_with_acl(
                active_port,
                &expected_lan_hosts,
                &forbidden_lan_hosts,
                &next_lan_allowed_ips,
            )
            .await
            {
                *self.data.write().await = previous;
                let _ = self.persist().await;
                let _ = self.disconnect_locked().await;
                self.invalidate_lan_ipv4_cache();
                if self.ensure_connect_current(close_revision).is_ok() {
                    let _ = self.connect_locked_at(close_revision).await;
                    self.refresh_routing_warning().await;
                }
                return Err(error.context("更新局域网监听校验失败，已回滚原设置"));
            }
        }
        self.invalidate_lan_ipv4_cache();
        self.refresh_routing_warning().await;
        Ok(())
    }

    pub async fn select_region(self: &Arc<Self>, input: SelectRegionInput) -> Result<ActionResult> {
        let code = input.code.trim().to_ascii_uppercase();
        if code.len() != 2 || !code.bytes().all(|ch| ch.is_ascii_alphabetic()) {
            bail!("请选择有效的地区");
        }
        self.transact_routing_data(|data| {
            if nodes_for_region(data, &code).is_empty() {
                bail!("{code} 地区还没有可用节点，请先检测节点");
            }
            data.selected_region = Some(code.clone());
            data.default_exit_mode = DefaultExitMode::Region;
            Ok(())
        })
        .await?;
        let connected = self.connection.lock().await.connected;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if connected {
                format!("已切换默认出口地区：{code}；新连接使用新出口，已有连接可在连接页结束")
            } else {
                format!("已预设默认出口地区：{code}")
            }),
        })
    }

    pub async fn set_default_exit_mode(
        self: &Arc<Self>,
        mode: DefaultExitMode,
    ) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            data.default_exit_mode = mode;
            crate::config::selected_exit(data)?;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                match mode {
                    DefaultExitMode::Auto => "默认出口已设为所有节点自动选择，出口地区可能变化",
                    DefaultExitMode::Region => "默认出口已恢复所选地区",
                }
                .into(),
            ),
        })
    }

    pub async fn set_region_pin(self: &Arc<Self>, input: RegionPinInput) -> Result<ActionResult> {
        let code = input.region.trim().to_ascii_uppercase();
        if code.len() != 2 || !code.chars().all(|ch| ch.is_ascii_alphabetic()) {
            bail!("请选择有效的地区");
        }
        let mut message = String::new();
        self.transact_routing_data(|data| {
            message = match input.node_id {
                Some(node_id) => {
                    let node = data
                        .node(&node_id)
                        .cloned()
                        .ok_or_else(|| anyhow!("节点不存在"))?;
                    if !data.node_available(&node) {
                        bail!("此节点的来源已停用");
                    }
                    if node.is_direct() {
                        bail!("直连网卡节点不参与代理地区固定，请在规则中单独指定");
                    }
                    if node.probe_error.is_some() {
                        bail!("此节点最近一次核验失败，请重新核验后再固定");
                    }
                    let node_code = node
                        .geo
                        .as_ref()
                        .map(|geo| geo.country_code.to_ascii_uppercase())
                        .ok_or_else(|| anyhow!("该节点还没有检测出真实归属地"))?;
                    if node_code != code {
                        bail!("该节点的真实归属地不是 {code}");
                    }
                    data.region_pins.insert(code.clone(), node_id);
                    format!(
                        "已将 {} 地区固定到「{}」，规则中的该地区也会跟随固定",
                        code, node.name
                    )
                }
                None => {
                    if data.region_pins.remove(&code).is_some() {
                        format!("{code} 地区已恢复自动选择，不再锁定单个节点")
                    } else {
                        format!("{code} 地区当前没有固定节点")
                    }
                }
            };
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

    pub async fn set_routing_policy(
        self: &Arc<Self>,
        policy: RoutingPolicy,
    ) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            data.direct_only = policy == RoutingPolicy::Direct;
            data.global_proxy = policy == RoutingPolicy::Global;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                match policy {
                    RoutingPolicy::Direct => "全部流量直接连接，规则与代理已暂停",
                    RoutingPolicy::Split => "已恢复按规则分流",
                    RoutingPolicy::Global => "全局代理已开启，规则暂时停用",
                }
                .into(),
            ),
        })
    }

    pub async fn set_fallback(self: &Arc<Self>, fallback: DefaultFallback) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            data.fallback = fallback;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                match fallback {
                    DefaultFallback::Direct => "未命中规则时使用本地直连",
                    DefaultFallback::Proxy => "未命中规则时使用默认代理出口",
                }
                .into(),
            ),
        })
    }

    pub async fn set_connection_mode(
        self: &Arc<Self>,
        mode: ConnectionMode,
    ) -> Result<ActionResult> {
        let connect_revision = self.connect_revision.load(Ordering::SeqCst);
        let _guard = self.lock_config_after_background_scan().await?;
        self.ensure_not_scanning().await?;
        let (connected, starting) = {
            let connection = self.connection.lock().await;
            (connection.connected, connection.starting)
        };
        let previous = self.data.read().await.connection_mode;
        if starting {
            bail!("正在建立连接，请稍候");
        }
        if previous == mode {
            return Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: None,
            });
        }
        let mut candidate = self.data.read().await.clone();
        candidate.connection_mode = mode;
        self.check_capacity(&candidate).await?;
        if connected {
            if let Err(error) = self.disconnect_locked().await {
                self.data.write().await.connection_mode = previous;
                self.persist().await?;
                let _ = self.connect_locked_at(connect_revision).await;
                bail!("切换接管方式失败，已尝试恢复原连接：{error}");
            }
            // Publish the new mode only after the old connection has stopped.
            self.data.write().await.connection_mode = mode;
            self.persist().await?;
            if let Err(error) = self.connect_locked_at(connect_revision).await {
                self.data.write().await.connection_mode = previous;
                self.persist().await?;
                self.ensure_connect_current(connect_revision)?;
                return match self.connect_locked_at(connect_revision).await {
                    Ok(_) => Err(anyhow!("切换接管方式失败，已恢复原连接：{error}")),
                    Err(rollback_error) => Err(anyhow!(
                        "切换接管方式失败，恢复原连接也失败：{error}；{rollback_error}"
                    )),
                };
            }
        } else {
            self.data.write().await.connection_mode = mode;
            self.persist().await?;
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(match mode {
                ConnectionMode::SystemProxy => {
                    if connected {
                        "已切换为系统代理，连接已自动恢复".into()
                    } else {
                        "已切换为系统代理模式".into()
                    }
                }
                ConnectionMode::Tun => {
                    if connected {
                        "已切换为 TUN，连接已自动恢复".into()
                    } else {
                        "已切换为 TUN 模式".into()
                    }
                }
            }),
        })
    }

    pub async fn set_system_proxy_bypass(
        self: &Arc<Self>,
        preferences: crate::system_proxy::SystemProxyBypassPreferences,
    ) -> Result<ActionResult> {
        let normalized = preferences.normalized()?;
        let connection = self.connection.lock().await.clone();
        anyhow::ensure!(!connection.starting, "正在连接，请稍候");
        let current_mode = self.data.read().await.connection_mode;
        if connection.connected && current_mode == ConnectionMode::Tun {
            // TUN consumes the shared list as route exclusions, DNS policies
            // and DIRECT rules. Rebuild and hot-reload the candidate atomically;
            // on failure the previous settings and kernel config are restored.
            self.transact_routing_data(|data| {
                data.system_proxy_bypass = normalized.clone();
                Ok(())
            })
            .await?;
            return Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: Some("内网直连名单已保存并已热更新，新建连接立即生效".into()),
            });
        }
        let _guard = self.lock_config_after_background_scan().await?;
        self.ensure_not_scanning().await?;
        let (previous, mode) = {
            let mut data = self.data.write().await;
            let prev = std::mem::replace(&mut data.system_proxy_bypass, normalized.clone());
            (prev, data.connection_mode)
        };
        if let Err(error) = self.persist().await {
            self.data.write().await.system_proxy_bypass = previous;
            return Err(error);
        }
        let applied_live = connection.connected && mode == ConnectionMode::SystemProxy;
        if applied_live {
            if let Some(port) = connection.proxy_port {
                let data_dir = self.data_dir.clone();
                let next_bypass = normalized.clone();
                if let Err(error) = tokio::task::spawn_blocking(move || {
                    crate::system_proxy::update_bypass(port, &next_bypass, &data_dir)
                })
                .await
                .map_err(|err| anyhow!("应用系统代理忽略列表失败：{err}"))?
                {
                    self.data.write().await.system_proxy_bypass = previous;
                    let _ = self.persist().await;
                    return Err(error);
                }
            }
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if applied_live {
                "内网直连名单已保存并应用到当前系统代理".into()
            } else {
                "内网直连名单已保存，连接时自动生效".into()
            }),
        })
    }

    pub async fn set_routing_strategy_preferences(
        self: &Arc<Self>,
        preferences: crate::models::RoutingStrategyPreferences,
    ) -> Result<ActionResult> {
        let normalized = preferences.normalized().map_err(|error| anyhow!(error))?;
        let connected = self.connection.lock().await.connected;
        self.transact_routing_data(|data| {
            data.routing_strategy = normalized.clone();
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if connected {
                "自动选路与健康检查设置已保存并热重载到当前连接".into()
            } else {
                "自动选路与健康检查设置已保存".into()
            }),
        })
    }

    pub async fn set_allow_lan(self: &Arc<Self>, allow_lan: bool) -> Result<ActionResult> {
        let (listen_interfaces, allowed_ips) = {
            let data = self.data.read().await;
            (data.lan_listen_interfaces.clone(), data.lan_allowed_ips.clone())
        };
        self.set_lan_preferences(allow_lan, listen_interfaces, allowed_ips)
            .await
    }

    pub async fn set_lan_preferences(
        self: &Arc<Self>,
        allow_lan: bool,
        listen_interfaces: Vec<String>,
        allowed_ips: Vec<String>,
    ) -> Result<ActionResult> {
        let own_tun = self.own_tun_interface_names().await;
        let listen_interfaces =
            crate::core::validate_lan_listen_interfaces(&listen_interfaces, &own_tun)?;
        let allowed_ips = crate::core::normalize_lan_allowed_ips(&allowed_ips)?;
        let connected = self.connection.lock().await.connected;
        let next_ifaces = listen_interfaces.clone();
        let next_allowed = allowed_ips.clone();
        self.transact_routing_data(|data| {
            data.allow_lan = allow_lan;
            data.lan_listen_interfaces = next_ifaces;
            data.lan_allowed_ips = next_allowed;
            Ok(())
        })
        .await?;
        self.invalidate_lan_ipv4_cache();
        let message = if allow_lan {
            if connected {
                if listen_interfaces.is_empty() {
                    "局域网共享已应用（所有可用网卡）".into()
                } else {
                    format!("局域网共享已应用（指定网卡：{}）", listen_interfaces.join("、"))
                }
            } else if listen_interfaces.is_empty() {
                "局域网共享已开启，连接后生效".into()
            } else {
                format!(
                    "局域网共享已设为仅监听指定网卡（{}），连接后生效",
                    listen_interfaces.join("、")
                )
            }
        } else if connected {
            "局域网共享已关闭，仅本机可连接".into()
        } else {
            "局域网共享已关闭".into()
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

    pub async fn cleanup_stale_system_proxy(self: &Arc<Self>) -> Result<ActionResult> {
        let _guard = self.lock_config_after_background_scan().await?;
        let (connected, starting, mode) = {
            let connection = self.connection.lock().await;
            let data = self.data.read().await;
            (connection.connected, connection.starting, data.connection_mode)
        };
        anyhow::ensure!(!starting, "正在建立连接，请稍候");
        anyhow::ensure!(
            !(connected && mode == ConnectionMode::SystemProxy),
            "当前正在使用系统代理连接，请先断开连接后再清理残留代理"
        );
        let data_dir = self.data_dir.clone();
        let (cleaned, dns_flushed) = tokio::task::spawn_blocking(move || {
            let cleaned = crate::system_proxy::cleanup_stale(&data_dir)?;
            Ok::<_, anyhow::Error>((cleaned, vela_runtime::flush_dns_cache()))
        })
            .await
            .map_err(|error| anyhow!("清理残留系统代理任务失败：{error}"))??;
        anyhow::ensure!(
            dns_flushed,
            "残留系统代理已处理，但刷新 Windows DNS 缓存失败；请以管理员身份运行 ipconfig /flushdns"
        );
        let message = if cleaned > 0 {
            format!("已清理 {cleaned} 项残留的 Vela 系统代理设置，并已刷新系统 DNS 缓存")
        } else if cfg!(windows) {
            "未发现残留的 Vela 系统代理设置；已刷新 Windows DNS 缓存".into()
        } else {
            "未发现残留的 Vela 系统代理设置".into()
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

    pub async fn set_proxy_port(self: &Arc<Self>, port: u16) -> Result<ActionResult> {
        anyhow::ensure!(port != 0, "代理端口需为 1–65535 的整数");
        let _guard = self.lock_config_after_background_scan().await?;
        self.ensure_not_scanning().await?;
        let connection = self.connection.lock().await.clone();
        anyhow::ensure!(!connection.starting, "正在连接，请稍候");
        let current = self.data.read().await.clone();
        if !connection.connected || connection.proxy_port != Some(port) {
            crate::core::runtime_proxy_port_for(
                current.allow_lan,
                &current.lan_listen_interfaces,
                current.ipv6_enabled,
                Some(current.dns.effective_fake_ip_net()),
                port,
            )?;
        }
        self.data.write().await.proxy_port = port;
        if let Err(error) = self.persist().await {
            self.data.write().await.proxy_port = current.proxy_port;
            return Err(error);
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                if connection.connected && connection.proxy_port != Some(port) {
                    "代理端口已保存，重新连接后生效".into()
                } else {
                    "代理端口已保存".into()
                },
            ),
        })
    }

    pub async fn set_dns_enhanced(self: &Arc<Self>, enabled: bool) -> Result<ActionResult> {
        let connected = {
            let connection = self.connection.lock().await;
            connection.connected
        };
        self.transact_routing_data(|data| {
            data.dns_enhanced = enabled;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if enabled && connected {
                "已开启智能 DNS，当前连接已热更新".into()
            } else if enabled {
                "已开启智能 DNS：内核接管解析与 TUN DNS".into()
            } else if connected {
                "已关闭智能 DNS，当前连接已使用系统 DNS".into()
            } else {
                "已关闭智能 DNS，将使用系统 DNS".into()
            }),
        })
    }

    pub async fn set_ipv6_enabled(self: &Arc<Self>, enabled: bool) -> Result<ActionResult> {
        let connected = {
            let connection = self.connection.lock().await;
            connection.connected
        };
        self.transact_routing_data(|data| {
            data.ipv6_enabled = enabled;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if enabled && connected {
                "已启用 IPv6，当前连接已热更新".into()
            } else if enabled {
                "已启用 IPv6；请确认节点网络支持 IPv6".into()
            } else if connected {
                "已禁用 IPv6，当前连接已热更新".into()
            } else {
                "已禁用 IPv6，避免绕过代理".into()
            }),
        })
    }

    pub async fn set_default_outbound_interface(
        self: &Arc<Self>,
        interface_name: Option<String>,
    ) -> Result<ActionResult> {
        let normalized = interface_name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let own_tun = self.own_tun_interface_names().await;
        if let Some(iface) = normalized.as_deref() {
            anyhow::ensure!(
                !iface.chars().any(char::is_control),
                "网卡名称包含无效控制字符"
            );
            anyhow::ensure!(
                !crate::network_interfaces::is_own_tun_interface(iface, &own_tun),
                "默认出站网卡不能指向应用自身的 TUN 接口"
            );
        }
        let online = match normalized.as_deref() {
            Some(iface) => {
                let own_tun_clone = own_tun.clone();
                let fake_ip_net = self.data.read().await.dns.effective_fake_ip_net();
                let active = tokio::task::spawn_blocking(move || {
                    crate::network_interfaces::active_interface_names(
                        &own_tun_clone,
                        Some(fake_ip_net),
                    )
                })
                .await
                .unwrap_or_default();
                active.contains(iface)
            }
            None => true,
        };
        let (connected, mode) = {
            let connection = self.connection.lock().await;
            let data = self.data.read().await;
            (connection.connected, data.connection_mode)
        };
        if let Some(iface) = normalized.as_deref() {
            if connected && mode == ConnectionMode::SystemProxy && !online {
                bail!("未检测到在线网卡「{iface}」，请先确认网卡已连接并可用");
            }
        }
        let target = normalized.clone();
        self.transact_routing_data(|data| {
            data.default_outbound_interface = target;
            Ok(())
        })
        .await?;
        let message = match normalized {
            Some(iface) if connected => format!("已将默认出站网卡设为「{iface}」，并已应用到当前连接"),
            Some(iface) if online => format!("已将默认出站网卡设为「{iface}」"),
            Some(iface) => format!("已保存默认出站网卡「{iface}」（当前未检测到在线状态，连接前请先接入）"),
            None if connected => "默认出站网卡已恢复为跟随系统，并已应用到当前连接".into(),
            None => "默认出站网卡已恢复为跟随系统".into(),
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

    pub async fn set_node_interface_override(
        self: &Arc<Self>,
        node_id: String,
        interface_name: Option<String>,
    ) -> Result<ActionResult> {
        let normalized = match interface_name {
            Some(raw) => {
                anyhow::ensure!(
                    !raw.chars().any(char::is_control),
                    "网卡名称包含无效控制字符"
                );
                let trimmed = raw.trim().to_string();
                if trimmed.is_empty() {
                    None
                } else {
                    anyhow::ensure!(trimmed.len() <= 128, "网卡名称过长");
                    if trimmed != crate::models::INTERFACE_OVERRIDE_DEFAULT {
                        let own_tun = self.own_tun_interface_names().await;
                        anyhow::ensure!(
                            !crate::network_interfaces::is_own_tun_interface(&trimmed, &own_tun),
                            "节点本机网卡映射不能指向应用自身的 TUN 接口"
                        );
                    }
                    Some(trimmed)
                }
            }
            None => None,
        };
        let target_iface = normalized.clone();
        self.transact_routing_data(|data| {
            let node = data
                .node(&node_id)
                .ok_or_else(|| anyhow!("节点不存在"))?;
            if target_iface.as_deref() == Some(crate::models::INTERFACE_OVERRIDE_DEFAULT)
                && node.is_direct()
            {
                bail!("直连网卡节点必须绑定具体出站网卡");
            }
            match target_iface {
                Some(iface) => {
                    data.direct_interface_overrides.insert(node_id.clone(), iface);
                }
                None => {
                    data.direct_interface_overrides.remove(&node_id);
                }
            }
            Ok(())
        })
        .await?;
        let message = match normalized.as_deref() {
            Some(crate::models::INTERFACE_OVERRIDE_DEFAULT) => {
                "已设为此设备跟随默认出站（仅对当前设备生效，不影响云同步配置）".into()
            }
            Some(iface) => {
                format!("已将节点在此设备映射至网卡「{iface}」（不影响云同步配置）")
            }
            None => "已恢复节点原有网卡配置".into(),
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

    pub async fn set_rule_interface_override(
        self: &Arc<Self>,
        rule_id: String,
        interface_name: Option<String>,
    ) -> Result<ActionResult> {
        let normalized = match interface_name {
            Some(raw) => {
                anyhow::ensure!(
                    !raw.chars().any(char::is_control),
                    "网卡名称包含无效控制字符"
                );
                let trimmed = raw.trim().to_string();
                if trimmed.is_empty() {
                    None
                } else {
                    anyhow::ensure!(trimmed.len() <= 128, "网卡名称过长");
                    if trimmed != crate::models::INTERFACE_OVERRIDE_DEFAULT {
                        let own_tun = self.own_tun_interface_names().await;
                        anyhow::ensure!(
                            !crate::network_interfaces::is_own_tun_interface(&trimmed, &own_tun),
                            "规则本机网卡映射不能指向应用自身的 TUN 接口"
                        );
                    }
                    Some(trimmed)
                }
            }
            None => None,
        };
        let target_iface = normalized.clone();
        self.transact_routing_data(|data| {
            let rule = data
                .rules
                .iter()
                .find(|r| r.id == rule_id)
                .ok_or_else(|| anyhow!("规则不存在"))?;
            anyhow::ensure!(
                rule.target.kind != TargetKind::Reject,
                "拒绝规则不支持绑定出站网卡"
            );
            match target_iface {
                Some(iface) => {
                    data.rule_interface_overrides.insert(rule_id.clone(), iface);
                }
                None => {
                    data.rule_interface_overrides.remove(&rule_id);
                }
            }
            Ok(())
        })
        .await?;
        let message = match normalized.as_deref() {
            Some(crate::models::INTERFACE_OVERRIDE_DEFAULT) => {
                "已将规则在此设备设为跟随默认出站（不影响云同步配置）".into()
            }
            Some(iface) => {
                format!("已将规则在此设备映射至网卡「{iface}」（不影响云同步配置）")
            }
            None => "已恢复规则原有网卡配置".into(),
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

    pub async fn set_theme(&self, theme: ThemePreference) -> Result<ActionResult> {
        let _config = self.config_apply.lock().await;
        let previous = self.data.read().await.theme;
        if previous != theme {
            self.data.write().await.theme = theme;
            if let Err(error) = self.persist().await {
                self.data.write().await.theme = previous;
                return Err(error);
            }
        }
        let latest = self.data.read().await.theme;
        self.apply_native_theme(latest)?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                match theme {
                    ThemePreference::System => "外观已跟随系统",
                    ThemePreference::Dark => "外观已切换为深色",
                    ThemePreference::Light => "外观已切换为浅色",
                }
                .into(),
            ),
        })
    }

}

#[cfg(test)]
mod tests {
    use super::needs_core_config_validation;
    use crate::models::{DefaultExitMode, DefaultFallback};

    #[test]
    fn skips_mihomo_validation_on_pure_routing_switches_and_requires_it_on_structural_changes() {
        let mut base = crate::test_support::config();
        base.direct_only = false;
        base.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({
            "ip": "203.0.113.10",
            "countryCode": "US",
            "country": "US",
            "source": "fixture",
            "checkedAt": chrono::Utc::now()
        })).unwrap());
        let mut pure = base.clone();
        pure.selected_region = Some("US".into());
        pure.default_exit_mode = DefaultExitMode::Auto;
        pure.fallback = DefaultFallback::Proxy;
        pure.global_proxy = true;
        pure.close_connections_on_switch = !base.close_connections_on_switch;
        pure.region_pins.insert("US".into(), base.nodes[0].id.clone());
        assert!(!needs_core_config_validation(&base, &pure));

        let mut from_direct = base.clone();
        from_direct.direct_only = true;
        assert!(needs_core_config_validation(&from_direct, &base));

        let mut tun_change = base.clone();
        tun_change.connection_mode = crate::models::ConnectionMode::Tun;
        assert!(needs_core_config_validation(&base, &tun_change));

        let mut allow_lan = base.clone();
        allow_lan.allow_lan = !base.allow_lan;
        assert!(needs_core_config_validation(&base, &allow_lan));

        let mut dns_change = base.clone();
        dns_change.dns_enhanced = !base.dns_enhanced;
        assert!(needs_core_config_validation(&base, &dns_change));

        let mut intranet_change = base.clone();
        intranet_change
            .system_proxy_bypass
            .custom_entries
            .push("*.corp.example.com".into());
        assert!(
            needs_core_config_validation(&base, &intranet_change),
            "intranet bypass edits change generated TUN DNS/rules"
        );

        let mut node_change = base.clone();
        node_change.nodes[0].server = "198.51.100.99".into();
        node_change.nodes[0].proxy["server"] = serde_yaml::Value::String("198.51.100.99".into());
        assert!(needs_core_config_validation(&base, &node_change));

        let mut rule_change = base.clone();
        rule_change.rules.push(serde_json::from_value(serde_json::json!({
            "id": "r1",
            "matchType": "domain",
            "value": "example.com",
            "target": { "kind": "direct" },
            "enabled": true
        })).unwrap());
        assert!(needs_core_config_validation(&base, &rule_change));

        let mut resource_change = base.clone();
        resource_change.rule_resources.insert(
            "res1".into(),
            serde_json::from_value(serde_json::json!({
                "id": "res1",
                "name": "Res 1",
                "behavior": "domain",
                "payload": ["+.example.com"],
                "updatedAt": chrono::Utc::now()
            })).unwrap(),
        );
        assert!(needs_core_config_validation(&base, &resource_change));

        let mut sub_change = base.clone();
        sub_change.subscriptions.push(serde_json::from_value(serde_json::json!({
            "id": "sub1",
            "name": "Sub",
            "url": null,
            "content": "proxies: []",
            "createdAt": chrono::Utc::now(),
            "nodeCount": 0,
            "enabled": true,
            "importRules": false
        })).unwrap());
        let mut sub_disabled = sub_change.clone();
        sub_disabled.subscriptions[0].enabled = false;
        assert!(needs_core_config_validation(&sub_change, &sub_disabled));
    }

    #[tokio::test]
    async fn blocks_tun_connected_interface_and_fakeip_edits_and_rejects_direct_exit_selection() {
        let dir = crate::test_support::TestDir::new();
        let mut data = crate::test_support::config();
        data.connection_mode = crate::models::ConnectionMode::Tun;
        data.nodes[0].geo = Some(
            serde_json::from_value(serde_json::json!({
                "ip": "203.0.113.10",
                "countryCode": "US",
                "country": "US",
                "source": "fixture",
                "checkedAt": chrono::Utc::now()
            }))
            .unwrap(),
        );
        data.nodes.push(crate::models::ManagedNode {
            id: "direct-1".into(),
            name: "LAN Direct".into(),
            protocol: "direct".into(),
            server: String::new(),
            port: 0,
            subscription_id: None,
            manual: true,
            proxy: serde_yaml::from_str("name: LAN Direct\ntype: direct\ninterface-name: en5")
                .unwrap(),
            geo: None,
            latency_ms: None,
            checked_at: None,
            probe_error: None,
        });
        let app = crate::test_support::app(dir.path(), data);

        // Rejects direct node for default node exit and region pin.
        assert!(app.use_node_exit("direct-1".into()).await.is_err());
        assert!(app
            .set_region_pin(crate::models::RegionPinInput {
                region: "US".into(),
                node_id: Some("direct-1".into()),
            })
            .await
            .is_err());

        // Simulates active TUN connection: live changes to default interface or fake-ip-range are blocked.
        app.connection.lock().await.connected = true;
        assert!(app.set_default_outbound_interface(Some("en5".into())).await.is_err());
        let mut next_dns = app.data.read().await.dns.clone();
        next_dns.fake_ip_range = Some("198.19.0.1/16".into());
        assert!(app.set_dns_preferences(next_dns).await.is_err());
        assert!(app.data.read().await.default_outbound_interface.is_none());
        assert!(app.data.read().await.dns.fake_ip_range.is_none());
    }
}
