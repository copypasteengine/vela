use crate::{models::*, rule_resources, test_support};
use std::collections::HashMap;

fn many_nodes(count: usize) -> String {
    let mut text = String::from("proxies:\n");
    for i in 0..count {
        text.push_str(&format!(" - {{name: Large-{i}, type: ss, server: example.com, port: 443, cipher: aes-128-gcm, password: test}}\n"));
    }
    text
}
#[tokio::test]
async fn imports_and_refreshes_5001_nodes_without_count_cap() {
    let dir = test_support::TestDir::new();
    let app = test_support::app(dir.path(), StoredState::default());
    let input =
        serde_json::from_value(serde_json::json!({"content":many_nodes(5001),"name":"Large"}))
            .unwrap();
    let preview = app.preview_new_subscription(input).await.unwrap();
    assert_eq!(preview.added.len(), 5001);
    assert!(preview.capacity.unwrap().backup_bytes < 12 * 1024 * 1024);
    assert!(app.data.read().await.nodes.is_empty());
    let next = app
        .pending_subscription
        .lock()
        .await
        .as_ref()
        .unwrap()
        .next
        .clone();
    let archive = crate::backup::archive(&next, true, true, vec![], dir.path()).unwrap();
    crate::backup::validate_archive(&archive).unwrap();
    let id = next.subscriptions[0].id.clone();
    *app.data.write().await = next;
    app.data.write().await.subscriptions[0].content = Some(many_nodes(5010));
    let preview = app.preview_subscription(id).await.unwrap();
    assert_eq!(preview.added.len(), 9);
    assert_eq!(app.data.read().await.nodes.len(), 5001);
    assert_eq!(
        app.pending_subscription
            .lock()
            .await
            .as_ref()
            .unwrap()
            .next
            .nodes
            .len(),
        5010
    );
}
#[tokio::test]
async fn provider_and_rule_read_paths_accept_more_than_2000_nodes() {
    let dir = test_support::TestDir::new();
    let content = many_nodes(2501);
    let provider = format!(
        "proxy-providers:\n  large:\n    type: inline\n    payload:\n{}",
        content
            .lines()
            .skip(1)
            .map(|line| format!("      {line}\n"))
            .collect::<String>()
    );
    let parsed = rule_resources::resolve(&provider, "large", dir.path(), None, false)
        .await
        .unwrap();
    assert_eq!(parsed.proxies.len(), 2501);
    let source=serde_json::from_value(serde_json::json!({"id":"large","name":"Large","content":content,"enabled":true,"createdAt":chrono::Utc::now(),"nodeCount":2501})).unwrap();
    assert_eq!(
        crate::subscription::read_subscription_bundle(&source, dir.path(), None)
            .await
            .unwrap()
            .0
            .proxies
            .len(),
        2501
    );
}
#[tokio::test]
async fn cancel_slow_import_stops_http_and_keeps_saved_state() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (started, ready) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut header = vec![];
        while !header.ends_with(b"\r\n\r\n") {
            header.push(socket.read_u8().await.unwrap());
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\nproxies:")
            .await
            .unwrap();
        let _ = started.send(());
        let mut b = [0u8; 1];
        tokio::time::timeout(std::time::Duration::from_secs(3), socket.read(&mut b))
            .await
            .unwrap()
            .unwrap_or_else(|e| {
                assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset);
                0
            })
    });
    let dir = test_support::TestDir::new();
    let app = test_support::app(dir.path(), Default::default());
    let id = uuid::Uuid::new_v4().to_string();
    let input = serde_json::from_value(serde_json::json!({"url":format!("http://{address}/feed")}))
        .unwrap();
    let cancel = async {
        ready.await.unwrap();
        assert!(app.subscription_job.cancel(&id));
    };
    let (result, _) = tokio::join!(
        app.subscription_job
            .run(id.clone(), app.preview_new_subscription(input)),
        cancel
    );
    assert!(result.unwrap_err().to_string().contains("取消"));
    assert_eq!(server.await.unwrap(), 0);
    assert!(app.data.read().await.nodes.is_empty());
    assert!(app.pending_subscription.lock().await.is_none());
    assert!(app.subscription_refresh.try_lock().is_ok());
}
#[tokio::test]
async fn shared_attachment_expansion_is_measured_before_tun_save() {
    let dir = test_support::TestDir::new();
    let path = dir.path().join("large.pem");
    std::fs::write(
        &path,
        format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            "A".repeat(3 * 1024 * 1024)
        ),
    )
    .unwrap();
    let mut data = test_support::config();
    data.default_exit_mode = DefaultExitMode::Auto;
    data.nodes[0].proxy["certificate"] = path.to_string_lossy().as_ref().into();
    for i in 1..4 {
        let mut node = data.nodes[0].clone();
        node.id = format!("n{i}");
        node.name = format!("n{i}");
        node.proxy["name"] = node.name.clone().into();
        data.nodes.push(node);
    }
    let capacity = crate::capacity::measure(&data, dir.path()).unwrap();
    assert!(capacity.backup_bytes < capacity.backup_limit);
    assert!(capacity.tun_bytes.unwrap() > capacity.tun_limit);
    assert!(capacity.validate(ConnectionMode::Tun).is_err());
    assert!(capacity.validate(ConnectionMode::SystemProxy).is_ok());
    let app = test_support::app(dir.path(), data);
    assert!(app.set_connection_mode(ConnectionMode::Tun).await.is_err());
    assert_eq!(
        app.data.read().await.connection_mode,
        ConnectionMode::SystemProxy
    );
}
#[tokio::test]
async fn resource_edit_preserves_references_and_rejects_stale_drafts() {
    let dir = test_support::TestDir::new();
    let app = test_support::app(dir.path(), Default::default());
    app.add_rule_resource(serde_json::from_value(serde_json::json!({"name":"Original","behavior":"domain","format":"text","content":"+.one.example"})).unwrap()).await.unwrap();
    let id = app.rule_resources().await[0].id.clone();
    let edit = app.rule_resource_edit(id.clone()).await.unwrap();
    app.data.write().await.rules = crate::app::build_imported_rules(
        "local",
        &[crate::subscription::ParsedSubscriptionRule {
            match_type: MatchType::RuleSet,
            value: id.clone(),
            target: RuleTarget {
                kind: TargetKind::Direct,
                value: None,
            },
            no_resolve: false,
        }],
        &HashMap::new(),
    )
    .0;
    app.data.write().await.rules[0].subscription_id = None;
    let input = || {
        serde_json::from_value(serde_json::json!({"name":"Edited","behavior":"domain","format":"text","content":"+.two.example"})).unwrap()
    };
    app.save_rule_resource(Some(id.clone()), Some(edit.revision.clone()), input())
        .await
        .unwrap();
    assert_eq!(app.rule_resources().await[0].references, 1);
    assert_eq!(app.rule_resources().await[0].rules.len(), 1);
    assert!(
        app.save_rule_resource(Some(id.clone()), Some(edit.revision), input())
            .await
            .unwrap_err()
            .to_string()
            .contains("已被")
    );
    assert!(
        app.clean_rule_resources(vec![id.clone()], true)
            .await
            .is_err()
    );
    app.data.write().await.rules.clear();
    app.clean_rule_resources(vec![id], true).await.unwrap();
    assert!(app.rule_resources().await.is_empty());
}

#[test]
fn capacity_includes_all_probe_groups_and_health_tunnel() {
    let dir = test_support::TestDir::new();
    let mut data = test_support::config();
    data.default_exit_mode = DefaultExitMode::Auto;
    let capacity = crate::capacity::measure(&data, dir.path()).unwrap();
    let runtime = crate::config::build_runtime_config_with_controller(
        &data,
        47801,
        true,
        47802,
        &"x".repeat(64),
        47803,
        dir.path(),
    )
    .unwrap();
    let routes = crate::core::ProbeRoute::allocate(
        &crate::mihomo_api::ControllerInfo {
            port: 47802,
            secret: "x".repeat(64),
        },
        &[47801, 47802, 47803],
        4,
    )
    .unwrap();
    let yaml = crate::core::ProbeRoute::attach(&runtime.yaml, &routes).unwrap();
    let (_, yaml) = crate::core_readiness::CoreReadiness::attach(&yaml).unwrap();
    let actual = serde_json::to_vec(&vela_ipc::HelperRequest {
        token: "x".repeat(64),
        command: vela_ipc::HelperCommand::Start { config: yaml },
    })
    .unwrap()
    .len();
    assert!(capacity.tun_bytes.unwrap() >= actual);
    assert!(capacity.tun_bytes.unwrap() - actual < 32);
    assert!(capacity.tun_bytes.unwrap() > runtime.yaml.len() + 500);
}
