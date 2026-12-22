use super::*;

impl AppInner {
    pub(crate) async fn validate_imported_nodes(&self, nodes: &[ManagedNode]) -> Result<()> {
        let ids: HashSet<_> = nodes.iter().map(|n| n.id.as_str()).collect();
        let names: HashSet<_> = nodes.iter().map(|n| n.name.as_str()).collect();
        let sources: HashSet<_> = nodes
            .iter()
            .filter_map(|n| n.subscription_id.as_deref())
            .collect();
        let current = self.data.read().await;
        let mut combined = current
            .nodes
            .iter()
            .filter(|node| {
                !ids.contains(node.id.as_str())
                    && !names.contains(node.name.as_str())
                    && !node
                        .subscription_id
                        .as_deref()
                        .is_some_and(|id| sources.contains(id))
            })
            .cloned()
            .collect::<Vec<_>>();
        combined.extend_from_slice(nodes);
        drop(current);
        self.validate_complete_nodes(&combined).await
    }

    pub(crate) async fn validate_complete_nodes(&self, nodes: &[ManagedNode]) -> Result<()> {
        let core = self
            .core_path()
            .ok_or_else(|| anyhow!("内核尚未就绪，无法校验节点配置"))?;
        crate::nodes::validate_dependencies(nodes)?;
        let state = StoredState {
            nodes: nodes.to_vec(),
            ..StoredState::default()
        };
        let ports = ProbePorts::allocate()?;
        let yaml = build_probe_config(
            &state,
            ports.proxy_port,
            ports.controller_port,
            &ports.secret,
            &self.runtime_dir,
        )?;
        crate::core::validate_config(&core, &self.runtime_dir, &yaml).await
    }

    pub async fn add_subscription(
        self: &Arc<Self>,
        input: SubscriptionInput,
    ) -> Result<ActionResult> {
        let _refresh = self
            .subscription_refresh
            .try_lock()
            .context("已有订阅正在处理，请稍候")?;
        self.import_subscription(input, false)
            .await?
            .context("导入结果缺失")
    }
    pub async fn preview_new_subscription(
        self: &Arc<Self>,
        input: SubscriptionInput,
    ) -> Result<crate::maintenance::SubscriptionPreview> {
        let _refresh = self
            .subscription_refresh
            .try_lock()
            .context("已有订阅正在处理，请稍候")?;
        *self.pending_subscription.lock().await = None;
        self.import_subscription(input, true).await?;
        Ok(self
            .pending_subscription
            .lock()
            .await
            .as_ref()
            .context("预览已失效")?
            .view
            .clone())
    }
    async fn import_subscription(
        self: &Arc<Self>,
        input: SubscriptionInput,
        preview_only: bool,
    ) -> Result<Option<ActionResult>> {
        self.prepare_user_edit().await?;
        let import_rules = input.import_rules.unwrap_or(true);
        let node_filter = crate::subscription::validate_node_filter(
            &input.node_filter.unwrap_or_default(),
        )?;
        let inline = input
            .content
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let is_inline = inline.is_some();
        let url = input
            .url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if inline.is_none() && url.is_none() {
            bail!("请填写订阅链接或粘贴订阅内容");
        }
        let mut suggested_name = input.name.filter(|value| !value.trim().is_empty());
        if preview_only {
            self.subscription_job.phase("下载订阅");
        }
        let fetch_mode = input.fetch_mode.unwrap_or_default();
        let active_proxy_port = self.subscription_proxy_port().await;
        let (content, usage, effective_proxy_port) = if let Some(content) = inline.clone() {
            (content, None, active_proxy_port)
        } else {
            let url = url.as_deref().expect("url exists");
            let (fetched, used_port) = crate::subscription::fetch_subscription_with_mode(
                url,
                None,
                None,
                fetch_mode,
                active_proxy_port,
                preview_only.then_some(&self.subscription_job),
            )
            .await
            .map_err(|error| anyhow!("下载订阅失败：{error}"))?;
            if suggested_name.is_none() {
                suggested_name = Some(fetched.host);
            }
            let resource_proxy_port = match fetch_mode {
                crate::models::SubscriptionFetchMode::Direct => None,
                crate::models::SubscriptionFetchMode::Auto
                | crate::models::SubscriptionFetchMode::Proxy => used_port.or(active_proxy_port),
            };
            (fetched.content, fetched.usage, resource_proxy_port)
        };
        let source_id = format!("sub-{}", Uuid::new_v4().simple());
        if preview_only {
            self.subscription_job.phase("解析订阅并下载规则与节点资源");
        }
        let parsed = crate::rule_resources::resolve(
            &content,
            &source_id,
            &self.data_dir,
            effective_proxy_port,
            import_rules,
        )
        .await?;
        let (kept_proxies, filtered_names) =
            crate::subscription::filter_proxies(parsed.proxies.clone(), &node_filter)?;
        let (imported_rules, invalid_rules) = if import_rules {
            build_imported_rules(&source_id, &parsed.rules, &HashMap::new())
        } else {
            (Vec::new(), 0)
        };
        let imported_rule_count = imported_rules.len();
        let node_count = kept_proxies.len();
        let rule_import_note = import_rules
            .then(|| subscription_rule_note(&parsed, imported_rules.len(), invalid_rules))
            .flatten();
        let source = SubscriptionSource {
            id: source_id.clone(),
            enabled: true,
            auto_update: !is_inline && input.auto_update.unwrap_or(true),
            fetch_mode: if is_inline {
                crate::models::SubscriptionFetchMode::Auto
            } else {
                fetch_mode
            },
            name: suggested_name.unwrap_or_else(|| "订阅".into()),
            url: if is_inline { None } else { url },
            content: if is_inline {
                Some(content.clone())
            } else {
                None
            },
            created_at: Utc::now(),
            updated_at: Some(Utc::now()),
            node_count,
            last_error: None,
            import_rules,
            rule_count: imported_rule_count,
            rule_import_note,
            usage,
            refresh: crate::maintenance::RefreshMetadata {
                checked_at: Some(Utc::now()),
                has_resources: crate::rule_resources::has_dependencies(&content),
                ..Default::default()
            },
            node_filter,
        };
        let nodes = {
            let data = self.data.read().await;
            if source.url.as_deref().is_some_and(|url| {
                data.subscriptions
                    .iter()
                    .any(|item| item.url.as_deref() == Some(url))
            }) {
                bail!("这个订阅链接已经添加过了");
            }
            build_subscription_nodes(&source_id, &[], &data.nodes, kept_proxies)?
        };
        if preview_only {
            self.subscription_job.phase("校验节点与前置代理");
        }
        self.validate_imported_nodes(&nodes).await?;
        if nodes.iter().any(|node| node.is_direct()) {
            let own_tun = self.own_tun_interface_names().await;
            for node in nodes.iter().filter(|node| node.is_direct()) {
                if let Some(iface) = node.proxy_interface_name() {
                    anyhow::ensure!(
                        !crate::network_interfaces::is_own_tun_interface(iface, &own_tun),
                        "直连节点不能绑定应用自身的 TUN 接口"
                    );
                }
            }
        }
        if preview_only {
            let current = self.data.read().await.clone();
            let baseline = serde_json::to_vec(&current)?;
            self.subscription_job.phase("检查完整配置容量");
            let filtered_hint = if filtered_names.is_empty() {
                String::new()
            } else {
                format!("（已过滤 {} 个）", filtered_names.len())
            };
            let mut view = crate::maintenance::SubscriptionPreview {
                token: Uuid::new_v4().to_string(),
                source_name: source.name.clone(),
                added: nodes.iter().map(|n| n.name.clone()).collect(),
                removed: Vec::new(),
                changed: Vec::new(),
                filtered: filtered_names,
                rules_before: 0,
                rules_after: imported_rules.len(),
                rule_note: source.rule_import_note.clone(),
                capacity: None,
                note: format!(
                    "即将导入 {} 个节点{filtered_hint}、{} 条规则；确认后才保存并检测出口",
                    nodes.len(),
                    imported_rules.len()
                ),
                sources: Vec::new(),
            };
            let commit_note = format!(
                "已导入 {} 个节点{filtered_hint}、{} 条规则",
                nodes.len(),
                imported_rules.len()
            );
            let next = routing::prepare_routing_change(&current, false, |data| {
                crate::rule_resources::merge(data, parsed.resources);
                data.subscriptions.push(source.clone());
                data.nodes.extend(nodes);
                data.rules.extend(imported_rules);
                Ok(())
            })?;
            view.capacity = Some(self.check_capacity(&next).await?);
            self.store_subscription_preview(
                crate::maintenance::PendingSubscription::new(view, baseline, next, source)
                    .with_commit_note(commit_note),
            )
            .await;
            return Ok(None);
        }
        let node_ids = nodes
            .iter()
            .filter(|node| node.needs_geo_verification())
            .map(|node| node.id.clone())
            .collect::<Vec<_>>();
        self.transact_routing_data(|data| {
            if source.url.as_deref().is_some_and(|url| {
                data.subscriptions
                    .iter()
                    .any(|item| item.url.as_deref() == Some(url))
            }) {
                bail!("这个订阅链接已经添加过了");
            }
            for node in &nodes {
                if data.nodes.iter().any(|existing| existing.name == node.name) {
                    bail!("节点名称「{}」已存在，请重试导入", node.name);
                }
            }
            crate::rule_resources::merge(data, parsed.resources);
            data.subscriptions.push(source);
            data.nodes.extend(nodes);
            data.rules.extend(imported_rules);
            data.normalize();
            Ok(())
        })
        .await?;
        self.verification_queue.lock().await.extend(node_ids);
        let _ = self.start_queued_verification().await;
        Ok(Some(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if import_rules && imported_rule_count == 0 {
                format!("订阅已导入 {node_count} 个节点；未发现可导入规则，正在分批检测真实出口")
            } else if import_rules {
                format!(
                    "订阅已导入 {node_count} 个节点、{imported_rule_count} 条规则，正在分批检测真实出口"
                )
            } else {
                format!("订阅已导入 {node_count} 个节点，正在分批检测真实出口")
            }),
        }))
    }

    pub async fn delete_subscription(
        self: &Arc<Self>,
        subscription_id: String,
    ) -> Result<ActionResult> {
        self.prepare_user_edit().await?;
        self.transact_routing_data(|data| {
            if !data
                .subscriptions
                .iter()
                .any(|source| source.id == subscription_id)
            {
                bail!("订阅不存在");
            }
            data.subscriptions
                .retain(|source| source.id != subscription_id);
            let removed_ids: Vec<String> = data
                .nodes
                .iter()
                .filter(|node| node.subscription_id.as_deref() == Some(subscription_id.as_str()))
                .map(|node| node.id.clone())
                .collect();
            data.nodes
                .retain(|node| node.subscription_id.as_deref() != Some(subscription_id.as_str()));
            data.rules.retain(|rule| {
                if rule.subscription_id.as_deref() == Some(subscription_id.as_str()) {
                    return false;
                }
                if rule.target.kind != TargetKind::Node {
                    return true;
                }
                let Some(node_id) = rule.target.value.as_deref() else {
                    return false;
                };
                !removed_ids.iter().any(|id| id == node_id)
            });
            data.direct_interface_overrides
                .retain(|id, _| !removed_ids.iter().any(|removed| removed == id));
            data.dns
                .policy_outbounds
                .retain(|_, node_id| !removed_ids.iter().any(|removed| removed == node_id));
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("订阅已删除".into()),
        })
    }

    pub async fn set_subscription_enabled(
        self: &Arc<Self>,
        id: String,
        enabled: bool,
        pause_proxy: bool,
    ) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            data.subscriptions.iter_mut().find(|s| s.id == id).ok_or_else(|| anyhow!("订阅不存在"))?.enabled = enabled;
            if !enabled && pause_proxy { data.direct_only = true; data.global_proxy = false; }
            if !enabled {
                for (domain, node_id) in &data.dns.policy_outbounds {
                    if data.node(node_id).is_some_and(|n| !data.node_available(n)) {
                        bail!("域名专用 DNS（{domain}）绑定了此订阅中的直连节点，请先在 DNS 设置中解绑后再停用");
                    }
                }
            }
            if !enabled && !data.direct_only {
                for (code, node_id) in &data.region_pins {
                    if data.node(node_id).is_some_and(|n| !data.node_available(n)) {
                        bail!("{code} 的固定节点来自此订阅；请解除固定、更换节点，或选择切换直连后停用");
                    }
                }
            }
            Ok(())
        }).await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                if enabled {
                    "来源已参与地区出口"
                } else if pause_proxy {
                    "已切换直连并停用来源，代理与相关规则已暂停"
                } else {
                    "来源已停用，节点和来源规则已暂停"
                }
                .into(),
            ),
        })
    }

    pub async fn set_subscription_rule_import(
        self: &Arc<Self>,
        subscription_id: String,
        enabled: bool,
    ) -> Result<ActionResult> {
        let source = {
            let data = self.data.read().await;
            data.subscriptions
                .iter()
                .find(|source| source.id == subscription_id)
                .cloned()
                .ok_or_else(|| anyhow!("订阅不存在"))?
        };
        if source.import_rules == enabled {
            return Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: None,
            });
        }
        let mut usage = None;
        let parsed = if enabled {
            let (parsed, fetched_usage) = read_subscription_bundle(
                &source,
                &self.data_dir,
                self.subscription_proxy_port().await,
            )
            .await
            .map_err(|error| anyhow!("启用订阅规则失败：{error}；订阅规则仍保持关闭"))?;
            usage = fetched_usage;
            Some(parsed)
        } else {
            None
        };
        let mut rule_count = 0;
        self.transact_routing_data(|data| {
            let previous_enabled = data
                .rules
                .iter()
                .filter(|rule| rule.subscription_id.as_deref() == Some(subscription_id.as_str()))
                .map(|rule| (rule.id.clone(), rule.enabled))
                .collect::<HashMap<_, _>>();
            let (imported, note) = if let Some(parsed) = parsed.as_ref() {
                crate::rule_resources::merge(data, parsed.resources.clone());
                let (imported, invalid) =
                    build_imported_rules(&subscription_id, &parsed.rules, &previous_enabled);
                let note = subscription_rule_note(parsed, imported.len(), invalid);
                (imported, note)
            } else {
                (Vec::new(), None)
            };
            let count = imported.len();
            data.rules =
                merge_refreshed_subscription_rules(&data.rules, &subscription_id, imported);
            if let Some(item) = data
                .subscriptions
                .iter_mut()
                .find(|item| item.id == subscription_id)
            {
                item.import_rules = enabled;
                item.refresh = Default::default();
                item.rule_count = count;
                item.rule_import_note = note.clone();
                if enabled {
                    item.usage = usage;
                }
            }
            data.normalize();
            rule_count = count;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(if enabled {
                format!("已导入 {rule_count} 条订阅规则")
            } else {
                "已停止导入该订阅的规则".into()
            }),
        })
    }

    pub async fn set_subscription_node_filter(
        self: &Arc<Self>,
        subscription_id: String,
        filter: crate::models::NodeFilter,
    ) -> Result<ActionResult> {
        let filter = crate::subscription::validate_node_filter(&filter)?;
        let _guard = self.config_apply.lock().await;
        let previous = {
            let mut data = self.data.write().await;
            let source = data
                .subscriptions
                .iter_mut()
                .find(|source| source.id == subscription_id)
                .ok_or_else(|| anyhow!("订阅不存在"))?;
            let old = (source.node_filter.clone(), source.refresh.clone());
            source.node_filter = filter;
            // Clear conditional cache validators so the next refresh re-parses and applies the new filter.
            source.refresh.etag = None;
            source.refresh.last_modified = None;
            source.refresh.content_hash = None;
            old
        };
        if let Err(error) = self.persist().await {
            if let Some(source) = self
                .data
                .write()
                .await
                .subscriptions
                .iter_mut()
                .find(|source| source.id == subscription_id)
            {
                source.node_filter = previous.0;
                source.refresh = previous.1;
            }
            return Err(error);
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("节点过滤规则已保存，刷新订阅后生效".into()),
        })
    }

    pub async fn get_node_config(&self, id: String) -> Result<serde_yaml::Value> {
        let data = self.data.read().await;
        let node = data.node(&id).ok_or_else(|| anyhow!("节点不存在"))?;
        let mut proxy = node.proxy.clone();
        if node.is_direct() {
            if let (Some(mapping), Some(iface)) =
                (proxy.as_mapping_mut(), data.effective_node_interface(node))
            {
                mapping.insert(
                    serde_yaml::Value::String("interface-name".into()),
                    serde_yaml::Value::String(iface.to_string()),
                );
            }
        }
        Ok(proxy)
    }
    pub async fn save_node_config(
        self: &Arc<Self>,
        id: Option<String>,
        value: serde_yaml::Value,
    ) -> Result<ActionResult> {
        self.prepare_user_edit().await?;
        let parsed = crate::manual::parsed_from_config(value)?;
        if id.is_none() {
            return self.import_manual_nodes(vec![parsed], None).await;
        }
        let mut node = {
            let data = self.data.read().await;
            let others = data
                .nodes
                .iter()
                .filter(|n| id.as_deref() != Some(n.id.as_str()))
                .cloned()
                .collect::<Vec<_>>();
            build_manual_node(parsed, &others, None)
        };
        if let Some(id) = id.as_ref() {
            node.id = id.clone();
        }
        // Keep user-selected certificate files inside the app-managed store so
        // later automatic sync never reads an arbitrary local path.
        let data_dir = self.data_dir.clone();
        node.proxy = tokio::task::spawn_blocking(move || {
            let mut proxy = node.proxy;
            crate::node_files::adopt(&mut proxy, &data_dir)?;
            Ok::<_, anyhow::Error>(proxy)
        })
        .await??;
        self.validate_imported_nodes(std::slice::from_ref(&node))
            .await?;
        let editing = id.is_some();
        let is_direct_node = node.is_direct();
        if is_direct_node {
            let own_tun = self.own_tun_interface_names().await;
            if let Some(iface) = node.proxy_interface_name() {
                anyhow::ensure!(
                    !crate::network_interfaces::is_own_tun_interface(iface, &own_tun),
                    "直连节点不能绑定应用自身的 TUN 接口"
                );
            }
        }
        let connected = self.connection.lock().await.connected;
        self.transact_routing_data(|data| {
            if let Some(id) = id {
                let paused = data.rule_pause_reasons();
                let old = data.node(&id).ok_or_else(|| anyhow!("节点不存在"))?;
                if !old.manual {
                    bail!("订阅节点请复制为手动节点后编辑");
                }
                let same = crate::nodes::connection_signature(&old.proxy)
                    == crate::nodes::connection_signature(&node.proxy);
                if same {
                    node.geo = old.geo.clone();
                    node.latency_ms = old.latency_ms;
                    node.checked_at = old.checked_at;
                    node.probe_error = old.probe_error.clone();
                } else if connected
                    && !node.is_direct()
                    && (data.region_pins.values().any(|v| v == &id)
                        || data.rules.iter().any(|r| {
                            !paused.contains_key(&r.id)
                                && r.target.kind == TargetKind::Node
                                && r.target.value.as_deref() == Some(&id)
                        }))
                {
                    bail!("此节点正在被固定出口或规则使用，请先断开连接再修改连接参数");
                }
                if old.is_direct() && !node.is_direct() {
                    if let Some((domain, _)) = data
                        .dns
                        .policy_outbounds
                        .iter()
                        .find(|(_, target_id)| **target_id == id)
                    {
                        bail!("此节点正在被域名专用 DNS（{domain}）用作直连出口，不能修改为其他协议");
                    }
                    data.direct_interface_overrides.remove(&id);
                } else if node.is_direct()
                    || old.proxy_interface_name() != node.proxy_interface_name()
                {
                    data.direct_interface_overrides.remove(&id);
                }
                node.id = id.clone();
                *data.nodes.iter_mut().find(|n| n.id == id).unwrap() = node.clone();
            } else {
                data.nodes.push(node.clone());
            }
            Ok(())
        })
        .await?;
        if is_direct_node {
            return Ok(ActionResult {
                snapshot: self.snapshot().await,
                message: Some(if editing {
                    "直连节点已保存，无需地区核验".into()
                } else {
                    "直连节点已添加，无需地区核验".into()
                }),
            });
        }
        // The node is already committed and persisted. A network safety check
        // can still refuse an immediate probe; report that instead of making
        // the UI believe saving failed and inviting a duplicate add.
        let scan_note = match self.start_scan(Some(vec![node.id])).await {
            Ok(()) => String::new(),
            Err(error) => format!("；暂未开始核验：{error}"),
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                if editing {
                    format!("节点已保存，正在重新核验{scan_note}")
                } else {
                    format!("节点已添加，正在核验真实出口{scan_note}")
                }
                .into(),
            ),
        })
    }

    pub async fn add_manual_node(self: &Arc<Self>, input: ManualNodeInput) -> Result<ActionResult> {
        self.import_manual_nodes(vec![parsed_from_manual(input)?], None)
            .await
    }

    pub async fn add_manual_links(
        self: &Arc<Self>,
        links: String,
        name_override: Option<String>,
    ) -> Result<ActionResult> {
        self.import_manual_nodes(parse_share_links(&links)?, name_override)
            .await
    }

    async fn import_manual_nodes(
        self: &Arc<Self>,
        parsed: Vec<crate::subscription::ParsedProxy>,
        name_override: Option<String>,
    ) -> Result<ActionResult> {
        self.prepare_user_edit().await?;
        let nodes = {
            let data = self.data.read().await;
            build_manual_nodes(parsed, &data.nodes, name_override.as_deref())?
        };
        let data_dir = self.data_dir.clone();
        let nodes = tokio::task::spawn_blocking(move || {
            let mut nodes = nodes;
            for node in &mut nodes {
                crate::node_files::adopt(&mut node.proxy, &data_dir)?;
            }
            Ok::<_, anyhow::Error>(nodes)
        })
        .await??;
        let added = nodes.len();
        if added == 0 {
            bail!("没有添加任何节点");
        }
        self.validate_imported_nodes(&nodes).await?;
        if nodes.iter().any(|node| node.is_direct()) {
            let own_tun = self.own_tun_interface_names().await;
            for node in nodes.iter().filter(|node| node.is_direct()) {
                if let Some(iface) = node.proxy_interface_name() {
                    anyhow::ensure!(
                        !crate::network_interfaces::is_own_tun_interface(iface, &own_tun),
                        "直连节点不能绑定应用自身的 TUN 接口"
                    );
                }
            }
        }
        let scan_ids: Vec<String> = nodes
            .iter()
            .filter(|node| node.needs_geo_verification())
            .map(|node| node.id.clone())
            .collect();
        self.transact_routing_data(|data| {
            for node in &nodes {
                if data.nodes.iter().any(|existing| existing.name == node.name) {
                    bail!("节点名称「{}」已存在，请重试添加", node.name);
                }
            }
            data.nodes.extend(nodes);
            data.normalize();
            Ok(())
        })
        .await?;
        let message = if scan_ids.is_empty() {
            format!("已添加 {added} 个直连节点，无需地区核验")
        } else {
            match self.start_scan(Some(scan_ids)).await {
                Ok(()) => format!("已添加 {added} 个节点，正在检测真实出口"),
                Err(error) => format!("已添加 {added} 个节点；暂未开始核验：{error}"),
            }
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

    pub async fn delete_manual_node(self: &Arc<Self>, node_id: String) -> Result<ActionResult> {
        self.prepare_user_edit().await?;
        let mut removed_rules = 0usize;
        let mut removed_dns_outbounds = 0usize;
        self.transact_routing_data(|data| {
            let node = data
                .node(&node_id)
                .cloned()
                .ok_or_else(|| anyhow!("节点不存在"))?;
            if !node.manual {
                bail!("订阅节点请在订阅管理中删除或刷新");
            }
            let before_rules = data.rules.len();
            let before_dns = data.dns.policy_outbounds.len();
            data.nodes.retain(|node| node.id != node_id);
            data.direct_interface_overrides.remove(&node_id);
            data.rules.retain(|rule| {
                rule.target.kind != TargetKind::Node
                    || rule.target.value.as_deref() != Some(node_id.as_str())
            });
            data.dns
                .policy_outbounds
                .retain(|_, target_id| target_id != &node_id);
            removed_rules = before_rules.saturating_sub(data.rules.len());
            removed_dns_outbounds = before_dns.saturating_sub(data.dns.policy_outbounds.len());
            Ok(())
        })
        .await?;
        let mut details = Vec::new();
        if removed_rules > 0 {
            details.push(format!("已移除 {removed_rules} 条关联规则"));
        }
        if removed_dns_outbounds > 0 {
            details.push(format!("已重置 {removed_dns_outbounds} 条 DNS 查询出口"));
        }
        let message = if details.is_empty() {
            "节点已删除".into()
        } else {
            format!("节点已删除（{}）", details.join("，"))
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

}

pub(crate) fn merge_refreshed_subscription_rules(
    existing: &[RouteRule],
    subscription_id: &str,
    refreshed: Vec<RouteRule>,
) -> Vec<RouteRule> {
    let refreshed_order: Vec<String> = refreshed.iter().map(|rule| rule.id.clone()).collect();
    let mut remaining: HashMap<String, RouteRule> = refreshed
        .into_iter()
        .map(|rule| (rule.id.clone(), rule))
        .collect();
    let mut merged = Vec::with_capacity(existing.len() + remaining.len());
    // Where this subscription's block started, used when nothing is retained.
    let mut block_start: Option<usize> = None;

    for rule in existing {
        if rule.subscription_id.as_deref() != Some(subscription_id) {
            merged.push(rule.clone());
            continue;
        }
        block_start.get_or_insert(merged.len());
        if let Some(updated) = remaining.remove(&rule.id) {
            merged.push(updated);
        }
    }

    // Retained rules keep their (possibly user-adjusted) positions. Each new
    // rule is placed right after its nearest upstream predecessor so the
    // subscription's own first-match order is preserved.
    let mut anchor: Option<usize> = None;
    for id in refreshed_order {
        if let Some(rule) = remaining.remove(&id) {
            let insert_at = anchor.unwrap_or_else(|| {
                merged
                    .iter()
                    .position(|item| item.subscription_id.as_deref() == Some(subscription_id))
                    .or(block_start)
                    .unwrap_or(merged.len())
                    .min(merged.len())
            });
            merged.insert(insert_at, rule);
            anchor = Some(insert_at + 1);
        } else if let Some(pos) = merged.iter().position(|item| item.id == id) {
            anchor = Some(pos + 1);
        }
    }
    merged
}

pub(crate) fn build_imported_rules(
    subscription_id: &str,
    parsed: &[ParsedSubscriptionRule],
    previous_enabled: &HashMap<String, bool>,
) -> (Vec<RouteRule>, usize) {
    let mut rules = Vec::new();
    let mut invalid = 0;
    for parsed_rule in parsed {
        let target_key = parsed_rule.target.value.as_deref().unwrap_or_default();
        let stable_source = format!(
            "{}|{}|{}|{:?}|{}",
            subscription_id,
            parsed_rule.match_type.clash_name(),
            if parsed_rule.match_type.preserves_case() {
                parsed_rule.value.clone()
            } else {
                parsed_rule.value.to_ascii_lowercase()
            },
            parsed_rule.target.kind,
            target_key
        );
        let current_id = stable_id("subrule", &stable_source);
        let id = if parsed_rule.match_type.supports_resolution()
            && parsed_rule.no_resolve != parsed_rule.match_type.legacy_no_resolve()
        {
            stable_id(
                "subrule",
                &format!("{stable_source}|no-resolve={}", parsed_rule.no_resolve),
            )
        } else {
            current_id.clone()
        };
        let legacy_id = stable_id(
            "subrule",
            &format!(
                "{}|{}|{}|{:?}|{}",
                subscription_id,
                parsed_rule.match_type.clash_name(),
                parsed_rule.value.to_ascii_lowercase(),
                parsed_rule.target.kind,
                target_key
            ),
        );
        let rule = RouteRule {
            enabled: previous_enabled
                .get(&id)
                .or_else(|| previous_enabled.get(&current_id))
                .or_else(|| {
                    previous_enabled
                        .get(&legacy_id)
                        .filter(|_| !parsed_rule.match_type.is_process())
                })
                .copied()
                .unwrap_or(true),
            id,
            match_type: parsed_rule.match_type,
            value: parsed_rule.value.clone(),
            target: parsed_rule.target.clone(),
            outbound_interface: None,
            no_resolve: Some(parsed_rule.no_resolve),
            subscription_id: Some(subscription_id.to_string()),
        };
        if rule.validate().is_ok() {
            rules.push(rule);
        } else {
            invalid += 1;
        }
    }
    (rules, invalid)
}

pub(crate) fn subscription_rule_note(
    parsed: &ParsedSubscription,
    imported: usize,
    invalid: usize,
) -> Option<String> {
    let mut notes = Vec::new();
    if parsed.skipped_catch_all > 0 {
        notes.push(format!("跳过 {} 条订阅兜底规则", parsed.skipped_catch_all));
    }
    if parsed.skipped_unsupported + invalid > 0 {
        notes.push(format!(
            "跳过 {} 条不支持规则",
            parsed.skipped_unsupported + invalid
        ));
    }
    if parsed.duplicate_rules > 0 {
        notes.push(format!("合并 {} 条重复规则", parsed.duplicate_rules));
    }
    let summary = if notes.is_empty() {
        if imported > 0 {
            format!("已导入 {imported} 条订阅规则")
        } else {
            "订阅未包含可导入规则".into()
        }
    } else {
        format!("导入 {imported} 条；{}", notes.join("；"))
    };
    let mut lines = vec![summary];
    let mut mapped_parts = Vec::new();
    if parsed.mapped_direct_rules > 0 {
        mapped_parts.push(format!("直连 {} 条", parsed.mapped_direct_rules));
    }
    if parsed.mapped_reject_rules > 0 {
        mapped_parts.push(format!("拦截 {} 条", parsed.mapped_reject_rules));
    }
    if parsed.mapped_default_rules > 0 {
        mapped_parts.push(format!("默认出口 {} 条", parsed.mapped_default_rules));
    }
    if !mapped_parts.is_empty() {
        lines.push(format!(
            "订阅策略组映射：{}（原分组与测速策略不会导入）",
            mapped_parts.join("、")
        ));
    }
    lines.extend(parsed.diagnostics.iter().cloned());
    let total = parsed.skipped_catch_all + parsed.skipped_unsupported + parsed.duplicate_rules;
    if total > parsed.diagnostics.len() {
        lines.push(format!(
            "其余 {} 条省略，仅展示前 200 条详情",
            total - parsed.diagnostics.len()
        ));
    }
    Some(lines.join("\n"))
}


#[cfg(test)]
mod merge_order_tests {
    use super::merge_refreshed_subscription_rules;
    use crate::models::{MatchType, RouteRule, RuleTarget, TargetKind};

    fn rule(id: &str, source: Option<&str>) -> RouteRule {
        RouteRule {
            id: id.into(),
            match_type: MatchType::Domain,
            value: format!("{id}.example"),
            target: RuleTarget { kind: TargetKind::Direct, value: None },
            outbound_interface: None,
            enabled: true,
            no_resolve: None,
            subscription_id: source.map(String::from),
        }
    }

    fn ids(rules: &[RouteRule]) -> Vec<&str> {
        rules.iter().map(|rule| rule.id.as_str()).collect()
    }

    #[test]
    fn new_rules_follow_their_upstream_predecessor_instead_of_the_block_end() {
        let existing = vec![
            rule("l1", None),
            rule("a", Some("s")),
            rule("b", Some("s")),
            rule("c", Some("s")),
            rule("l2", None),
        ];
        // Upstream retargeted x/y (new ids) between a and b, and z before a.
        let refreshed = ["z", "a", "x", "y", "b", "c"]
            .into_iter()
            .map(|id| rule(id, Some("s")))
            .collect();
        let merged = merge_refreshed_subscription_rules(&existing, "s", refreshed);
        assert_eq!(ids(&merged), vec!["l1", "z", "a", "x", "y", "b", "c", "l2"]);
    }

    #[test]
    fn fully_replaced_block_stays_where_the_subscription_was() {
        let existing = vec![rule("l1", None), rule("a", Some("s")), rule("l2", None)];
        let refreshed = ["x", "y"].into_iter().map(|id| rule(id, Some("s"))).collect();
        let merged = merge_refreshed_subscription_rules(&existing, "s", refreshed);
        assert_eq!(ids(&merged), vec!["l1", "x", "y", "l2"]);
    }

    #[tokio::test]
    async fn import_manual_nodes_rejects_own_tun_direct_interface() {
        let dir = crate::test_support::TestDir::new();
        let app = crate::test_support::app(dir.path(), crate::test_support::config());
        let err = app
            .add_manual_node(crate::models::ManualNodeInput {
                name: Some("Loop TUN".into()),
                protocol: crate::models::ManualProtocol::Direct,
                server: String::new(),
                port: 0,
                interface_name: Some("vela0".into()),
                password: None,
                uuid: None,
                cipher: None,
                sni: None,
                tls: None,
                network: None,
                host: None,
                path: None,
            })
            .await
            .expect_err("own TUN interface must be rejected on manual direct import");
        assert!(err.to_string().contains("TUN 接口"), "err={err}");
    }
}
