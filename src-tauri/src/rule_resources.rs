//! Validated, portable snapshots. Mihomo receives only inline providers: it never
//! downloads an unreviewed resource or opens a subscription-supplied file path.
use crate::models::{MatchType, RouteRule, RuleTarget, TargetKind};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_yaml::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    time::Duration,
};

static CACHE_OPERATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const MAX_RESOURCE: usize = 12 * 1024 * 1024;
const MAX_ENTRIES: usize = 200_000;
pub const GEOSITE_URL: &str =
    "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Behavior {
    Domain,
    Ipcidr,
    Classical,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resource {
    pub name: String,
    pub behavior: Behavior,
    pub payload: Vec<String>,
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}
impl Resource {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.format
                .as_deref()
                .is_none_or(|f| matches!(f, "yaml" | "text" | "mrs" | "auto")),
            "规则资源格式无效"
        );
        ensure!(
            !self.name.is_empty() && self.name.len() <= 160,
            "规则集名称需为 1–160 字节"
        );
        ensure!(
            !self.payload.is_empty() && self.payload.len() <= MAX_ENTRIES,
            "规则集为空或超过 200000 条"
        );
        ensure!(
            self.payload.iter().map(String::len).sum::<usize>() <= MAX_RESOURCE,
            "规则集超过 12 MB"
        );
        for (index, line) in self.payload.iter().enumerate() {
            let valid = match self.behavior {
                Behavior::Domain => {
                    let domain = line
                        .trim_start_matches("+.")
                        .trim_start_matches("*.")
                        .trim_start_matches('.');
                    !domain.is_empty()
                        && line.len() <= 253
                        && domain.split('.').all(|label| {
                            !label.is_empty()
                                && (label == "*"
                                    || label.bytes().all(|b| {
                                        b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
                                    }))
                        })
                }
                Behavior::Ipcidr => line.parse::<ipnet::IpNet>().is_ok(),
                Behavior::Classical => validate_classical(line),
            };
            ensure!(
                valid,
                "规则集“{}”第 {} 条格式无效或包含不支持的类型",
                self.name,
                index + 1
            );
        }
        Ok(())
    }
    pub fn needs_geoip(&self) -> bool {
        matches!(self.behavior, Behavior::Classical)
            && self.payload.iter().any(|line| line.starts_with("GEOIP,"))
    }
    pub fn needs_process(&self) -> bool {
        matches!(self.behavior, Behavior::Classical)
            && self
                .payload
                .iter()
                .any(|line| line.starts_with("PROCESS-NAME,") || line.starts_with("PROCESS-PATH,"))
    }
}
fn validate_classical(line: &str) -> bool {
    let Some((kind, value)) = line.split_once(',') else {
        return false;
    };
    let Some(match_type) = (match kind {
        "DOMAIN" => Some(MatchType::Domain),
        "DOMAIN-SUFFIX" => Some(MatchType::DomainSuffix),
        "DOMAIN-KEYWORD" => Some(MatchType::DomainKeyword),
        "DOMAIN-REGEX" => Some(MatchType::DomainRegex),
        "IP-CIDR" => Some(MatchType::IpCidr),
        "IP-CIDR6" => Some(MatchType::IpCidr6),
        "SRC-IP-CIDR" => Some(MatchType::SrcIpCidr),
        "GEOIP" => Some(MatchType::GeoIp),
        "PROCESS-NAME" => Some(MatchType::ProcessName),
        "PROCESS-PATH" => Some(MatchType::ProcessPath),
        "DST-PORT" => Some(MatchType::DstPort),
        "IN-NAME" => Some(MatchType::InName),
        "IN-PORT" => Some(MatchType::InPort),
        "NETWORK" => Some(MatchType::Network),
        _ => None,
    }) else {
        return false;
    };
    let (value, no_resolve) = if match_type.supports_resolution() {
        value
            .strip_suffix(",no-resolve")
            .map(|v| (v, true))
            .unwrap_or((value, false))
    } else {
        (value, false)
    };
    if matches!(match_type, MatchType::Domain | MatchType::DomainSuffix) {
        return !value.is_empty()
            && value.len() <= 253
            && value.split('.').all(|label| {
                !label.is_empty()
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            });
    }
    RouteRule {
        id: "resource-check".into(),
        match_type,
        value: value.into(),
        target: RuleTarget {
            kind: TargetKind::Direct,
            value: None,
        },
        outbound_interface: None,
        enabled: true,
        no_resolve: Some(no_resolve),
        subscription_id: None,
    }
    .validate()
    .is_ok()
}
pub fn key(match_type: MatchType, value: &str) -> Option<String> {
    match match_type {
        MatchType::GeoSite => Some(format!("geosite-{}", value.to_ascii_lowercase())),
        MatchType::RuleSet => Some(value.into()),
        _ => None,
    }
}
pub fn provider_id(source: &str, name: &str) -> String {
    format!(
        "rs-{}",
        &format!("{:x}", Sha256::digest(format!("{source}\0{name}")))[..20]
    )
}

#[derive(Clone, Copy)]
struct ResourceBudget {
    resources: usize,
    entries: usize,
    bytes: usize,
    json_bytes: usize,
}
impl Default for ResourceBudget {
    fn default() -> Self {
        Self { resources: 0, entries: 0, bytes: 0, json_bytes: 2 }
    }
}
impl ResourceBudget {
    fn check_payload(&self, entries: usize, bytes: usize) -> Result<()> {
        ensure!(
            self.entries + entries <= 500_000 && self.bytes + bytes <= 6 * 1024 * 1024,
            "规则资源合计超过 500000 条或 6 MB，请减少重复的大型分类"
        );
        Ok(())
    }

    fn add(&mut self, id: &str, resource: &Resource) -> Result<()> {
        ensure!(self.resources < 128, "规则资源超过 128 个");
        let bytes = resource.payload.iter().map(String::len).sum();
        self.check_payload(resource.payload.len(), bytes)?;
        // Include the map key, colon, and inter-entry comma, without serializing
        // all previously accepted payloads again for every provider.
        let json_bytes = self.json_bytes + serde_json::to_vec(id)?.len() + 1
            + serde_json::to_vec(resource)?.len() + usize::from(self.resources > 0);
        ensure!(
            json_bytes <= 6 * 1024 * 1024,
            "规则资源合计超过 500000 条或 6 MB，请减少重复的大型分类"
        );
        self.resources += 1;
        self.entries += resource.payload.len();
        self.bytes += bytes;
        self.json_bytes = json_bytes;
        Ok(())
    }
}

pub fn validate_all(resources: &BTreeMap<String, Resource>) -> Result<()> {
    ensure!(resources.len() <= 128, "规则资源超过 128 个");
    let mut budget = ResourceBudget::default();
    for (id, resource) in resources {
        ensure!(
            id.len() <= 192
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.@!".contains(&b)),
            "规则资源标识无效"
        );
        resource.validate()?;
        budget.add(id, resource)?;
    }
    Ok(())
}
pub fn attach(root: &mut serde_yaml::Mapping, state: &crate::models::StoredState) -> Result<()> {
    validate_all(&state.rule_resources)?;
    let paused = state.rule_pause_reasons_with_geo(state.geoip_unavailable);
    let mut providers = serde_yaml::Mapping::new();
    for rule in &state.rules {
        if paused.contains_key(&rule.id) {
            continue;
        }
        if let Some(key) = key(rule.match_type, &rule.value) {
            let resource = state
                .rule_resources
                .get(&key)
                .context("规则资源缺失，请重新导入订阅或刷新资源")?;
            providers.insert(Value::String(key), serde_yaml::to_value(serde_json::json!({"type":"inline", "behavior":resource.behavior, "payload":resource.payload}))?);
        }
    }
    if !providers.is_empty() {
        root.insert(
            Value::String("rule-providers".into()),
            Value::Mapping(providers),
        );
    }
    Ok(())
}
#[derive(Serialize, Deserialize)]
struct Cache {
    digest: String,
    etag: Option<String>,
    modified: Option<String>,
}
async fn fetch_checked(
    url: &str,
    dir: &Path,
    port: Option<u16>,
    limit: usize,
    validate: impl Fn(&[u8]) -> Result<()>,
) -> Result<Vec<u8>> {
    let _cache = CACHE_OPERATION.lock().await;
    let parsed = url::Url::parse(url).context("资源网址无效")?;
    ensure!(
        matches!(parsed.scheme(), "http" | "https"),
        "资源仅支持 HTTP / HTTPS，禁止读取本地路径"
    );
    let key = format!("{:x}", Sha256::digest(url));
    let root = dir.join("resources/cache");
    let metadata = root.join(format!("{key}.json"));
    let body_path = root.join(format!("{key}.body"));
    let cached = if tokio::fs::metadata(&metadata)
        .await
        .is_ok_and(|m| m.len() <= 4096)
        && tokio::fs::metadata(&body_path)
            .await
            .is_ok_and(|m| m.len() <= limit as u64)
    {
        match (
            tokio::fs::read(&metadata).await,
            tokio::fs::read(&body_path).await,
        ) {
            (Ok(meta), Ok(bytes)) => serde_json::from_slice::<Cache>(&meta)
                .ok()
                .filter(|c| c.digest == format!("{:x}", Sha256::digest(&bytes)))
                .map(|c| (c, bytes)),
            _ => None,
        }
    } else {
        None
    };
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .user_agent(crate::subscription::USER_AGENT)
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::limited(5));
    if let Some(port) = port {
        builder = builder.proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))?);
    }
    let mut request = builder.build()?.get(parsed);
    if let Some((cache, _)) = &cached {
        if let Some(tag) = &cache.etag {
            request = request.header("If-None-Match", tag);
        }
        if let Some(modified) = &cache.modified {
            request = request.header("If-Modified-Since", modified);
        }
    }
    let response = request
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("资源下载失败，请检查网络或资源地址；原有配置已保留"))?;
    if response.status().as_u16() == 304 {
        let (_, bytes) = cached.context("资源返回 304，但没有可验证的本地缓存")?;
        validate(&bytes)?;
        return Ok(bytes);
    }
    // The validated disk cache remains available if the replacement fails.
    // Release its body before buffering a new, potentially 128 MiB database.
    drop(cached);
    ensure!(
        response.status().is_success(),
        "资源服务器返回 HTTP {}；原有配置已保留",
        response.status()
    );
    let etag = response
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let modified = response
        .headers()
        .get("last-modified")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let bytes = crate::http::limited_body(response, limit).await?;
    validate(&bytes)?;
    crate::storage::atomic_write(&body_path, &bytes).await?;
    crate::storage::atomic_write(
        &metadata,
        &serde_json::to_vec(&Cache {
            digest: format!("{:x}", Sha256::digest(&bytes)),
            etag,
            modified,
        })?,
    )
    .await?;
    prune_cache(&root, false).await?;
    Ok(bytes)
}
fn payload(bytes: &[u8], format: &str) -> Result<Vec<String>> {
    match format {
        "yaml" => {
            let value: Value = serde_yaml::from_slice(bytes).context("资源不是有效 YAML")?;
            value
                .get("payload")
                .and_then(Value::as_sequence)
                .context("规则资源缺少 payload 列表")?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .context("payload 必须包含字符串")
                })
                .collect()
        }
        "text" => Ok(std::str::from_utf8(bytes)?
            .lines()
            .map(str::trim)
            .filter(|v| !v.is_empty() && !v.starts_with('#') && !v.starts_with("//"))
            .map(str::to_owned)
            .collect()),
        _ => bail!("规则资源格式需为 yaml / text / mrs"),
    }
}
fn resource_payload(bytes: &[u8], format: &str, behavior: &Behavior) -> Result<Vec<String>> {
    if format == "mrs" || (format == "auto" && bytes.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])) {
        crate::mrs::decode(bytes, behavior)
    } else if format == "auto" {
        payload(bytes, "yaml").or_else(|_| payload(bytes, "text"))
    } else {
        payload(bytes, format)
    }
}
fn field<'a>(value: &'a Value, name: &str, default: &'a str) -> Result<&'a str> {
    match value.get(name) {
        Some(v) => v.as_str().context("资源声明字段类型无效"),
        None => Ok(default),
    }
}
async fn load_provider(
    name: &str,
    declaration: &Value,
    dir: &Path,
    port: Option<u16>,
) -> Result<Resource> {
    let behavior = match field(declaration, "behavior", "")? {
        "domain" => Behavior::Domain,
        "ipcidr" => Behavior::Ipcidr,
        "classical" => Behavior::Classical,
        _ => bail!("规则集“{name}”需要 domain / ipcidr / classical 类型"),
    };
    let mut resource = Resource {
        name: name.into(),
        behavior,
        payload: Vec::new(),
        url: None,
        format: None,
        updated_at: chrono::Utc::now(),
    };
    match field(declaration, "type", "http")? {
        "inline" => {
            resource.payload = declaration
                .get("payload")
                .and_then(Value::as_sequence)
                .context("inline 规则集缺少 payload")?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .context("规则集条目需为字符串")
                })
                .collect::<Result<_>>()?;
        }
        "http" => {
            let url = field(declaration, "url", "")?;
            let format = field(declaration, "format", "yaml")?;
            let bytes = fetch_checked(url, dir, port, MAX_RESOURCE, |bytes| {
                let mut candidate = resource.clone();
                candidate.payload = resource_payload(bytes, format, &resource.behavior)?;
                candidate.validate()
            })
            .await?;
            resource.payload = resource_payload(&bytes, format, &resource.behavior)?;
            resource.format = Some(format.into());
            resource.url = Some(url.into());
        }
        _ => bail!("规则集“{name}”仅支持 http / inline；不会读取订阅中的本地文件路径"),
    }
    resource.validate()?;
    Ok(resource)
}

pub async fn resolve(
    input: &str,
    source: &str,
    dir: &Path,
    port: Option<u16>,
    import_rules: bool,
) -> Result<crate::subscription::ParsedSubscription> {
    tokio::time::timeout(
        Duration::from_secs(180),
        resolve_inner(input, source, dir, port, import_rules),
    )
    .await
    .context("订阅资源下载总计超过 180 秒；原有配置已保留")?
}
async fn resolve_inner(
    input: &str,
    source: &str,
    dir: &Path,
    port: Option<u16>,
    import_rules: bool,
) -> Result<crate::subscription::ParsedSubscription> {
    ensure!(
        input.len() <= MAX_RESOURCE,
        "订阅内容超过 12 MiB，请拆分订阅"
    );
    // Reuse the subscription decoder, including base64-wrapped YAML.
    let normalized = crate::subscription::decoded_clash(input);
    let mut value: Value = match serde_yaml::from_str(&normalized) {
        Ok(v @ Value::Mapping(_)) => v,
        _ => return crate::subscription::parse_subscription_bundle(input),
    };
    // Validate the original response before adding expanded fields. An HTTP
    // 200 error object must never become a valid empty subscription by gaining
    // an injected `rules: []`, nor may a mistyped field silently lose data.
    crate::subscription::validate_clash_mapping(value.as_mapping().unwrap())?;
    let mut notes = Vec::new();
    if let Some(providers) = value.get("proxy-providers") {
        let providers = providers
            .as_mapping()
            .context("proxy-providers 必须是映射")?;
        ensure!(providers.len() <= 32, "节点资源超过 32 个");
        let mut proxies = value
            .get("proxies")
            .and_then(Value::as_sequence)
            .cloned()
            .unwrap_or_default();
        let mut proxy_bytes = proxies
            .iter()
            .try_fold(0usize, |total, node| -> Result<usize> {
                Ok(total + serde_json::to_vec(node)?.len())
            })?;
        ensure!(
            proxy_bytes <= MAX_RESOURCE,
            "节点配置展开后超过 12 MiB，请拆分订阅"
        );
        for (name, definition) in providers {
            let name = name.as_str().context("节点资源名称无效")?;
            let entries = match field(definition, "type", "http")? {
                "inline" => definition
                    .get("payload")
                    .and_then(Value::as_sequence)
                    .cloned()
                    .context("inline 节点资源缺少 payload")?,
                "http" => {
                    let bytes = fetch_checked(
                        field(definition, "url", "")?,
                        dir,
                        port,
                        MAX_RESOURCE,
                        |bytes| provider_nodes(bytes).map(|_| ()),
                    )
                    .await?;
                    provider_nodes(&bytes)?
                }
                _ => bail!("节点资源“{name}”仅支持 http / inline，禁止读取本地文件"),
            };
            let include = definition
                .get("filter")
                .map(|v| -> Result<_> {
                    Ok(regex::Regex::new(v.as_str().context("filter 需为字符串")?)?)
                })
                .transpose()
                .context("节点资源 filter 正则无效")?;
            let exclude = definition
                .get("exclude-filter")
                .map(|v| -> Result<_> {
                    Ok(regex::Regex::new(
                        v.as_str().context("exclude-filter 需为字符串")?,
                    )?)
                })
                .transpose()
                .context("节点资源 exclude-filter 正则无效")?;
            let exclude_types = field(definition, "exclude-type", "")?
                .split('|')
                .collect::<HashSet<_>>();
            let before = proxies.len();
            for mut entry in entries {
                let n = entry
                    .get("name")
                    .and_then(Value::as_str)
                    .context("资源节点缺少名称")?;
                let t = entry.get("type").and_then(Value::as_str).unwrap_or("");
                if include.as_ref().is_some_and(|r| !r.is_match(n))
                    || exclude.as_ref().is_some_and(|r| r.is_match(n))
                    || exclude_types.contains(t)
                {
                    continue;
                }
                if let Some(overrides) = definition.get("override") {
                    let overrides = overrides
                        .as_mapping()
                        .context("节点资源 override 需为映射")?;
                    for (key, val) in overrides {
                        let key = key.as_str().context("override 键无效")?;
                        ensure!(
                            matches!(
                                key,
                                "udp" | "skip-cert-verify" | "tfo" | "mptcp" | "dialer-proxy"
                            ),
                            "节点资源 override 暂不支持 {key}"
                        );
                        entry
                            .as_mapping_mut()
                            .context("节点格式无效")?
                            .insert(Value::String(key.into()), val.clone());
                    }
                }
                crate::manual::parsed_from_config(entry.clone())
                    .with_context(|| format!("节点资源“{name}”包含无效节点"))?;
                proxy_bytes += serde_json::to_vec(&entry)?.len();
                ensure!(
                    proxy_bytes <= MAX_RESOURCE,
                    "节点资源展开后合计超过 12 MiB，请减少资源或拆分订阅"
                );
                proxies.push(entry);
            }
            notes.push(format!(
                "节点资源“{name}”：导入 {} 个节点；使用 Vela 的地区及默认出口策略",
                proxies.len() - before
            ));
        }
        value
            .as_mapping_mut()
            .unwrap()
            .insert(Value::String("proxies".into()), Value::Sequence(proxies));
    }
    let mut resources = BTreeMap::new();
    if import_rules {
        let mut budget = ResourceBudget::default();
        let mut geosites = HashSet::new();
        let mut rules = value
            .get("rules")
            .and_then(Value::as_sequence)
            .cloned()
            .unwrap_or_default();
        let definitions = value.get("rule-providers").and_then(Value::as_mapping);
        let mut names = HashSet::new();
        for rule in &mut rules {
            let Some(raw) = rule.as_str() else {
                continue;
            };
            let parts = raw.split(',').map(str::trim).collect::<Vec<_>>();
            if parts
                .first()
                .is_some_and(|p| p.eq_ignore_ascii_case("RULE-SET"))
            {
                ensure!(
                    (3..=4).contains(&parts.len())
                        && (parts.len() == 3 || parts[3].eq_ignore_ascii_case("no-resolve")),
                    "RULE-SET 附加选项无效"
                );
                let name = parts[1];
                let id = provider_id(source, name);
                if names.insert(name.to_owned()) {
                    ensure!(names.len() <= 64, "订阅规则集超过 64 个");
                    let definition = definitions
                        .and_then(|d| d.get(Value::String(name.into())))
                        .with_context(|| format!("RULE-SET 引用了未声明的规则集“{name}”"))?;
                    let resource = load_provider(name, definition, dir, port).await?;
                    budget.add(&id, &resource)?;
                    notes.push(format!(
                        "规则集“{name}”：已验证 {} 条，本地快照随订阅刷新",
                        resource.payload.len()
                    ));
                    resources.insert(id.clone(), resource);
                }
                *rule = Value::String(format!(
                    "RULE-SET,{id},{}{}",
                    parts[2],
                    if parts.len() == 4 { ",no-resolve" } else { "" }
                ));
            } else if parts
                .first()
                .is_some_and(|p| p.eq_ignore_ascii_case("GEOSITE"))
                && parts.len() == 3
            {
                validate_geosite_name(parts[1])?;
                geosites.insert(parts[1].to_ascii_lowercase());
            }
        }
        if !geosites.is_empty() {
            ensure!(geosites.len() <= 64, "订阅 GEOSITE 分类超过 64 个");
            let bytes = fetch_checked(GEOSITE_URL, dir, port, 128 * 1024 * 1024, |bytes| {
                geosite_resources_with_budget(bytes, &geosites, budget).map(|_| ())
            })
            .await?;
            resources.extend(geosite_resources_with_budget(&bytes, &geosites, budget)?);
            notes.push(format!(
                "GEOSITE：已验证 {} 个分类，使用 MetaCubeX 数据库本地快照",
                geosites.len()
            ));
        }
        value
            .as_mapping_mut()
            .unwrap()
            .insert(Value::String("rules".into()), Value::Sequence(rules));
    } else {
        value
            .as_mapping_mut()
            .unwrap()
            .remove(Value::String("rules".into()));
    }
    // Definitions have been expanded into local snapshots. Avoid serializing
    // inline provider payloads twice during the final parsing pass.
    value
        .as_mapping_mut()
        .unwrap()
        .remove(Value::String("proxy-providers".into()));
    value
        .as_mapping_mut()
        .unwrap()
        .remove(Value::String("rule-providers".into()));
    let mut parsed =
        crate::subscription::parse_subscription_bundle(&serde_yaml::to_string(&value)?)?;
    parsed.resources = resources;
    validate_all(&parsed.resources)?;
    notes.extend(parsed.diagnostics);
    parsed.diagnostics = notes;
    Ok(parsed)
}
fn provider_nodes(bytes: &[u8]) -> Result<Vec<Value>> {
    let value: Value = serde_yaml::from_slice(bytes).context("节点资源不是有效 YAML")?;
    ensure!(
        value.get("proxy-providers").is_none(),
        "节点资源禁止嵌套 proxy-providers"
    );
    let nodes = value
        .get("proxies")
        .and_then(Value::as_sequence)
        .context("节点资源缺少 proxies 列表")?;
    ensure!(!nodes.is_empty(), "节点资源为空");
    for node in nodes {
        crate::manual::parsed_from_config(node.clone()).context("节点资源包含无效配置")?;
    }
    Ok(nodes.clone())
}
pub fn validate_geosite_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 120
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.@!".contains(&b)),
        "GEOSITE 分类格式无效，例如 cn、geolocation-!cn、google@cn"
    );
    ensure!(
        name.split('@').count() <= 2 && name.split('@').all(|v| !v.is_empty() && v != "!"),
        "GEOSITE 暂支持一个属性筛选"
    );
    Ok(())
}
// The geosite protobuf schema has only strings, integers and nested messages.
// Decode with explicit byte/entry limits; unknown scalar fields are skipped.
fn varint(bytes: &mut &[u8]) -> Result<u64> {
    let mut value = 0;
    for shift in (0..70).step_by(7) {
        let (&byte, rest) = bytes.split_first().context("GEOSITE 数据截断")?;
        *bytes = rest;
        ensure!(shift < 63 || byte <= 1, "GEOSITE 整数溢出");
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Ok(value);
        }
    }
    bail!("GEOSITE 整数无效")
}
enum Wire<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Other,
}
fn fields<'a>(
    mut bytes: &'a [u8],
    mut visit: impl FnMut(u64, Wire<'a>) -> Result<()>,
) -> Result<()> {
    while !bytes.is_empty() {
        let tag = varint(&mut bytes)?;
        ensure!(tag >> 3 > 0, "GEOSITE 字段编号无效");
        let value = match tag & 7 {
            0 => Wire::Number(varint(&mut bytes)?),
            2 => {
                let length = usize::try_from(varint(&mut bytes)?)?;
                ensure!(length <= bytes.len(), "GEOSITE 字段截断");
                let (value, rest) = bytes.split_at(length);
                bytes = rest;
                Wire::Bytes(value)
            }
            1 | 5 => {
                let length = if tag & 7 == 1 { 8 } else { 4 };
                ensure!(bytes.len() >= length, "GEOSITE 字段截断");
                bytes = &bytes[length..];
                Wire::Other
            }
            _ => bail!("GEOSITE 编码类型无效"),
        };
        visit(tag >> 3, value)?;
    }
    Ok(())
}
fn geosite_domain(bytes: &[u8], filter: Option<&str>) -> Result<Option<String>> {
    let mut kind = 0;
    let mut domain = None;
    let mut attributes = HashSet::new();
    fields(bytes, |tag, wire| {
        match (tag, wire) {
            (1, Wire::Number(value)) => kind = value,
            (2, Wire::Bytes(value)) => domain = Some(std::str::from_utf8(value)?),
            (3, Wire::Bytes(value)) => {
                let mut key = None;
                let mut enabled = false;
                fields(value, |tag, wire| {
                    match (tag, wire) {
                        (1, Wire::Bytes(v)) => key = Some(std::str::from_utf8(v)?),
                        (2 | 3, Wire::Number(v)) => enabled = v != 0,
                        _ => {}
                    };
                    Ok(())
                })?;
                if enabled {
                    if let Some(key) = key {
                        attributes.insert(key.to_ascii_lowercase());
                    }
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    if let Some(filter) = filter {
        let (name, invert) = filter
            .strip_prefix('!')
            .map(|v| (v, true))
            .unwrap_or((filter, false));
        if attributes.contains(name) == invert {
            return Ok(None);
        }
    }
    let domain = domain.context("GEOSITE 条目缺少域名")?;
    let prefix = match kind {
        0 => "DOMAIN-KEYWORD",
        1 => "DOMAIN-REGEX",
        2 => "DOMAIN-SUFFIX",
        3 => "DOMAIN",
        _ => bail!("GEOSITE 域名类型不受支持"),
    };
    let line = format!("{prefix},{domain}");
    ensure!(
        validate_classical(&line),
        "GEOSITE 包含不受支持的域名表达式"
    );
    Ok(Some(line))
}
fn geosite_resources(
    bytes: &[u8],
    requested: &HashSet<String>,
) -> Result<BTreeMap<String, Resource>> {
    geosite_resources_with_budget(bytes, requested, ResourceBudget::default())
}
fn geosite_resources_with_budget(
    bytes: &[u8],
    requested: &HashSet<String>,
    mut budget: ResourceBudget,
) -> Result<BTreeMap<String, Resource>> {
    let mut output = BTreeMap::new();
    let mut sites = 0;
    fields(bytes, |tag, wire| {
        let (1, Wire::Bytes(site)) = (tag, wire) else {
            return Ok(());
        };
        sites += 1;
        ensure!(sites <= 50_000, "GEOSITE 分类数量异常");
        let mut code = None;
        fields(site, |tag, wire| {
            if let (1, Wire::Bytes(v)) = (tag, wire) {
                code = Some(std::str::from_utf8(v)?.to_ascii_lowercase());
            }
            Ok(())
        })?;
        let code = code.context("GEOSITE 分类缺少名称")?;
        for name in requested
            .iter()
            .filter(|name| name.split('@').next() == Some(code.as_str()))
        {
            let mut payload = Vec::new();
            let mut payload_bytes = 0;
            fields(site, |tag, wire| {
                if let (2, Wire::Bytes(domain)) = (tag, wire) {
                    if let Some(line) =
                        geosite_domain(domain, name.split_once('@').map(|(_, a)| a))?
                    {
                        payload_bytes += line.len();
                        budget.check_payload(payload.len() + 1, payload_bytes)?;
                        payload.push(line);
                        ensure!(payload.len() <= MAX_ENTRIES, "GEOSITE 分类超过 200000 条");
                    }
                }
                Ok(())
            })?;
            let resource = Resource {
                name: format!("GEOSITE:{name}"),
                behavior: Behavior::Classical,
                payload,
                url: Some(GEOSITE_URL.into()),
                format: None,
                updated_at: chrono::Utc::now(),
            };
            resource.validate()?;
            let id = format!("geosite-{name}");
            budget.add(&id, &resource)?;
            ensure!(
                output.insert(id, resource).is_none(),
                "GEOSITE 分类重复"
            );
        }
        Ok(())
    })?;
    ensure!(
        output.len() == requested.len(),
        "GEOSITE 数据库缺少请求的分类，请检查分类名称"
    );
    Ok(output)
}
impl crate::state::AppInner {
    pub async fn load_geosite(&self, name: &str) -> Result<Resource> {
        validate_geosite_name(name)?;
        let requested = HashSet::from([name.to_ascii_lowercase()]);
        let bytes = fetch_checked(
            GEOSITE_URL,
            &self.data_dir,
            self.subscription_proxy_port().await,
            128 * 1024 * 1024,
            |bytes| geosite_resources(bytes, &requested).map(|_| ()),
        )
        .await?;
        Ok(geosite_resources(&bytes, &requested)?
            .into_values()
            .next()
            .unwrap())
    }
}

pub fn has_dependencies(input: &str) -> bool {
    let text = crate::subscription::decoded_clash(input);
    serde_yaml::from_str::<Value>(&text).is_ok_and(|v| {
        v.get("proxy-providers").is_some()
            || v.get("rule-providers").is_some()
            || v.get("rules")
                .and_then(Value::as_sequence)
                .is_some_and(|rules| {
                    rules
                        .iter()
                        .filter_map(Value::as_str)
                        .any(|rule| rule.trim().to_ascii_uppercase().starts_with("GEOSITE,"))
                })
    })
}
pub fn merge(data: &mut crate::models::StoredState, resources: BTreeMap<String, Resource>) {
    for (key, mut resource) in resources {
        if let Some(old) = data.rule_resources.get(&key) {
            if old.payload == resource.payload
                && old.name == resource.name
                && old.url == resource.url
                && old.format == resource.format
                && std::mem::discriminant(&old.behavior)
                    == std::mem::discriminant(&resource.behavior)
            {
                resource.updated_at = old.updated_at;
            }
        }
        data.rule_resources.insert(key, resource);
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub id: String,
    pub name: String,
    pub behavior: Behavior,
    pub entries: usize,
    pub updated_at: chrono::DateTime<chrono::Utc>,
    pub refreshable: bool,
    pub references: usize,
    pub rules: Vec<Reference>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub id: String,
    pub value: String,
    pub enabled: bool,
    pub source: String,
}
#[derive(Serialize)]
pub struct EditView {
    pub input: Input,
    pub revision: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Input {
    pub name: String,
    pub behavior: Behavior,
    pub format: String,
    pub url: Option<String>,
    pub content: Option<String>,
}
impl crate::state::AppInner {
    pub async fn rule_resources(&self) -> Vec<View> {
        let data = self.data.read().await;
        data.rule_resources
            .iter()
            .map(|(id, resource)| View {
                id: id.clone(),
                name: resource.name.clone(),
                behavior: resource.behavior.clone(),
                entries: resource.payload.len(),
                updated_at: resource.updated_at,
                refreshable: resource.url.is_some(),
                rules: data
                    .rules
                    .iter()
                    .filter(|r| key(r.match_type, &r.value).as_ref() == Some(id))
                    .map(|r| Reference {
                        id: r.id.clone(),
                        value: r.value.clone(),
                        enabled: r.enabled,
                        source: r
                            .subscription_id
                            .as_deref()
                            .and_then(|sid| data.subscriptions.iter().find(|s| s.id == sid))
                            .map(|s| s.name.clone())
                            .unwrap_or_else(|| "本地规则".into()),
                    })
                    .collect(),
                references: data
                    .rules
                    .iter()
                    .filter(|r| key(r.match_type, &r.value).as_ref() == Some(id))
                    .count(),
            })
            .collect()
    }
    pub async fn add_rule_resource(
        self: &std::sync::Arc<Self>,
        input: Input,
    ) -> Result<crate::models::ActionResult> {
        self.save_rule_resource(None, None, input).await
    }
    pub async fn rule_resource_edit(&self, id: String) -> Result<EditView> {
        let data = self.data.read().await;
        let resource = data.rule_resources.get(&id).context("资源已删除")?;
        ensure!(
            !id.starts_with("geosite-"),
            "GEOSITE 是数据库分类，请通过刷新更新"
        );
        Ok(EditView {
            revision: format!("{:x}", Sha256::digest(serde_json::to_vec(resource)?)),
            input: Input {
                name: resource.name.clone(),
                behavior: resource.behavior.clone(),
                format: if resource.url.is_some() {
                    resource.format.clone().unwrap_or_else(|| "auto".into())
                } else {
                    "text".into()
                },
                url: resource.url.clone(),
                content: resource.url.is_none().then(|| resource.payload.join("\n")),
            },
        })
    }
    pub async fn save_rule_resource(
        self: &std::sync::Arc<Self>,
        id: Option<String>,
        revision: Option<String>,
        input: Input,
    ) -> Result<crate::models::ActionResult> {
        let resource = if let Some(content) = input.content.filter(|s| !s.trim().is_empty()) {
            ensure!(content.len() <= MAX_RESOURCE, "规则资源超过 12 MB");
            Resource {
                name: input.name,
                behavior: input.behavior.clone(),
                payload: resource_payload(content.as_bytes(), &input.format, &input.behavior)?,
                url: None,
                format: None,
                updated_at: chrono::Utc::now(),
            }
        } else {
            let definition = serde_yaml::to_value(
                serde_json::json!({"type":"http", "behavior":input.behavior, "format":input.format, "url":input.url.context("请填写网址或粘贴资源内容")?}),
            )?;
            load_provider(
                &input.name,
                &definition,
                &self.data_dir,
                self.subscription_proxy_port().await,
            )
            .await?
        };
        resource.validate()?;
        let editing = id.is_some();
        let id = id.unwrap_or_else(|| format!("local-{}", uuid::Uuid::new_v4().simple()));
        ensure!(!id.starts_with("geosite-"), "GEOSITE 分类不可手动编辑");
        self.transact_routing_data(|data| {
            if editing {
                let old = data
                    .rule_resources
                    .get(&id)
                    .context("资源已删除，请重新打开编辑")?;
                ensure!(
                    revision.as_deref()
                        == Some(format!("{:x}", Sha256::digest(serde_json::to_vec(old)?)).as_str()),
                    "资源已被订阅或同步更新，请重新打开编辑；当前草稿已保留"
                );
            }
            data.rule_resources.insert(id, resource);
            Ok(())
        })
        .await?;
        Ok(crate::models::ActionResult {
            snapshot: self.snapshot().await,
            message: Some("规则资源已验证并保存，可在新建规则中选择 RULE-SET".into()),
        })
    }
    pub async fn refresh_rule_resource(
        self: &std::sync::Arc<Self>,
        id: String,
    ) -> Result<crate::models::ActionResult> {
        let previous = self
            .data
            .read()
            .await
            .rule_resources
            .get(&id)
            .cloned()
            .context("规则资源不存在")?;
        let url = previous
            .url
            .as_deref()
            .context("此资源来自粘贴内容，请重新导入更新版本")?;
        let next = if let Some(name) = id.strip_prefix("geosite-") {
            self.load_geosite(name).await?
        } else {
            // Cache contains the format-independent validated snapshot. Try the
            // two supported text encodings, never interpret arbitrary paths.
            let bytes = fetch_checked(
                url,
                &self.data_dir,
                self.subscription_proxy_port().await,
                MAX_RESOURCE,
                |bytes| {
                    let mut next = previous.clone();
                    next.payload = refreshed_payload(bytes, &previous)?;
                    next.validate()
                },
            )
            .await?;
            let mut next = previous.clone();
            next.payload = refreshed_payload(&bytes, &previous)?;
            next.updated_at = chrono::Utc::now();
            next
        };
        self.transact_routing_data(|data| {
            let current = data
                .rule_resources
                .get(&id)
                .context("资源已删除，下载结果已丢弃")?;
            ensure!(
                serde_json::to_vec(current)? == serde_json::to_vec(&previous)?,
                "资源在下载期间已更新，请重试"
            );
            merge(data, BTreeMap::from([(id, next)]));
            Ok(())
        })
        .await?;
        Ok(crate::models::ActionResult {
            snapshot: self.snapshot().await,
            message: Some("规则资源已更新并应用；相关订阅下次刷新仍按订阅定义更新".into()),
        })
    }
    pub async fn delete_rule_resource(
        self: &std::sync::Arc<Self>,
        id: String,
    ) -> Result<crate::models::ActionResult> {
        self.transact_routing_data(|data| {
            ensure!(
                !data
                    .rules
                    .iter()
                    .any(|r| key(r.match_type, &r.value).as_ref() == Some(&id)),
                "仍有规则引用此资源，请先删除相关规则或订阅"
            );
            data.rule_resources.remove(&id);
            Ok(())
        })
        .await?;
        Ok(crate::models::ActionResult {
            snapshot: self.snapshot().await,
            message: Some("未使用的规则资源已删除".into()),
        })
    }
}
fn refreshed_payload(bytes: &[u8], previous: &Resource) -> Result<Vec<String>> {
    let payload = if let Some(format) = &previous.format {
        resource_payload(bytes, format, &previous.behavior)?
    } else if bytes.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        crate::mrs::decode(bytes, &previous.behavior)?
    } else {
        payload(bytes, "yaml").or_else(|_| payload(bytes, "text"))?
    };
    let mut candidate = previous.clone();
    candidate.payload = payload;
    candidate.validate()?;
    Ok(candidate.payload)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn oversized_resource_bundles_stop_before_fetching_remaining_providers() {
        use crate::test_support::{HttpFixture, http_response};
        use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

        for (payload, expected_requests) in [
            (format!("{}.example.com\n", "a".repeat(28)).repeat(80_000), 2),
            ("a.cn\n".repeat(180_000), 3),
        ] {
            let requests = Arc::new(AtomicUsize::new(0));
            let server = HttpFixture::new({
                let requests = requests.clone();
                move |_| {
                    requests.fetch_add(1, Ordering::SeqCst);
                    http_response("200 OK", "", payload.as_bytes())
                }
            }).await;
            let providers = (0..4).map(|i| (format!("sites{i}"), serde_json::json!({
                "type": "http", "behavior": "domain", "format": "text",
                "url": format!("http://127.0.0.1:{}/rules/{i}", server.port),
            }))).collect::<BTreeMap<_, _>>();
            let input = serde_yaml::to_string(&serde_json::json!({
                "rule-providers": providers,
                "rules": (0..4).map(|i| format!("RULE-SET,sites{i},DIRECT")).collect::<Vec<_>>(),
            })).unwrap();
            let dir = crate::test_support::TestDir::new();
            let error = resolve(&input, "source", dir.path(), None, true).await.unwrap_err();
            assert!(error.to_string().contains("规则资源合计超过"), "{error}");
            assert_eq!(requests.load(Ordering::SeqCst), expected_requests);
        }
    }

    #[tokio::test]
    async fn subscription_errors_and_mistyped_fields_are_rejected_before_expansion() {
        let dir = crate::test_support::TestDir::new();
        for input in [
            r#"{"error":"subscription expired"}"#,
            "status: failed\nmessage: unavailable\n",
            "proxies: unavailable\nrules: []\n",
            "proxies: []\nrules: unavailable\n",
            "proxies: []\nrules: [42]\n",
            "proxy-providers: []\n",
            "rule-providers: []\nrules: []\n",
        ] {
            assert!(crate::subscription::parse_subscription_bundle(input).is_err(), "{input}");
            for import_rules in [false, true] {
                assert!(resolve(input, "source", dir.path(), None, import_rules).await.is_err(), "{input}");
            }
        }
        // A deliberate, correctly typed empty list remains distinguishable
        // from an error response, and rules-only subscriptions remain valid.
        for input in ["proxies: []\n", "rules: ['DOMAIN,example.com,DIRECT']\n"] {
            assert!(resolve(input, "source", dir.path(), None, true).await.is_ok());
        }
    }

    #[tokio::test]
    async fn inline_resources_are_namespaced_and_validated_by_the_real_core() {
        let dir = crate::test_support::TestDir::new();
        let input = "proxy-providers:\n  local:\n    type: inline\n    payload:\n      - {name: Local, type: socks5, server: 127.0.0.1, port: 1080}\nrule-providers:\n  sites:\n    type: inline\n    behavior: domain\n    payload: ['+.example.com']\nrules:\n  - RULE-SET,sites,DIRECT\n";
        let parsed = resolve(input, "first", dir.path(), None, true)
            .await
            .unwrap();
        assert_eq!(parsed.proxies.len(), 1);
        assert_eq!(parsed.rules.len(), 1);
        let other = resolve(input, "second", dir.path(), None, true)
            .await
            .unwrap();
        assert_ne!(parsed.rules[0].value, other.rules[0].value);
        let mut state = crate::test_support::config();
        state.default_exit_mode = crate::models::DefaultExitMode::Auto;
        state.rules =
            crate::app::build_imported_rules("first", &parsed.rules, &Default::default()).0;
        state.rule_resources = parsed.resources;
        for rule in &mut state.rules {
            rule.subscription_id = None;
        }
        let yaml = crate::config::build_runtime_config(&state, 17891, false, dir.path())
            .unwrap()
            .yaml;
        let generated: Value = serde_yaml::from_str(&yaml).unwrap();
        let providers = generated["rule-providers"].as_mapping().unwrap();
        assert!(
            providers
                .values()
                .all(|provider| provider["type"].as_str() == Some("inline")
                    && provider.get("url").is_none())
        );
        let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/bin/mihomo");
        if core.exists() {
            crate::core::validate_config(&core, dir.path(), &yaml)
                .await
                .unwrap();
        }
        assert!(
            resolve(
                &input.replace("type: inline", "type: file"),
                "first",
                dir.path(),
                None,
                true
            )
            .await
            .is_err()
        );
        assert!(
            resolve(
                &input.replace("+.example.com", "<html>"),
                "first",
                dir.path(),
                None,
                true
            )
            .await
            .is_err()
        );
        assert!(
            resolve(
                &input.replace("RULE-SET,sites", "RULE-SET,missing"),
                "first",
                dir.path(),
                None,
                true
            )
            .await
            .is_err()
        );
    }
    #[tokio::test]
    async fn resource_cache_validates_304_and_rejects_bad_replacements() {
        use crate::test_support::{HttpFixture, http_response};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let step = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(AtomicUsize::new(0));
        let server = HttpFixture::new({
            let step = step.clone();
            let requests = requests.clone();
            move |request| {
                requests.fetch_add(1, Ordering::SeqCst);
                match step.load(Ordering::SeqCst) {
                    0 => {
                        http_response("200 OK", "ETag: \"one\"\r\n", b"payload: ['+.example.com']")
                    }
                    1 => {
                        assert!(
                            request
                                .to_ascii_lowercase()
                                .contains("if-none-match: \"one\"")
                        );
                        http_response("304 Not Modified", "", b"")
                    }
                    2 => http_response("200 OK", "ETag: \"bad\"\r\n", b"<html>failed</html>"),
                    3 => http_response("200 OK", "ETag: \"two\"\r\n", b"payload: ['+.changed.example']"),
                    _ => {
                        assert!(request.to_ascii_lowercase().contains("if-none-match: \"two\""));
                        http_response("304 Not Modified", "", b"")
                    }
                }
            }
        })
        .await;
        let dir = crate::test_support::TestDir::new();
        let definition = serde_yaml::to_value(serde_json::json!({"type":"http","behavior":"domain","url":format!("http://127.0.0.1:{}/rules",server.port)})).unwrap();
        let first = load_provider("sites", &definition, dir.path(), None)
            .await
            .unwrap();
        step.store(1, Ordering::SeqCst);
        let cached = load_provider("sites", &definition, dir.path(), None)
            .await
            .unwrap();
        assert_eq!(cached.payload, first.payload);
        step.store(2, Ordering::SeqCst);
        assert!(
            load_provider("sites", &definition, dir.path(), None)
                .await
                .is_err()
        );
        step.store(1, Ordering::SeqCst);
        let retained = load_provider("sites", &definition, dir.path(), None)
            .await
            .unwrap();
        assert_eq!(retained.payload, first.payload);
        step.store(3, Ordering::SeqCst);
        let replacement = load_provider("sites", &definition, dir.path(), None).await.unwrap();
        assert_eq!(replacement.payload, ["+.changed.example"]);
        step.store(4, Ordering::SeqCst);
        let replacement_cached = load_provider("sites", &definition, dir.path(), None).await.unwrap();
        assert_eq!(replacement_cached.payload, replacement.payload);
        assert_eq!(requests.load(Ordering::SeqCst), 6);
    }
    #[tokio::test]
    async fn process_lookup_follows_active_rules_inside_providers() {
        let dir = crate::test_support::TestDir::new();
        let input = "proxies: [{name: Local, type: socks5, server: 127.0.0.1, port: 1080}]\nrule-providers:\n  apps: {type: inline, behavior: classical, payload: ['PROCESS-NAME,example.exe']}\nrules: ['RULE-SET,apps,DIRECT']";
        let parsed = resolve(input, "source", dir.path(), None, true)
            .await
            .unwrap();
        let mut state = crate::test_support::config();
        state.default_exit_mode = crate::models::DefaultExitMode::Auto;
        state.rules =
            crate::app::build_imported_rules("source", &parsed.rules, &Default::default()).0;
        state.rules[0].subscription_id = None;
        state.rule_resources = parsed.resources;
        let build = |state: &crate::models::StoredState| {
            let yaml = crate::config::build_runtime_config(state, 17891, false, dir.path())
                .unwrap()
                .yaml;
            serde_yaml::from_str::<Value>(&yaml).unwrap()["find-process-mode"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(build(&state), "strict");
        state.rules[0].enabled = false;
        assert_eq!(build(&state), "off");
        state.rules[0].enabled = true;
        state.global_proxy = true;
        assert_eq!(build(&state), "off");
    }
    fn string(tag: u8, value: &[u8]) -> Vec<u8> {
        let mut bytes = vec![(tag << 3) | 2];
        let mut length = value.len();
        while length >= 128 {
            bytes.push((length as u8 & 0x7f) | 0x80);
            length >>= 7;
        }
        bytes.push(length as u8);
        bytes.extend_from_slice(value);
        bytes
    }

    #[test]
    fn geosite_expansion_stops_at_the_shared_budget_before_later_invalid_data() {
        let attr = [string(1, b"cn"), vec![16, 1]].concat();
        let domain = [vec![8, 3], string(2, b"a.cn"), string(3, &attr)].concat();
        let site = [string(1, b"EXAMPLE"), string(2, &domain).repeat(180_000)].concat();
        let mut bytes = string(1, &site);
        // If the decoder keeps expanding after exceeding the budget, it reaches
        // this malformed record instead of reporting the aggregate limit.
        bytes.push(0xff);
        let error = geosite_resources(&bytes, &HashSet::from([
            "example".into(), "example@cn".into(), "example@!other".into(),
        ])).unwrap_err();
        assert!(error.to_string().contains("规则资源合计超过"), "{error}");

        let resource = Resource {
            name: "existing".into(), behavior: Behavior::Domain,
            payload: vec!["a.cn".into(); 180_000], url: None, format: None,
            updated_at: chrono::Utc::now(),
        };
        let mut budget = ResourceBudget::default();
        budget.add("first", &resource).unwrap();
        budget.add("second", &resource).unwrap();
        let error = geosite_resources_with_budget(
            &bytes, &HashSet::from(["example".into()]), budget,
        ).unwrap_err();
        assert!(error.to_string().contains("规则资源合计超过"), "{error}");
    }
    #[test]
    fn geosite_filters_attributes_and_refuses_truncated_or_unknown_data() {
        let attr = [string(1, b"cn"), vec![16, 1]].concat();
        let domain = [vec![8, 2], string(2, b"example.com"), string(3, &attr)].concat();
        let full = [vec![8, 3], string(2, b"outside.example")].concat();
        let site = [string(1, b"EXAMPLE"), string(2, &domain), string(2, &full)].concat();
        let bytes = string(1, &site);
        let selected = geosite_resources(
            &bytes,
            &HashSet::from(["example@cn".into(), "example@!cn".into()]),
        )
        .unwrap();
        assert_eq!(
            selected["geosite-example@cn"].payload,
            ["DOMAIN-SUFFIX,example.com"]
        );
        assert_eq!(
            selected["geosite-example@!cn"].payload,
            ["DOMAIN,outside.example"]
        );
        assert!(
            geosite_resources(
                &bytes[..bytes.len() - 1],
                &HashSet::from(["example".into()])
            )
            .is_err()
        );
        assert!(geosite_resources(&bytes, &HashSet::from(["missing".into()])).is_err());
    }
    #[tokio::test]
    #[ignore = "requires VELA_GEOSITE_FIXTURE pointing to a real downloaded geosite.dat"]
    async fn validates_real_geosite_categories() {
        let Some(path) = std::env::var_os("VELA_GEOSITE_FIXTURE") else {
            return;
        };
        let bytes = std::fs::read(path).unwrap();
        let resources = geosite_resources(
            &bytes,
            &HashSet::from([
                "cn".into(),
                "geolocation-!cn".into(),
                "google".into(),
                "google@cn".into(),
                "category-ads-all".into(),
                "private".into(),
            ]),
        )
        .unwrap();
        validate_all(&resources).unwrap();
        let dir = crate::test_support::TestDir::new();
        let mut state = crate::test_support::config();
        state.default_exit_mode = crate::models::DefaultExitMode::Auto;
        state.rule_resources = resources.clone();
        state.rules = resources
            .keys()
            .map(|key| RouteRule {
                id: key.clone(),
                match_type: MatchType::RuleSet,
                value: key.clone(),
                enabled: true,
                subscription_id: None,
                no_resolve: None,
                target: RuleTarget {
                    kind: TargetKind::Direct,
                    value: None,
                },
                outbound_interface: None,
            })
            .collect();
        let config = crate::config::build_runtime_config(&state, 17891, false, dir.path()).unwrap();
        let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/bin/mihomo");
        crate::core::validate_config(&core, dir.path(), &config.yaml)
            .await
            .unwrap();
        let request = vela_ipc::HelperRequest {
            token: "fixture".into(),
            command: vela_ipc::HelperCommand::Start {
                config: config.yaml,
            },
        };
        assert!(serde_json::to_vec(&request).unwrap().len() < vela_ipc::MAX_HELPER_REQUEST_BYTES);
        for (name, resource) in resources {
            println!("{name}: {} validated entries", resource.payload.len());
        }
    }
    #[tokio::test]
    async fn initial_import_preview_does_not_commit_and_rejects_changed_baseline() {
        let dir = crate::test_support::TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        let input = serde_json::from_value(serde_json::json!({"content":"proxies: [{name: Local, type: socks5, server: 127.0.0.1, port: 1080}]\nrule-providers:\n  domains: {type: inline, behavior: domain, payload: ['+.example.com']}\nrules: ['RULE-SET,domains,DIRECT']"})).unwrap();
        let preview = app.preview_new_subscription(input).await.unwrap();
        assert!(app.data.read().await.subscriptions.is_empty());
        assert!(app.data.read().await.rule_resources.is_empty());
        assert!(preview.rule_note.unwrap().contains("已验证"));
        app.data.write().await.ipv6_enabled = true;
        assert!(
            app.apply_subscription_preview(preview.token)
                .await
                .unwrap_err()
                .to_string()
                .contains("配置在预览后已变化")
        );
        assert!(app.data.read().await.subscriptions.is_empty());
    }
}

// Cache files are re-downloadable; validated snapshots live in StoredState.
// Serialize deletion with readers/writers so an active download is never torn.
async fn prune_cache(root: &Path, all: bool) -> Result<(usize, u64)> {
    let mut entries = match tokio::fs::read_dir(root).await {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(e) => return Err(e.into()),
    };
    let mut files = Vec::new();
    let mut total = 0u64;
    while let Some(entry) = entries.next_entry().await? {
        if !entry.file_type().await?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let Some((key, extension)) = name.rsplit_once('.') else {
            continue;
        };
        if key.len() != 64
            || !key.bytes().all(|b| b.is_ascii_hexdigit())
            || !matches!(extension, "body" | "json")
        {
            continue;
        }
        let meta = entry.metadata().await?;
        total += meta.len();
        files.push((meta.modified()?, entry.path(), meta.len()));
    }
    files.sort_by_key(|v| v.0);
    let mut removed = 0;
    let mut bytes = 0;
    for (at, path, size) in files {
        if all
            || total > 256 * 1024 * 1024
            || at
                .elapsed()
                .is_ok_and(|age| age > Duration::from_secs(30 * 86400))
        {
            tokio::fs::remove_file(path).await?;
            total = total.saturating_sub(size);
            removed += 1;
            bytes += size;
        }
    }
    Ok((removed, bytes))
}
impl crate::state::AppInner {
    pub async fn clean_rule_resources(
        self: &std::sync::Arc<Self>,
        ids: Vec<String>,
        cache: bool,
    ) -> Result<crate::models::ActionResult> {
        ensure!(ids.len() <= 128, "待清理资源列表过大");
        // Only delete the exact entries shown to the user. Newly imported entries
        // are not swept up; a new reference blocks the whole transaction.
        self.transact_routing_data(|data| {
            let used: HashSet<_> = data
                .rules
                .iter()
                .filter_map(|r| key(r.match_type, &r.value))
                .collect();
            ensure!(
                ids.iter().all(|id| !used.contains(id)),
                "待清理资源已有新引用，请刷新列表后重试"
            );
            for id in &ids {
                data.rule_resources.remove(id);
            }
            Ok(())
        })
        .await?;
        let mut message = format!("已清理 {} 个无引用资源", ids.len());
        if cache {
            let _guard = CACHE_OPERATION.lock().await;
            match prune_cache(&self.data_dir.join("resources/cache"), true).await {
                Ok((_, bytes)) => message.push_str(&format!(
                    "；释放 {:.2} MiB 下载缓存",
                    bytes as f64 / 1048576.0
                )),
                Err(e) => message.push_str(&format!("；配置已保存，但缓存清理失败：{e}")),
            }
        }
        Ok(crate::models::ActionResult {
            snapshot: self.snapshot().await,
            message: Some(message),
        })
    }
}
