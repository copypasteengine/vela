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
                let local_end = data
                    .rules
                    .iter()
                    .position(|rule| rule.subscription_id.is_some())
                    .unwrap_or(data.rules.len());
                let insert_at = if input.insert_first {
                    0
                } else if let Some(anchor_id) = input.before_rule_id.as_deref() {
                    data.rules
                        .iter()
                        .position(|rule| rule.id == anchor_id)
                        .map(|pos| pos.min(local_end))
                        .unwrap_or(local_end)
                } else {
                    local_end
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
            if data.rules[from_index].subscription_id.is_some() {
                bail!("订阅规则保持订阅顺序，不能单独移动");
            }
            let local_count = data
                .rules
                .iter()
                .filter(|rule| rule.subscription_id.is_none())
                .count();
            let dest_index = if to_top {
                0
            } else if let Some(target_id) = target_rule_id.as_deref() {
                let Some(target_idx) = data.rules.iter().position(|rule| rule.id == target_id) else {
                    bail!("目标规则不存在");
                };
                if data.rules[target_idx].subscription_id.is_some() {
                    bail!("不能将本地规则移到订阅规则之后");
                }
                target_idx.min(local_count.saturating_sub(1))
            } else {
                return Ok(());
            };
            if dest_index != from_index {
                let rule = data.rules.remove(from_index);
                data.rules.insert(dest_index.min(local_count.saturating_sub(1)), rule);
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
        let data = self.data.read().await;
        crate::rule_matcher::evaluate(&data, &self.data_dir, input)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{MatchType, RuleTarget, SubscriptionSource};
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
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "local-2".into(),
                match_type: MatchType::Domain,
                value: "b.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "sub-1".into(),
                match_type: MatchType::Domain,
                value: "sub.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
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
    async fn move_rule_pins_to_top_reorders_between_local_and_rejects_subscription_rules() {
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
                id: "l1".into(),
                match_type: MatchType::Domain,
                value: "one.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "l2".into(),
                match_type: MatchType::Domain,
                value: "two.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "l3".into(),
                match_type: MatchType::Domain,
                value: "three.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            RouteRule {
                id: "s1".into(),
                match_type: MatchType::Domain,
                value: "sub.example".into(),
                target: RuleTarget { kind: TargetKind::Direct, value: None },
                enabled: true,
                no_resolve: None,
                subscription_id: Some("sub-src".into()),
            },
        ];
        let app = test_support::app(dir.path(), data);

        fn ids(data: &StoredState) -> Vec<&str> {
            data.rules.iter().map(|r| r.id.as_str()).collect()
        }

        app.move_rule("l3".into(), None, true).await.unwrap();
        assert_eq!(ids(&*app.data.read().await), vec!["l3", "l1", "l2", "s1"]);

        app.move_rule("l3".into(), Some("l2".into()), false).await.unwrap();
        assert_eq!(ids(&*app.data.read().await), vec!["l1", "l2", "l3", "s1"]);

        assert!(app.move_rule("s1".into(), None, true).await.is_err());
        assert!(app.move_rule("l1".into(), Some("s1".into()), false).await.is_err());
        assert_eq!(ids(&*app.data.read().await), vec!["l1", "l2", "l3", "s1"]);
    }
}

