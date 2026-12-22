use crate::models::{ManualNodeInput, ManualProtocol};
use crate::subscription::ParsedProxy;
use anyhow::{Result, bail};
use serde_yaml::{Mapping, Value};

pub fn parsed_from_manual(input: ManualNodeInput) -> Result<ParsedProxy> {
    if input.protocol == ManualProtocol::Direct {
        let iface = input
            .interface_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| anyhow::anyhow!("直连节点需要指定出站网卡"))?;
        let name = input
            .name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("直连 · {iface}"));
        let mut proxy = Mapping::new();
        insert_str(&mut proxy, "name", &name);
        insert_str(&mut proxy, "type", "direct");
        insert_str(&mut proxy, "interface-name", iface);
        return parsed_from_config(Value::Mapping(proxy));
    }
    let server = input.server.trim().to_string();
    if server.is_empty() {
        bail!("服务器地址不能为空");
    }
    if input.port == 0 {
        bail!("端口无效");
    }
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}:{}", server, input.port));
    let mut proxy = Mapping::new();
    insert_str(&mut proxy, "name", &name);
    insert_str(&mut proxy, "server", &server);
    insert_num(&mut proxy, "port", input.port as u64);
    match input.protocol {
        ManualProtocol::Shadowsocks => {
            let cipher = input.cipher.as_deref().unwrap_or("aes-128-gcm").trim();
            let password = input.password.as_deref().unwrap_or_default();
            if password.is_empty() {
                bail!("Shadowsocks 密码不能为空");
            }
            insert_str(&mut proxy, "type", "ss");
            insert_str(&mut proxy, "cipher", cipher);
            insert_str(&mut proxy, "password", password);
            insert_bool(&mut proxy, "udp", true);
            "ss"
        }
        ManualProtocol::Trojan => {
            let password = input.password.as_deref().unwrap_or_default();
            if password.is_empty() {
                bail!("Trojan 密码不能为空");
            }
            insert_str(&mut proxy, "type", "trojan");
            insert_str(&mut proxy, "password", password);
            insert_bool(&mut proxy, "udp", true);
            apply_tls(&mut proxy, &input, true);
            "trojan"
        }
        ManualProtocol::Vmess => {
            let uuid = input.uuid.as_deref().unwrap_or_default();
            if uuid.is_empty() {
                bail!("VMess UUID 不能为空");
            }
            insert_str(&mut proxy, "type", "vmess");
            insert_str(&mut proxy, "uuid", uuid);
            insert_str(
                &mut proxy,
                "cipher",
                input.cipher.as_deref().unwrap_or("auto"),
            );
            insert_num(&mut proxy, "alterId", 0u64);
            insert_bool(&mut proxy, "udp", true);
            apply_tls(&mut proxy, &input, input.tls.unwrap_or(false));
            apply_network(&mut proxy, &input);
            "vmess"
        }
        ManualProtocol::Vless => {
            let uuid = input.uuid.as_deref().unwrap_or_default();
            if uuid.is_empty() {
                bail!("VLESS UUID 不能为空");
            }
            insert_str(&mut proxy, "type", "vless");
            insert_str(&mut proxy, "uuid", uuid);
            insert_bool(&mut proxy, "udp", true);
            apply_tls(&mut proxy, &input, input.tls.unwrap_or(false));
            apply_network(&mut proxy, &input);
            "vless"
        }
        ManualProtocol::Hysteria2 => {
            let password = input.password.as_deref().unwrap_or_default();
            if password.is_empty() {
                bail!("Hysteria2 密码不能为空");
            }
            insert_str(&mut proxy, "type", "hysteria2");
            insert_str(&mut proxy, "password", password);
            apply_sni(&mut proxy, &input);
            "hysteria2"
        }
        ManualProtocol::Tuic => {
            let uuid = input.uuid.as_deref().unwrap_or_default();
            let password = input.password.as_deref().unwrap_or_default();
            if uuid.is_empty() || password.is_empty() {
                bail!("TUIC 需要 UUID 和密码");
            }
            if uuid::Uuid::parse_str(uuid).is_err() {
                bail!("TUIC UUID 格式无效，请输入有效 UUID");
            }
            insert_str(&mut proxy, "type", "tuic");
            insert_str(&mut proxy, "uuid", uuid);
            insert_str(&mut proxy, "password", password);
            insert_bool(&mut proxy, "udp", true);
            apply_sni(&mut proxy, &input);
            "tuic"
        }
        ManualProtocol::Direct => unreachable!("handled above"),
    };
    parsed_from_config(Value::Mapping(proxy))
}

fn apply_tls(proxy: &mut Mapping, input: &ManualNodeInput, enabled: bool) {
    if enabled {
        insert_bool(proxy, "tls", true);
    }
    apply_sni(proxy, input);
}

fn apply_sni(proxy: &mut Mapping, input: &ManualNodeInput) {
    if let Some(sni) = input
        .sni
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let key = match input.protocol {
            ManualProtocol::Vmess | ManualProtocol::Vless => "servername",
            _ => "sni",
        };
        insert_str(proxy, key, sni);
    }
}

fn apply_network(proxy: &mut Mapping, input: &ManualNodeInput) {
    let network = input
        .network
        .as_deref()
        .unwrap_or("tcp")
        .to_ascii_lowercase();
    match network.as_str() {
        "ws" => {
            insert_str(proxy, "network", "ws");
            let mut opts = Mapping::new();
            insert_str(&mut opts, "path", input.path.as_deref().unwrap_or("/"));
            if let Some(host) = input.host.as_deref().filter(|value| !value.is_empty()) {
                let mut headers = Mapping::new();
                insert_str(&mut headers, "Host", host);
                opts.insert(Value::String("headers".into()), Value::Mapping(headers));
            }
            proxy.insert(Value::String("ws-opts".into()), Value::Mapping(opts));
        }
        "grpc" => {
            insert_str(proxy, "network", "grpc");
            let mut opts = Mapping::new();
            insert_str(
                &mut opts,
                "grpc-service-name",
                input.path.as_deref().unwrap_or_default(),
            );
            proxy.insert(Value::String("grpc-opts".into()), Value::Mapping(opts));
        }
        "h2" => {
            insert_str(proxy, "network", "h2");
            let mut opts = Mapping::new();
            let path = input.path.as_deref().unwrap_or("/");
            insert_str(&mut opts, "path", path);
            if let Some(host) = input.host.as_deref().filter(|value| !value.is_empty()) {
                opts.insert(
                    Value::String("host".into()),
                    Value::Sequence(vec![Value::String(host.into())]),
                );
            }
            proxy.insert(Value::String("h2-opts".into()), Value::Mapping(opts));
        }
        "http" => {
            insert_str(proxy, "network", "http");
            let mut opts = Mapping::new();
            let path = input.path.as_deref().unwrap_or("/");
            opts.insert(
                Value::String("path".into()),
                Value::Sequence(vec![Value::String(path.into())]),
            );
            if let Some(host) = input.host.as_deref().filter(|value| !value.is_empty()) {
                let mut headers = Mapping::new();
                headers.insert(
                    Value::String("Host".into()),
                    Value::Sequence(vec![Value::String(host.into())]),
                );
                opts.insert(Value::String("headers".into()), Value::Mapping(headers));
            }
            proxy.insert(Value::String("http-opts".into()), Value::Mapping(opts));
        }
        _ => {}
    }
}

fn insert_str(mapping: &mut Mapping, key: &str, value: &str) {
    mapping.insert(Value::String(key.into()), Value::String(value.to_string()));
}

fn insert_bool(mapping: &mut Mapping, key: &str, value: bool) {
    mapping.insert(Value::String(key.into()), Value::Bool(value));
}

fn insert_num(mapping: &mut Mapping, key: &str, value: impl Into<u64>) {
    mapping.insert(
        Value::String(key.into()),
        Value::Number(serde_yaml::Number::from(value.into())),
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn malformed_tuic_uuids_are_rejected_in_both_import_paths() {
        let mut input = serde_json::json!({
            "protocol": "tuic", "server": "127.0.0.1", "port": 443,
            "uuid": "not-a-uuid", "password": "test-password"
        });
        let error = super::parsed_from_manual(serde_json::from_value(input.clone()).unwrap())
            .unwrap_err()
            .to_string();
        assert!(error.contains("TUIC UUID"), "{error}");
        let error = crate::subscription::parse_share_links(
            "tuic://not-a-uuid:test-password@127.0.0.1:443#Invalid",
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("第 1 行") && error.contains("TUIC UUID"),
            "{error}"
        );
        input["uuid"] = "bb584f40-c0fb-4f5f-ae37-785d8e180a6c".into();
        assert!(super::parsed_from_manual(serde_json::from_value(input).unwrap()).is_ok());
    }
}

/// Accept one complete outbound object; global application/controller settings are not node data.
pub fn parsed_from_config(mut value: Value) -> Result<ParsedProxy> {
    let map = value
        .as_mapping()
        .ok_or_else(|| anyhow::anyhow!("请输入单节点 YAML 对象"))?;
    for key in [
        "proxies",
        "rules",
        "proxy-groups",
        "external-controller",
        "secret",
        "listeners",
        "tun",
        "dns",
        "script",
    ] {
        if map.contains_key(Value::String(key.into())) {
            bail!("单节点配置不能包含全局字段：{key}");
        }
    }
    let string = |key: &str| {
        map.get(Value::String(key.into()))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
    };
    let protocol = string("type").to_ascii_lowercase();
    // The form covers 12+ protocols. Other Mihomo protocols retain their complete
    // YAML and are validated by the same core before saving/importing.
    if protocol.is_empty() {
        bail!("节点协议 type 不能为空");
    }
    if protocol == "direct" {
        let iface = string("interface-name").to_owned();
        if iface.is_empty() || iface.chars().any(char::is_control) {
            bail!("直连节点必须指定有效的出站网卡名称（interface-name）");
        }
        if crate::network_interfaces::is_own_tun_interface(&iface, &[]) {
            bail!("直连节点不能绑定应用自身的 TUN 接口");
        }
        if !string("dialer-proxy").is_empty() {
            bail!("直连网卡节点不能设置前置代理（dialer-proxy）");
        }
        if !string("server").is_empty() {
            bail!("direct 直连节点不需要填写服务器地址");
        }
        if map
            .get(Value::String("port".into()))
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()))
            .is_some_and(|p| p != 0)
        {
            bail!("direct 直连节点不需要填写端口");
        }
        let name = if string("name").is_empty() {
            format!("直连 · {iface}")
        } else {
            string("name").to_owned()
        };
        if let Some(m) = value.as_mapping_mut() {
            m.remove(Value::String("server".into()));
            m.remove(Value::String("port".into()));
        }
        value["type"] = Value::String("direct".into());
        value["name"] = Value::String(name.clone());
        value["interface-name"] = Value::String(iface);
        return Ok(ParsedProxy {
            name,
            protocol: "direct".into(),
            server: String::new(),
            port: 0,
            proxy: value,
        });
    }
    let server = string("server").to_owned();
    if server.is_empty() || server.chars().any(char::is_whitespace) {
        bail!("服务器地址不能为空或包含空白");
    }
    let port = map
        .get(Value::String("port".into()))
        .and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str()?.trim().parse().ok())
        })
        .filter(|p| *p > 0 && *p <= 65535)
        .ok_or_else(|| anyhow::anyhow!("端口需为 1–65535 的整数"))? as u16;
    for key in match protocol.as_str() {
        "ss" | "ssr" => vec!["cipher", "password"],
        "vmess" | "vless" => vec!["uuid"],
        "trojan" | "hysteria2" | "anytls" => vec!["password"],
        "snell" => vec!["psk"],
        _ => vec![],
    } {
        if string(key).is_empty() {
            bail!("{protocol} 的 {key} 不能为空");
        }
    }
    if matches!(protocol.as_str(), "vmess" | "vless")
        || (protocol == "tuic" && string("token").is_empty())
    {
        if uuid::Uuid::parse_str(string("uuid")).is_err() {
            bail!("UUID 格式无效");
        }
    }
    if protocol == "tuic" && string("token").is_empty() && string("password").is_empty() {
        bail!("TUIC 需要 token 或 UUID 与密码");
    }
    let tls = map
        .get(Value::String("tls".into()))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !string("flow").is_empty() && (protocol != "vless" || !tls) {
        bail!("flow 仅适用于启用 TLS 的 VLESS");
    }
    if map
        .get(Value::String("reality-opts".into()))
        .is_some_and(|v| v.as_mapping().is_some_and(|m| !m.is_empty()))
        && !tls
        && matches!(protocol.as_str(), "vmess" | "vless")
    {
        bail!("Reality 需要开启 TLS");
    }
    let name = if string("name").is_empty() {
        format!("{server}:{port}")
    } else {
        string("name").to_owned()
    };
    let validated_iface = match map.get(Value::String("interface-name".into())) {
        Some(raw_iface) => {
            let raw_str = raw_iface
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("节点出站网卡（interface-name）必须是文本"))?;
            if raw_str.chars().any(char::is_control) {
                bail!("节点出站网卡名称（interface-name）无效");
            }
            let iface = raw_str.trim().to_string();
            if iface.is_empty() {
                Some(None)
            } else {
                if iface.len() > 128 {
                    bail!("节点出站网卡名称（interface-name）无效");
                }
                if crate::network_interfaces::is_own_tun_interface(&iface, &[]) {
                    bail!("节点不能绑定应用自身的 TUN 接口");
                }
                Some(Some(iface))
            }
        }
        None => None,
    };
    if let Some(iface_opt) = validated_iface {
        match iface_opt {
            Some(iface) => value["interface-name"] = Value::String(iface),
            None => {
                if let Some(m) = value.as_mapping_mut() {
                    m.remove(Value::String("interface-name".into()));
                }
            }
        }
    }
    value["type"] = Value::String(protocol.clone());
    value["server"] = Value::String(server.clone());
    value["port"] = Value::Number(port.into());
    value["name"] = Value::String(name.clone());
    Ok(ParsedProxy {
        name,
        protocol,
        server,
        port,
        proxy: value,
    })
}

#[cfg(test)]
mod complete_config_tests {
    use super::*;
    #[test]
    fn complete_node_model_retains_advanced_and_unrecognized_fields() {
        let value: Value = serde_yaml::from_str("name: complex\ntype: vless\nserver: example.com\nport: 443\nuuid: bb584f40-c0fb-4f5f-ae37-785d8e180a6c\ntls: true\nflow: xtls-rprx-vision\nreality-opts:\n  public-key: test-key\n  short-id: abcd\nws-opts:\n  path: /proxy\n  headers:\n    Host: example.net\nfuture-server-option:\n  nested: [1, 2, 3]\n").unwrap();
        let parsed = parsed_from_config(value.clone()).unwrap();
        assert_eq!(parsed.proxy, value);
        let mut bad = value.clone();
        bad["tls"] = false.into();
        assert!(parsed_from_config(bad).is_err());
        let mut bad = value.clone();
        bad["external-controller"] = "0.0.0.0:9090".into();
        assert!(parsed_from_config(bad).is_err());
        let mut bad = value.clone();
        bad["uuid"] = "bad".into();
        assert!(parsed_from_config(bad).is_err());
        let mut changed = value;
        changed["reality-opts"]["short-id"] = "ef01".into();
        assert_ne!(
            crate::nodes::connection_signature(&parsed.proxy),
            crate::nodes::connection_signature(&changed)
        );
    }

    #[test]
    fn direct_node_config_validates_interface_and_rejects_server_or_dialer_or_own_tun() {
        let valid: Value = serde_yaml::from_str(
            "name: \"\" \ntype: direct\ninterface-name: \"以太网\"\n",
        )
        .unwrap();
        let parsed = parsed_from_config(valid).unwrap();
        assert_eq!(parsed.protocol, "direct");
        assert_eq!(parsed.server, "");
        assert_eq!(parsed.port, 0);
        assert_eq!(parsed.name, "直连 · 以太网");
        assert_eq!(parsed.fallback_label(), "以太网");
        assert!(parsed.proxy.get("server").is_none());
        assert!(parsed.proxy.get("port").is_none());

        let other: Value =
            serde_yaml::from_str("type: direct\ninterface-name: \"eth0\"\n").unwrap();
        let parsed_other = parsed_from_config(other).unwrap();
        assert_ne!(parsed.fingerprint(), parsed_other.fingerprint());

        for bad_yaml in [
            "type: direct\ninterface-name: \"\"\n",
            "type: direct\ninterface-name: \"Vela\"\n",
            "type: direct\ninterface-name: \"en5\"\nserver: 1.2.3.4\n",
            "type: direct\ninterface-name: \"en5\"\nport: 443\n",
            "type: direct\ninterface-name: \"en5\"\ndialer-proxy: proxy1\n",
        ] {
            let bad: Value = serde_yaml::from_str(bad_yaml).unwrap();
            assert!(parsed_from_config(bad).is_err(), "expected err: {bad_yaml}");
        }
    }

    #[test]
    fn non_direct_node_validates_and_trims_interface_name() {
        let valid: Value = serde_yaml::from_str(
            "name: s1\ntype: ss\nserver: 198.51.100.1\nport: 443\ncipher: aes-128-gcm\npassword: secret\ninterface-name: \" en5 \"\n",
        )
        .unwrap();
        let parsed = parsed_from_config(valid).unwrap();
        assert_eq!(parsed.proxy["interface-name"].as_str(), Some("en5"));

        let blank: Value = serde_yaml::from_str(
            "name: s2\ntype: ss\nserver: 198.51.100.1\nport: 443\ncipher: aes-128-gcm\npassword: secret\ninterface-name: \"   \"\n",
        )
        .unwrap();
        assert!(parsed_from_config(blank).unwrap().proxy.get("interface-name").is_none());

        for bad_yaml in [
            "name: s3\ntype: ss\nserver: 198.51.100.1\nport: 443\ncipher: aes-128-gcm\npassword: secret\ninterface-name: \"Vela\"\n",
            "name: s4\ntype: ss\nserver: 198.51.100.1\nport: 443\ncipher: aes-128-gcm\npassword: secret\ninterface-name: 123\n",
            "name: s5\ntype: ss\nserver: 198.51.100.1\nport: 443\ncipher: aes-128-gcm\npassword: secret\ninterface-name: \"en5\\n\"\n",
        ] {
            let bad: Value = serde_yaml::from_str(bad_yaml).unwrap();
            assert!(parsed_from_config(bad).is_err(), "expected err: {bad_yaml}");
        }
    }
}
