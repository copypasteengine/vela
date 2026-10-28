use crate::models::{ManualNodeInput, ManualProtocol};
use crate::subscription::ParsedProxy;
use anyhow::{Result, bail};
use serde_yaml::{Mapping, Value};

pub fn parsed_from_manual(input: ManualNodeInput) -> Result<ParsedProxy> {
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
    let protocol = match input.protocol {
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
            insert_str(&mut proxy, "type", "tuic");
            insert_str(&mut proxy, "uuid", uuid);
            insert_str(&mut proxy, "password", password);
            insert_bool(&mut proxy, "udp", true);
            apply_sni(&mut proxy, &input);
            "tuic"
        }
    };
    Ok(ParsedProxy {
        name,
        protocol: protocol.to_string(),
        server,
        port: input.port,
        proxy: Value::Mapping(proxy),
    })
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
        insert_str(proxy, "sni", sni);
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
        "h2" | "http" => {
            insert_str(proxy, "network", "h2");
            let mut opts = Mapping::new();
            let path = input.path.as_deref().unwrap_or("/");
            opts.insert(
                Value::String("path".into()),
                Value::Sequence(vec![Value::String(path.into())]),
            );
            if let Some(host) = input.host.as_deref().filter(|value| !value.is_empty()) {
                opts.insert(
                    Value::String("host".into()),
                    Value::Sequence(vec![Value::String(host.into())]),
                );
            }
            proxy.insert(Value::String("h2-opts".into()), Value::Mapping(opts));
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
