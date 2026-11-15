use super::*;

pub(super) fn prepare_routing_change(
    current: &StoredState,
    connected: bool,
    change: impl FnOnce(&mut StoredState) -> Result<()>,
) -> Result<StoredState> {
    let mut next = current.clone();
    change(&mut next)?;
    crate::nodes::invalidate_changed_verification(&current.nodes, &mut next.nodes);
    next.normalize();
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
                .ok_or_else(|| anyhow!("节点已不存在，请重新选择线路"))?;
            anyhow::ensure!(data.node_available(node), "此节点的来源已停用");
            anyhow::ensure!(node.probe_error.is_none(), "线路核验失败，请重新核验后使用");
            let code = node
                .geo
                .as_ref()
                .ok_or_else(|| anyhow!("请等待线路完成出口核验"))?
                .country_code
                .to_ascii_uppercase();
            anyhow::ensure!(
                code.len() == 2 && code.bytes().all(|ch| ch.is_ascii_alphabetic()),
                "线路尚未获得有效的出口地区"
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
            message: Some("已将线路设为默认出口；该地区的规则也会使用此线路".into()),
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
        let mut next = self.effective_routing_state(&next);
        if connected {
            // `block_unavailable_regions` makes validate_for_connect accept a
            // live session that currently has no usable region. That is right
            // for background quarantine, but a user routing change must still
            // prove it can produce a valid configuration before it is applied.
            next.block_unavailable_regions = false;
            validate_for_connect(&next).context("无法应用更改，请先调整默认地区或断开连接")?;
        }
        next.block_unavailable_regions = connected;
        self.check_capacity(&next).await?;
        let geo_needed = self.require_geo_ready(&next).await?;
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
        if connected {
            let controller = self
                .runtime_controller
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| anyhow!("内核控制器未就绪"))?;
            let port = self.runtime_proxy_port.load(Ordering::SeqCst);
            if !previous.allow_lan && next.allow_lan {
                crate::core::check_lan_expansion(port)?;
            }
            let tun = next.connection_mode == ConnectionMode::Tun;
            self.prepare_geo_runtime(tun, geo_needed).await?;
            let mut candidate = build_runtime_config_with_controller(
                &next,
                port,
                tun,
                controller.port,
                &controller.secret,
                self.runtime_exit_probe_port.load(Ordering::SeqCst),
                &self.runtime_dir,
            )?;
            let mut old = build_runtime_config_with_controller(
                &previous,
                port,
                tun,
                controller.port,
                &controller.secret,
                self.runtime_exit_probe_port.load(Ordering::SeqCst),
                &self.runtime_dir,
            )?;
            let routes = self.runtime_probe_routes.lock().unwrap().clone();
            candidate.yaml = crate::core::ProbeRoute::attach(&candidate.yaml, &routes)?;
            old.yaml = crate::core::ProbeRoute::attach(&old.yaml, &routes)?;
            if let Some(readiness) = self.runtime_readiness.lock().unwrap().as_ref() {
                candidate.yaml = readiness.preserve(&candidate.yaml)?;
                old.yaml = readiness.preserve(&old.yaml)?;
            }
            let core = self.core_path().ok_or_else(|| anyhow!("内核未就绪"))?;
            crate::core::validate_config(&core, &self.runtime_dir, &candidate.yaml).await?;
            let client = mihomo_api::client()?;
            if next.close_connections_on_switch {
                let groups = crate::connection_actions::affected_groups(&previous, &next);
                if !groups.is_empty() {
                    let raw = mihomo_api::connections(&client, &controller)
                        .await
                        .context("无法预览受影响连接，尚未切换线路")?;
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
                mihomo_api::reload_config(&client, &controller, &candidate.yaml).await?;
                if previous.allow_lan != next.allow_lan {
                    crate::core::verify_proxy_listener(port, next.allow_lan).await?;
                }
                Ok::<(), anyhow::Error>(())
            }
            .await;
            if let Err(error) = apply {
                return match mihomo_api::reload_config(&client, &controller, &old.yaml).await {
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
            old_runtime = Some((client, controller, old.yaml));
        }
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
                        "线路已切换，{} 条旧连接未能结束，请在连接页重试",
                        result.failed
                    ))
                }
                Err(error) => {
                    self.connection.lock().await.warning =
                        Some(format!("线路已切换，结束旧连接失败：{error}"))
                }
            }
        }
        if connected {
            self.invalidate_exit_check().await;
            self.clear_route_apply_warning().await;
            self.refresh_routing_warning().await;
            self.trigger_exit_check();
        }
        Ok(())
    }
}
