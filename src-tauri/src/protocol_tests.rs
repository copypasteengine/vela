//! Public, synthetic credentials only. Real handshakes are recorded separately.
use crate::{
    manual::parsed_from_config,
    subscription::{parse_share_links, parse_subscription},
};
use serde_json::Value;

#[test]
fn all_twelve_protocols_share_the_same_parameters_after_each_input_adapter() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../test-data/protocol-cases.json")).unwrap();
    assert_eq!(cases.len(), 12);
    for case in cases {
        let protocol = case["protocol"].as_str().unwrap();
        let raw = serde_yaml::to_value(&case["config"]).unwrap();
        let form = parsed_from_config(raw.clone()).unwrap();
        let yaml = parse_subscription(&serde_yaml::to_string(&vec![raw]).unwrap())
            .unwrap()
            .remove(0);
        let link = parse_share_links(case["link"].as_str().unwrap())
            .unwrap()
            .remove(0);
        assert_eq!(form.proxy, yaml.proxy, "{protocol}: YAML/form mismatch");
        for (key, expected) in form.proxy.as_mapping().unwrap() {
            assert_eq!(
                link.proxy.get(key),
                Some(expected),
                "{protocol}: share link parameter {key:?}"
            );
        }
    }
}

#[test]
fn invalid_import_batches_are_atomic_and_keep_actionable_error_context() {
    for body in [
        "proxies: [{name: Good, type: http, server: localhost, port: 80}, {type: ss, server: localhost, port: 443}]",
        "http://localhost:80#Good\nvless://bad-uuid@localhost:443#Bad",
    ] {
        let error = format!("{:#}", parse_subscription(body).unwrap_err());
        assert!(error.contains('2'), "{error}");
        assert!(
            error.contains("cipher") || error.contains("UUID"),
            "{error}"
        );
    }
    // Protocols without a parameter form still retain their complete YAML.
    let node = parsed_from_config(serde_yaml::from_str("type: ssh\nserver: localhost\nport: '22'\nusername: fixture\nprivate-key: fixture-key\n").unwrap()).unwrap();
    assert_eq!(node.port, 22);
    assert_eq!(node.proxy["private-key"].as_str(), Some("fixture-key"));
}

#[test]
fn configured_proxy_port_requires_both_tcp_and_udp_and_migrates_old_configs() {
    use crate::{core::runtime_proxy_port, models::StoredState};
    let state: StoredState = serde_json::from_str("{}").unwrap();
    assert_eq!(state.proxy_port, 7890);
    assert!(runtime_proxy_port(false, 0).is_err());
    // Keep TCP and UDP reserved together, outside the ephemeral range used by
    // concurrent core tests, until each occupied-port assertion is complete.
    let (tcp, udp, port) = (20000..28000)
        .find_map(|port| {
            let tcp = std::net::TcpListener::bind(("127.0.0.1", port)).ok()?;
            let udp = std::net::UdpSocket::bind(("127.0.0.1", port)).ok()?;
            Some((tcp, udp, port))
        })
        .expect("no test port available");
    assert!(
        runtime_proxy_port(false, port)
            .unwrap_err()
            .to_string()
            .contains("已被占用")
    );
    drop(tcp);
    assert!(
        runtime_proxy_port(false, port)
            .unwrap_err()
            .to_string()
            .contains("已被占用")
    );
    drop(udp);
    assert_eq!(runtime_proxy_port(false, port).unwrap(), port);
}
