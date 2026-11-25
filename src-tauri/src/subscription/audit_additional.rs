use super::*;
use serde_yaml::Value;

#[test]
fn rejects_unknown_transports_and_decodes_auth_exactly_once() {
    let prefix = "vless://bb584f40-c0fb-4f5f-ae37-785d8e180a6c@example.com:443";
    assert!(parse_share_links(&format!("{prefix}?type=unknown")).is_err());
    assert!(parse_share_links(&format!("{prefix}?type=xhttp&extra=%7B%7D")).is_err());
    for (userinfo, expected) in [
        ("alice:secret", "alice:secret"),
        ("alice%3Asecret", "alice:secret"),
        ("a%40b:p%3Aa%25ss", "a@b:p:a%ss"),
        ("plain%253Apass", "plain%3Apass"),
    ] {
        let nodes =
            parse_share_links(&format!("hysteria2://{userinfo}@example.com:443")).unwrap();
        assert_eq!(nodes[0].proxy["password"].as_str(), Some(expected));
    }
    let nodes = parse_share_links(&format!(
        "{prefix}?type=tcp&headerType=http&host=cdn.example&path=%2Fgateway"
    ))
    .unwrap();
    assert_eq!(nodes[0].proxy["network"].as_str(), Some("http"));
    assert_eq!(
        nodes[0].proxy["http-opts"]["path"][0].as_str(),
        Some("/gateway")
    );
}
#[test]
fn audit_xhttp_link_must_preserve_transport() {
    let Ok(nodes) = parse_share_links(
        "vless://bb584f40-c0fb-4f5f-ae37-785d8e180a6c@example.com:443?security=tls&type=xhttp&host=cdn.example&path=%2Fgateway&mode=packet-up#XHTTP",
    ) else {
        return;
    };
    // An explicit unsupported-transport error is also safe; silent TCP is not.
    assert_eq!(
        nodes[0].proxy["network"].as_str(),
        Some("xhttp"),
        "xhttp was silently converted to TCP"
    );
    assert_eq!(
        nodes[0].proxy["xhttp-opts"]["host"].as_str(),
        Some("cdn.example")
    );
    assert_eq!(
        nodes[0].proxy["xhttp-opts"]["path"].as_str(),
        Some("/gateway")
    );
    assert_eq!(
        nodes[0].proxy["xhttp-opts"]["mode"].as_str(),
        Some("packet-up")
    );
}
#[test]
fn audit_hysteria2_userpass_must_preserve_complete_auth() {
    let nodes = parse_share_links("hysteria2://alice:secret@example.com:443#HY2").unwrap();
    assert_eq!(nodes[0].proxy["password"].as_str(), Some("alice:secret"));
}

#[test]
fn node_filter_excludes_info_keywords_regex_and_rejects_empty_result() {
    use crate::models::NodeFilter;
    let sample = |name: &str| ParsedProxy {
        name: name.into(),
        protocol: "ss".into(),
        server: "127.0.0.1".into(),
        port: 443,
        proxy: Value::Null,
    };
    let list = vec![
        sample("剩余流量：120 GB"),
        sample("套餐到期：2027-01-01"),
        sample("官网：example.com"),
        sample("🇭🇰 香港 01 [1x]"),
        sample("🇯🇵 日本 02 [0.2x]"),
        sample("🇺🇸 美国 实验线路"),
    ];

    let preset = NodeFilter {
        exclude_info_nodes: true,
        exclude_pattern: None,
    };
    let (kept, excluded) = filter_proxies(list.clone(), &preset).unwrap();
    assert_eq!(excluded.len(), 3);
    assert_eq!(kept.len(), 3);

    let kw = NodeFilter {
        exclude_info_nodes: true,
        exclude_pattern: Some("实验|测试".into()),
    };
    let (kept, excluded) = filter_proxies(list.clone(), &kw).unwrap();
    assert_eq!(excluded.len(), 4);
    assert_eq!(kept.len(), 2);

    let re = NodeFilter {
        exclude_info_nodes: true,
        exclude_pattern: Some("/0\\.[12]x/i".into()),
    };
    let (kept, excluded) = filter_proxies(list.clone(), &re).unwrap();
    assert_eq!(excluded.len(), 4);
    assert_eq!(kept.len(), 2);

    let bad_re = NodeFilter {
        exclude_info_nodes: false,
        exclude_pattern: Some("/[unclosed/".into()),
    };
    assert!(filter_proxies(list.clone(), &bad_re).is_err());

    let all_excluded = NodeFilter {
        exclude_info_nodes: true,
        exclude_pattern: Some("香港|日本|美国".into()),
    };
    assert!(filter_proxies(list, &all_excluded).is_err());
}
