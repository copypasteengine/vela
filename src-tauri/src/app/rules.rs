use super::*;
use crate::models::RuleTarget;

impl AppInner {
    pub(crate) fn runtime_rule_pause_reasons(&self, data: &StoredState) -> HashMap<String, String> {
        data.rule_pause_reasons_with_geo(!crate::geodata::path(&self.data_dir).is_file())
    }
    pub async fn rules(&self, query: RuleQuery) -> RulePage {
        let data = self.data.read().await;
        let paused = self.runtime_rule_pause_reasons(&data);
        let source_names = data
            .subscriptions
            .iter()
            .map(|source| (source.id.as_str(), source.name.as_str()))
            .collect::<HashMap<_, _>>();
        let normalized_query = query.query.trim().to_lowercase();
        let total = data.rules.len();
        let enabled_total = data
            .rules
            .iter()
            .filter(|rule| !paused.contains_key(&rule.id))
            .count();
        let subscription_total = data
            .rules
            .iter()
            .filter(|rule| rule.subscription_id.is_some())
            .count();
        let local_total = total.saturating_sub(subscription_total);
        let filtered = data
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| match query.source {
                RuleSourceFilter::All => true,
                RuleSourceFilter::Local => rule.subscription_id.is_none(),
                RuleSourceFilter::Subscription => rule.subscription_id.is_some(),
            })
            .filter(|(_, rule)| query.enabled.is_none_or(|enabled| rule.enabled == enabled))
            .filter(|(_, rule)| {
                query
                    .match_type
                    .is_none_or(|match_type| rule.match_type == match_type)
            })
            .filter(|(_, rule)| {
                if normalized_query.is_empty() {
                    return true;
                }
                let source_name = rule
                    .subscription_id
                    .as_deref()
                    .and_then(|id| source_names.get(id))
                    .copied()
                    .unwrap_or_default();
                let target_node_info = (rule.target.kind == TargetKind::Node)
                    .then(|| rule.target.value.as_deref().and_then(|id| data.node(id)))
                    .flatten()
                    .map(|node| {
                        let iface = data.effective_node_interface(node).unwrap_or_default();
                        format!("{} {iface}", node.name)
                    })
                    .unwrap_or_default();
                [
                    rule.value.as_str(),
                    rule.match_type.clash_name(),
                    rule.target.value.as_deref().unwrap_or_default(),
                    rule.outbound_interface.as_deref().unwrap_or_default(),
                    data.effective_rule_interface(rule).unwrap_or_default(),
                    target_node_info.as_str(),
                    source_name,
                ]
                .join(" ")
                .to_lowercase()
                .contains(&normalized_query)
            })
            .map(|(priority, rule)| RuleListItem {
                effective_outbound_interface: data
                    .effective_rule_interface(rule)
                    .map(str::to_owned),
                interface_overridden: data.rule_interface_overridden(rule),
                rule: rule.clone(),
                effective: !paused.contains_key(&rule.id),
                pause_reason: paused.get(&rule.id).cloned(),
                priority: priority + 1,
                source_name: rule
                    .subscription_id
                    .as_deref()
                    .and_then(|id| source_names.get(id))
                    .map(|name| (*name).to_string()),
                can_move_up: priority > 0,
                can_move_down: priority + 1 < total,
            })
            .collect::<Vec<_>>();
        let filtered_total = filtered.len();
        let limit = query.limit.clamp(1, 200);
        let offset = if filtered_total == 0 {
            0
        } else if query.offset >= filtered_total {
            ((filtered_total - 1) / limit) * limit
        } else {
            query.offset
        };
        RulePage {
            items: filtered.into_iter().skip(offset).take(limit).collect(),
            total,
            filtered_total,
            enabled_total,
            local_total,
            subscription_total,
            offset,
            limit,
        }
    }

    pub async fn save_rule(
        self: &Arc<Self>,
        rule_id: Option<String>,
        input: RuleInput,
    ) -> Result<ActionResult> {
        let id = rule_id.unwrap_or_else(|| format!("rule-{}", Uuid::new_v4().simple()));
        let outbound_interface = if input.target.kind == TargetKind::Reject {
            None
        } else {
            input
                .outbound_interface
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        if let Some(iface) = outbound_interface.as_deref() {
            let own_tun = self.own_tun_interface_names().await;
            anyhow::ensure!(
                !crate::network_interfaces::is_own_tun_interface(iface, &own_tun),
                "规则出站网卡不能指向应用自身的 TUN 接口"
            );
        }
        let mut rule = RouteRule {
            id: id.clone(),
            match_type: input.match_type,
            value: normalize_rule_value(input.match_type, &input.value),
            target: input.target,
            outbound_interface,
            enabled: input.enabled.unwrap_or(true),
            no_resolve: input.no_resolve,
            subscription_id: None,
        };
        if rule.target.kind == TargetKind::Region {
            rule.target.value = Some(
                rule.target
                    .value
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_uppercase(),
            );
        }
        rule.validate().map_err(|error| anyhow!(error))?;
        let resource =
            if rule.match_type == crate::models::MatchType::GeoSite
                && !self.data.read().await.rule_resources.contains_key(
                    &crate::rule_resources::key(rule.match_type, &rule.value).unwrap(),
                )
            {
                Some(self.load_geosite(&rule.value).await?)
            } else {
                None
            };
        self.transact_routing_data(|data| {
            if let Some(key) = crate::rule_resources::key(rule.match_type, &rule.value) {
                if let Some(resource) = resource {
                    data.rule_resources.insert(key.clone(), resource);
                }
                anyhow::ensure!(
                    data.rule_resources.contains_key(&key),
                    "请先导入此规则集资源"
                );
            }

            if rule.target.kind == TargetKind::Node {
                let node_id = rule.target.value.as_deref().unwrap_or_default();
                data.node(node_id)
                    .ok_or_else(|| anyhow!("规则指向的节点不存在"))?;
            }
            if let Some(existing) = data.rules.iter_mut().find(|existing| existing.id == id) {
                if existing.subscription_id.is_some() {
                    let unchanged = existing.match_type == rule.match_type
                        && existing.value == rule.value
                        && existing.target.kind == rule.target.kind
                        && existing.target.value == rule.target.value
                        && existing.outbound_interface_trimmed() == rule.outbound_interface_trimmed()
                        && (input.no_resolve.is_none()
                            || existing.no_resolve() == rule.no_resolve());
                    if !unchanged {
                        bail!("订阅规则为只读，只能启用或停用");
                    }
                    existing.enabled = input.enabled.unwrap_or(existing.enabled);
                } else {
                    let clear_override = rule.target.kind == TargetKind::Reject
                        || existing.outbound_interface_trimmed() != rule.outbound_interface_trimmed();
                    if input.no_resolve.is_none() && existing.match_type == rule.match_type {
                        rule.no_resolve = existing.no_resolve;
                    }
                    *existing = rule;
                    if clear_override {
                        data.rule_interface_overrides.remove(&id);
                    }
                }
            } else {
                let default_insert_at = data
                    .rules
                    .iter()
                    .rposition(|rule| rule.subscription_id.is_none())
                    .map(|index| index + 1)
                    .unwrap_or(0);
                let insert_at = if input.insert_first {
                    0
                } else if let Some(anchor_id) = input.before_rule_id.as_deref() {
                    data.rules
                        .iter()
                        .position(|rule| rule.id == anchor_id)
                        .unwrap_or(default_insert_at)
                } else {
                    default_insert_at
                };
                data.rules.insert(insert_at, rule);
            }
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn delete_rule(self: &Arc<Self>, rule_id: String) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            if data
                .rules
                .iter()
                .find(|rule| rule.id == rule_id)
                .is_some_and(|rule| rule.subscription_id.is_some())
            {
                bail!("订阅规则会随订阅更新，不能单独删除；可以停用或删除订阅");
            }
            data.rules.retain(|rule| rule.id != rule_id);
            data.rule_interface_overrides.remove(&rule_id);
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn reorder_rule(
        self: &Arc<Self>,
        rule_id: String,
        direction: i32,
    ) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            let Some(index) = data.rules.iter().position(|rule| rule.id == rule_id) else {
                bail!("规则不存在");
            };
            let target_index = if direction < 0 {
                index.saturating_sub(1)
            } else {
                (index + 1).min(data.rules.len().saturating_sub(1))
            };
            if target_index != index {
                data.rules.swap(index, target_index);
            }
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn move_rule(
        self: &Arc<Self>,
        rule_id: String,
        target_rule_id: Option<String>,
        to_top: bool,
    ) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            let Some(from_index) = data.rules.iter().position(|rule| rule.id == rule_id) else {
                bail!("规则不存在");
            };
            let dest_index = if to_top {
                0
            } else if let Some(target_id) = target_rule_id.as_deref() {
                let Some(target_idx) = data.rules.iter().position(|rule| rule.id == target_id) else {
                    bail!("目标规则不存在");
                };
                target_idx
            } else {
                return Ok(());
            };
            if dest_index != from_index {
                let rule = data.rules.remove(from_index);
                let clamped = dest_index.min(data.rules.len());
                data.rules.insert(clamped, rule);
            }
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: None,
        })
    }

    pub async fn test_rule_match(
        &self,
        input: crate::rule_matcher::RuleTestInput,
    ) -> Result<crate::rule_matcher::RuleTestResult> {
        let data = self.data.read().await.clone();
        let own_tun = self.own_tun_interface_names().await;
        let interfaces = self.list_network_interfaces(false).await.ok();
        let os_outbound = interfaces
            .as_ref()
            .and_then(|list| list.iter().find(|i| i.is_default).map(|i| i.name.clone()))
            .or_else(|| self.cached_os_outbound_interface());
        let fake_ip_net = data.dns.effective_fake_ip_net();
        let active = tokio::task::spawn_blocking(move || {
            crate::network_interfaces::active_interface_names(&own_tun, Some(fake_ip_net))
        })
        .await
        .ok();
        crate::rule_matcher::evaluate_with_interface(
            &data,
            &self.data_dir,
            input,
            os_outbound.as_deref(),
            active.as_ref(),
        )
    }

    pub async fn batch_update_rules(
        self: &Arc<Self>,
        input: crate::models::RuleBatchInput,
    ) -> Result<ActionResult> {
        use crate::models::RuleBatchAction;
        let mut seen = HashSet::new();
        let ids: Vec<String> = input
            .rule_ids
            .into_iter()
            .filter(|id| !id.trim().is_empty() && seen.insert(id.clone()))
            .collect();
        anyhow::ensure!(!ids.is_empty(), "请先选择至少一条本地规则");
        let id_set: HashSet<&str> = ids.iter().map(String::as_str).collect();

        let normalized_target = match &input.action {
            RuleBatchAction::SetTarget { target } => {
                let mut t = target.clone();
                if t.kind == TargetKind::Region {
                    let code = t
                        .value
                        .as_deref()
                        .unwrap_or_default()
                        .trim()
                        .to_ascii_uppercase();
                    anyhow::ensure!(
                        code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()),
                        "请选择有效的国家或地区"
                    );
                    t.value = Some(code);
                } else if t.kind == TargetKind::Node {
                    anyhow::ensure!(
                        !t.value.as_deref().unwrap_or_default().trim().is_empty(),
                        "请选择目标节点"
                    );
                } else {
                    t.value = None;
                }
                Some(t)
            }
            _ => None,
        };

        let normalized_outbound_interface = match &input.action {
            RuleBatchAction::SetOutboundInterface { outbound_interface } => {
                let cleaned = outbound_interface
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned);
                if let Some(iface) = cleaned.as_deref() {
                    anyhow::ensure!(
                        iface.len() <= 128 && !iface.chars().any(char::is_control),
                        "出站网卡名称无效"
                    );
                    let own_tun = self.own_tun_interface_names().await;
                    anyhow::ensure!(
                        !crate::network_interfaces::is_own_tun_interface(iface, &own_tun),
                        "规则出站网卡不能指向应用自身的 TUN 接口"
                    );
                }
                Some(cleaned)
            }
            _ => None,
        };

        let mut affected = 0usize;
        let mut skipped_reject = 0usize;
        self.transact_routing_data(|data| {
            if let Some(target) = &normalized_target {
                if target.kind == TargetKind::Node {
                    let node_id = target.value.as_deref().unwrap_or_default();
                    data.node(node_id)
                        .ok_or_else(|| anyhow!("规则指向的节点不存在"))?;
                }
            }
            for id in &ids {
                let Some(rule) = data.rules.iter().find(|rule| &rule.id == id) else {
                    bail!("部分选中的规则已不存在，请刷新列表后重试");
                };
                if rule.subscription_id.is_some() {
                    bail!("批量操作仅支持本地规则；订阅导入规则请通过订阅或单条开关管理");
                }
            }
            match &input.action {
                RuleBatchAction::Enable => {
                    for rule in &mut data.rules {
                        if id_set.contains(rule.id.as_str()) {
                            rule.enabled = true;
                            affected += 1;
                        }
                    }
                }
                RuleBatchAction::Disable => {
                    for rule in &mut data.rules {
                        if id_set.contains(rule.id.as_str()) {
                            rule.enabled = false;
                            affected += 1;
                        }
                    }
                }
                RuleBatchAction::SetTarget { .. } => {
                    let target = normalized_target.clone().unwrap();
                    for rule in &mut data.rules {
                        if id_set.contains(rule.id.as_str()) {
                            rule.target = target.clone();
                            if target.kind == TargetKind::Reject {
                                rule.outbound_interface = None;
                                data.rule_interface_overrides.remove(&rule.id);
                            }
                            affected += 1;
                        }
                    }
                }
                RuleBatchAction::SetOutboundInterface { .. } => {
                    let iface = normalized_outbound_interface.clone().unwrap();
                    for rule in &mut data.rules {
                        if id_set.contains(rule.id.as_str()) {
                            if iface.is_some() && rule.target.kind == TargetKind::Reject {
                                skipped_reject += 1;
                                continue;
                            }
                            rule.outbound_interface = iface.clone();
                            data.rule_interface_overrides.remove(&rule.id);
                            affected += 1;
                        }
                    }
                    if affected == 0 && skipped_reject > 0 {
                        bail!("拒绝规则不支持指定出站网卡");
                    }
                }
                RuleBatchAction::Delete => {
                    let before = data.rules.len();
                    data.rules.retain(|rule| !id_set.contains(rule.id.as_str()));
                    data.rule_interface_overrides
                        .retain(|id, _| !id_set.contains(id.as_str()));
                    affected = before.saturating_sub(data.rules.len());
                }
            }
            Ok(())
        })
        .await?;

        let message = match &input.action {
            RuleBatchAction::Enable => format!("已批量启用 {affected} 条本地规则"),
            RuleBatchAction::Disable => format!("已批量停用 {affected} 条本地规则"),
            RuleBatchAction::SetTarget { .. } => format!("已批量更新目标 {affected} 条本地规则"),
            RuleBatchAction::SetOutboundInterface { .. } => {
                let base = if normalized_outbound_interface.as_ref().is_some_and(Option::is_some) {
                    format!("已为 {affected} 条本地规则绑定出站网卡")
                } else {
                    format!("已将 {affected} 条本地规则重置为跟随默认出站网卡")
                };
                if skipped_reject > 0 {
                    format!("{base}（跳过 {skipped_reject} 条拒绝规则）")
                } else {
                    base
                }
            }
            RuleBatchAction::Delete => format!("已批量删除 {affected} 条本地规则"),
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

    pub async fn list_rule_presets(&self) -> Vec<crate::rule_presets::RulePresetView> {
        let data = self.data.read().await;
        crate::rule_presets::list_views(&data)
    }

    pub async fn apply_rule_preset(
        self: &Arc<Self>,
        preset_id: String,
        target: Option<RuleTarget>,
        outbound_interface: Option<String>,
    ) -> Result<ActionResult> {
        let preset = crate::rule_presets::find_preset(preset_id.trim())
            .ok_or_else(|| anyhow!("未找到指定的场景规则包"))?;
        let mut resolved_target = if preset.target_configurable {
            target.unwrap_or(RuleTarget {
                kind: preset.default_target_kind,
                value: None,
            })
        } else {
            RuleTarget {
                kind: preset.default_target_kind,
                value: None,
            }
        };
        let resolved_outbound_interface = if resolved_target.kind == TargetKind::Reject {
            None
        } else {
            outbound_interface
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        if let Some(iface) = resolved_outbound_interface.as_deref() {
            anyhow::ensure!(
                iface.len() <= 128 && !iface.chars().any(char::is_control),
                "出站网卡名称无效"
            );
            let own_tun = self.own_tun_interface_names().await;
            anyhow::ensure!(
                !crate::network_interfaces::is_own_tun_interface(iface, &own_tun),
                "规则出站网卡不能指向应用自身的 TUN 接口"
            );
        }
        if resolved_target.kind == TargetKind::Region {
            let code = resolved_target
                .value
                .as_deref()
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase();
            anyhow::ensure!(
                code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()),
                "请选择有效的国家或地区"
            );
            resolved_target.value = Some(code);
        } else if resolved_target.kind == TargetKind::Node {
            anyhow::ensure!(
                !resolved_target
                    .value
                    .as_deref()
                    .unwrap_or_default()
                    .trim()
                    .is_empty(),
                "请选择目标节点"
            );
        } else {
            resolved_target.value = None;
        }

        // Pre-fetch any missing GeoSite resources needed by non-duplicate rules in this preset.
        let mut geosite_resources = Vec::new();
        {
            let existing = crate::rule_presets::local_condition_keys(&*self.data.read().await);
            let missing_geosites: Vec<&str> = {
                let data = self.data.read().await;
                preset
                    .rules
                    .iter()
                    .filter(|item| item.match_type == crate::models::MatchType::GeoSite)
                    .filter(|item| {
                        let key = crate::models::rule_condition_key_with_resolution(
                            item.match_type,
                            item.value,
                            false,
                        );
                        !existing.contains(&key)
                    })
                    .filter(|item| {
                        crate::rule_resources::key(item.match_type, item.value)
                            .is_some_and(|res_key| !data.rule_resources.contains_key(&res_key))
                    })
                    .map(|item| item.value)
                    .collect()
            };
            for site in missing_geosites {
                let resource = self.load_geosite(site).await?;
                if let Some(res_key) =
                    crate::rule_resources::key(crate::models::MatchType::GeoSite, site)
                {
                    geosite_resources.push((res_key, resource));
                }
            }
        }

        let mut added = 0usize;
        let mut skipped = 0usize;
        let mut local_kept_default = 0usize;
        self.transact_routing_data(|data| {
            if resolved_target.kind == TargetKind::Node {
                let node_id = resolved_target.value.as_deref().unwrap_or_default();
                data.node(node_id)
                    .ok_or_else(|| anyhow!("规则指向的节点不存在"))?;
            }
            for (res_key, resource) in geosite_resources {
                data.rule_resources.entry(res_key).or_insert(resource);
            }
            let mut existing = crate::rule_presets::local_condition_keys(data);
            let mut insert_at = data
                .rules
                .iter()
                .rposition(|rule| rule.subscription_id.is_none())
                .map(|index| index + 1)
                .unwrap_or(0);
            for item in preset.rules {
                let no_resolve = item
                    .match_type
                    .supports_resolution()
                    .then_some(item.no_resolve);
                let host_local = crate::rule_presets::is_host_local_cidr(item.match_type, item.value);
                let rule_iface = if host_local {
                    None
                } else {
                    resolved_outbound_interface.clone()
                };
                let rule = RouteRule {
                    id: format!("rule-{}", Uuid::new_v4().simple()),
                    match_type: item.match_type,
                    value: normalize_rule_value(item.match_type, item.value),
                    target: resolved_target.clone(),
                    outbound_interface: rule_iface,
                    enabled: true,
                    no_resolve,
                    subscription_id: None,
                };
                rule.validate().map_err(|error| anyhow!(error))?;
                if !existing.insert(rule.condition_key()) {
                    skipped += 1;
                    continue;
                }
                if host_local && resolved_outbound_interface.is_some() {
                    local_kept_default += 1;
                }
                data.rules.insert(insert_at, rule);
                insert_at += 1;
                added += 1;
            }
            Ok(())
        })
        .await?;

        let local_note = if local_kept_default > 0 {
            format!("（其中 {local_kept_default} 条本机回环/链路本地网段保持默认直连）")
        } else {
            String::new()
        };
        let message = if added == 0 {
            format!("「{}」的 {} 条规则均已存在，未重复添加", preset.name, skipped)
        } else if skipped > 0 {
            format!(
                "已应用「{}」：新增 {} 条本地规则，跳过 {} 条已存在规则{}",
                preset.name, added, skipped, local_note
            )
        } else {
            format!("已应用「{}」：新增 {} 条本地规则{}", preset.name, added, local_note)
        };
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }

}

fn normalize_rule_value(match_type: crate::models::MatchType, value: &str) -> String {
    let trimmed = value.trim();
    match match_type {
        crate::models::MatchType::Domain | crate::models::MatchType::DomainSuffix => trimmed
            .trim_start_matches("+.")
            .trim_start_matches("*.")
            .trim_end_matches('.')
            .to_ascii_lowercase(),
        crate::models::MatchType::DomainKeyword => trimmed.to_ascii_lowercase(),
        crate::models::MatchType::DomainRegex
        | crate::models::MatchType::ProcessName
        | crate::models::MatchType::ProcessPath
        | crate::models::MatchType::IpCidr
        | crate::models::MatchType::IpCidr6
        | crate::models::MatchType::SrcIpCidr
        | crate::models::MatchType::InName => trimmed.to_string(),
        crate::models::MatchType::GeoIp => trimmed.to_ascii_uppercase(),
        crate::models::MatchType::GeoSite => trimmed.to_ascii_lowercase(),
        crate::models::MatchType::RuleSet => trimmed.into(),
        crate::models::MatchType::DstPort | crate::models::MatchType::InPort => {
            crate::models::normalize_dst_port_spec(trimmed).unwrap_or_else(|_| trimmed.to_string())
        }
        crate::models::MatchType::Network => trimmed.to_ascii_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{MatchType, SubscriptionSource};
    use crate::test_support::{self, TestDir};
    use chrono::Utc;

    #[tokio::test]
    async fn save_rule_before_rule_id_inserts_before_local_and_clamps_before_subscription() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.subscriptions = vec![SubscriptionSource {
            enabled: true,
            auto_update: true,
            fetch_mode: Default::default(),
            id: "sub-src".into(),
            name: "Test Sub".into(),
            url: Some("https://sub.example".into()),
            content: None,
            created_at: Utc::now(),
            updated_at: None,
            node_count: 0,
            last_error: None,
            import_rules: true,
            rule_count: 1,
            rule_import_note: None,
            usage: None,
            refresh: Default::default(),
            node_filter: Default::default(),
        }];
        data.rules = vec![
            RouteRule {
                id: "local-1".into(),
                match_type: MatchType::Domain,
                value: "a.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "local-2".into(),
                match_type: MatchType::Domain,
                value: "b.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "sub-1".into(),
                match_type: MatchType::Domain,
                value: "sub.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: Some("sub-src".into()),
            },
        ];
        let app = test_support::app(dir.path(), data);

        app.save_rule(
            None,
            RuleInput {
                insert_first: false,
                before_rule_id: Some("local-2".into()),
                match_type: MatchType::Domain,
                value: "before-local-2.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: Some(true),
                no_resolve: None,
            },
        )
        .await
        .unwrap();

        app.save_rule(
            None,
            RuleInput {
                insert_first: false,
                before_rule_id: Some("sub-1".into()),
                match_type: MatchType::Domain,
                value: "before-sub.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: Some(true),
                no_resolve: None,
            },
        )
        .await
        .unwrap();

        app.save_rule(
            None,
            RuleInput {
                insert_first: true,
                before_rule_id: Some("local-2".into()),
                match_type: MatchType::Domain,
                value: "first.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: Some(true),
                no_resolve: None,
            },
        )
        .await
        .unwrap();

        let guard = app.data.read().await;
        let values: Vec<&str> = guard.rules.iter().map(|rule| rule.value.as_str()).collect();
        assert_eq!(
            values,
            vec![
                "first.example",
                "a.example",
                "before-local-2.example",
                "b.example",
                "before-sub.example",
                "sub.example",
            ]
        );
    }

    #[tokio::test]
    async fn rules_query_clamps_out_of_range_offset_to_last_non_empty_page() {
        let dir = crate::test_support::TestDir::new();
        let app = crate::test_support::app(dir.path(), crate::test_support::config());
        {
            let mut data = app.data.write().await;
            data.rules = (0..12)
                .map(|index| RouteRule {
                    no_resolve: None,
                    id: format!("r-{index}"),
                    match_type: MatchType::Domain,
                    value: format!("r{index}.example"),
                    target: RuleTarget {
                        kind: TargetKind::Direct,
                        value: None,
                    },
                    outbound_interface: None,
                    enabled: true,
                    subscription_id: None,
                })
                .collect();
        }
        let page = app
            .rules(crate::models::RuleQuery {
                query: String::new(),
                source: crate::models::RuleSourceFilter::All,
                enabled: None,
                match_type: None,
                offset: 20,
                limit: 10,
            })
            .await;
        assert_eq!(page.filtered_total, 12);
        assert_eq!(page.offset, 10);
        assert_eq!(page.items.len(), 2);
    }

    #[tokio::test]
    async fn move_rule_and_reorder_rule_support_unified_local_and_subscription_ordering() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.subscriptions = vec![SubscriptionSource {
            enabled: true,
            auto_update: true,
            fetch_mode: Default::default(),
            id: "sub-src".into(),
            name: "Test Sub".into(),
            url: Some("https://sub.example".into()),
            content: None,
            created_at: Utc::now(),
            updated_at: None,
            node_count: 0,
            last_error: None,
            import_rules: true,
            rule_count: 2,
            rule_import_note: None,
            usage: None,
            refresh: Default::default(),
            node_filter: Default::default(),
        }];
        data.rules = vec![
            RouteRule {
                id: "l1".into(),
                match_type: MatchType::Domain,
                value: "one.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "l2".into(),
                match_type: MatchType::Domain,
                value: "two.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "s1".into(),
                match_type: MatchType::Domain,
                value: "sub1.example".into(),
                target: RuleTarget { kind: TargetKind::Reject, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: Some("sub-src".into()),
            },
            RouteRule {
                id: "s2".into(),
                match_type: MatchType::Domain,
                value: "sub2.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: Some("sub-src".into()),
            },
        ];
        let app = test_support::app(dir.path(), data);

        fn ids(data: &StoredState) -> Vec<&str> {
            data.rules.iter().map(|r| r.id.as_str()).collect()
        }

        // Pin a subscription rule to #01 above all local rules
        app.move_rule("s1".into(), None, true).await.unwrap();
        assert_eq!(ids(&*app.data.read().await), vec!["s1", "l1", "l2", "s2"]);

        // Drag a local rule below a subscription rule
        app.move_rule("l1".into(), Some("s2".into()), false).await.unwrap();
        assert_eq!(ids(&*app.data.read().await), vec!["s1", "l2", "s2", "l1"]);

        // Step reorder works across local/subscription boundary
        app.reorder_rule("s2".into(), -1).await.unwrap();
        assert_eq!(ids(&*app.data.read().await), vec!["s1", "s2", "l2", "l1"]);

        // Verify query flags enable moving both subscription and local rules
        let page = app
            .rules(crate::models::RuleQuery {
                query: String::new(),
                source: crate::models::RuleSourceFilter::All,
                enabled: None,
                match_type: None,
                offset: 0,
                limit: 20,
            })
            .await;
        assert!(!page.items[0].can_move_up && page.items[0].can_move_down);
        assert!(page.items[1].can_move_up && page.items[1].can_move_down);
        assert!(page.items[3].can_move_up && !page.items[3].can_move_down);

        // Verify normalize() and ordered_rules() preserve the interleaved order
        {
            let mut guard = app.data.write().await;
            guard.normalize();
            assert_eq!(ids(&guard), vec!["s1", "s2", "l2", "l1"]);
            let ordered_ids: Vec<&str> = guard.ordered_rules().iter().map(|r| r.id.as_str()).collect();
            assert_eq!(ordered_ids, vec!["s1", "s2", "l2", "l1"]);
        }

        // Verify subscription refresh preserves interleaved order in-place and inserts new rules after last surviving sub rule
        let refreshed = vec![
            RouteRule {
                id: "s1".into(),
                match_type: MatchType::Domain,
                value: "sub1.example".into(),
                target: RuleTarget { kind: TargetKind::Reject, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: Some("sub-src".into()),
            },
            RouteRule {
                id: "s3".into(),
                match_type: MatchType::Domain,
                value: "sub3.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: Some("sub-src".into()),
            },
        ];
        let existing = app.data.read().await.rules.clone();
        let merged = crate::app::merge_refreshed_subscription_rules(&existing, "sub-src", refreshed);
        let merged_ids: Vec<&str> = merged.iter().map(|r| r.id.as_str()).collect();
        // s1 stays at index 0, s2 was removed upstream, s3 inserts right after s1 (before l2, l1)
        assert_eq!(merged_ids, vec!["s1", "s3", "l2", "l1"]);
    }

    #[tokio::test]
    async fn batch_update_rules_is_atomic_and_protects_subscription_rules() {
        use crate::models::{RuleBatchAction, RuleBatchInput};
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.subscriptions = vec![SubscriptionSource {
            enabled: true,
            auto_update: true,
            fetch_mode: Default::default(),
            id: "sub-src".into(),
            name: "Sub".into(),
            url: Some("https://sub.example".into()),
            content: None,
            created_at: Utc::now(),
            updated_at: None,
            node_count: 0,
            last_error: None,
            import_rules: true,
            rule_count: 1,
            rule_import_note: None,
            usage: None,
            refresh: Default::default(),
            node_filter: Default::default(),
        }];
        data.rules = vec![
            RouteRule {
                id: "l1".into(),
                match_type: MatchType::DstPort,
                value: "443".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "l2".into(),
                match_type: MatchType::Network,
                value: "udp".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "s1".into(),
                match_type: MatchType::Domain,
                value: "sub.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: Some("sub-src".into()),
            },
        ];
        let app = test_support::app(dir.path(), data);

        // Including a subscription rule must reject the entire batch without mutating l1
        assert!(
            app.batch_update_rules(RuleBatchInput {
                rule_ids: vec!["l1".into(), "s1".into()],
                action: RuleBatchAction::Disable,
            })
            .await
            .is_err()
        );
        assert!(app.data.read().await.rules[0].enabled);

        // Disable, Retarget, Enable, Delete on local rules
        app.batch_update_rules(RuleBatchInput {
            rule_ids: vec!["l1".into(), "l2".into()],
            action: RuleBatchAction::Disable,
        })
        .await
        .unwrap();
        assert!(!app.data.read().await.rules[0].enabled);
        assert!(!app.data.read().await.rules[1].enabled);

        app.batch_update_rules(RuleBatchInput {
            rule_ids: vec!["l1".into(), "l2".into()],
            action: RuleBatchAction::SetTarget {
                target: RuleTarget::region("jp"),
            },
        })
        .await
        .unwrap();
        assert_eq!(
            app.data.read().await.rules[0].target.value.as_deref(),
            Some("JP")
        );

        app.batch_update_rules(RuleBatchInput {
            rule_ids: vec!["l1".into()],
            action: RuleBatchAction::Delete,
        })
        .await
        .unwrap();
        assert_eq!(app.data.read().await.rules.len(), 2);
        assert_eq!(app.data.read().await.rules[0].id, "l2");
    }

    #[tokio::test]
    async fn rule_presets_preview_deduplicate_and_preserve_custom_local_rules() {
        let dir = TestDir::new();
        let mut data = test_support::config();
        data.rules.push(RouteRule {
            id: "existing-openai".into(),
            match_type: MatchType::DomainSuffix,
            value: "openai.com".into(),
            target: RuleTarget::region("SG"),
            outbound_interface: None,
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        });
        let app = test_support::app(dir.path(), data);

        let presets = app.list_rule_presets().await;
        let ai = presets.iter().find(|p| p.id == "ai-services").unwrap();
        assert_eq!(ai.duplicate_count, 1);
        assert_eq!(ai.new_count, ai.total_count - 1);

        let res = app
            .apply_rule_preset("ai-services".into(), Some(RuleTarget::region("us")), None)
            .await
            .unwrap();
        assert!(res.message.as_deref().unwrap_or_default().contains("跳过 1"));
        {
            let guard = app.data.read().await;
            assert_eq!(guard.rules.len(), ai.total_count);
            // Existing custom rule target SG must never be overwritten
            let existing = guard.rules.iter().find(|r| r.id == "existing-openai").unwrap();
            assert_eq!(existing.target.value.as_deref(), Some("SG"));
            // Newly inserted rules get target US
            let claude = guard.rules.iter().find(|r| r.value == "claude.ai").unwrap();
            assert_eq!(claude.target.value.as_deref(), Some("US"));
        }

        // Re-applying is a clean no-op
        let again = app
            .apply_rule_preset("ai-services".into(), Some(RuleTarget::region("us")), None)
            .await
            .unwrap();
        assert!(again.message.as_deref().unwrap_or_default().contains("均已存在"));
        assert_eq!(app.data.read().await.rules.len(), ai.total_count);
    }

    #[tokio::test]
    async fn save_rule_batch_update_and_preset_handle_orthogonal_outbound_interface() {
        use crate::models::{RuleBatchAction, RuleBatchInput};
        let dir = TestDir::new();
        let data = test_support::config();
        let app = test_support::app(dir.path(), data);

        // Saving with own TUN interface must be rejected
        assert!(
            app.save_rule(
                None,
                RuleInput {
                    insert_first: false,
                    before_rule_id: None,
                    match_type: MatchType::DomainSuffix,
                    value: "bad-tun.example".into(),
                    target: RuleTarget { kind: TargetKind::Direct, value: None },
                    outbound_interface: Some("vela0".into()),
                    enabled: Some(true),
                    no_resolve: None,
                },
            )
            .await
            .is_err()
        );

        // Save direct + en5 rule and reject + en5 (reject clears outbound_interface)
        app.save_rule(
            Some("r1".into()),
            RuleInput {
                insert_first: false,
                before_rule_id: None,
                match_type: MatchType::DomainSuffix,
                value: "work.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                outbound_interface: Some(" en5 ".into()),
                enabled: Some(true),
                no_resolve: None,
            },
        )
        .await
        .unwrap();
        app.save_rule(
            Some("r2".into()),
            RuleInput {
                insert_first: false,
                before_rule_id: None,
                match_type: MatchType::DomainSuffix,
                value: "ads.example".into(),
                target: RuleTarget { kind: TargetKind::Reject, value: None },
                outbound_interface: Some("en5".into()),
                enabled: Some(true),
                no_resolve: None,
            },
        )
        .await
        .unwrap();
        {
            let guard = app.data.read().await;
            assert_eq!(guard.rules[0].outbound_interface.as_deref(), Some("en5"));
            assert_eq!(guard.rules[1].outbound_interface, None);
        }

        // Search by outbound interface name matches r1
        let page = app
            .rules(crate::models::RuleQuery {
                query: "en5".into(),
                source: crate::models::RuleSourceFilter::All,
                enabled: None,
                match_type: None,
                offset: 0,
                limit: 20,
            })
            .await;
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].rule.id, "r1");

        // Batch SetTarget preserves outbound_interface on non-reject and clears on reject
        app.batch_update_rules(RuleBatchInput {
            rule_ids: vec!["r1".into()],
            action: RuleBatchAction::SetTarget {
                target: RuleTarget::region("US"),
            },
        })
        .await
        .unwrap();
        assert_eq!(
            app.data.read().await.rules[0].outbound_interface.as_deref(),
            Some("en5")
        );

        // Batch SetOutboundInterface updates non-reject and skips reject
        let batch_res = app
            .batch_update_rules(RuleBatchInput {
                rule_ids: vec!["r1".into(), "r2".into()],
                action: RuleBatchAction::SetOutboundInterface {
                    outbound_interface: Some("en7".into()),
                },
            })
            .await
            .unwrap();
        assert!(batch_res.message.as_deref().unwrap_or_default().contains("跳过 1"));
        {
            let guard = app.data.read().await;
            assert_eq!(guard.rules[0].outbound_interface.as_deref(), Some("en7"));
            assert_eq!(guard.rules[1].outbound_interface, None);
        }

        // Preset with orthogonal outbound_interface skips host-local loopback/link-local CIDRs
        let preset_res = app
            .apply_rule_preset("private-lan".into(), None, Some("en8".into()))
            .await
            .unwrap();
        assert!(
            preset_res
                .message
                .as_deref()
                .unwrap_or_default()
                .contains("本机回环/链路本地")
        );
        let rules_after = app.data.read().await.rules.clone();
        for bound in ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "100.64.0.0/10", "home.arpa", r"\.local$"] {
            assert!(
                rules_after
                    .iter()
                    .any(|r| r.value == bound && r.outbound_interface.as_deref() == Some("en8")),
                "expected {bound} bound to en8"
            );
        }
        for local in ["127.0.0.0/8", "169.254.0.0/16"] {
            assert!(
                rules_after
                    .iter()
                    .any(|r| r.value == local && r.outbound_interface.is_none()),
                "expected {local} kept unbound"
            );
        }
    }
}

