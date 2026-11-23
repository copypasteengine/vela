use super::*;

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
        let local_positions = data
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.subscription_id.is_none())
            .enumerate()
            .map(|(local_index, (index, _))| (index, local_index))
            .collect::<HashMap<_, _>>();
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
                [
                    rule.value.as_str(),
                    rule.match_type.clash_name(),
                    rule.target.value.as_deref().unwrap_or_default(),
                    source_name,
                ]
                .join(" ")
                .to_lowercase()
                .contains(&normalized_query)
            })
            .map(|(priority, rule)| RuleListItem {
                rule: rule.clone(),
                effective: !paused.contains_key(&rule.id),
                pause_reason: paused.get(&rule.id).cloned(),
                priority: priority + 1,
                source_name: rule
                    .subscription_id
                    .as_deref()
                    .and_then(|id| source_names.get(id))
                    .map(|name| (*name).to_string()),
                can_move_up: local_positions
                    .get(&priority)
                    .is_some_and(|local_index| *local_index > 0),
                can_move_down: local_positions
                    .get(&priority)
                    .is_some_and(|local_index| *local_index + 1 < local_total),
            })
            .collect::<Vec<_>>();
        let filtered_total = filtered.len();
        let offset = query.offset.min(filtered_total);
        let limit = query.limit.clamp(1, 200);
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
        let mut rule = RouteRule {
            id: id.clone(),
            match_type: input.match_type,
            value: normalize_rule_value(input.match_type, &input.value),
            target: input.target,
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
                        && (input.no_resolve.is_none()
                            || existing.no_resolve() == rule.no_resolve());
                    if !unchanged {
                        bail!("订阅规则为只读，只能启用或停用");
                    }
                    existing.enabled = input.enabled.unwrap_or(existing.enabled);
                } else {
                    if input.no_resolve.is_none() && existing.match_type == rule.match_type {
                        rule.no_resolve = existing.no_resolve;
                    }
                    *existing = rule;
                }
            } else {
                let insert_at = data
                    .rules
                    .iter()
                    .position(|rule| rule.subscription_id.is_some())
                    .unwrap_or(data.rules.len());
                data.rules
                    .insert(if input.insert_first { 0 } else { insert_at }, rule);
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
            if data.rules[index].subscription_id.is_some() {
                bail!("订阅规则保持订阅顺序，不能单独移动");
            }
            let local_indices = data
                .rules
                .iter()
                .enumerate()
                .filter(|(_, rule)| rule.subscription_id.is_none())
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let Some(local_position) = local_indices.iter().position(|item| *item == index) else {
                bail!("规则不存在");
            };
            let target_position = if direction < 0 {
                local_position.saturating_sub(1)
            } else {
                (local_position + 1).min(local_indices.len().saturating_sub(1))
            };
            let target_index = local_indices[target_position];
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
        | crate::models::MatchType::IpCidr6 => trimmed.to_string(),
        crate::models::MatchType::GeoIp => trimmed.to_ascii_uppercase(),
        crate::models::MatchType::GeoSite => trimmed.to_ascii_lowercase(),
        crate::models::MatchType::RuleSet => trimmed.into(),
    }
}

