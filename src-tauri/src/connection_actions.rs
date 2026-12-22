use crate::{
    mihomo_api::{self, ControllerInfo},
    models::{ActionResult, LiveConnectionView, StoredState},
    state::AppInner,
    sync_util::MutexExt,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum CloseScope {
    Selected(Vec<String>),
    ProcessPath(String),
    ProcessName(String),
    Node(String),
    OutboundInterface(String),
    SourceIp(String),
}
impl CloseScope {
    fn matches(&self, item: &LiveConnectionView) -> bool {
        match self {
            Self::Selected(ids) => ids.contains(&item.id),
            Self::ProcessPath(path) => item.process_path.as_ref() == Some(path),
            Self::ProcessName(name) => item.process.as_ref() == Some(name),
            Self::Node(name) => item.exit_node.as_ref() == Some(name),
            Self::OutboundInterface(iface) => {
                item.outbound_interface.as_deref() == Some(iface.trim())
            }
            Self::SourceIp(ip) => item.source_ip.as_deref() == Some(ip.trim()),
        }
    }
    fn validate(&self) -> Result<()> {
        match self {
            Self::Selected(ids) => ensure!(
                !ids.is_empty()
                    && ids.len() <= 1000
                    && ids.iter().all(|id| uuid::Uuid::parse_str(id).is_ok()),
                "请选择 1 至 1000 条有效连接"
            ),
            Self::ProcessPath(value) | Self::ProcessName(value) | Self::Node(value) => ensure!(
                !value.trim().is_empty() && value.len() <= 2048,
                "请选择有效的进程或节点"
            ),
            Self::OutboundInterface(iface) => {
                ensure!(
                    !iface.chars().any(char::is_control),
                    "出站网卡名称不能包含控制字符"
                );
                let trimmed = iface.trim();
                ensure!(
                    !trimmed.is_empty() && trimmed.len() <= 128,
                    "请选择有效的出站网卡"
                );
            }
            Self::SourceIp(ip) => {
                ensure!(!ip.chars().any(char::is_control), "来源 IP 不能包含控制字符");
                ip.trim()
                    .parse::<std::net::IpAddr>()
                    .context("请选择有效的来源 IP 地址")?;
            }
        }
        Ok(())
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosePreview {
    pub token: String,
    pub count: usize,
    pub session: DateTime<Utc>,
    pub examples: Vec<String>,
}
pub struct ClosePlan {
    created: Instant,
    session: DateTime<Utc>,
    controller: ControllerInfo,
    revision: u64,
    ids: Vec<String>,
}
#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseResult {
    pub closed: usize,
    pub failed: usize,
    pub interrupted: bool,
}

pub fn affected_groups(previous: &StoredState, next: &StoredState) -> HashSet<String> {
    let mut groups = HashSet::new();
    let default_exit_changed = previous.default_exit_mode != next.default_exit_mode
        || previous.selected_region != next.selected_region;
    if default_exit_changed || previous.default_outbound_interface != next.default_outbound_interface {
        groups.insert("PIN-CURRENT".into());
    }
    if default_exit_changed {
        for rule in &previous.rules {
            if rule.target.kind == crate::models::TargetKind::Default {
                if let Some(group) = crate::config::rule_runtime_group_name(previous, rule) {
                    groups.insert(group);
                }
            }
        }
    }
    if previous.default_outbound_interface != next.default_outbound_interface {
        groups.insert("DIRECT".into());
        if let Some(code) = previous.selected_region.as_deref() {
            groups.insert(format!("REGION-{}", code.to_ascii_uppercase()));
        }
        for code in previous.region_pins.keys() {
            groups.insert(format!("REGION-{}", code.to_ascii_uppercase()));
        }
        for rule in &previous.rules {
            if previous.effective_rule_interface(rule).is_some() {
                continue;
            }
            match rule.target.kind {
                crate::models::TargetKind::Region => {
                    if let Some(code) = rule.target.value.as_deref() {
                        groups.insert(format!("REGION-{}", code.to_ascii_uppercase()));
                    }
                }
                crate::models::TargetKind::Node => {
                    let inherits_global = rule
                        .target
                        .value
                        .as_deref()
                        .and_then(|id| previous.node(id))
                        .is_some_and(|node| {
                            let (entry, _) =
                                crate::network_interfaces::resolve_entry_hop(node, previous);
                            previous.effective_node_interface(entry).is_none()
                        });
                    if inherits_global {
                        groups.insert(format!("NODE-{}", rule.id));
                    }
                }
                _ => {}
            }
        }
    }
    for code in previous.region_pins.keys().chain(next.region_pins.keys()) {
        if previous.region_pins.get(code) != next.region_pins.get(code) {
            groups.insert(format!("REGION-{code}"));
            for rule in &previous.rules {
                if rule.target.kind == crate::models::TargetKind::Region
                    && rule
                        .target
                        .value
                        .as_deref()
                        .is_some_and(|v| v.eq_ignore_ascii_case(code))
                {
                    if let Some(group) = crate::config::rule_runtime_group_name(previous, rule) {
                        groups.insert(group);
                    }
                }
            }
            if previous.selected_region.as_ref() == Some(code)
                || next.selected_region.as_ref() == Some(code)
            {
                groups.insert("PIN-CURRENT".into());
                for rule in &previous.rules {
                    if rule.target.kind == crate::models::TargetKind::Default {
                        if let Some(group) = crate::config::rule_runtime_group_name(previous, rule) {
                            groups.insert(group);
                        }
                    }
                }
            }
        }
    }
    for rule in &previous.rules {
        let next_rule = next.rules.iter().find(|item| item.id == rule.id);
        let prev_iface = previous.effective_rule_interface(rule);
        let next_iface = next_rule.and_then(|r| next.effective_rule_interface(r));
        let rule_base_changed = next_rule.is_none_or(|r| {
            r.target != rule.target
                || r.enabled != rule.enabled
                || next_iface != prev_iface
        });
        if rule.target.kind == crate::models::TargetKind::Node {
            let prev_node = rule.target.value.as_deref().and_then(|id| previous.node(id));
            let next_node = next_rule
                .and_then(|r| r.target.value.as_deref())
                .and_then(|id| next.node(id));
            let changed = rule_base_changed
                || prev_node.map(|n| (n.name.as_str(), previous.effective_node_interface(n)))
                    != next_node.map(|n| (n.name.as_str(), next.effective_node_interface(n)));
            if changed {
                groups.insert(format!("NODE-{}", rule.id));
            }
        } else if rule_base_changed
            && (prev_iface.is_some() || next_iface.is_some())
        {
            if let Some(group) = crate::config::rule_runtime_group_name(previous, rule) {
                groups.insert(group);
            } else if rule.target.kind == crate::models::TargetKind::Direct
                && prev_iface.is_none()
                && next_iface.is_some()
            {
                groups.insert("DIRECT".into());
            }
        }
    }
    groups
}
impl AppInner {
    async fn close_context(&self, session: DateTime<Utc>) -> Result<ControllerInfo> {
        let connection = self.connection.lock().await;
        ensure!(
            connection.connected && connection.started_at == Some(session),
            "连接会话已变化，请重新预览"
        );
        self.runtime_controller
            .lock_recover()
            .clone()
            .context("内核控制器未就绪")
    }
    pub async fn preview_close_connections(
        &self,
        scope: CloseScope,
        session: DateTime<Utc>,
    ) -> Result<ClosePreview> {
        scope.validate()?;
        let _guard = self.config_apply.lock().await;
        let controller = self.close_context(session).await?;
        let raw = mihomo_api::connections(&mihomo_api::client()?, &controller).await?;
        let data = self.data.read().await;
        let os_outbound = self.cached_os_outbound_interface();
        let enable_tun = data.connection_mode == crate::models::ConnectionMode::Tun;
        let current = crate::telemetry::enrich_connections_with_context(
            raw,
            &data,
            os_outbound.as_deref(),
            enable_tun,
            session,
        );
        let matched: Vec<_> = current
            .connections
            .into_iter()
            .filter(|item| scope.matches(item))
            .collect();
        ensure!(
            matched.len() <= 1000,
            "一次最多结束 1000 条连接，请缩小选择范围"
        );
        let token = uuid::Uuid::new_v4().to_string();
        let result = ClosePreview {
            token: token.clone(),
            count: matched.len(),
            session,
            examples: matched
                .iter()
                .take(5)
                .map(|item| item.host.clone())
                .collect(),
        };
        let mut pending = self.pending_connection_close.lock().await;
        pending.retain(|_, plan| plan.created.elapsed() < Duration::from_secs(60));
        if pending.len() >= 8 {
            pending.clear();
        }
        pending.insert(
            token,
            ClosePlan {
                created: Instant::now(),
                session,
                controller,
                revision: self.connect_revision.load(Ordering::SeqCst),
                ids: matched.into_iter().map(|item| item.id).collect(),
            },
        );
        Ok(result)
    }
    pub async fn apply_close_connections(&self, token: String) -> Result<CloseResult> {
        let _guard = self.config_apply.lock().await;
        let plan = self
            .pending_connection_close
            .lock()
            .await
            .remove(&token)
            .context("预览已失效，请重新选择连接")?;
        ensure!(
            plan.created.elapsed() < Duration::from_secs(60),
            "预览已过期，请重新确认"
        );
        ensure!(
            self.close_context(plan.session).await? == plan.controller,
            "内核会话已变化，请重新预览"
        );
        self.close_connection_ids(&plan.controller, plan.ids, plan.revision)
            .await
    }
    pub(crate) async fn close_connection_ids(
        &self,
        controller: &ControllerInfo,
        ids: Vec<String>,
        revision: u64,
    ) -> Result<CloseResult> {
        let client = mihomo_api::client()?;
        let ids: HashSet<_> = ids.into_iter().collect();
        let total = ids.len();
        let mut requests = stream::iter(ids.into_iter().map(|id| {
            let client = client.clone();
            let controller = controller.clone();
            async move { mihomo_api::close_connection(&client, &controller, &id).await }
        }))
        .buffer_unordered(8);
        let deadline = tokio::time::sleep(Duration::from_secs(20));
        tokio::pin!(deadline);
        let mut result = CloseResult::default();
        loop {
            if self.shutting_down.load(Ordering::SeqCst)
                || self.connect_revision.load(Ordering::SeqCst) != revision
            {
                result.interrupted = true;
                break;
            }
            tokio::select! {
                biased;
                _ = &mut deadline => { result.interrupted = true; break; }
                _ = tokio::time::sleep(Duration::from_millis(25)) => {
                    if self.shutting_down.load(Ordering::SeqCst) || self.connect_revision.load(Ordering::SeqCst) != revision { result.interrupted = true; break; }
                }
                next = requests.next() => match next {
                    Some(Ok(())) => result.closed += 1,
                    Some(Err(_)) => result.failed += 1,
                    None => break,
                }
            }
        }
        if result.interrupted {
            result.failed = total - result.closed;
        }
        Ok(result)
    }
    pub async fn set_close_on_switch(self: &Arc<Self>, enabled: bool) -> Result<ActionResult> {
        self.transact_routing_data(|data| {
            data.close_connections_on_switch = enabled;
            Ok(())
        })
        .await?;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(
                if enabled {
                    "切换地区或固定节点后，将结束受影响的已有连接；下载或通话可能中断"
                } else {
                    "切换出口后保留已有连接，新请求使用新出口"
                }
                .into(),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{self, HttpFixture, TestDir, http_response};
    use std::sync::Mutex;
    #[tokio::test]
    async fn preview_freezes_ids_and_rejects_replaced_sessions() {
        let dir = TestDir::new();
        let app = test_support::app(dir.path(), test_support::config());
        let original = uuid::Uuid::new_v4().to_string();
        let later = uuid::Uuid::new_v4().to_string();
        let rows = Arc::new(Mutex::new(vec![original.clone()]));
        let closed = Arc::new(Mutex::new(Vec::new()));
        let seen = closed.clone();
        let current = rows.clone();
        let controller = HttpFixture::new(move |request| {
            let first = request.lines().next().unwrap();
            if first.starts_with("DELETE ") {
                seen.lock().unwrap().push(first.split_whitespace().nth(1).unwrap().trim_start_matches("/connections/").to_owned());
                return http_response("204 No Content", "", b"");
            }
            let rows: Vec<_> = current.lock().unwrap().iter().map(|id| serde_json::json!({"id":id,"metadata":{"process":"Browser", "host":"example.test"},"chains":["Test","PIN-CURRENT"]})).collect();
            http_response("200 OK", "Content-Type: application/json\r\n", &serde_json::to_vec(&serde_json::json!({"connections":rows})).unwrap())
        }).await;
        let session = Utc::now();
        {
            let mut connection = app.connection.lock().await;
            connection.connected = true;
            connection.started_at = Some(session);
        }
        *app.runtime_controller.lock().unwrap() = Some(ControllerInfo {
            port: controller.port,
            secret: "fixture".into(),
        });
        let preview = app
            .preview_close_connections(CloseScope::ProcessName("Browser".into()), session)
            .await
            .unwrap();
        assert_eq!(preview.count, 1);
        rows.lock().unwrap().push(later);
        let result = app
            .apply_close_connections(preview.token.clone())
            .await
            .unwrap();
        assert_eq!(result.closed, 1);
        assert_eq!(*closed.lock().unwrap(), [original]);
        assert!(app.apply_close_connections(preview.token).await.is_err());
        let preview = app
            .preview_close_connections(CloseScope::Node("Test".into()), session)
            .await
            .unwrap();
        app.connection.lock().await.started_at = Some(session + chrono::Duration::seconds(1));
        assert!(app.apply_close_connections(preview.token).await.is_err());
        assert_eq!(closed.lock().unwrap().len(), 1);
    }
    #[tokio::test]
    async fn cancellation_before_batch_start_sends_no_delete() {
        let dir = TestDir::new();
        let app = test_support::app(dir.path(), Default::default());
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = requests.clone();
        let server = HttpFixture::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
            http_response("204 No Content", "", b"")
        })
        .await;
        app.connect_revision.store(2, Ordering::SeqCst);
        let result = app
            .close_connection_ids(
                &ControllerInfo {
                    port: server.port,
                    secret: "fixture".into(),
                },
                vec![uuid::Uuid::new_v4().to_string()],
                1,
            )
            .await
            .unwrap();
        assert!(result.interrupted);
        assert_eq!(result.closed, 0);
        assert_eq!(result.failed, 1);
        assert_eq!(requests.load(Ordering::SeqCst), 0);
    }
    #[test]
    fn route_switch_only_affects_changed_groups() {
        let old = StoredState::default();
        let mut next = old.clone();
        next.dns.bootstrap = vec!["1.1.1.1".into()];
        assert!(affected_groups(&old, &next).is_empty());
        next.region_pins.insert("JP".into(), "node".into());
        assert_eq!(
            affected_groups(&old, &next),
            HashSet::from(["REGION-JP".into()])
        );
        next.selected_region = Some("US".into());
        assert_eq!(
            affected_groups(&old, &next),
            HashSet::from(["REGION-JP".into(), "PIN-CURRENT".into()])
        );

        let mut prev_nic = StoredState::default();
        prev_nic.rules.push(crate::models::RouteRule {
            id: "r-dir-nic".into(),
            match_type: crate::models::MatchType::Domain,
            value: "lan.example".into(),
            target: crate::models::RuleTarget {
                kind: crate::models::TargetKind::Direct,
                value: None,
            },
            outbound_interface: Some("en5".into()),
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        });
        let mut next_nic = prev_nic.clone();
        next_nic.rules[0].outbound_interface = Some("en6".into());
        assert_eq!(
            affected_groups(&prev_nic, &next_nic),
            HashSet::from(["RULE-NIC-r-dir-nic".into()])
        );
    }
    #[tokio::test]
    async fn route_switch_closes_only_after_commit_and_preserves_resources_on_failure() {
        use crate::models::{
            DefaultExitMode, GeoInfo, MatchType, RouteRule, RuleTarget, TargetKind,
        };
        use crate::rule_resources::{Behavior, Resource};
        use std::sync::atomic::AtomicUsize;
        // Exercise success, runtime rejection, failed disk commit, and a partial
        // DELETE failure through the production transaction and real HTTP API.
        for scenario in ["success", "reload-failure", "save-failure", "partial-close"] {
            let dir = TestDir::new();
            let mut data = test_support::config();
            data.nodes[0].geo = Some(
                serde_json::from_value::<GeoInfo>(serde_json::json!({
                    "ip":"203.0.113.1", "countryCode":"US", "country":"United States",
                    "source":"fixture", "checkedAt":Utc::now()
                }))
                .unwrap(),
            );
            data.nodes[0].latency_ms = Some(42);
            data.default_exit_mode = DefaultExitMode::Auto;
            data.close_connections_on_switch = true;
            data.rule_resources.insert(
                "fixture".into(),
                Resource {
                    name: "Fixture".into(),
                    behavior: Behavior::Domain,
                    format: None,
                    payload: vec!["+.old.example".into()],
                    url: None,
                    updated_at: Utc::now(),
                },
            );
            data.rules.push(RouteRule {
                id: "fixture-rule".into(),
                match_type: MatchType::RuleSet,
                value: "fixture".into(),
                enabled: true,
                subscription_id: None,
                no_resolve: None,
                target: RuleTarget {
                    kind: TargetKind::Direct,
                    value: None,
                },
                outbound_interface: None,
            });
            let app = test_support::app(dir.path(), data);
            app.persist().await.unwrap();
            if scenario == "save-failure" {
                std::fs::remove_file(dir.path().join("state.json")).unwrap();
                std::fs::create_dir(dir.path().join("state.json")).unwrap();
            }
            let calls = Arc::new(Mutex::new(Vec::new()));
            let reloads = Arc::new(AtomicUsize::new(0));
            let selected = uuid::Uuid::new_v4().to_string();
            let selected2 = uuid::Uuid::new_v4().to_string();
            let controller = HttpFixture::new({
                let calls = calls.clone(); let reloads = reloads.clone();
                let selected = selected.clone(); let selected2 = selected2.clone();
                let state_file = dir.path().join("state.json");
                move |request| {
                    let line = request.lines().next().unwrap().to_owned();
                    calls.lock().unwrap().push(line.clone());
                    if line.starts_with("GET /connections ") {
                        let connection = |id: String, group: &str, inbound: &str| serde_json::json!({
                            "id":id, "chains":["Test",group], "metadata":{"host":"example.test","inboundName":inbound}
                        });
                        return http_response("200 OK", "", &serde_json::to_vec(&serde_json::json!({"connections":[
                            connection(selected.clone(), "PIN-CURRENT", "mixed"),
                            connection(selected2.clone(), "PIN-CURRENT", "mixed"),
                            connection(uuid::Uuid::new_v4().to_string(), "REGION-JP", "mixed"),
                            connection(uuid::Uuid::new_v4().to_string(), "PIN-CURRENT", "vela-exit-check")
                        ]})).unwrap());
                    }
                    if line.starts_with("PUT /configs") {
                        let count = reloads.fetch_add(1, Ordering::SeqCst);
                        return if scenario == "reload-failure" && count == 0 {
                            http_response("500 Internal Server Error", "", b"fixture rejected new configuration")
                        } else { http_response("204 No Content", "", b"") };
                    }
                    if line.starts_with("DELETE /connections/") {
                        assert_eq!(reloads.load(Ordering::SeqCst), 1, "close must follow runtime apply");
                        let persisted: StoredState = serde_json::from_slice(&std::fs::read(&state_file).unwrap()).unwrap();
                        assert_eq!(persisted.default_exit_mode, DefaultExitMode::Region, "close must follow disk commit");
                        assert_eq!(persisted.rule_resources["fixture"].payload, ["+.new.example"]);
                        return if scenario == "partial-close" && line.contains(&selected2) {
                            http_response("500 Internal Server Error", "", b"fixture close failed")
                        } else { http_response("204 No Content", "", b"") };
                    }
                    http_response("404 Not Found", "", b"")
                }
            }).await;
            app.connection.lock().await.connected = true;
            app.runtime_proxy_port.store(17899, Ordering::SeqCst);
            app.runtime_exit_probe_port.store(17901, Ordering::SeqCst);
            *app.runtime_controller.lock().unwrap() = Some(ControllerInfo {
                port: controller.port,
                secret: "fixture".into(),
            });
            let result = app
                .transact_routing_data(|next| {
                    next.default_exit_mode = DefaultExitMode::Region;
                    next.rule_resources.get_mut("fixture").unwrap().payload =
                        vec!["+.new.example".into()];
                    Ok(())
                })
                .await;
            app.connection.lock().await.connected = false;
            let succeeded = matches!(scenario, "success" | "partial-close");
            assert_eq!(result.is_ok(), succeeded, "{scenario}: {result:?}");
            let data = app.data.read().await;
            assert_eq!(
                data.rule_resources["fixture"].payload,
                [if succeeded {
                    "+.new.example"
                } else {
                    "+.old.example"
                }]
            );
            assert_eq!(
                data.default_exit_mode,
                if succeeded {
                    DefaultExitMode::Region
                } else {
                    DefaultExitMode::Auto
                }
            );
            let calls = calls.lock().unwrap();
            let deletes: Vec<_> = calls
                .iter()
                .filter(|line| line.starts_with("DELETE "))
                .collect();
            if succeeded {
                assert_eq!(deletes.len(), 2);
                assert!(
                    deletes
                        .iter()
                        .all(|line| line.contains(&selected) || line.contains(&selected2))
                );
            } else {
                assert!(deletes.is_empty(), "rollback must not close any connection");
                assert_eq!(reloads.load(Ordering::SeqCst), 2);
            }
            if scenario == "partial-close" {
                assert!(
                    app.connection
                        .lock()
                        .await
                        .warning
                        .as_deref()
                        .unwrap()
                        .contains("1 条旧连接未能结束")
                );
            }
        }
    }

    #[test]
    fn affected_groups_includes_region_default_and_direct_when_adding_rule_outbound_interface() {
        let mut previous = crate::test_support::config();
        previous.rules = vec![
            crate::models::RouteRule {
                id: "r-region".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "us.example".into(),
                target: crate::models::RuleTarget::region("US"),
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-default".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "def.example".into(),
                target: crate::models::RuleTarget {
                    kind: crate::models::TargetKind::Default,
                    value: None,
                },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-direct".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "dir.example".into(),
                target: crate::models::RuleTarget {
                    kind: crate::models::TargetKind::Direct,
                    value: None,
                },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
        ];
        let mut next = previous.clone();
        for rule in &mut next.rules {
            rule.outbound_interface = Some("en5".into());
        }
        let groups = affected_groups(&previous, &next);
        assert!(groups.contains("REGION-US"), "groups={groups:?}");
        assert!(groups.contains("PIN-CURRENT"), "groups={groups:?}");
        assert!(groups.contains("DIRECT"), "groups={groups:?}");
    }

    #[test]
    fn affected_groups_includes_inheriting_region_and_node_groups_on_global_interface_switch() {
        let mut previous = crate::test_support::config();
        let inheriting_id = previous.nodes[0].id.clone();
        let mut pinned_node = previous.nodes[0].clone();
        pinned_node.id = "pinned-nic".into();
        pinned_node.name = "Pinned Node".into();
        pinned_node.proxy["name"] = "Pinned Node".into();
        pinned_node.proxy["interface-name"] = "en7".into();
        previous.nodes.push(pinned_node);
        let mut entry_node = previous.nodes[0].clone();
        entry_node.id = "entry-nic".into();
        entry_node.name = "Entry NIC".into();
        entry_node.proxy["name"] = "Entry NIC".into();
        entry_node.proxy["interface-name"] = "en9".into();
        previous.nodes.push(entry_node);
        let mut chained_node = previous.nodes[0].clone();
        chained_node.id = "chained-via-nic".into();
        chained_node.name = "Chained".into();
        chained_node.proxy["name"] = "Chained".into();
        chained_node.proxy["dialer-proxy"] = "Entry NIC".into();
        previous.nodes.push(chained_node);

        previous.selected_region = Some("JP".into());
        previous.rules = vec![
            crate::models::RouteRule {
                id: "r-reg-inherit".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "us.example".into(),
                target: crate::models::RuleTarget::region("US"),
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-reg-explicit".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "uk.example".into(),
                target: crate::models::RuleTarget::region("GB"),
                outbound_interface: Some("en5".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-node-inherit".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "n1.example".into(),
                target: crate::models::RuleTarget {
                    kind: crate::models::TargetKind::Node,
                    value: Some(inheriting_id.clone()),
                },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-node-explicit".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "n2.example".into(),
                target: crate::models::RuleTarget {
                    kind: crate::models::TargetKind::Node,
                    value: Some("pinned-nic".into()),
                },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-node-rule-nic".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "n3.example".into(),
                target: crate::models::RuleTarget {
                    kind: crate::models::TargetKind::Node,
                    value: Some(inheriting_id),
                },
                outbound_interface: Some("en5".into()),
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
            crate::models::RouteRule {
                id: "r-node-chain-nic".into(),
                match_type: crate::models::MatchType::DomainSuffix,
                value: "n4.example".into(),
                target: crate::models::RuleTarget {
                    kind: crate::models::TargetKind::Node,
                    value: Some("chained-via-nic".into()),
                },
                outbound_interface: None,
                enabled: true,
                no_resolve: None,
                subscription_id: None,
            },
        ];
        let mut next = previous.clone();
        next.default_outbound_interface = Some("en6".into());
        let groups = affected_groups(&previous, &next);
        assert!(groups.contains("PIN-CURRENT"));
        assert!(groups.contains("DIRECT"));
        assert!(groups.contains("REGION-JP"));
        assert!(groups.contains("REGION-US"));
        assert!(groups.contains("NODE-r-node-inherit"));
        assert!(!groups.contains("REGION-GB"));
        assert!(!groups.contains("REGION-GB-NIC-"));
        assert!(!groups.contains("NODE-r-node-explicit"));
        assert!(!groups.contains("NODE-r-node-rule-nic"));
        assert!(!groups.contains("NODE-r-node-chain-nic"));
    }

    #[test]
    fn close_scope_matches_and_validates_interface_and_source_ip() {
        let conn = LiveConnectionView {
            id: "1".into(),
            inbound: "Mixed".into(),
            inbound_name: None,
            inbound_ip: None,
            inbound_port: None,
            inbound_user: None,
            source: "192.168.10.5:5555".into(),
            source_ip: Some("192.168.10.5".into()),
            network: "tcp".into(),
            host: "example.com".into(),
            destination_ip: "93.184.216.34".into(),
            destination_port: "443".into(),
            process: None,
            process_path: None,
            rule: "Match".into(),
            rule_payload: String::new(),
            exit_kind: "proxy".into(),
            exit_node: Some("JP".into()),
            outbound_interface: Some("en5".into()),
            outbound_interface_source: Some("rule".into()),
            country_code: Some("JP".into()),
            last_verified_ip: None,
            last_verified_at: None,
            chains: vec![],
            upload: 0,
            download: 0,
            started_at: None,
        };
        let by_iface = CloseScope::OutboundInterface("en5".into());
        assert!(by_iface.validate().is_ok());
        assert!(by_iface.matches(&conn));
        assert!(!CloseScope::OutboundInterface("en0".into()).matches(&conn));
        assert!(CloseScope::OutboundInterface("en5\n".into()).validate().is_err());

        let by_src = CloseScope::SourceIp("192.168.10.5".into());
        assert!(by_src.validate().is_ok());
        assert!(by_src.matches(&conn));
        assert!(!CloseScope::SourceIp("192.168.10.6".into()).matches(&conn));
        assert!(CloseScope::SourceIp("not-an-ip".into()).validate().is_err());
        assert!(CloseScope::SourceIp("192.168.10.5\n".into()).validate().is_err());
    }
}
