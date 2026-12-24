use crate::{
    backup, config,
    dns::DnsPreferences,
    models::*,
    test_support::{self, TestDir},
};
use std::{collections::HashMap, path::Path};

fn custom_dns() -> DnsPreferences {
    DnsPreferences {
        bootstrap: vec!["1.1.1.1".into(), "2606:4700:4700::1111".into()],
        upstreams: vec!["https://cloudflare-dns.com/dns-query".into()],
        policies: [("+.corp.example".into(), vec!["192.0.2.53:5353".into()])].into(),
        fake_ip_filter: vec!["+.device.example".into()],
        hosts: [(
            "nas.corp.example".into(),
            vec!["192.0.2.10".into(), "fd00::10".into()],
        )]
        .into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn custom_dns_is_validated_and_shared_by_runtime_and_independent_probes() {
    let dir = TestDir::new();
    let mut data = test_support::config();
    data.dns = custom_dns();
    data.direct_only = true;
    let inner = test_support::app(dir.path(), data.clone());
    let runtime = config::build_runtime_config(&data, 17899, false, dir.path()).unwrap();
    let probe = config::build_probe_config(&data, 17900, 17901, "synthetic", dir.path()).unwrap();
    let runtime_value: serde_yaml::Value = serde_yaml::from_str(&runtime.yaml).unwrap();
    let probe_value: serde_yaml::Value = serde_yaml::from_str(&probe).unwrap();
    for key in [
        "default-nameserver",
        "nameserver",
        "proxy-server-nameserver",
        "nameserver-policy",
        "proxy-server-nameserver-policy",
    ] {
        assert_eq!(runtime_value["dns"][key], probe_value["dns"][key]);
    }
    assert_eq!(runtime_value["hosts"], probe_value["hosts"]);
    let filter = runtime_value["dns"]["fake-ip-filter"]
        .as_sequence()
        .unwrap();
    for domain in [
        "+.lan",
        "+.local",
        "+.home.arpa",
        "+.in-addr.arpa",
        "+.corp.example",
        "+.device.example",
        "nas.corp.example",
    ] {
        assert!(filter.contains(&serde_yaml::Value::String(domain.into())));
    }
    assert_eq!(
        runtime_value["dns"]["default-nameserver"][0].as_str(),
        Some("1.1.1.1")
    );
    assert_eq!(
        runtime_value["dns"]["nameserver"][0].as_str(),
        Some("https://cloudflare-dns.com/dns-query")
    );
    assert_eq!(
        runtime_value["dns"]["enhanced-mode"].as_str(),
        Some("fake-ip")
    );
    assert_eq!(
        probe_value["dns"]["enhanced-mode"].as_str(),
        Some("redir-host")
    );
    for yaml in [&runtime.yaml, &probe] {
        crate::core::validate_config(&inner.core_path().unwrap(), &inner.runtime_dir, yaml)
            .await
            .unwrap();
    }
    data.dns_enhanced = false;
    let runtime: serde_yaml::Value = serde_yaml::from_str(
        &config::build_runtime_config(&data, 17899, false, dir.path())
            .unwrap()
            .yaml,
    )
    .unwrap();
    assert_eq!(runtime["dns"]["enable"].as_bool(), Some(false));
    assert!(runtime["hosts"].is_null());
    assert!(runtime["dns"]["nameserver-policy"].is_null());
    let probe: serde_yaml::Value = serde_yaml::from_str(
        &config::build_probe_config(&data, 17900, 17901, "synthetic", dir.path()).unwrap(),
    )
    .unwrap();
    assert_eq!(probe["dns"]["nameserver"], probe_value["dns"]["nameserver"]);
}

#[tokio::test]
async fn dns_edits_are_atomic_and_invalid_input_never_replaces_saved_preferences() {
    let dir = TestDir::new();
    let inner = test_support::app(dir.path(), StoredState::default());
    inner.set_dns_preferences(custom_dns()).await.unwrap();
    let saved = std::fs::read(dir.path().join("state.json")).unwrap();
    let mut invalid = custom_dns();
    invalid.bootstrap = vec!["bootstrap.example".into()];
    assert!(inner.set_dns_preferences(invalid).await.is_err());
    assert_eq!(std::fs::read(dir.path().join("state.json")).unwrap(), saved);
    assert_eq!(inner.data.read().await.dns, custom_dns());
    std::fs::remove_file(dir.path().join("state.json")).unwrap();
    std::fs::create_dir(dir.path().join("state.json")).unwrap();
    assert!(
        inner
            .set_dns_preferences(DnsPreferences::default())
            .await
            .is_err()
    );
    assert_eq!(inner.data.read().await.dns, custom_dns());
    assert!(!inner.connection.lock().await.connected);
}

#[tokio::test]
async fn dns_backup_restore_respects_device_preferences_and_cloud_hash_compatibility() {
    for device in [false, true] {
        let dir = TestDir::new();
        let mut archived = StoredState::default();
        archived.dns = custom_dns();
        let original_hash = backup::config_hash(&StoredState::default(), dir.path());
        assert_eq!(
            backup::config_hash(&archived, dir.path()),
            original_hash,
            "DNS is local to each device"
        );
        assert_ne!(
            backup::full_config_hash(&archived),
            backup::full_config_hash(&StoredState::default())
        );
        let archive = backup::archive(&archived, device, false, vec![], dir.path()).unwrap();
        let archive = backup::decrypt(
            &backup::encrypt(&archive, "synthetic-password").unwrap(),
            "synthetic-password",
        )
        .unwrap();
        let mut local = StoredState::default();
        local.dns.bootstrap = vec!["9.9.9.9".into()];
        let expected = if device {
            custom_dns()
        } else {
            local.dns.clone()
        };
        let inner = test_support::app(dir.path(), local);
        let preview = inner.stage_restore(archive, "test".into()).await.unwrap();
        inner.apply_restore(preview.token).await.unwrap();
        assert_eq!(inner.data.read().await.dns, expected);
    }
    let legacy: StoredState = serde_json::from_value(serde_json::json!({"version":3})).unwrap();
    assert_eq!(legacy.dns, DnsPreferences::default());
    assert!(
        serde_json::to_value(legacy).unwrap().get("dns").is_none(),
        "default DNS must not change old cloud content hashes"
    );
}

fn process_rules() -> Vec<RouteRule> {
    let parsed = crate::subscription::parse_subscription_bundle("proxies: []\nrules:\n - PROCESS-NAME,App,DIRECT\n - PROCESS-NAME,app,REJECT\n - PROCESS-PATH,/Applications/Example App.app/Contents/MacOS/App,DIRECT\n - PROCESS-PATH,C:\\Program Files\\Example\\App.exe,REJECT\n").unwrap();
    assert_eq!(parsed.rules.len(), 4);
    let (mut rules, invalid) =
        crate::app::build_imported_rules("source", &parsed.rules, &HashMap::new());
    assert_eq!(invalid, 0);
    assert_ne!(rules[0].id, rules[1].id);
    for rule in &mut rules {
        rule.subscription_id = None;
    }
    rules
}

#[test]
fn process_rules_keep_case_and_enable_lookup_only_when_active() {
    let mut data = StoredState::default();
    data.default_exit_mode = DefaultExitMode::Auto;
    data.block_unavailable_regions = true;
    data.rules = process_rules();
    assert_eq!(data.rules[0].value, "App");
    assert_ne!(data.rules[0].condition_key(), data.rules[1].condition_key());
    let generated = |data: &StoredState| -> serde_yaml::Value {
        serde_yaml::from_str(
            &config::build_runtime_config_with_controller(
                data,
                17899,
                false,
                17900,
                "synthetic",
                17901,
                Path::new("."),
            )
            .unwrap()
            .yaml,
        )
        .unwrap()
    };
    let value = generated(&data);
    assert_eq!(value["find-process-mode"].as_str(), Some("strict"));
    assert!(
        value["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .any(|r| r.as_str() == Some("PROCESS-NAME,App,DIRECT"))
    );
    data.global_proxy = true;
    assert_eq!(generated(&data)["find-process-mode"].as_str(), Some("off"));
    data.global_proxy = false;
    for rule in &mut data.rules {
        rule.enabled = false;
    }
    assert_eq!(generated(&data)["find-process-mode"].as_str(), Some("off"));
    let mut invalid = process_rules()[0].clone();
    for bad in ["App,REJECT", "App\nMATCH", "dir/App", "App*"] {
        invalid.value = bad.into();
        assert!(invalid.validate().is_err(), "{bad}");
    }
    invalid.match_type = MatchType::ProcessPath;
    invalid.value = "relative/App".into();
    assert!(invalid.validate().is_err());
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires prepared Mihomo and /usr/bin/curl"]
async fn real_process_rules_reject_only_matching_local_processes() {
    use crate::test_support::{HttpFixture, http_response};
    use std::time::Duration;
    let dir = TestDir::new();
    let inner = test_support::app(dir.path(), StoredState::default());
    let origin = HttpFixture::new(|_| http_response("200 OK", "", b"reachable")).await;
    for (kind, value) in [
        (MatchType::ProcessName, "curl"),
        (MatchType::ProcessPath, "/usr/bin/curl"),
    ] {
        let mut data = StoredState::default();
        data.default_exit_mode = DefaultExitMode::Auto;
        data.block_unavailable_regions = true;
        data.dns_enhanced = false;
        data.fallback = DefaultFallback::Direct;
        let mut rule = process_rules()[0].clone();
        rule.match_type = kind;
        rule.value = value.into();
        rule.target.kind = TargetKind::Reject;
        data.rules = vec![rule];
        let ports = crate::core::ProbePorts::allocate().unwrap();
        let proxy = ports.proxy_port;
        let controller = crate::mihomo_api::ControllerInfo {
            port: ports.controller_port,
            secret: ports.secret.clone(),
        };
        let exit = loop {
            let port = crate::core::allocate_local_port(proxy).unwrap();
            if port != controller.port {
                break port;
            }
        };
        let build = |data: &StoredState| {
            let built = config::build_runtime_config_with_controller(
                data,
                proxy,
                false,
                controller.port,
                &controller.secret,
                exit,
                dir.path(),
            )
            .unwrap()
            .yaml;
            let mut yaml: serde_yaml::Value = serde_yaml::from_str(&built).unwrap();
            yaml["log-level"] = "debug".into();
            serde_yaml::to_string(&yaml).unwrap()
        };
        let core = crate::core::ProbeCore::start(
            &inner.core_path().unwrap(),
            dir.path(),
            &build(&data),
            ports,
        )
        .await
        .unwrap();
        let request = || async {
            crate::process::command("/usr/bin/curl")
                .args([
                    "--noproxy",
                    "",
                    "--proxy",
                    &format!("http://127.0.0.1:{proxy}"),
                    "--fail",
                    "--silent",
                    "--show-error",
                    "--max-time",
                    "4",
                    &origin.url(),
                ])
                .kill_on_drop(true)
                .output()
                .await
                .unwrap()
        };
        let rejected = tokio::time::timeout(Duration::from_secs(6), request())
            .await
            .unwrap();
        assert!(
            !rejected.status.success(),
            "{kind:?} must match the curl process; core log:\n{}",
            core.test_log().await
        );
        let other_process = reqwest::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::http(format!("http://127.0.0.1:{proxy}")).unwrap())
            .timeout(Duration::from_secs(4))
            .build()
            .unwrap()
            .get(origin.url())
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(
            other_process, "reachable",
            "{kind:?} must allow other processes"
        );
        data.rules[0].enabled = false;
        crate::mihomo_api::reload_config(
            &crate::mihomo_api::client().unwrap(),
            &controller,
            &build(&data),
        )
        .await
        .unwrap();
        let accepted = request().await;
        assert!(
            accepted.status.success(),
            "{}",
            String::from_utf8_lossy(&accepted.stderr)
        );
        assert_eq!(accepted.stdout, b"reachable");
        core.stop().await;
    }
}

#[tokio::test]
async fn phase1_auto_connect_bypass_and_subscription_fetch_mode_persist_and_validate() {
    use crate::models::{SubscriptionFetchMode, SubscriptionSource};
    use crate::system_proxy::SystemProxyBypassPreferences;

    let dir = TestDir::new();
    let mut state = StoredState::default();
    state.subscriptions.push(SubscriptionSource {
        id: "sub-remote".into(),
        enabled: true,
        auto_update: true,
        fetch_mode: SubscriptionFetchMode::Auto,
        name: "Remote".into(),
        url: Some("https://example.com/sub".into()),
        content: None,
        created_at: chrono::Utc::now(),
        updated_at: None,
        node_count: 0,
        last_error: None,
        import_rules: true,
        rule_count: 0,
        rule_import_note: None,
        usage: None,
        refresh: Default::default(),
        node_filter: Default::default(),
    });
    state.subscriptions.push(SubscriptionSource {
        id: "sub-inline".into(),
        enabled: true,
        auto_update: false,
        fetch_mode: SubscriptionFetchMode::Auto,
        name: "Inline".into(),
        url: None,
        content: Some("proxies: []".into()),
        created_at: chrono::Utc::now(),
        updated_at: None,
        node_count: 0,
        last_error: None,
        import_rules: true,
        rule_count: 0,
        rule_import_note: None,
        usage: None,
        refresh: Default::default(),
        node_filter: Default::default(),
    });
    let inner = test_support::app(dir.path(), state);

    // auto_connect persists and resets in non-device backup
    inner.set_auto_connect(true).await.unwrap();
    assert!(inner.snapshot().await.auto_connect);
    let portable = crate::backup::portable_config(&*inner.data.read().await, false);
    assert!(!portable.auto_connect);
    let device_portable = crate::backup::portable_config(&*inner.data.read().await, true);
    assert!(device_portable.auto_connect);

    // system_proxy_bypass rejects malformed entries and normalizes valid entries
    assert!(
        inner
            .set_system_proxy_bypass(SystemProxyBypassPreferences {
                use_defaults: true,
                custom_entries: vec!["bad host".into()],
            })
            .await
            .is_err()
    );
    assert!(
        inner
            .set_system_proxy_bypass(SystemProxyBypassPreferences {
                use_defaults: true,
                custom_entries: vec!["a;b".into()],
            })
            .await
            .is_err()
    );
    let result = inner
        .set_system_proxy_bypass(SystemProxyBypassPreferences {
            use_defaults: true,
            custom_entries: vec![
                " *.corp.internal ".into(),
                "*.CORP.INTERNAL".into(),
                "10.88.0.0/16".into(),
            ],
        })
        .await
        .unwrap();
    assert_eq!(
        result.snapshot.system_proxy_bypass.custom_entries,
        vec!["*.corp.internal".to_string(), "10.88.0.0/16".to_string()]
    );
    let portable = crate::backup::portable_config(&*inner.data.read().await, false);
    assert_eq!(
        portable.system_proxy_bypass,
        SystemProxyBypassPreferences::default()
    );

    // subscription fetch_mode persists on remote and rejects inline
    let result = inner
        .set_subscription_fetch_mode("sub-remote".into(), SubscriptionFetchMode::Direct)
        .await
        .unwrap();
    assert_eq!(
        result
            .snapshot
            .subscriptions
            .iter()
            .find(|s| s.id == "sub-remote")
            .unwrap()
            .fetch_mode,
        SubscriptionFetchMode::Direct
    );
    assert!(
        inner
            .set_subscription_fetch_mode("sub-inline".into(), SubscriptionFetchMode::Proxy)
            .await
            .is_err()
    );
}
