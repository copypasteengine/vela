use super::{ParsedProxy, decode_base64_text};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value as JsonValue;
use serde_yaml::{Mapping, Value};
use std::collections::HashMap;
use url::Url;

pub fn parse_share_links(text: &str) -> Result<Vec<ParsedProxy>> {
    let mut nodes = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        match parse_share_link(line) {
            Ok(Some(node)) => nodes.push(
                crate::manual::parsed_from_config(node.proxy)
                    .with_context(|| format!("第 {} 行节点参数无效，未导入任何节点", index + 1))?,
            ),
            Ok(None) => {
                return Err(anyhow!(
                    "第 {} 行：未识别的分享格式，未导入任何节点",
                    index + 1
                ));
            }
            Err(error) => {
                return Err(anyhow!("第 {} 行：{error}", index + 1));
            }
        }
    }
    if nodes.is_empty() {
        bail!("没有识别到可用的分享链接");
    }
    Ok(nodes)
}

pub fn parse_share_link(line: &str) -> Result<Option<ParsedProxy>> {
    let lower = line.to_ascii_lowercase();
    if lower.starts_with("ss://") {
        return parse_ss(line).map(Some);
    }
    if lower.starts_with("ssr://") {
        return parse_ssr(line).map(Some);
    }
    if lower.starts_with("vmess://") {
        return parse_vmess(line).map(Some);
    }
    if lower.starts_with("vless://") {
        return parse_url_proxy(line, "vless").map(Some);
    }
    if lower.starts_with("trojan://") {
        return parse_url_proxy(line, "trojan").map(Some);
    }
    if lower.starts_with("hysteria2://") || lower.starts_with("hy2://") {
        return parse_hysteria2(line).map(Some);
    }
    if lower.starts_with("hysteria://") {
        return parse_hysteria(line).map(Some);
    }
    if lower.starts_with("tuic://") {
        return parse_tuic(line).map(Some);
    }
    if lower.starts_with("anytls://") {
        return parse_anytls(line).map(Some);
    }
    if lower.starts_with("snell://") {
        return parse_snell(line).map(Some);
    }
    if lower.starts_with("wireguard://") || lower.starts_with("wg://") {
        return parse_wireguard(line).map(Some);
    }
    if lower.starts_with("socks5://") || lower.starts_with("socks://") {
        return parse_socks_like(line, "socks5").map(Some);
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return parse_socks_like(line, "http").map(Some);
    }
    Ok(None)
}

fn strip_scheme_ci<'a>(line: &'a str, scheme: &str) -> &'a str {
    line.get(..scheme.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(scheme))
        .and_then(|_| line.get(scheme.len()..))
        .unwrap_or_default()
}

fn parse_ss(line: &str) -> Result<ParsedProxy> {
    let body = strip_scheme_ci(line, "ss://");
    let (body, fragment) = split_fragment(body);
    let name = decode_component(fragment)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "Shadowsocks".into());
    let (main, query) = body
        .split_once('?')
        .map(|(main, query)| (main, parse_query(query)))
        .unwrap_or((body, HashMap::new()));
    let (method, password, server, port) = if let Some((userinfo, hostport)) = main.rsplit_once('@')
    {
        let decoded_userinfo = if userinfo.contains(':') {
            decode_component(userinfo).unwrap_or_else(|| userinfo.to_string())
        } else {
            decode_base64_text(userinfo)
                .ok_or_else(|| anyhow!("Shadowsocks 用户信息 Base64 无效"))?
        };
        let (method, password) = decoded_userinfo
            .split_once(':')
            .ok_or_else(|| anyhow!("Shadowsocks 缺少加密方式或密码"))?;
        let (server, port) = split_host_port(hostport)?;
        (method.to_string(), password.to_string(), server, port)
    } else {
        let decoded =
            decode_base64_text(main).ok_or_else(|| anyhow!("Shadowsocks Base64 内容无效"))?;
        let (userinfo, hostport) = decoded
            .rsplit_once('@')
            .ok_or_else(|| anyhow!("Shadowsocks 节点缺少服务器地址"))?;
        let (method, password) = userinfo
            .split_once(':')
            .ok_or_else(|| anyhow!("Shadowsocks 缺少加密方式或密码"))?;
        let (server, port) = split_host_port(hostport)?;
        (method.to_string(), password.to_string(), server, port)
    };
    let mut proxy = base_proxy("ss", &name, &server, port);
    insert_str(&mut proxy, "cipher", &method);
    insert_str(&mut proxy, "password", &password);
    insert_bool(&mut proxy, "udp", true);
    if let Some(plugin) = query.get("plugin") {
        apply_ss_plugin(&mut proxy, plugin);
    }
    finish(name, "ss", server, port, proxy)
}

fn apply_ss_plugin(proxy: &mut Mapping, plugin: &str) {
    let parts: Vec<&str> = plugin.split(';').collect();
    let plugin_name = parts
        .first()
        .copied()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut options = HashMap::new();
    for part in parts.iter().skip(1) {
        let (key, value) = part.split_once('=').unwrap_or((part, "true"));
        options.insert(key.to_ascii_lowercase(), value.to_string());
    }
    if plugin_name.contains("v2ray") {
        insert_str(proxy, "plugin", "v2ray-plugin");
        let mut opts = Mapping::new();
        insert_str(
            &mut opts,
            "mode",
            options
                .get("mode")
                .map(String::as_str)
                .unwrap_or("websocket"),
        );
        if options.get("tls").is_some_and(|value| value == "true") {
            insert_bool(&mut opts, "tls", true);
        }
        if let Some(host) = options.get("host") {
            insert_str(&mut opts, "host", host);
        }
        if let Some(path) = options.get("path") {
            insert_str(&mut opts, "path", path);
        }
        proxy.insert(Value::String("plugin-opts".into()), Value::Mapping(opts));
    } else if plugin_name.contains("obfs") {
        insert_str(proxy, "plugin", "obfs");
        let mut opts = Mapping::new();
        insert_str(
            &mut opts,
            "mode",
            options.get("obfs").map(String::as_str).unwrap_or("http"),
        );
        if let Some(host) = options.get("obfs-host") {
            insert_str(&mut opts, "host", host);
        }
        proxy.insert(Value::String("plugin-opts".into()), Value::Mapping(opts));
    }
}

fn parse_ssr(line: &str) -> Result<ParsedProxy> {
    let body = strip_scheme_ci(line, "ssr://");
    let decoded = decode_base64_text(body).ok_or_else(|| anyhow!("SSR Base64 内容无效"))?;
    let (main, params) = decoded
        .split_once("/?")
        .map(|(main, params)| (main, parse_query(params)))
        .unwrap_or((decoded.as_str(), HashMap::new()));
    let parts: Vec<&str> = main.split(':').collect();
    if parts.len() < 6 {
        bail!("SSR 节点字段不完整");
    }
    let port = parts[parts.len() - 5]
        .parse::<u16>()
        .context("SSR 端口无效")?;
    let protocol = parts[parts.len() - 4].to_string();
    let cipher = parts[parts.len() - 3].to_string();
    let obfs = parts[parts.len() - 2].to_string();
    let server = parts[..parts.len() - 5].join(":");
    let password =
        decode_base64_text(parts[parts.len() - 1]).ok_or_else(|| anyhow!("SSR 密码无效"))?;
    let name = params
        .get("remarks")
        .and_then(|value| decode_base64_text(value))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "ShadowsocksR".into());
    let mut proxy = base_proxy("ssr", &name, &server, port);
    insert_str(&mut proxy, "cipher", &cipher);
    insert_str(&mut proxy, "password", &password);
    insert_str(&mut proxy, "protocol", &protocol);
    insert_str(&mut proxy, "obfs", &obfs);
    if let Some(value) = params
        .get("protoparam")
        .and_then(|value| decode_base64_text(value))
    {
        insert_str(&mut proxy, "protocol-param", &value);
    }
    if let Some(value) = params
        .get("obfsparam")
        .and_then(|value| decode_base64_text(value))
    {
        insert_str(&mut proxy, "obfs-param", &value);
    }
    insert_bool(&mut proxy, "udp", true);
    finish(name, "ssr", server, port, proxy)
}

fn parse_vmess(line: &str) -> Result<ParsedProxy> {
    let body = strip_scheme_ci(line, "vmess://");
    let decoded = decode_base64_text(body).ok_or_else(|| anyhow!("VMess Base64 内容无效"))?;
    let json: JsonValue = serde_json::from_str(&decoded).context("VMess 配置不是有效 JSON")?;
    let get = |key: &str| -> String {
        match json.get(key) {
            Some(JsonValue::String(value)) => value.clone(),
            Some(value) if !value.is_null() => value.to_string(),
            _ => String::new(),
        }
    };
    let server = get("add");
    let port = get("port").parse::<u16>().context("VMess 端口无效")?;
    let uuid = get("id");
    if server.is_empty() || uuid.is_empty() {
        bail!("VMess 缺少服务器或 UUID");
    }
    let mut name = get("ps");
    if name.is_empty() {
        name = format!("VMess {server}");
    }
    let network = get("net");
    let tls = get("tls").eq_ignore_ascii_case("tls")
        || get("tls").eq_ignore_ascii_case("reality")
        || get("security").eq_ignore_ascii_case("tls");
    let mut proxy = base_proxy("vmess", &name, &server, port);
    insert_str(&mut proxy, "uuid", &uuid);
    let alter_id = get("aid").parse::<u32>().unwrap_or(0);
    insert_num(&mut proxy, "alterId", alter_id);
    let cipher = get("scy");
    insert_str(
        &mut proxy,
        "cipher",
        if cipher.is_empty() { "auto" } else { &cipher },
    );
    insert_bool(&mut proxy, "udp", true);
    if tls {
        insert_bool(&mut proxy, "tls", true);
        let sni = {
            let value = get("sni");
            if value.is_empty() { get("host") } else { value }
        };
        if !sni.is_empty() {
            insert_str(&mut proxy, "servername", &sni);
        }
    }
    apply_network(
        &mut proxy,
        &network,
        &get("host"),
        &get("path"),
        &get("type"),
        tls,
    )?;
    let alpn = get("alpn");
    if !alpn.is_empty() {
        insert_alpn(&mut proxy, &alpn);
    }
    if !get("fp").is_empty() {
        insert_str(&mut proxy, "client-fingerprint", &get("fp"));
    }
    finish(name, "vmess", server, port, proxy)
}

fn parse_url_proxy(line: &str, protocol: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("分享链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let name = fragment_name(&url);
    let username = decode_component(url.username()).unwrap_or_default();
    let tls = query
        .get("security")
        .is_some_and(|value| value == "tls" || value == "reality" || value == "xtls")
        || protocol == "trojan";
    let mut proxy = base_proxy(protocol, &name, &server, port);
    match protocol {
        "vless" => {
            if username.is_empty() {
                bail!("VLESS 缺少 UUID");
            }
            insert_str(&mut proxy, "uuid", &username);
            insert_bool(&mut proxy, "udp", true);
            if let Some(flow) = query.get("flow").filter(|value| !value.is_empty()) {
                insert_str(&mut proxy, "flow", flow);
            }
        }
        "trojan" => {
            if username.is_empty() {
                bail!("Trojan 缺少密码");
            }
            insert_str(&mut proxy, "password", &username);
            insert_bool(&mut proxy, "udp", true);
        }
        _ => {}
    }
    if tls {
        insert_bool(&mut proxy, "tls", true);
    }
    if let Some(sni) = query
        .get("sni")
        .or_else(|| query.get("peer"))
        .filter(|value| !value.is_empty())
    {
        insert_str(
            &mut proxy,
            if protocol == "trojan" {
                "sni"
            } else {
                "servername"
            },
            sni,
        );
    }
    if query
        .get("allowInsecure")
        .or_else(|| query.get("insecure"))
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        insert_bool(&mut proxy, "skip-cert-verify", true);
    }
    if let Some(alpn) = query.get("alpn").filter(|value| !value.is_empty()) {
        insert_alpn(&mut proxy, alpn);
    }
    if let Some(fp) = query.get("fp").filter(|value| !value.is_empty()) {
        insert_str(&mut proxy, "client-fingerprint", fp);
    }
    if query
        .get("security")
        .is_some_and(|value| value == "reality")
    {
        let mut reality = Mapping::new();
        if let Some(public_key) = query.get("pbk").filter(|value| !value.is_empty()) {
            insert_str(&mut reality, "public-key", public_key);
        }
        if let Some(short_id) = query.get("sid") {
            insert_str(&mut reality, "short-id", short_id);
        }
        proxy.insert(
            Value::String("reality-opts".into()),
            Value::Mapping(reality),
        );
    }
    let network = query.get("type").map(String::as_str).unwrap_or("tcp");
    let host = query.get("host").map(String::as_str).unwrap_or("");
    let path = query
        .get("path")
        .or_else(|| query.get("serviceName"))
        .map(String::as_str)
        .unwrap_or("");
    let header_type = query.get("headerType").map(String::as_str).unwrap_or("");
    apply_network(&mut proxy, network, host, path, header_type, tls)?;
    if network.eq_ignore_ascii_case("xhttp") {
        anyhow::ensure!(protocol == "vless", "XHTTP 分享链接只支持 VLESS");
        anyhow::ensure!(
            query.get("extra").is_none_or(|value| value.is_empty()),
            "XHTTP extra 参数暂不支持自动转换，请使用完整 Mihomo YAML 导入"
        );
        if let Some(mode) = query.get("mode") {
            anyhow::ensure!(
                matches!(
                    mode.as_str(),
                    "auto" | "packet-up" | "stream-up" | "stream-one"
                ),
                "不支持的 XHTTP mode：{mode}"
            );
            proxy.get_mut(Value::String("xhttp-opts".into())).unwrap()["mode"] =
                mode.clone().into();
        }
    }
    if protocol == "vless" {
        if let Some(packet_encoding) = query.get("packetEncoding") {
            insert_str(&mut proxy, "packet-encoding", packet_encoding);
        }
    }
    finish(name, protocol, server, port, proxy)
}

fn parse_hysteria2(line: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("Hysteria2 链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let password = if !url.username().is_empty() {
        let username = decode_component(url.username()).context("Hysteria2 认证编码无效")?;
        match url.password() {
            Some(password) => format!(
                "{username}:{}",
                decode_component(password).context("Hysteria2 认证编码无效")?
            ),
            None => username,
        }
    } else {
        query.get("auth").cloned().unwrap_or_default()
    };
    if password.is_empty() {
        bail!("Hysteria2 缺少密码");
    }
    let name = fragment_name(&url);
    let mut proxy = base_proxy("hysteria2", &name, &server, port);
    insert_str(&mut proxy, "password", &password);
    apply_tls_query(&mut proxy, &query);
    if let Some(obfs) = query.get("obfs").filter(|value| !value.is_empty()) {
        insert_str(&mut proxy, "obfs", obfs);
        if let Some(value) = query
            .get("obfs-password")
            .or_else(|| query.get("obfs_password"))
        {
            insert_str(&mut proxy, "obfs-password", value);
        }
    }
    if let Some(ports) = query.get("mport").or_else(|| query.get("ports")) {
        insert_str(&mut proxy, "ports", ports);
    }
    if let Some(up) = query.get("up") {
        insert_str(&mut proxy, "up", up);
    }
    if let Some(down) = query.get("down") {
        insert_str(&mut proxy, "down", down);
    }
    finish(name, "hysteria2", server, port, proxy)
}

fn parse_hysteria(line: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("Hysteria 链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let auth = if !url.username().is_empty() {
        decode_component(url.username()).unwrap_or_default()
    } else {
        query.get("auth").cloned().unwrap_or_default()
    };
    if auth.is_empty() {
        bail!("Hysteria 缺少认证信息");
    }
    let name = fragment_name(&url);
    let mut proxy = base_proxy("hysteria", &name, &server, port);
    insert_str(&mut proxy, "auth-str", &auth);
    apply_tls_query(&mut proxy, &query);
    if let Some(value) = query
        .get("protocol")
        .or_else(|| query.get("protocol"))
        .filter(|value| !value.is_empty())
    {
        insert_str(&mut proxy, "protocol", value);
    }
    if let Some(up) = query.get("upmbps").or_else(|| query.get("up")) {
        insert_str(&mut proxy, "up", up);
    }
    if let Some(down) = query.get("downmbps").or_else(|| query.get("down")) {
        insert_str(&mut proxy, "down", down);
    }
    if let Some(ports) = query.get("mport").or_else(|| query.get("ports")) {
        insert_str(&mut proxy, "ports", ports);
    }
    if let Some(obfs) = query.get("obfs").filter(|value| !value.is_empty()) {
        insert_str(&mut proxy, "obfs", obfs);
    }
    finish(name, "hysteria", server, port, proxy)
}

fn parse_tuic(line: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("TUIC 链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let uuid = decode_component(url.username()).unwrap_or_default();
    let password = url
        .password()
        .and_then(decode_component)
        .unwrap_or_default();
    if uuid.is_empty() || password.is_empty() {
        bail!("TUIC 缺少 UUID 或密码");
    }
    if uuid::Uuid::parse_str(&uuid).is_err() {
        bail!("TUIC UUID 格式无效，请输入有效 UUID");
    }
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let name = fragment_name(&url);
    let mut proxy = base_proxy("tuic", &name, &server, port);
    insert_str(&mut proxy, "uuid", &uuid);
    insert_str(&mut proxy, "password", &password);
    apply_tls_query(&mut proxy, &query);
    if let Some(value) = query
        .get("congestion_control")
        .or_else(|| query.get("congestion-controller"))
    {
        insert_str(&mut proxy, "congestion-controller", value);
    }
    if let Some(value) = query
        .get("udp_relay_mode")
        .or_else(|| query.get("udp-relay-mode"))
    {
        insert_str(&mut proxy, "udp-relay-mode", value);
    }
    if query
        .get("reduce_rtt")
        .or_else(|| query.get("reduce-rtt"))
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        insert_bool(&mut proxy, "reduce-rtt", true);
    }
    insert_bool(&mut proxy, "udp", true);
    finish(name, "tuic", server, port, proxy)
}

fn parse_anytls(line: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("AnyTLS 链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let password = if !url.username().is_empty() {
        decode_component(url.username()).unwrap_or_default()
    } else {
        query.get("password").cloned().unwrap_or_default()
    };
    if password.is_empty() {
        bail!("AnyTLS 缺少密码");
    }
    let name = fragment_name(&url);
    let mut proxy = base_proxy("anytls", &name, &server, port);
    insert_str(&mut proxy, "password", &password);
    apply_tls_query(&mut proxy, &query);
    finish(name, "anytls", server, port, proxy)
}

fn parse_snell(line: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("Snell 链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url.port().ok_or_else(|| anyhow!("节点缺少端口"))?;
    let psk = decode_component(url.username()).unwrap_or_default();
    if psk.is_empty() {
        bail!("Snell 缺少 PSK");
    }
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let name = fragment_name(&url);
    let mut proxy = base_proxy("snell", &name, &server, port);
    insert_str(&mut proxy, "psk", &psk);
    insert_num(
        &mut proxy,
        "version",
        query
            .get("version")
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(4),
    );
    if let Some(obfs) = query.get("obfs").filter(|value| !value.is_empty()) {
        let mut opts = Mapping::new();
        insert_str(&mut opts, "mode", obfs);
        if let Some(host) = query.get("obfs-host") {
            insert_str(&mut opts, "host", host);
        }
        proxy.insert(Value::String("obfs-opts".into()), Value::Mapping(opts));
    }
    finish(name, "snell", server, port, proxy)
}

fn parse_socks_like(line: &str, protocol: &str) -> Result<ParsedProxy> {
    let url = Url::parse(line).context("代理链接格式不正确")?;
    let server = url
        .host_str()
        .ok_or_else(|| anyhow!("节点缺少服务器地址"))?
        .trim_matches(['[', ']'])
        .to_string();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| anyhow!("节点缺少端口"))?;
    let username = decode_component(url.username()).unwrap_or_default();
    let password = url
        .password()
        .and_then(decode_component)
        .unwrap_or_default();
    let name = fragment_name(&url);
    let mut proxy = base_proxy(protocol, &name, &server, port);
    if !username.is_empty() {
        insert_str(&mut proxy, "username", &username);
    }
    if !password.is_empty() {
        insert_str(&mut proxy, "password", &password);
    }
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    if (protocol == "http" && url.scheme() == "https")
        || query
            .get("tls")
            .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        insert_bool(&mut proxy, "tls", true);
    }
    apply_tls_query(&mut proxy, &query);
    finish(name, protocol, server, port, proxy)
}

fn parse_wireguard(line: &str) -> Result<ParsedProxy> {
    let start = line
        .find("://")
        .map(|index| index + 3)
        .ok_or_else(|| anyhow!("WireGuard 链接格式不正确"))?;
    let body = line.get(start..).unwrap_or_default();
    let (body, fragment) = split_fragment(body);
    let (main, query) = body
        .split_once('?')
        .map(|(main, query)| (main, parse_raw_query_lowercase(query)))
        .unwrap_or((body, HashMap::new()));
    let (userinfo_private_key, hostport) = match main.rsplit_once('@') {
        Some((userinfo, hostport)) => (
            decode_component(userinfo)
                .unwrap_or_else(|| userinfo.to_string())
                .trim()
                .to_string(),
            hostport,
        ),
        None => (String::new(), main),
    };
    let (server, port) = split_host_port(hostport).context("WireGuard 节点缺少服务器地址或端口")?;
    let private_key = if !userinfo_private_key.is_empty() {
        userinfo_private_key
    } else {
        query
            .get("privatekey")
            .or_else(|| query.get("private-key"))
            .or_else(|| query.get("private_key"))
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    };
    if private_key.is_empty() {
        bail!("WireGuard 缺少私钥");
    }
    let public_key = query
        .get("publickey")
        .or_else(|| query.get("public-key"))
        .or_else(|| query.get("public_key"))
        .or_else(|| query.get("peer-public-key"))
        .or_else(|| query.get("pbk"))
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    if public_key.is_empty() {
        bail!("WireGuard 缺少服务端公钥 publickey");
    }

    let mut ipv4: Option<String> = None;
    let mut ipv6: Option<String> = None;
    let mut push_addr = |raw: &str| {
        for part in raw.split(',') {
            let candidate = part.trim().split('/').next().unwrap_or_default().trim();
            if let Ok(addr) = candidate.parse::<std::net::IpAddr>() {
                match addr {
                    std::net::IpAddr::V4(v4) if ipv4.is_none() => ipv4 = Some(v4.to_string()),
                    std::net::IpAddr::V6(v6) if ipv6.is_none() => ipv6 = Some(v6.to_string()),
                    _ => {}
                }
            }
        }
    };
    for key in ["address", "ip", "ipv4", "ipv6"] {
        if let Some(value) = query.get(key) {
            push_addr(value);
        }
    }
    if ipv4.is_none() && ipv6.is_none() {
        bail!("WireGuard 缺少有效的本地隧道地址（address / ip）");
    }

    let name = decode_component(fragment)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("WireGuard {server}"));

    let mut proxy = base_proxy("wireguard", &name, &server, port);
    insert_str(&mut proxy, "private-key", &private_key);
    insert_str(&mut proxy, "public-key", &public_key);
    if let Some(ip) = ipv4 {
        insert_str(&mut proxy, "ip", &ip);
    }
    if let Some(ip6) = ipv6 {
        insert_str(&mut proxy, "ipv6", &ip6);
    }
    if let Some(psk) = query
        .get("presharedkey")
        .or_else(|| query.get("preshared-key"))
        .or_else(|| query.get("pre-shared-key"))
        .or_else(|| query.get("preshared_key"))
        .or_else(|| query.get("psk"))
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        insert_str(&mut proxy, "pre-shared-key", psk);
    }
    if let Some(mtu_raw) = query
        .get("mtu")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        let mtu = mtu_raw
            .parse::<u64>()
            .ok()
            .filter(|&value| (576..=65535).contains(&value))
            .ok_or_else(|| anyhow!("WireGuard MTU 参数无效：{mtu_raw}"))?;
        insert_num(&mut proxy, "mtu", mtu);
    }
    if let Some(reserved_raw) = query
        .get("reserved")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        let reserved = parse_wireguard_reserved(reserved_raw)?;
        proxy.insert(
            Value::String("reserved".into()),
            Value::Sequence(
                reserved
                    .into_iter()
                    .map(|byte| Value::Number(serde_yaml::Number::from(byte as u64)))
                    .collect(),
            ),
        );
    }
    if let Some(dns_raw) = query
        .get("dns")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        let servers: Vec<Value> = dns_raw
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| Value::String(value.to_string()))
            .collect();
        if !servers.is_empty() {
            proxy.insert(Value::String("dns".into()), Value::Sequence(servers));
            insert_bool(&mut proxy, "remote-dns-resolve", true);
        }
    }
    if query
        .get("remote-dns-resolve")
        .or_else(|| query.get("remotednsresolve"))
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        insert_bool(&mut proxy, "remote-dns-resolve", true);
    }
    insert_bool(&mut proxy, "udp", true);
    finish(name, "wireguard", server, port, proxy)
}

fn parse_raw_query_lowercase(value: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in value.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_component(k)
            .unwrap_or_else(|| k.to_string())
            .to_ascii_lowercase();
        let val = decode_component(v).unwrap_or_else(|| v.to_string());
        map.insert(key, val);
    }
    map
}

fn parse_wireguard_reserved(raw: &str) -> Result<[u8; 3]> {
    let trimmed = raw.trim().trim_matches(['[', ']']);
    if trimmed.contains(',') {
        let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        if parts.len() != 3 {
            bail!("WireGuard reserved 需为 3 个 0-255 字节或对应 Base64");
        }
        let mut out = [0u8; 3];
        for (slot, part) in out.iter_mut().zip(parts) {
            *slot = part
                .parse::<u8>()
                .map_err(|_| anyhow!("WireGuard reserved 字节无效：{part}"))?;
        }
        return Ok(out);
    }
    use base64::Engine;
    for engine in [
        base64::engine::general_purpose::STANDARD,
        base64::engine::general_purpose::STANDARD_NO_PAD,
        base64::engine::general_purpose::URL_SAFE,
        base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ] {
        if let Ok(bytes) = engine.decode(trimmed) {
            if bytes.len() == 3 {
                return Ok([bytes[0], bytes[1], bytes[2]]);
            }
        }
    }
    bail!("WireGuard reserved 需为 3 个 0-255 字节或 3 字节 Base64")
}

fn apply_tls_query(proxy: &mut Mapping, query: &HashMap<String, String>) {
    if let Some(sni) = query
        .get("sni")
        .or_else(|| query.get("peer"))
        .filter(|value| !value.is_empty())
    {
        insert_str(proxy, "sni", sni);
    }
    if query
        .get("insecure")
        .or_else(|| query.get("allowInsecure"))
        .or_else(|| query.get("allow_insecure"))
        .or_else(|| query.get("skip-cert-verify"))
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    {
        insert_bool(proxy, "skip-cert-verify", true);
    }
    if let Some(alpn) = query.get("alpn").filter(|value| !value.is_empty()) {
        insert_alpn(proxy, alpn);
    }
    if let Some(value) = query.get("fingerprint").filter(|value| !value.is_empty()) {
        insert_str(proxy, "fingerprint", value);
    }
}

fn apply_network(
    proxy: &mut Mapping,
    network: &str,
    host: &str,
    path: &str,
    header_type: &str,
    _tls: bool,
) -> Result<()> {
    let network = network.to_ascii_lowercase();
    let network =
        if matches!(network.as_str(), "" | "tcp") && header_type.eq_ignore_ascii_case("http") {
            "http"
        } else {
            network.as_str()
        };
    match network {
        "" | "tcp" => {}
        "ws" => {
            insert_str(proxy, "network", "ws");
            let mut opts = Mapping::new();
            insert_str(&mut opts, "path", if path.is_empty() { "/" } else { path });
            if !host.is_empty() {
                let mut headers = Mapping::new();
                insert_str(&mut headers, "Host", host);
                opts.insert(Value::String("headers".into()), Value::Mapping(headers));
            }
            proxy.insert(Value::String("ws-opts".into()), Value::Mapping(opts));
        }
        "grpc" => {
            insert_str(proxy, "network", "grpc");
            let mut opts = Mapping::new();
            insert_str(&mut opts, "grpc-service-name", path);
            proxy.insert(Value::String("grpc-opts".into()), Value::Mapping(opts));
        }
        "h2" => {
            insert_str(proxy, "network", "h2");
            let mut opts = Mapping::new();
            insert_str(&mut opts, "path", if path.is_empty() { "/" } else { path });
            if !host.is_empty() {
                let hosts = Value::Sequence(vec![Value::String(host.into())]);
                opts.insert(Value::String("host".into()), hosts);
            }
            proxy.insert(Value::String("h2-opts".into()), Value::Mapping(opts));
        }
        "http" => {
            insert_str(proxy, "network", "http");
            let mut opts = Mapping::new();
            opts.insert(
                Value::String("path".into()),
                Value::Sequence(vec![Value::String(
                    if path.is_empty() { "/" } else { path }.into(),
                )]),
            );
            if !host.is_empty() {
                let mut headers = Mapping::new();
                headers.insert(
                    Value::String("Host".into()),
                    Value::Sequence(vec![Value::String(host.into())]),
                );
                opts.insert(Value::String("headers".into()), Value::Mapping(headers));
            }
            proxy.insert(Value::String("http-opts".into()), Value::Mapping(opts));
        }
        "httpupgrade" => {
            insert_str(proxy, "network", "ws");
            let mut opts = Mapping::new();
            insert_bool(&mut opts, "v2ray-http-upgrade", true);
            insert_str(&mut opts, "path", if path.is_empty() { "/" } else { path });
            if !host.is_empty() {
                let mut headers = Mapping::new();
                insert_str(&mut headers, "Host", host);
                opts.insert(Value::String("headers".into()), Value::Mapping(headers));
            }
            proxy.insert(Value::String("ws-opts".into()), Value::Mapping(opts));
        }
        "xhttp" => {
            insert_str(proxy, "network", "xhttp");
            let mut opts = Mapping::new();
            insert_str(&mut opts, "path", if path.is_empty() { "/" } else { path });
            if !host.is_empty() {
                insert_str(&mut opts, "host", host);
            }
            proxy.insert(Value::String("xhttp-opts".into()), Value::Mapping(opts));
        }
        _ => bail!("不支持的分享链接传输方式：{network}；请使用完整 Mihomo YAML 导入"),
    }
    Ok(())
}

fn base_proxy(protocol: &str, name: &str, server: &str, port: u16) -> Mapping {
    let mut proxy = Mapping::new();
    insert_str(&mut proxy, "name", name);
    insert_str(&mut proxy, "type", protocol);
    insert_str(&mut proxy, "server", server);
    insert_num(&mut proxy, "port", port as u64);
    proxy
}

fn finish(
    name: String,
    protocol: &str,
    server: String,
    port: u16,
    proxy: Mapping,
) -> Result<ParsedProxy> {
    Ok(ParsedProxy {
        name,
        protocol: protocol.to_string(),
        server,
        port,
        proxy: Value::Mapping(proxy),
    })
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

fn insert_alpn(mapping: &mut Mapping, value: &str) {
    let protocols = value
        .split(|ch: char| ch == ',' || ch == '\n')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| Value::String(value.to_string()))
        .collect::<Vec<_>>();
    if !protocols.is_empty() {
        mapping.insert(Value::String("alpn".into()), Value::Sequence(protocols));
    }
}

fn split_fragment(value: &str) -> (&str, &str) {
    value.split_once('#').unwrap_or((value, ""))
}

fn parse_query(value: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(value.as_bytes())
        .into_owned()
        .collect()
}

fn fragment_name(url: &Url) -> String {
    url.fragment()
        .map(|value| decode_component(value).unwrap_or_else(|| value.to_string()))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            url.host_str()
                .map(|host| format!("{} {}", url.scheme().to_ascii_uppercase(), host))
                .unwrap_or_else(|| url.scheme().to_ascii_uppercase())
        })
}

fn decode_component(value: &str) -> Option<String> {
    percent_encoding::percent_decode_str(value)
        .decode_utf8()
        .ok()
        .map(|value| value.into_owned())
}

fn split_host_port(value: &str) -> Result<(String, u16)> {
    let value = value.trim_end_matches('/');
    if let Some(rest) = value.strip_prefix('[') {
        let (host, tail) = rest
            .split_once(']')
            .ok_or_else(|| anyhow!("IPv6 地址格式不正确"))?;
        let port = tail
            .strip_prefix(':')
            .ok_or_else(|| anyhow!("节点缺少端口"))?
            .parse::<u16>()
            .context("节点端口无效")?;
        return Ok((host.to_string(), port));
    }
    let (host, port) = value
        .rsplit_once(':')
        .ok_or_else(|| anyhow!("节点缺少端口"))?;
    Ok((
        host.to_string(),
        port.parse::<u16>().context("节点端口无效")?,
    ))
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeShareExport {
    pub node_id: String,
    pub node_name: String,
    pub protocol: String,
    pub share_link: Option<String>,
    pub yaml: String,
    pub is_chain: bool,
    pub note: Option<String>,
}

pub fn export_node_share_link(node: &crate::models::ManagedNode) -> Result<NodeShareExport> {
    let yaml = serde_yaml::to_string(&node.proxy).context("序列化节点 YAML 失败")?;
    let is_chain = node
        .proxy
        .as_mapping()
        .and_then(|map| map_str(map, "dialer-proxy"))
        .is_some_and(|dialer| !dialer.eq_ignore_ascii_case("DIRECT"));
    if is_chain {
        return Ok(NodeShareExport {
            node_id: node.id.clone(),
            node_name: node.name.clone(),
            protocol: node.protocol.clone(),
            share_link: None,
            yaml,
            is_chain: true,
            note: Some(
                "此节点包含链式前置代理（dialer-proxy），单条分享链接无法携带前置跳配置，建议使用下方完整 YAML 导出。"
                    .into(),
            ),
        });
    }
    let Some(map) = node.proxy.as_mapping() else {
        return Ok(NodeShareExport {
            node_id: node.id.clone(),
            node_name: node.name.clone(),
            protocol: node.protocol.clone(),
            share_link: None,
            yaml,
            is_chain: false,
            note: Some("节点配置不是标准对象，已提供 YAML 导出。".into()),
        });
    };
    let protocol = node.protocol.to_ascii_lowercase();
    let link = match protocol.as_str() {
        "ss" => export_ss(map, &node.name, &node.server, node.port),
        "vmess" => export_vmess(map, &node.name, &node.server, node.port),
        "vless" => export_vless_or_trojan(map, "vless", &node.name, &node.server, node.port),
        "trojan" => export_vless_or_trojan(map, "trojan", &node.name, &node.server, node.port),
        "hysteria2" => export_hysteria2(map, &node.name, &node.server, node.port),
        "tuic" => export_tuic(map, &node.name, &node.server, node.port),
        "socks5" => export_socks_or_http(map, "socks5", &node.name, &node.server, node.port),
        "http" => export_socks_or_http(map, "http", &node.name, &node.server, node.port),
        "wireguard" => export_wireguard(map, &node.name, &node.server, node.port),
        _ => None,
    };
    let note = if protocol == "direct" {
        Some("直连网卡节点绑定本机接口，无通用分享链接，可复制下方完整 YAML 导入或查看。".into())
    } else if link.is_none() {
        Some(format!(
            "{} 协议暂不生成单条分享链接，可复制下方完整 Mihomo YAML 导入。",
            node.protocol
        ))
    } else {
        None
    };
    Ok(NodeShareExport {
        node_id: node.id.clone(),
        node_name: node.name.clone(),
        protocol: node.protocol.clone(),
        share_link: link,
        yaml,
        is_chain: false,
        note,
    })
}

fn map_str<'a>(map: &'a Mapping, key: &str) -> Option<&'a str> {
    map.get(Value::String(key.into()))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn map_bool(map: &Mapping, key: &str) -> bool {
    map.get(Value::String(key.into()))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn map_u64(map: &Mapping, key: &str) -> Option<u64> {
    map.get(Value::String(key.into()))
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()))
}

fn map_str_seq(map: &Mapping, key: &str) -> Vec<String> {
    match map.get(Value::String(key.into())) {
        Some(Value::Sequence(seq)) => seq
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(s)) if !s.trim().is_empty() => vec![s.trim().to_string()],
        _ => Vec::new(),
    }
}

fn format_host_port(server: &str, port: u16) -> String {
    if server.contains(':') && !server.starts_with('[') {
        format!("[{server}]:{port}")
    } else {
        format!("{server}:{port}")
    }
}

fn pct(value: &str) -> String {
    percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC).to_string()
}

fn encode_query(params: &[(&str, String)]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in params {
        if !v.is_empty() {
            ser.append_pair(k, v);
        }
    }
    ser.finish()
}

fn export_ss(map: &Mapping, name: &str, server: &str, port: u16) -> Option<String> {
    use base64::Engine;
    let cipher = map_str(map, "cipher")?;
    let password = map_str(map, "password")?;
    let userinfo = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(format!("{cipher}:{password}").as_bytes());
    let mut query = Vec::new();
    if let Some(plugin) = map_str(map, "plugin") {
        let mut parts = vec![plugin.to_string()];
        if let Some(Value::Mapping(opts)) = map.get(Value::String("plugin-opts".into())) {
            if let Some(mode) = map_str(opts, "mode") {
                if plugin.contains("obfs") {
                    parts.push(format!("obfs={mode}"));
                } else {
                    parts.push(format!("mode={mode}"));
                }
            }
            if map_bool(opts, "tls") {
                parts.push("tls".into());
            }
            if let Some(host) = map_str(opts, "host") {
                if plugin.contains("obfs") {
                    parts.push(format!("obfs-host={host}"));
                } else {
                    parts.push(format!("host={host}"));
                }
            }
            if let Some(path) = map_str(opts, "path") {
                parts.push(format!("path={path}"));
            }
        }
        query.push(("plugin", parts.join(";")));
    }
    let qs = encode_query(&query);
    let qpart = if qs.is_empty() {
        String::new()
    } else {
        format!("?{qs}")
    };
    Some(format!(
        "ss://{userinfo}@{}{qpart}#{}",
        format_host_port(server, port),
        pct(name)
    ))
}

fn export_vmess(map: &Mapping, name: &str, server: &str, port: u16) -> Option<String> {
    use base64::Engine;
    let uuid = map_str(map, "uuid")?;
    let raw_net = map_str(map, "network").unwrap_or("tcp");
    let (host, path, raw_header_type) = extract_transport_fields(map, raw_net);
    let (net, header_type) = if raw_net.eq_ignore_ascii_case("ws")
        && raw_header_type == "httpupgrade"
    {
        ("httpupgrade", "none".to_string())
    } else {
        (raw_net, raw_header_type)
    };
    let tls = map_bool(map, "tls");
    let sni = map_str(map, "servername")
        .or_else(|| map_str(map, "sni"))
        .unwrap_or_default();
    let alpn = map_str_seq(map, "alpn").join(",");
    let obj = serde_json::json!({
        "v": "2",
        "ps": name,
        "add": server,
        "port": port.to_string(),
        "id": uuid,
        "aid": map_u64(map, "alterId").unwrap_or(0).to_string(),
        "scy": map_str(map, "cipher").unwrap_or("auto"),
        "net": net,
        "type": header_type,
        "host": host,
        "path": path,
        "tls": if tls { "tls" } else { "" },
        "sni": sni,
        "alpn": alpn,
        "fp": map_str(map, "client-fingerprint").unwrap_or_default(),
    });
    let encoded =
        base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(&obj).ok()?);
    Some(format!("vmess://{encoded}"))
}

fn extract_transport_fields(map: &Mapping, net: &str) -> (String, String, String) {
    match net.to_ascii_lowercase().as_str() {
        "ws" => {
            if let Some(Value::Mapping(opts)) = map.get(Value::String("ws-opts".into())) {
                let path = map_str(opts, "path").unwrap_or("/").to_string();
                let host = opts
                    .get(Value::String("headers".into()))
                    .and_then(Value::as_mapping)
                    .and_then(|h| map_str(h, "Host").or_else(|| map_str(h, "host")))
                    .unwrap_or_default()
                    .to_string();
                let kind = if map_bool(opts, "v2ray-http-upgrade") {
                    "httpupgrade"
                } else {
                    "none"
                };
                return (host, path, kind.into());
            }
            (String::new(), "/".into(), "none".into())
        }
        "grpc" => {
            let service = map
                .get(Value::String("grpc-opts".into()))
                .and_then(Value::as_mapping)
                .and_then(|opts| map_str(opts, "grpc-service-name"))
                .unwrap_or_default()
                .to_string();
            (String::new(), service, "none".into())
        }
        "h2" => {
            if let Some(Value::Mapping(opts)) = map.get(Value::String("h2-opts".into())) {
                let path = map_str(opts, "path").unwrap_or("/").to_string();
                let host = map_str_seq(opts, "host").into_iter().next().unwrap_or_default();
                return (host, path, "none".into());
            }
            (String::new(), "/".into(), "none".into())
        }
        "http" => {
            if let Some(Value::Mapping(opts)) = map.get(Value::String("http-opts".into())) {
                let path = map_str_seq(opts, "path")
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "/".into());
                let host = opts
                    .get(Value::String("headers".into()))
                    .and_then(Value::as_mapping)
                    .and_then(|h| map_str_seq(h, "Host").into_iter().next())
                    .unwrap_or_default();
                return (host, path, "http".into());
            }
            (String::new(), "/".into(), "http".into())
        }
        "xhttp" => {
            if let Some(Value::Mapping(opts)) = map.get(Value::String("xhttp-opts".into())) {
                let path = map_str(opts, "path").unwrap_or("/").to_string();
                let host = map_str(opts, "host").unwrap_or_default().to_string();
                return (host, path, "none".into());
            }
            (String::new(), "/".into(), "none".into())
        }
        _ => (String::new(), String::new(), "none".into()),
    }
}

fn export_vless_or_trojan(
    map: &Mapping,
    protocol: &str,
    name: &str,
    server: &str,
    port: u16,
) -> Option<String> {
    let cred = if protocol == "vless" {
        map_str(map, "uuid")?
    } else {
        map_str(map, "password")?
    };
    let mut params: Vec<(&str, String)> = Vec::new();
    let net = map_str(map, "network").unwrap_or("tcp");
    let (host, path, header_type) = extract_transport_fields(map, net);
    let effective_net = if net == "ws" && header_type == "httpupgrade" {
        "httpupgrade"
    } else {
        net
    };
    if protocol == "vless" {
        params.push(("encryption", "none".into()));
    }
    params.push(("type", effective_net.to_string()));
    if !host.is_empty() {
        params.push(("host", host));
    }
    if !path.is_empty() {
        if effective_net == "grpc" {
            params.push(("serviceName", path));
        } else {
            params.push(("path", path));
        }
    }
    if effective_net == "xhttp" {
        if let Some(mode) = map
            .get(Value::String("xhttp-opts".into()))
            .and_then(Value::as_mapping)
            .and_then(|o| map_str(o, "mode"))
        {
            params.push(("mode", mode.to_string()));
        }
    }
    let reality = map
        .get(Value::String("reality-opts".into()))
        .and_then(Value::as_mapping);
    let tls = map_bool(map, "tls") || protocol == "trojan";
    if let Some(reality_map) = reality.filter(|m| !m.is_empty()) {
        params.push(("security", "reality".into()));
        if let Some(pbk) = map_str(reality_map, "public-key") {
            params.push(("pbk", pbk.to_string()));
        }
        if let Some(sid) = map_str(reality_map, "short-id") {
            params.push(("sid", sid.to_string()));
        }
    } else if tls {
        params.push(("security", "tls".into()));
    } else {
        params.push(("security", "none".into()));
    }
    if let Some(sni) = map_str(map, "servername").or_else(|| map_str(map, "sni")) {
        params.push(("sni", sni.to_string()));
    }
    if let Some(fp) = map_str(map, "client-fingerprint") {
        params.push(("fp", fp.to_string()));
    }
    if let Some(flow) = map_str(map, "flow") {
        params.push(("flow", flow.to_string()));
    }
    let alpn = map_str_seq(map, "alpn");
    if !alpn.is_empty() {
        params.push(("alpn", alpn.join(",")));
    }
    if map_bool(map, "skip-cert-verify") {
        params.push(("allowInsecure", "1".into()));
    }
    if let Some(pe) = map_str(map, "packet-encoding") {
        params.push(("packetEncoding", pe.to_string()));
    }
    let qs = encode_query(&params);
    Some(format!(
        "{protocol}://{}@{}?{qs}#{}",
        pct(cred),
        format_host_port(server, port),
        pct(name)
    ))
}

fn export_hysteria2(map: &Mapping, name: &str, server: &str, port: u16) -> Option<String> {
    let password = map_str(map, "password")?;
    let mut params: Vec<(&str, String)> = Vec::new();
    if let Some(sni) = map_str(map, "sni") {
        params.push(("sni", sni.to_string()));
    }
    if map_bool(map, "skip-cert-verify") {
        params.push(("insecure", "1".into()));
    }
    if let Some(obfs) = map_str(map, "obfs") {
        params.push(("obfs", obfs.to_string()));
        if let Some(obfs_pw) = map_str(map, "obfs-password") {
            params.push(("obfs-password", obfs_pw.to_string()));
        }
    }
    if let Some(ports) = map_str(map, "ports") {
        params.push(("mport", ports.to_string()));
    }
    if let Some(up) = map_str(map, "up") {
        params.push(("up", up.to_string()));
    }
    if let Some(down) = map_str(map, "down") {
        params.push(("down", down.to_string()));
    }
    let alpn = map_str_seq(map, "alpn");
    if !alpn.is_empty() {
        params.push(("alpn", alpn.join(",")));
    }
    if let Some(fp) = map_str(map, "fingerprint") {
        params.push(("fingerprint", fp.to_string()));
    }
    let qs = encode_query(&params);
    let qpart = if qs.is_empty() {
        String::new()
    } else {
        format!("?{qs}")
    };
    Some(format!(
        "hysteria2://{}@{}{qpart}#{}",
        pct(password),
        format_host_port(server, port),
        pct(name)
    ))
}

fn export_tuic(map: &Mapping, name: &str, server: &str, port: u16) -> Option<String> {
    let uuid = map_str(map, "uuid")?;
    let password = map_str(map, "password")?;
    let mut params: Vec<(&str, String)> = Vec::new();
    if let Some(sni) = map_str(map, "sni") {
        params.push(("sni", sni.to_string()));
    }
    if let Some(cc) = map_str(map, "congestion-controller") {
        params.push(("congestion_control", cc.to_string()));
    }
    if let Some(mode) = map_str(map, "udp-relay-mode") {
        params.push(("udp_relay_mode", mode.to_string()));
    }
    if map_bool(map, "reduce-rtt") {
        params.push(("reduce_rtt", "1".into()));
    }
    if map_bool(map, "skip-cert-verify") {
        params.push(("allow_insecure", "1".into()));
    }
    let alpn = map_str_seq(map, "alpn");
    if !alpn.is_empty() {
        params.push(("alpn", alpn.join(",")));
    }
    if let Some(fp) = map_str(map, "fingerprint") {
        params.push(("fingerprint", fp.to_string()));
    }
    let qs = encode_query(&params);
    let qpart = if qs.is_empty() {
        String::new()
    } else {
        format!("?{qs}")
    };
    Some(format!(
        "tuic://{}:{}@{}{qpart}#{}",
        pct(uuid),
        pct(password),
        format_host_port(server, port),
        pct(name)
    ))
}

fn export_socks_or_http(
    map: &Mapping,
    protocol: &str,
    name: &str,
    server: &str,
    port: u16,
) -> Option<String> {
    let tls = map_bool(map, "tls");
    let scheme = if protocol == "http" && tls {
        "https"
    } else {
        protocol
    };
    let user = map_str(map, "username");
    let pass = map_str(map, "password");
    let auth = match (user, pass) {
        (Some(u), Some(p)) => format!("{}:{}@", pct(u), pct(p)),
        (Some(u), None) => format!("{}@", pct(u)),
        (None, Some(p)) => format!(":{}@", pct(p)),
        (None, None) => String::new(),
    };
    let mut params: Vec<(&str, String)> = Vec::new();
    if protocol == "socks5" && tls {
        params.push(("tls", "1".into()));
    }
    if let Some(sni) = map_str(map, "sni") {
        params.push(("sni", sni.to_string()));
    }
    if map_bool(map, "skip-cert-verify") {
        params.push(("allowInsecure", "1".into()));
    }
    let alpn = map_str_seq(map, "alpn");
    if !alpn.is_empty() {
        params.push(("alpn", alpn.join(",")));
    }
    if let Some(fp) = map_str(map, "fingerprint") {
        params.push(("fingerprint", fp.to_string()));
    }
    let qs = encode_query(&params);
    let qpart = if qs.is_empty() {
        String::new()
    } else {
        format!("?{qs}")
    };
    Some(format!(
        "{scheme}://{auth}{}{qpart}#{}",
        format_host_port(server, port),
        pct(name)
    ))
}

fn export_wireguard(map: &Mapping, name: &str, server: &str, port: u16) -> Option<String> {
    let private_key = map_str(map, "private-key")?;
    let public_key = map_str(map, "public-key")?;
    let mut addrs = Vec::new();
    if let Some(ip) = map_str(map, "ip") {
        addrs.push(if ip.contains('/') {
            ip.to_string()
        } else {
            format!("{ip}/32")
        });
    }
    if let Some(ip6) = map_str(map, "ipv6") {
        addrs.push(if ip6.contains('/') {
            ip6.to_string()
        } else {
            format!("{ip6}/128")
        });
    }
    if addrs.is_empty() {
        return None;
    }
    let mut pairs = vec![
        format!("publickey={}", pct(public_key)),
        format!("address={}", pct(&addrs.join(","))),
    ];
    if let Some(psk) = map_str(map, "pre-shared-key") {
        pairs.push(format!("presharedkey={}", pct(psk)));
    }
    if let Some(mtu) = map_u64(map, "mtu") {
        pairs.push(format!("mtu={mtu}"));
    }
    match map.get(Value::String("reserved".into())) {
        Some(Value::Sequence(seq)) => {
            let nums: Vec<String> = seq
                .iter()
                .filter_map(Value::as_u64)
                .map(|n| n.to_string())
                .collect();
            if nums.len() == 3 {
                pairs.push(format!("reserved={}", nums.join(",")));
            }
        }
        Some(Value::String(raw)) if !raw.trim().is_empty() => {
            pairs.push(format!("reserved={}", pct(raw.trim())));
        }
        _ => {}
    }
    let dns = map_str_seq(map, "dns");
    if !dns.is_empty() {
        pairs.push(format!("dns={}", pct(&dns.join(","))));
    }
    if map_bool(map, "remote-dns-resolve") {
        pairs.push("remote-dns-resolve=1".into());
    }
    Some(format!(
        "wireguard://{}@{}?{}#{}",
        pct(private_key),
        format_host_port(server, port),
        pairs.join("&"),
        pct(name)
    ))
}
