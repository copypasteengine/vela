use crate::model::Route;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_yaml::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
#[derive(Deserialize)]
struct Archive {
    schema: u32,
    config: Config,
    #[serde(default)]
    attachments: BTreeMap<String, String>,
}
#[derive(Deserialize)]
struct Config {
    version: u32,
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    id: String,
    name: String,
    proxy: Value,
}
#[derive(Serialize, Clone)]
pub struct RouteChoice {
    pub id: String,
    pub name: String,
}
pub struct Import {
    archive: Archive,
}
impl Import {
    pub fn decrypt(bytes: &[u8], password: &str) -> Result<Self> {
        let archive: Archive = vela_backup_codec::decrypt(bytes, password)?;
        ensure!(
            archive.schema == 1 && archive.config.version <= 4,
            "备份版本不兼容"
        );
        let mut ids = HashSet::new();
        for n in &archive.config.nodes {
            ensure!(ids.insert(&n.id), "节点 ID 重复");
            ensure!(
                n.proxy["name"].as_str() == Some(&n.name),
                "节点名称与参数不一致"
            );
        }
        vela_runtime::routes::validate(
            archive
                .config
                .nodes
                .iter()
                .map(|n| (n.name.as_str(), n.proxy["dialer-proxy"].as_str())),
        )
        .map_err(anyhow::Error::msg)?;
        Ok(Self { archive })
    }
    pub fn choices(&self) -> Vec<RouteChoice> {
        self.archive
            .config
            .nodes
            .iter()
            .map(|n| RouteChoice {
                id: n.id.clone(),
                name: n.name.clone(),
            })
            .collect()
    }
    pub fn select(&self, id: &str) -> Result<Route> {
        let nodes = &self.archive.config.nodes;
        let selected = nodes
            .iter()
            .find(|n| n.id == id)
            .context("所选节点不存在")?;
        let mut proxies = vec![];
        let mut seen = HashSet::new();
        let mut current = selected;
        loop {
            ensure!(seen.insert(&current.name), "前置链路循环");
            let mut proxy = current.proxy.clone();
            inline_files(&mut proxy, &self.archive.attachments)?;
            proxies.push(proxy);
            match current.proxy["dialer-proxy"]
                .as_str()
                .filter(|s| !s.is_empty() && *s != "DIRECT")
            {
                Some(name) => {
                    current = nodes
                        .iter()
                        .find(|n| n.name == name)
                        .context("前置链路不完整")?
                }
                None => break,
            }
        }
        let route = Route {
            id: uuid::Uuid::new_v4().to_string(),
            name: selected.name.clone(),
            source: "Vela 加密备份的独立副本".into(),
            selected: selected.name.clone(),
            proxies,
            attachments: BTreeMap::new(),
        };
        validate(&route)?;
        Ok(route)
    }
}
fn inline_files(value: &mut Value, attachments: &BTreeMap<String, String>) -> Result<()> {
    match value {
        Value::Mapping(map) => {
            for (key, value) in map {
                if matches!(key.as_str(), Some("certificate" | "private-key" | "ca")) {
                    fn field(value: &mut Value, a: &BTreeMap<String, String>) -> Result<()> {
                        if let Value::String(s) = value {
                            if let Some(id) = s
                                .strip_prefix("$vela-file:")
                                .or_else(|| s.strip_prefix("$pinroute-file:"))
                            {
                                ensure!(
                                    id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()),
                                    "附件标识无效"
                                );
                                let data = STANDARD.decode(a.get(id).context("缺少线路附件")?)?;
                                ensure!(
                                    data.len() <= 4 * 1024 * 1024
                                        && format!("{:x}", Sha256::digest(&data)) == id,
                                    "附件校验失败"
                                );
                                *s = String::from_utf8(data).context("证书必须是 UTF-8 文本")?;
                            } else {
                                let inline = s.contains('\n')
                                    || s.starts_with("-----BEGIN")
                                    || STANDARD.decode(s.as_bytes()).is_ok_and(|b| b.len() == 32);
                                ensure!(
                                    inline
                                        || (!s.contains(['/', '\\'])
                                            && ![".pem", ".key", ".crt", ".cer"]
                                                .iter()
                                                .any(|e| s.ends_with(e))),
                                    "线路引用了未打包文件，请在 Vela 中包含附件后重新导出"
                                );
                            }
                        } else if let Value::Sequence(list) = value {
                            for v in list {
                                field(v, a)?;
                            }
                        }
                        Ok(())
                    }
                    field(value, attachments)?;
                } else {
                    inline_files(value, attachments)?;
                }
            }
        }
        Value::Sequence(list) => {
            for v in list {
                inline_files(v, attachments)?;
            }
        }
        _ => {}
    }
    Ok(())
}
pub fn manual(name: &str, endpoint: &str, username: &str, password: &str) -> Result<Route> {
    let url = url::Url::parse(endpoint).context("请输入 http:// 或 socks5:// 地址及端口")?;
    ensure!(
        matches!(url.scheme(), "http" | "https" | "socks5"),
        "仅支持 HTTP、HTTPS 和 SOCKS5"
    );
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && matches!(url.path(), "" | "/"),
        "用户名和密码请填写在独立字段，地址不能含路径或参数"
    );
    let host = url.host_str().context("缺少服务器地址")?;
    let port = url.port_or_known_default().context("请指定端口")?;
    ensure!(
        port > 0 && !name.trim().is_empty() && name.len() <= 160,
        "名称或端口无效"
    );
    let selected = format!("route-{}", uuid::Uuid::new_v4());
    let mut node = serde_json::json!({"name":selected,"type":if url.scheme()=="socks5"{"socks5"}else{"http"},"server":host.trim_matches(['[',']']),"port":port,"udp":false});
    if url.scheme() == "https" {
        node["tls"] = true.into();
    }
    if !username.is_empty() {
        node["username"] = username.into();
    }
    if !password.is_empty() {
        node["password"] = password.into();
    }
    Ok(Route {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.trim().into(),
        source: "手动添加".into(),
        selected,
        proxies: vec![serde_yaml::to_value(node)?],
        attachments: BTreeMap::new(),
    })
}
pub fn validate(route: &Route) -> Result<()> {
    uuid::Uuid::parse_str(&route.id)?;
    ensure!(
        !route.proxies.is_empty() && route.proxies.len() <= 128,
        "线路链路过长或为空"
    );
    ensure!(
        route
            .proxies
            .iter()
            .any(|p| p["name"].as_str() == Some(&route.selected)),
        "所选出口不存在"
    );
    for p in &route.proxies {
        let name = p["name"].as_str().context("缺少节点名")?;
        ensure!(
            !matches!(name, "DIRECT" | "REJECT" | "GLOBAL" | "REJECT-DROP"),
            "节点名使用了保留字"
        );
        ensure!(
            p["type"]
                .as_str()
                .is_some_and(|s| !matches!(s, "direct" | "reject" | "dns")),
            "不能使用直连或内置节点作为出口"
        );
        ensure!(
            p["server"].as_str().is_some_and(|s| !s.is_empty())
                && p["port"].as_u64().is_some_and(|p| p > 0 && p <= 65535),
            "节点服务器或端口无效"
        );
        if p["dialer-proxy"].is_string() && p["dialer-proxy"].as_str() == Some("GLOBAL") {
            bail!("不支持全局策略引用");
        }
        let mut copy = p.clone();
        inline_files(&mut copy, &BTreeMap::new())?;
    }
    vela_runtime::routes::validate(
        route
            .proxies
            .iter()
            .map(|p| (p["name"].as_str().unwrap_or(""), p["dialer-proxy"].as_str())),
    )
    .map_err(anyhow::Error::msg)
}
pub fn gateway_config(route: &Route, port: u16, controller: u16, secret: &str) -> Result<String> {
    validate(route)?;
    ensure!(
        port != 0 && controller != 0 && port != controller,
        "监听端口冲突"
    );
    // No user/subscription rules, automatic groups, LAN listener or DIRECT fallback.
    Ok(serde_yaml::to_string(&serde_json::json!({
        "mixed-port":port,"bind-address":"127.0.0.1","allow-lan":false,"mode":"rule","ipv6":false,
        "external-controller":format!("127.0.0.1:{controller}"),"secret":secret,"log-level":"warning",
        "proxies":route.proxies,"rules":[format!("MATCH,{}",route.selected)],
        "profile":{"store-selected":false},"tun":{"enable":false},
        "dns":{"enable":true,"ipv6":false,"respect-rules":true,"enhanced-mode":"fake-ip","default-nameserver":["1.1.1.1"],"proxy-server-nameserver":["1.1.1.1"],"nameserver":["https://1.1.1.1/dns-query"]}
    }))?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn import_only_selected_transitive_dependencies() {
        let value = serde_json::json!({"schema":1,"config":{"version":4,"nodes":[
   {"id":"exit","name":"Exit","proxy":{"name":"Exit","type":"http","server":"x","port":80,"dialer-proxy":"Entry"}},
   {"id":"entry","name":"Entry","proxy":{"name":"Entry","type":"socks5","server":"y","port":1080}},
   {"id":"other","name":"Other","proxy":{"name":"Other","type":"http","server":"z","port":80}}],"rules":["MATCH,DIRECT"],"proxyPort":12345}});
        let bytes = vela_backup_codec::encrypt(&value, "password123").unwrap();
        let import = Import::decrypt(&bytes, "password123").unwrap();
        let route = import.select("exit").unwrap();
        assert_eq!(route.proxies.len(), 2);
        let config: Value =
            serde_yaml::from_str(&gateway_config(&route, 1234, 1235, "secret").unwrap()).unwrap();
        assert_eq!(config["rules"][0].as_str(), Some("MATCH,Exit"));
        assert_eq!(config["allow-lan"].as_bool(), Some(false));
    }
    #[test]
    fn rejects_credentials_in_url_and_missing_port() {
        assert!(manual("x", "socks5://host", "", "").is_err());
        assert!(manual("x", "http://user:pass@host", "", "").is_err());
    }
    #[test]
    fn missing_and_cyclic_routes_rejected() {
        let mut r = manual("x", "http://host:1234", "", "").unwrap();
        r.proxies[0]["dialer-proxy"] = "missing".into();
        assert!(validate(&r).is_err());
        r.proxies[0]["dialer-proxy"] = r.selected.clone().into();
        assert!(validate(&r).is_err());
    }
    #[test]
    fn external_files_and_bad_attachments_rejected() {
        let mut p: Value = serde_yaml::from_str("ca: /etc/private.pem").unwrap();
        assert!(inline_files(&mut p, &BTreeMap::new()).is_err());
    }
}
