use super::*;
use crate::models::{MatchType, SubscriptionSource, TargetKind};
use chrono::Utc;
use serde_yaml::Value;


#[test]
fn skipped_rules_include_bounded_individual_reasons() {
    let content = "proxies:\n - {name: test, type: ss, server: example.com, port: 443, cipher: aes-128-gcm, password: test}\nrules:\n - UNSUPPORTED,remote,Proxy\n - DOMAIN,example.com,DIRECT,unknown\n - MATCH,Proxy\n - DOMAIN,example.org,DIRECT\n - DOMAIN,example.org,DIRECT\n - GEOIP,INVALID,DIRECT\n";
    let parsed = parse_subscription_bundle(content).unwrap();
    assert_eq!(parsed.rules.len(), 1);
    assert_eq!(parsed.skipped_unsupported, 3);
    assert_eq!(parsed.skipped_catch_all, 1);
    assert_eq!(parsed.duplicate_rules, 1);
    assert!(
        parsed.diagnostics[0].contains("第 1 条") && parsed.diagnostics[0].contains("规则类型")
    );
    assert!(parsed.diagnostics[1].contains("附加选项"));
    let many = format!("{content}{}", " - UNSUPPORTED,remote,Proxy\n".repeat(220));
    assert_eq!(
        parse_subscription_bundle(&many).unwrap().diagnostics.len(),
        200
    );
}

#[test]
fn custom_group_names_cannot_turn_into_direct_or_reject_rules() {
    for name in [
        "广告放行",
        "直连优先",
        "BYPASS-PROXY",
        "REJECT-备选",
        "日本流媒体",
    ] {
        let bundle = parse_subscription_bundle(&format!(
            "proxies: []\nrules:\n - DOMAIN,example.com,{name}\n"
        ))
        .unwrap();
        assert_eq!(bundle.rules[0].target.kind, TargetKind::Default, "{name}");
    }
    for (name, target) in [
        ("DIRECT", TargetKind::Direct),
        ("REJECT", TargetKind::Reject),
        ("REJECT-DROP", TargetKind::Reject),
    ] {
        assert_eq!(map_imported_target(name).kind, target);
    }
}

#[test]
fn remote_subscriptions_cannot_reference_local_files() {
    let error = parse_subscription_bundle(
        "proxies:\n  - name: evil\n    type: http\n    server: 127.0.0.1\n    port: 8080\n    certificate: /etc/passwd\n",
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("本机文件"), "{error}");
}

#[test]
fn regex_import_preserves_commas_and_the_original_target() {
    let bundle = parse_subscription_bundle(
        "proxies: []\nrules:\n  - 'DOMAIN-REGEX,^a{1,3}\\.example\\.com$,REJECT'\n",
    )
    .unwrap();
    assert_eq!(bundle.rules[0].value, "^a{1,3}\\.example\\.com$");
    assert_eq!(bundle.rules[0].target.kind, TargetKind::Reject);
}

#[test]
fn default_group_mappings_do_not_crowd_out_skipped_rule_diagnostics() {
    let mut lines = String::from("proxies: []\nrules:\n");
    for idx in 0..250 {
        lines.push_str(&format!("  - DOMAIN,site-{idx}.example,Apple Push\n"));
    }
    lines.push_str("  - UNSUPPORTED,bad-1.example,Proxy\n");
    lines.push_str("  - GEOIP,INVALID,DIRECT\n");
    lines.push_str("  - DOMAIN,site-0.example,Apple Push\n");

    let parsed = parse_subscription_bundle(&lines).unwrap();
    assert_eq!(parsed.rules.len(), 250);
    assert_eq!(parsed.mapped_default_rules, 250);
    assert_eq!(parsed.skipped_unsupported, 2);
    assert_eq!(parsed.duplicate_rules, 1);
    assert_eq!(parsed.diagnostics.len(), 3);
    assert!(parsed.diagnostics[0].contains("bad-1.example"));
    assert!(parsed.diagnostics[1].contains("INVALID"));
    assert!(parsed.diagnostics[2].contains("重复"));
    assert!(!parsed
        .diagnostics
        .iter()
        .any(|line| line.contains("订阅策略组映射到")));

    let rendered = crate::app::subscription_rule_note(&parsed, parsed.rules.len(), 0).unwrap();
    let rendered_lines = rendered.lines().collect::<Vec<_>>();
    assert!(rendered_lines[0].contains("导入 250 条"));
    assert!(rendered_lines[1].contains("共 250 条订阅策略组规则已映射到 Vela 默认出口"));
    assert_eq!(rendered_lines.len(), 5);
}

fn serve_once(response: Vec<u8>) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let _ = stream.read(&mut [0u8; 4096]);
        let _ = stream.write_all(&response);
    });
    format!("http://{address}/subscription")
}

#[tokio::test]
async fn failed_rule_read_does_not_poison_a_later_node_refresh() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/subscription", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for content in [
            "temporarily unavailable",
            "proxies:\n  - {name: Retry, type: ss, server: example.com, port: 443, cipher: aes-128-gcm, password: test}\nrules:\n  - DOMAIN,example.org,DIRECT\n",
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let _ = stream.read(&mut [0u8; 4096]);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{content}",
                content.len()
            )
            .unwrap();
        }
    });
    let source = SubscriptionSource {
        enabled: true,
        auto_update: true,
        fetch_mode: Default::default(),
        id: "retry-source".into(),
        name: "Retry".into(),
        url: Some(url),
        content: None,
        created_at: Utc::now(),
        updated_at: None,
        node_count: 0,
        last_error: None,
        import_rules: false,
        rule_count: 0,
        rule_import_note: None,
        usage: None,
        refresh: Default::default(),
        node_filter: Default::default(),
    };
    let dir = crate::test_support::TestDir::new();
    assert!(
        read_subscription_bundle(&source, dir.path(), None)
            .await
            .is_err()
    );
    let (parsed, _) = read_subscription_bundle(&source, dir.path(), None)
        .await
        .unwrap();
    assert_eq!(parsed.proxies.len(), 1);
    assert_eq!(parsed.rules.len(), 1);
    server.join().unwrap();
}

#[tokio::test]
async fn subscription_download_rejects_oversized_headers_before_reading_the_body() {
    let url = serve_once(
        b"HTTP/1.1 200 OK\r\nContent-Length: 12582913\r\nConnection: close\r\n\r\n".to_vec(),
    );
    let error = fetch_subscription(&url, None)
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("12 MB"), "{error}");
}

#[tokio::test]
async fn subscription_download_limits_chunked_responses() {
    let mut response =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
    for _ in 0..13 {
        response.extend_from_slice(b"100000\r\n");
        response.resize(response.len() + 1024 * 1024, b'x');
        response.extend_from_slice(b"\r\n");
    }
    response.extend_from_slice(b"0\r\n\r\n");
    let url = serve_once(response);
    let error = fetch_subscription(&url, None)
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("12 MB"), "{error}");
}

#[test]
fn parses_clash_yaml() {
    let text = r#"
proxies:
  - name: Tokyo 01
    type: ss
    server: example.com
    port: 443
    cipher: aes-128-gcm
    password: secret
"#;
    let nodes = parse_subscription(text).unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].name, "Tokyo 01");
    assert_eq!(nodes[0].protocol, "ss");
}

#[test]
fn parses_base64_vmess() {
    let json = r#"{"v":"2","ps":"US Node","add":"1.2.3.4","port":"443","id":"11111111-1111-1111-1111-111111111111","aid":"0","net":"ws","host":"example.com","path":"/ws","tls":"tls","sni":"example.com"}"#;
    let encoded = STANDARD.encode(json);
    let nodes = parse_subscription(&format!("vmess://{encoded}")).unwrap();
    assert_eq!(nodes[0].name, "US Node");
    assert_eq!(nodes[0].protocol, "vmess");
}

#[test]
fn parses_ss_sip002() {
    let userinfo = STANDARD.encode("aes-128-gcm:pass word");
    let link = format!(
        "ss://{}@example.com:8388#{}",
        userinfo,
        percent_encoding::utf8_percent_encode("日本 01", percent_encoding::NON_ALPHANUMERIC)
    );
    let node = parse_share_link(&link).unwrap().unwrap();
    assert_eq!(node.name, "日本 01");
    assert_eq!(node.port, 8388);
}

#[test]
fn malformed_share_links_reject_the_batch_regardless_of_order() {
    let valid = format!(
        "ss://{}@example.com:8388#Valid",
        STANDARD.encode("aes-128-gcm:password")
    );
    let invalid = "vmess://NOT-BASE64";
    assert!(
        parse_share_links(&format!("{valid}\n{invalid}"))
            .unwrap_err()
            .to_string()
            .contains("第 2 行")
    );
    assert!(
        parse_share_links(&format!("{invalid}\n{valid}"))
            .unwrap_err()
            .to_string()
            .contains("第 1 行")
    );
    assert_eq!(
        parse_share_links(&format!("# a comment\n\n{valid}"))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn parses_vless_reality() {
    let link = "vless://11111111-1111-1111-1111-111111111111@example.com:443?security=reality&pbk=abc&sid=12&sni=www.example.com&type=grpc&serviceName=svc#Reality";
    let node = parse_share_link(link).unwrap().unwrap();
    assert_eq!(node.name, "Reality");
    assert_eq!(node.protocol, "vless");
}

#[test]
fn normalizes_alpn_to_sequence() {
    let link = "anytls://secret@example.com:443?alpn=h2,http/1.1&sni=example.com#AnyTLS";
    let node = parse_share_link(link).unwrap().unwrap();
    let proxy = node.proxy.as_mapping().unwrap();
    let alpn = proxy
        .get(Value::String("alpn".into()))
        .and_then(Value::as_sequence)
        .unwrap();
    let protocols = alpn.iter().filter_map(Value::as_str).collect::<Vec<_>>();
    assert_eq!(protocols, vec!["h2", "http/1.1"]);
}

#[test]
fn base64_subscription_works() {
    let yaml = "proxies:\n  - name: A\n    type: trojan\n    server: a.com\n    port: 443\n    password: p\n";
    let encoded = STANDARD.encode(yaml);
    let nodes = parse_subscription(&encoded).unwrap();
    assert_eq!(nodes.len(), 1);
}

#[test]
fn subscription_metadata_headers_do_not_relax_manual_link_validation() {
    let link = "ss://YWVzLTEyOC1nY206c2VjcmV0@example.com:443#Example";
    let text = format!("REMARKS=Example%20feed\nMAX=10\n{link}\n");
    for input in [
        text.clone(),
        STANDARD.encode(&text),
        URL_SAFE_NO_PAD.encode(&text),
    ] {
        let parsed = parse_subscription_bundle(&input).unwrap();
        assert_eq!(parsed.proxies.len(), 1);
        assert_eq!(parsed.proxies[0].name, "Example");
        assert!(parsed.rules.is_empty());
    }
    assert!(parse_share_links(&text).is_err());
    for text in [
        format!("unknown metadata\n{link}"),
        format!("MAX=invalid\n{link}"),
        format!("{link}\nREMARKS=late"),
        "REMARKS=empty feed\nMAX=0".into(),
    ] {
        assert!(parse_subscription_bundle(&text).is_err());
    }
    let error = parse_subscription_bundle(&format!("REMARKS=Feed\n{link}\ninvalid"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("第 3 行"), "{error}");
}

#[test]
fn parses_subscription_userinfo_header() {
    let usage = parse_subscription_userinfo(
        "upload=1073741824; download=5368709120; total=107374182400; expire=1798761600",
    )
    .unwrap();
    assert_eq!(usage.upload_bytes, 1_073_741_824);
    assert_eq!(usage.download_bytes, 5_368_709_120);
    assert_eq!(usage.total_bytes, 107_374_182_400);
    assert_eq!(
        usage.expires_at.map(|value| value.timestamp()),
        Some(1_798_761_600)
    );
}

#[test]
fn subscription_userinfo_supports_unlimited_and_millisecond_expiry() {
    let usage =
        parse_subscription_userinfo("upload=0; download=1024; total=0; expire=1798761600000")
            .unwrap();
    assert_eq!(usage.total_bytes, 0);
    assert_eq!(
        usage.expires_at.map(|value| value.timestamp()),
        Some(1_798_761_600)
    );
    assert!(parse_subscription_userinfo("unknown=1").is_none());
}

#[test]
fn imports_supported_subscription_rules_and_skips_catch_all() {
    let text = r#"
proxies:
  - name: Tokyo 01
    type: ss
    server: example.com
    port: 443
    cipher: aes-128-gcm
    password: secret
proxy-groups:
  - name: PROXY
    type: select
    proxies: [Tokyo 01]
rules:
  - DOMAIN-SUFFIX,example.org,PROXY
  - IP-CIDR,10.0.0.0/8,DIRECT,no-resolve
  - RULE-SET,ads,REJECT
  - MATCH,PROXY
"#;
    let bundle = parse_subscription_bundle(text).unwrap();
    assert_eq!(bundle.proxies.len(), 1);
    assert_eq!(bundle.rules.len(), 3);
    assert_eq!(bundle.skipped_catch_all, 1);
    assert_eq!(bundle.skipped_unsupported, 0);
    assert_eq!(bundle.rules[2].match_type, MatchType::RuleSet);
    assert_eq!(bundle.rules[0].match_type, MatchType::DomainSuffix);
    assert_eq!(bundle.rules[0].target.kind, TargetKind::Default);
    assert_eq!(bundle.rules[1].target.kind, TargetKind::Direct);
}

#[test]
fn imported_duplicates_preserve_case_sensitive_regex_and_conflicting_targets() {
    let text = "proxies: []\nrules:\n  - DOMAIN-SUFFIX,Example.COM,DIRECT\n  - DOMAIN-SUFFIX,example.com,DIRECT\n  - DOMAIN-SUFFIX,example.com,REJECT\n  - DOMAIN-REGEX,^Example,DIRECT\n  - DOMAIN-REGEX,^example,DIRECT\n";
    let bundle = parse_subscription_bundle(text).unwrap();
    assert_eq!(bundle.duplicate_rules, 1);
    assert_eq!(bundle.rules.len(), 4);
}

#[test]
fn parses_wireguard_and_wg_share_links_with_reserved_and_ipv6() {
    let link = "wireguard://cHJpdmF0ZS9rZXk+@engage.cloudflareclient.com:2408?publickey=bmXOC+F1FxEMF9dyiK2H5/1SUtzH0JuVo51h2wPfgyo=&address=172.16.0.2/32,2606:4700:110::2/128&reserved=1,2,3&mtu=1280&presharedkey=cHNrLWtleQ==#WARP%20JP";
    let parsed = parse_share_links(link).unwrap();
    assert_eq!(parsed.len(), 1);
    let node = &parsed[0];
    assert_eq!(node.protocol, "wireguard");
    assert_eq!(node.name, "WARP JP");
    assert_eq!(node.server, "engage.cloudflareclient.com");
    assert_eq!(node.port, 2408);
    assert_eq!(node.proxy["private-key"].as_str(), Some("cHJpdmF0ZS9rZXk+"));
    assert_eq!(
        node.proxy["public-key"].as_str(),
        Some("bmXOC+F1FxEMF9dyiK2H5/1SUtzH0JuVo51h2wPfgyo=")
    );
    assert_eq!(node.proxy["ip"].as_str(), Some("172.16.0.2"));
    assert_eq!(node.proxy["ipv6"].as_str(), Some("2606:4700:110::2"));
    assert_eq!(node.proxy["mtu"].as_u64(), Some(1280));
    assert_eq!(node.proxy["pre-shared-key"].as_str(), Some("cHNrLWtleQ=="));
    assert_eq!(node.proxy["udp"].as_bool(), Some(true));
    assert_eq!(
        node.proxy["reserved"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );

    // wg:// scheme with base64 reserved ([1, 2, 3] -> AQID) and privatekey in query
    let wg_link = "wg://198.51.100.10:51820?privatekey=priv123&public-key=pub456&ip=10.0.0.2/24&reserved=AQID#WG-Home";
    let parsed_wg = parse_share_links(wg_link).unwrap();
    assert_eq!(parsed_wg[0].name, "WG-Home");
    assert_eq!(parsed_wg[0].proxy["ip"].as_str(), Some("10.0.0.2"));
    assert_eq!(
        parsed_wg[0].proxy["reserved"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );

    // Reject missing publickey or missing address
    assert!(parse_share_links("wireguard://priv@1.2.3.4:51820?address=10.0.0.2").is_err());
    assert!(parse_share_links("wireguard://priv@1.2.3.4:51820?publickey=pub").is_err());
    assert!(
        parse_share_links(
            "wireguard://priv@1.2.3.4:51820?publickey=pub&address=10.0.0.2&mtu=100"
        )
        .is_err()
    );
}

#[tokio::test]
async fn fetch_subscription_with_mode_respects_direct_proxy_and_auto_fallback() {
    use crate::models::SubscriptionFetchMode;
    use crate::test_support::{HttpFixture, http_response};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let direct_hits = Arc::new(AtomicUsize::new(0));
    let direct_counter = direct_hits.clone();
    let origin = HttpFixture::new(move |_| {
        direct_counter.fetch_add(1, Ordering::SeqCst);
        http_response("200 OK", "", b"proxies: []\n")
    })
    .await;

    let proxy_hits = Arc::new(AtomicUsize::new(0));
    let proxy_counter = proxy_hits.clone();
    let proxy = HttpFixture::new(move |_| {
        proxy_counter.fetch_add(1, Ordering::SeqCst);
        http_response("200 OK", "", b"proxies: []\n")
    })
    .await;

    // 1. Direct ignores proxy even when a proxy port is present
    let (_, used_port) = fetch_subscription_with_mode(
        &origin.url(),
        None,
        None,
        SubscriptionFetchMode::Direct,
        Some(proxy.port),
        None,
    )
    .await
    .unwrap();
    assert_eq!(used_port, None);
    assert_eq!(direct_hits.load(Ordering::SeqCst), 1);
    assert_eq!(proxy_hits.load(Ordering::SeqCst), 0);

    // 2. Proxy fails cleanly when disconnected (proxy_port = None)
    let err = fetch_subscription_with_mode(
        &origin.url(),
        None,
        None,
        SubscriptionFetchMode::Proxy,
        None,
        None,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("仅走代理"), "{err}");

    // 3. Proxy uses the proxy port when connected
    let (_, used_port) = fetch_subscription_with_mode(
        &origin.url(),
        None,
        None,
        SubscriptionFetchMode::Proxy,
        Some(proxy.port),
        None,
    )
    .await
    .unwrap();
    assert_eq!(used_port, Some(proxy.port));
    assert_eq!(proxy_hits.load(Ordering::SeqCst), 1);

    // 4. Auto tries direct first (does not touch proxy when direct works)
    let (_, used_port) = fetch_subscription_with_mode(
        &origin.url(),
        None,
        None,
        SubscriptionFetchMode::Auto,
        Some(proxy.port),
        None,
    )
    .await
    .unwrap();
    assert_eq!(used_port, None);
    assert_eq!(direct_hits.load(Ordering::SeqCst), 2);
    assert_eq!(proxy_hits.load(Ordering::SeqCst), 1);

    // 5. Auto falls back to proxy when direct fails
    let dead = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let dead_url = format!("http://127.0.0.1:{}/sub", dead.local_addr().unwrap().port());
    drop(dead);
    let (_, used_port) = fetch_subscription_with_mode(
        &dead_url,
        None,
        None,
        SubscriptionFetchMode::Auto,
        Some(proxy.port),
        None,
    )
    .await
    .unwrap();
    assert_eq!(used_port, Some(proxy.port));
    assert_eq!(proxy_hits.load(Ordering::SeqCst), 2);

    origin.stop().await;
    proxy.stop().await;
}

#[test]
fn export_node_share_link_round_trips_all_supported_protocols_and_handles_chains() {
    let cases = [
        "ss://YWVzLTEyOC1nY206c2VjcmV0@1.2.3.4:8388#SS%20Tokyo",
        "vless://bb584f40-c0fb-4f5f-ae37-785d8e180a6c@vless.example.com:443?encryption=none&type=ws&security=tls&sni=vless.example.com&host=cdn.example.com&path=%2Fws&fp=chrome#VLESS%20WS",
        "trojan://pass123@trojan.example.com:443?security=tls&sni=trojan.example.com&type=grpc&serviceName=svc#Trojan%20gRPC",
        "hysteria2://hy2pass@hy2.example.com:443?sni=hy2.example.com&obfs=salamander&obfs-password=obfspw#Hy2%20Fast",
        "tuic://bb584f40-c0fb-4f5f-ae37-785d8e180a6c:tuicpass@tuic.example.com:443?sni=tuic.example.com&congestion_control=bbr#TUIC%20Node",
        "socks5://user:pass@198.51.100.2:1080#Socks%20Relay",
        "https://user:pass@proxy.example.com:8443#HTTPS%20Proxy",
        "wireguard://cHJpdmF0ZS9rZXk+@engage.cloudflareclient.com:2408?publickey=bmXOC+F1FxEMF9dyiK2H5/1SUtzH0JuVo51h2wPfgyo=&address=172.16.0.2/32,2606:4700:110::2/128&reserved=1,2,3&mtu=1280#WARP%20JP",
    ];
    for link in cases {
        let parsed = parse_share_links(link).unwrap().remove(0);
        let node = crate::nodes::build_manual_node(parsed.clone(), &[], None);
        let exported = export_node_share_link(&node).unwrap();
        assert!(!exported.is_chain);
        let exported_uri = exported.share_link.expect("share link exported");
        let reparsed = parse_share_links(&exported_uri)
            .unwrap_or_else(|e| panic!("failed reparsing {exported_uri}: {e}"))
            .remove(0);
        assert_eq!(reparsed.protocol, parsed.protocol);
        assert_eq!(reparsed.server, parsed.server);
        assert_eq!(reparsed.port, parsed.port);
        assert_eq!(reparsed.name, parsed.name);
    }

    // VMess round-trip
    let vmess_yaml: serde_yaml::Value = serde_yaml::from_str(
        "name: VMess HK\ntype: vmess\nserver: hk.example.com\nport: 443\nuuid: bb584f40-c0fb-4f5f-ae37-785d8e180a6c\nalterId: 0\ncipher: auto\ntls: true\nservername: hk.example.com\nnetwork: ws\nws-opts:\n  path: /vmess\n  headers:\n    Host: hk.example.com\n",
    )
    .unwrap();
    let vmess_parsed = crate::manual::parsed_from_config(vmess_yaml).unwrap();
    let vmess_node = crate::nodes::build_manual_node(vmess_parsed, &[], None);
    let vmess_export = export_node_share_link(&vmess_node).unwrap();
    let vmess_reparsed = parse_share_links(vmess_export.share_link.as_deref().unwrap())
        .unwrap()
        .remove(0);
    assert_eq!(vmess_reparsed.protocol, "vmess");
    assert_eq!(vmess_reparsed.name, "VMess HK");
    assert_eq!(vmess_reparsed.proxy["ws-opts"]["path"].as_str(), Some("/vmess"));

    // Chained node falls back to YAML with clear note
    let mut chain_node = vmess_node;
    chain_node.proxy["dialer-proxy"] = serde_yaml::Value::String("Landing Relay".into());
    let chain_export = export_node_share_link(&chain_node).unwrap();
    assert!(chain_export.is_chain);
    assert!(chain_export.share_link.is_none());
    assert!(chain_export.note.is_some());
    assert!(chain_export.yaml.contains("VMess HK"));
}
