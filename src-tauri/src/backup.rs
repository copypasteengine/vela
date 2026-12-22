use crate::{
    models::{ActionResult, DATA_VERSION, StoredState},
    state::AppInner,
    storage,
};
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use anyhow::{Context, Result, bail, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    sync::Arc,
};
use zeroize::Zeroizing;

pub const MAX_ARCHIVE: usize = 24 * 1024 * 1024;
pub const EXTENSION: &str = "velabackup";
pub const LEGACY_EXTENSION: &str = "prbackup";
const AAD: &[u8] = b"Vela encrypted configuration v1";
const LEGACY_AAD: &[u8] = b"PinRoute encrypted configuration v1";
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Archive {
    pub schema: u32,
    pub revision: String,
    pub parents: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub config: StoredState,
    pub content_hash: String,
    pub device_preferences: bool,
    pub attachments: BTreeMap<String, String>,
    pub warnings: Vec<String>,
}
#[derive(Serialize, Deserialize)]
struct Envelope {
    format: String,
    version: u32,
    salt: String,
    nonce: String,
    ciphertext: String,
}
#[derive(Serialize, Deserialize)]
struct PlainEnvelope {
    format: String,
    version: u32,
    archive: Archive,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePreview {
    pub token: String,
    pub created_at: DateTime<Utc>,
    pub subscriptions: usize,
    pub nodes: usize,
    pub rules: usize,
    pub current_subscriptions: usize,
    pub current_nodes: usize,
    pub current_rules: usize,
    pub device_preferences: bool,
    pub warnings: Vec<String>,
    pub source: String,
}
#[derive(Clone)]
pub struct PendingRestore {
    pub token: String,
    pub archive: Archive,
    pub baseline: String,
    pub source: String,
    pub cloud: Option<crate::sync::CloudRestore>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotView {
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub size: u64,
}

pub fn portable_config(data: &StoredState, device: bool) -> StoredState {
    let mut config = data.clone();
    config.version = DATA_VERSION;
    for n in &mut config.nodes {
        n.geo = None;
        n.latency_ms = None;
        n.checked_at = None;
        n.probe_error = None;
    }
    for s in &mut config.subscriptions {
        s.usage = None;
        s.last_error = None;
        s.updated_at = None;
        s.rule_import_note = None;
        s.refresh = Default::default();
    }
    if !device {
        let defaults = StoredState::default();
        config.connection_mode = defaults.connection_mode;
        config.allow_lan = defaults.allow_lan;
        config.lan_listen_interfaces.clear();
        config.lan_allowed_ips.clear();
        config.proxy_port = defaults.proxy_port;
        config.dns_enhanced = defaults.dns_enhanced;
        config.dns = defaults.dns;
        config.tun = defaults.tun;
        config.ipv6_enabled = defaults.ipv6_enabled;
        config.default_outbound_interface = None;
        config.direct_interface_overrides.clear();
        config.rule_interface_overrides.clear();
        config.close_connections_on_switch = false;
        config.silent_start = defaults.silent_start;
        config.auto_connect = defaults.auto_connect;
        config.system_proxy_bypass = defaults.system_proxy_bypass;
        config.core_auto_check = defaults.core_auto_check;
        config.core_auto_update = defaults.core_auto_update;
        config.maintenance = defaults.maintenance;
    }
    config
}
pub fn config_hash(data: &StoredState, file_base: &Path) -> String {
    // File locations vary by device; hash readable references by their content.
    let mut config = portable_config(data, false);
    // Schema is transport metadata, not a user edit. Keep the original cloud
    // hash version so schema-2 archives and saved sync bases still compare
    // correctly after compatible additions such as optional rule DNS flags.
    config.version = 2;
    for node in &mut config.nodes {
        let _ = visit_files(
            &mut node.proxy,
            true,
            true,
            &mut BTreeMap::new(),
            &mut Vec::new(),
            file_base,
        );
        normalize_hash_files(&mut node.proxy);
    }
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&config).unwrap_or_default())
    )
}
// Keep content hashes stable across the brand change. This marker is only used
// while hashing; new archives contain Vela attachment references.
fn normalize_hash_files(value: &mut serde_yaml::Value) {
    match value {
        serde_yaml::Value::String(text) => {
            if let Some(id) = crate::node_files::attachment_id(text) {
                *text = format!("$pinroute-file:{id}");
            }
        }
        serde_yaml::Value::Mapping(map) => {
            for value in map.values_mut() {
                normalize_hash_files(value);
            }
        }
        serde_yaml::Value::Sequence(items) => {
            for value in items {
                normalize_hash_files(value);
            }
        }
        _ => {}
    }
}
pub fn full_config_hash(data: &StoredState) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&portable_config(data, true)).unwrap_or_default())
    )
}
pub fn archive(
    data: &StoredState,
    device: bool,
    files: bool,
    parents: Vec<String>,
    file_base: &Path,
) -> Result<Archive> {
    archive_with_policy(data, device, files, parents, file_base, true)
}

/// Cloud sync must not read arbitrary local paths that a crafted restore could
/// have planted; only app-managed attachment files are uploaded.
pub fn archive_for_sync(
    data: &StoredState,
    device: bool,
    files: bool,
    parents: Vec<String>,
    file_base: &Path,
) -> Result<Archive> {
    archive_with_policy(data, device, files, parents, file_base, false)
}

fn archive_with_policy(
    data: &StoredState,
    device: bool,
    files: bool,
    parents: Vec<String>,
    file_base: &Path,
    allow_external: bool,
) -> Result<Archive> {
    let mut config = portable_config(data, device);
    let mut attachments = BTreeMap::new();
    let mut warnings = Vec::new();
    for node in &mut config.nodes {
        visit_files(
            &mut node.proxy,
            files,
            allow_external,
            &mut attachments,
            &mut warnings,
            file_base,
        )?;
    }
    Ok(Archive {
        content_hash: config_hash(data, file_base),
        schema: 1,
        revision: uuid::Uuid::new_v4().to_string(),
        parents,
        created_at: Utc::now(),
        config,
        device_preferences: device,
        attachments,
        warnings,
    })
}
fn managed_attachment(text: &str, file_base: &Path) -> bool {
    let Ok(path) = crate::node_files::resolve(text, file_base) else {
        return false;
    };
    let data_dir = file_base.parent().unwrap_or(file_base);
    let Ok(root) = data_dir.join("attachments").canonicalize() else {
        return false;
    };
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    path.starts_with(&root)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
}

fn visit_files(
    value: &mut serde_yaml::Value,
    include: bool,
    allow_external: bool,
    attachments: &mut BTreeMap<String, String>,
    warnings: &mut Vec<String>,
    file_base: &Path,
) -> Result<()> {
    crate::node_files::visit(value, &mut |text| {
        if !include {
            warnings.push(format!("外部文件未包含，恢复后请重新指定：{text}"));
            return Ok(());
        }
        if !allow_external && !managed_attachment(text, file_base) {
            warnings.push(format!("外部文件不在应用附件目录中，未纳入云同步：{text}"));
            return Ok(());
        }
        let bytes = match crate::node_files::read(text, file_base) {
            Ok(bytes) => bytes,
            Err(error) => {
                // Missing attachments remain explicit warnings; oversized files
                // must not silently disappear from an otherwise valid backup.
                if crate::node_files::resolve(text, file_base).is_ok_and(|p| p.is_file()) {
                    return Err(error);
                }
                warnings.push(format!(
                    "外部文件未包含，恢复后请重新指定：{text}（{error}）"
                ));
                return Ok(());
            }
        };
        let id = format!("{:x}", Sha256::digest(&bytes));
        attachments.insert(id.clone(), STANDARD.encode(bytes));
        *text = format!("$vela-file:{id}");
        Ok(())
    })
}
fn derive(password: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(65536, 3, 1, Some(32)).map_err(|_| anyhow::anyhow!("加密参数无效"))?,
    )
    .hash_password_into(password.as_bytes(), salt, &mut *key)
    .map_err(|_| anyhow::anyhow!("无法生成加密密钥"))?;
    Ok(key)
}
pub fn encrypt(archive: &Archive, password: &str) -> Result<Vec<u8>> {
    ensure!(password.chars().count() >= 8, "备份密码至少 8 位");
    validate_archive(archive)?;
    let plain = Zeroizing::new(serde_json::to_vec(archive)?);
    ensure!(plain.len() <= MAX_ARCHIVE / 2, "配置包超过 12 MB");
    let salt: [u8; 16] = rand::random();
    let nonce: [u8; 12] = rand::random();
    let key = derive(password, &salt)?;
    let encrypted = Aes256Gcm::new_from_slice(&*key)
        .map_err(|_| anyhow::anyhow!("无法初始化加密"))?
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &plain,
                aad: AAD,
            },
        )
        .map_err(|_| anyhow::anyhow!("配置加密失败"))?;
    Ok(serde_json::to_vec(&Envelope {
        format: "Vela".into(),
        version: 1,
        salt: STANDARD.encode(salt),
        nonce: STANDARD.encode(nonce),
        ciphertext: STANDARD.encode(encrypted),
    })?)
}
pub fn decrypt(bytes: &[u8], password: &str) -> Result<Archive> {
    ensure!(bytes.len() <= MAX_ARCHIVE, "配置包超过大小限制");
    let envelope: Envelope = serde_json::from_slice(bytes).context("不是有效的 Vela 加密备份")?;
    let aad = match (envelope.format.as_str(), envelope.version) {
        ("Vela", 1) => AAD,
        ("PinRoute", 1) => LEGACY_AAD,
        _ => anyhow::bail!("备份版本不兼容，请更新 Vela"),
    };
    let salt = STANDARD.decode(envelope.salt).context("备份格式损坏")?;
    let nonce = STANDARD.decode(envelope.nonce).context("备份格式损坏")?;
    ensure!(salt.len() == 16 && nonce.len() == 12, "备份格式损坏");
    let ciphertext = STANDARD
        .decode(envelope.ciphertext)
        .context("备份格式损坏")?;
    let key = derive(password, &salt)?;
    let plain = Zeroizing::new(
        Aes256Gcm::new_from_slice(&*key)
            .map_err(|_| anyhow::anyhow!("无法解密"))?
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &ciphertext,
                    aad,
                },
            )
            .map_err(|_| anyhow::anyhow!("密码错误或备份已被修改"))?,
    );
    let archive: Archive = serde_json::from_slice(&plain).context("备份内容损坏")?;
    validate_archive(&archive)?;
    Ok(archive)
}
pub fn decode(bytes: &[u8], password: Option<&str>) -> Result<(Archive, bool)> {
    ensure!(bytes.len() <= MAX_ARCHIVE, "配置包超过大小限制");
    let value: serde_json::Value = serde_json::from_slice(bytes).context("不是有效的 Vela 备份")?;
    if value.get("version").and_then(serde_json::Value::as_u64) == Some(0)
        && value.get("archive").is_some()
    {
        let envelope: PlainEnvelope =
            serde_json::from_value(value).context("未加密备份格式损坏")?;
        ensure!(
            envelope.format == "Vela",
            "未加密备份格式不兼容，请更新 Vela"
        );
        validate_archive(&envelope.archive)?;
        return Ok((envelope.archive, true));
    }
    let password = password
        .filter(|value| !value.is_empty())
        .context("这是加密备份，请输入备份密码或恢复密钥")?;
    Ok((decrypt(bytes, password)?, false))
}
pub fn encrypt_plain(archive: &Archive) -> Result<Vec<u8>> {
    validate_archive(archive)?;
    let bytes = serde_json::to_vec(&PlainEnvelope {
        format: "Vela".into(),
        version: 0,
        archive: archive.clone(),
    })?;
    ensure!(bytes.len() <= MAX_ARCHIVE / 2, "配置包超过 12 MB");
    Ok(bytes)
}
fn validate_backup_interface(iface: &str, label: &str) -> Result<()> {
    let trimmed = iface.trim();
    ensure!(
        !trimmed.is_empty() && trimmed.len() <= 128 && !iface.chars().any(char::is_control),
        "{label}名称无效"
    );
    ensure!(
        !crate::network_interfaces::is_own_tun_interface(trimmed, &[]),
        "{label}不能指向应用自身的 TUN 接口"
    );
    Ok(())
}

fn validate_backup_interface_override(
    iface: &str,
    allow_default: bool,
    label: &str,
) -> Result<()> {
    ensure!(!iface.chars().any(char::is_control), "{label}名称无效");
    if allow_default && iface.trim() == crate::models::INTERFACE_OVERRIDE_DEFAULT {
        return Ok(());
    }
    validate_backup_interface(iface, label)
}

pub fn validate_archive(archive: &Archive) -> Result<()> {
    archive.config.dns.validate()?;
    archive
        .config
        .tun
        .clone()
        .normalized_with_fake_ip(archive.config.dns.effective_fake_ip_net())?;
    archive.config.system_proxy_bypass.clone().normalized()?;
    archive
        .config
        .routing_strategy
        .clone()
        .normalized()
        .map_err(|error| anyhow::anyhow!(error))?;
    crate::rule_resources::validate_all(&archive.config.rule_resources)?;
    ensure!(archive.config.proxy_port != 0, "备份中的代理端口无效");
    ensure!(
        archive.schema == 1 && archive.config.version <= DATA_VERSION,
        "配置版本不兼容"
    );
    ensure!(
        uuid::Uuid::parse_str(&archive.revision).is_ok(),
        "配置版本标识无效"
    );
    ensure!(
        serde_json::to_vec(archive)?.len() <= MAX_ARCHIVE / 2,
        "配置包超过 12 MB"
    );
    ensure!(
        archive.parents.len() <= 2000
            && archive
                .parents
                .iter()
                .all(|p| uuid::Uuid::parse_str(p).is_ok() && p != &archive.revision),
        "配置父版本无效"
    );
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let source_ids = archive
        .config
        .subscriptions
        .iter()
        .map(|s| &s.id)
        .collect::<HashSet<_>>();
    ensure!(
        source_ids.len() == archive.config.subscriptions.len(),
        "订阅 ID 重复"
    );
    for node in &archive.config.nodes {
        ensure!(
            !node.id.is_empty() && !node.name.trim().is_empty(),
            "节点 ID 和名称不能为空"
        );
        ensure!(
            node.manual == node.subscription_id.is_none(),
            "节点来源标记不一致"
        );
        let proxy = &node.proxy;
        if node.is_direct() {
            ensure!(
                proxy["name"].as_str() == Some(node.name.as_str())
                    && proxy["type"].as_str() == Some(node.protocol.as_str())
                    && node.server.is_empty()
                    && node.port == 0
                    && proxy["server"].is_null()
                    && proxy["port"].is_null(),
                "直连节点摘要与实际参数不一致"
            );
            let iface = proxy["interface-name"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("直连节点缺少出站网卡名称"))?;
            validate_backup_interface(iface, "直连节点出站网卡")?;
            ensure!(
                proxy["dialer-proxy"]
                    .as_str()
                    .is_none_or(|dialer| dialer.trim().is_empty()),
                "直连节点不能设置前置代理"
            );
        } else {
            ensure!(
                proxy["name"].as_str() == Some(node.name.as_str())
                    && proxy["type"].as_str() == Some(node.protocol.as_str())
                    && proxy["server"].as_str() == Some(node.server.as_str())
                    && proxy["port"].as_u64() == Some(node.port as u64),
                "节点摘要与实际连接参数不一致"
            );
            if let Some(iface) = proxy["interface-name"].as_str() {
                if !iface.trim().is_empty() {
                    validate_backup_interface(iface, "节点出站网卡")?;
                }
            }
        }
        if node.subscription_id.is_some() && crate::node_files::contains_reference(proxy) {
            bail!("备份中的订阅节点不能引用本机文件：{}", node.name);
        }
        let mut copy = node.proxy.clone();
        rewrite_files(
            &mut copy,
            Path::new("/vela-restore-validation"),
            &archive.attachments,
        )?;
        ensure!(
            ids.insert(&node.id) && names.insert(&node.name),
            "节点 ID 或名称重复"
        );
        ensure!(
            node.subscription_id
                .as_ref()
                .is_none_or(|s| source_ids.contains(s)),
            "节点引用了不存在的订阅"
        );
        if !node.is_direct() {
            ensure!(
                node.port != 0 && !node.server.is_empty(),
                "节点服务器或端口无效"
            );
        }
    }
    crate::nodes::validate_dependencies(&archive.config.nodes)?;
    for (domain, node_id) in &archive.config.dns.policy_outbounds {
        let node = archive
            .config
            .node(node_id)
            .ok_or_else(|| anyhow::anyhow!("DNS 查询出口（{domain}）引用了不存在的节点"))?;
        ensure!(
            node.is_direct(),
            "DNS 查询出口（{domain}）仅支持绑定直连网卡节点"
        );
    }
    if let Some(iface) = archive.config.default_outbound_interface.as_deref() {
        validate_backup_interface(iface, "默认出站网卡")?;
    }
    crate::core::validate_lan_listen_interfaces(&archive.config.lan_listen_interfaces, &[])?;
    crate::core::normalize_lan_allowed_ips(&archive.config.lan_allowed_ips)?;
    for (node_id, iface) in &archive.config.direct_interface_overrides {
        let node = archive
            .config
            .node(node_id)
            .ok_or_else(|| anyhow::anyhow!("网卡覆写引用了不存在的节点"))?;
        validate_backup_interface_override(iface, !node.is_direct(), "节点本地网卡覆写")?;
    }
    let mut rules = HashSet::new();
    for rule in &archive.config.rules {
        rule.validate().map_err(anyhow::Error::msg)?;
        ensure!(rules.insert(&rule.id), "规则 ID 重复");
        ensure!(
            rule.subscription_id
                .as_ref()
                .is_none_or(|s| source_ids.contains(s)),
            "规则引用了不存在的订阅"
        );
        if rule.target.kind == crate::models::TargetKind::Node {
            ensure!(
                rule.target
                    .value
                    .as_ref()
                    .is_some_and(|id| ids.contains(id)),
                "规则目标节点不存在"
            );
        }
    }
    for (rule_id, iface) in &archive.config.rule_interface_overrides {
        let rule = archive
            .config
            .rules
            .iter()
            .find(|r| &r.id == rule_id)
            .ok_or_else(|| anyhow::anyhow!("规则网卡覆写引用了不存在的规则"))?;
        ensure!(
            rule.target.kind != crate::models::TargetKind::Reject,
            "拒绝规则不支持本地网卡覆写"
        );
        validate_backup_interface_override(iface, true, "规则本地网卡覆写")?;
    }
    for id in archive.config.region_pins.values() {
        ensure!(ids.contains(id), "固定节点引用了不存在的节点");
    }
    let mut attachment_size = 0;
    for (id, bytes) in &archive.attachments {
        ensure!(
            id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "附件 ID 无效"
        );
        let bytes = STANDARD.decode(bytes)?;
        attachment_size += bytes.len();
        ensure!(attachment_size <= MAX_ARCHIVE / 2, "附件总大小超过限制");
        ensure!(
            bytes.len() <= 4 * 1024 * 1024 && format!("{:x}", Sha256::digest(&bytes)) == *id,
            "附件校验失败"
        );
    }
    Ok(())
}
fn rewrite_files(
    value: &mut serde_yaml::Value,
    data_dir: &Path,
    files: &BTreeMap<String, String>,
) -> Result<()> {
    match value {
        serde_yaml::Value::String(text) => {
            if let Some(id) = crate::node_files::attachment_id(text) {
                ensure!(files.contains_key(id), "备份缺少引用附件");
                *text = data_dir
                    .join("attachments")
                    .join(id)
                    .to_string_lossy()
                    .into();
            }
        }
        serde_yaml::Value::Mapping(map) => {
            for (_, v) in map {
                rewrite_files(v, data_dir, files)?;
            }
        }
        serde_yaml::Value::Sequence(items) => {
            for v in items {
                rewrite_files(v, data_dir, files)?;
            }
        }
        _ => {}
    }
    Ok(())
}
impl AppInner {
    pub async fn export_backup(
        &self,
        password: String,
        encrypted: bool,
        device: bool,
        files: bool,
    ) -> Result<Option<String>> {
        let data = self.data.read().await.clone();
        let file_base = self.runtime_dir.clone();
        let bytes = tokio::task::spawn_blocking(move || {
            let archive = archive(&data, device, files, Vec::new(), &file_base)?;
            if encrypted {
                encrypt(&archive, &Zeroizing::new(password))
            } else {
                encrypt_plain(&archive)
            }
        })
        .await??;
        let file = rfd::AsyncFileDialog::new()
            .set_title(if encrypted {
                "导出加密配置备份"
            } else {
                "导出未加密配置备份"
            })
            .set_file_name(format!(
                "Vela-{}.{EXTENSION}",
                Utc::now().format("%Y%m%d-%H%M")
            ))
            .add_filter("Vela 配置", &[EXTENSION])
            .save_file()
            .await;
        let Some(file) = file else {
            return Ok(None);
        };
        storage::atomic_write(file.path(), &bytes).await?;
        Ok(Some(file.path().to_string_lossy().into()))
    }
    pub async fn preview_backup(&self, password: Option<String>) -> Result<Option<RestorePreview>> {
        let file = rfd::AsyncFileDialog::new()
            .set_title("导入 Vela 配置")
            .add_filter("Vela 配置（含旧版备份）", &[EXTENSION, LEGACY_EXTENSION])
            .pick_file()
            .await;
        let Some(file) = file else {
            return Ok(None);
        };
        ensure!(
            tokio::fs::metadata(file.path()).await?.len() <= MAX_ARCHIVE as u64,
            "配置包超过大小限制"
        );
        let bytes = tokio::fs::read(file.path()).await?;
        let password = password.unwrap_or_default();
        let (mut archive, plain) = tokio::task::spawn_blocking(move || {
            decode(&bytes, Some(Zeroizing::new(password).as_str()))
        })
        .await??;
        if plain {
            archive
                .warnings
                .push("这是未加密备份：订阅地址、节点密码等敏感信息以明文保存。".into());
        }
        self.stage_restore(archive, "本地备份".into())
            .await
            .map(Some)
    }
    pub async fn stage_restore(&self, archive: Archive, source: String) -> Result<RestorePreview> {
        self.stage_restore_with_context(archive, source, None, None)
            .await?
            .context("本机配置已变化，请重新预览")
    }

    pub(crate) async fn stage_restore_with_context(
        &self,
        archive: Archive,
        source: String,
        cloud: Option<crate::sync::CloudRestore>,
        expected_local_hash: Option<&str>,
    ) -> Result<Option<RestorePreview>> {
        let _config = self.config_apply.lock().await;
        validate_archive(&archive)?;
        let (baseline_hash, current_sub_count, current_node_count, current_rule_count, mut candidate) = {
            let data = self.data.read().await;
            if expected_local_hash.is_some_and(|hash| config_hash(&data, &self.runtime_dir) != hash) {
                return Ok(None);
            }
            let mut candidate = archive.config.clone();
            if !archive.device_preferences {
                candidate.connection_mode = data.connection_mode;
                candidate.allow_lan = data.allow_lan;
                candidate.lan_listen_interfaces = data.lan_listen_interfaces.clone();
                candidate.lan_allowed_ips = data.lan_allowed_ips.clone();
                candidate.proxy_port = data.proxy_port;
                candidate.dns_enhanced = data.dns_enhanced;
                candidate.dns = data.dns.clone();
                candidate.tun = data.tun.clone();
                candidate.ipv6_enabled = data.ipv6_enabled;
                candidate.default_outbound_interface = data.default_outbound_interface.clone();
                candidate.direct_interface_overrides = data.direct_interface_overrides.clone();
                candidate.rule_interface_overrides = data.rule_interface_overrides.clone();
            }
            (
                full_config_hash(&data),
                data.subscriptions.len(),
                data.nodes.len(),
                data.rules.len(),
                candidate,
            )
        };
        let token = uuid::Uuid::new_v4().to_string();
        for node in &mut candidate.nodes {
            crate::node_files::visit_all(&mut node.proxy, &mut |text| {
                if let Some(id) = crate::node_files::attachment_id(text) {
                    *text = String::from_utf8(
                        STANDARD.decode(archive.attachments.get(id).context("备份附件缺失")?)?,
                    )
                    .context("备份附件不是有效文本")?;
                }
                Ok(())
            })?;
        }
        let mut capacity = crate::capacity::measure(&candidate, &self.runtime_dir)?;
        capacity.backup_bytes = serde_json::to_vec(&archive)?.len();
        capacity.validate(candidate.connection_mode)?;
        let mut warnings = archive.warnings.clone();
        warnings.extend(capacity.warnings);
        let needs_iface_preview = candidate.default_outbound_interface.is_some()
            || (archive.device_preferences
                && ((candidate.allow_lan && !candidate.lan_listen_interfaces.is_empty())
                    || !candidate.tun.exclude_interfaces.is_empty()
                    || !candidate.tun.include_interfaces.is_empty()))
            || candidate
                .nodes
                .iter()
                .any(|n| candidate.node_available(n) && candidate.effective_node_interface(n).is_some())
            || candidate
                .rules
                .iter()
                .any(|r| r.enabled && candidate.effective_rule_interface(r).is_some());
        if needs_iface_preview {
            let own_tun = self.own_tun_interface_names().await;
            let fake_ip_net = candidate.dns.effective_fake_ip_net();
            let active_ifaces = tokio::task::spawn_blocking(move || {
                crate::network_interfaces::active_interface_names(&own_tun, Some(fake_ip_net))
            })
            .await
            .unwrap_or_default();
            if !active_ifaces.is_empty() {
                if let Some(iface) = candidate.default_outbound_interface.as_deref() {
                    if !active_ifaces.contains(iface) {
                        warnings.push(format!(
                            "默认出站网卡「{iface}」当前在本机未检测到，恢复后请在设置中调整或切回跟随系统。"
                        ));
                    }
                }
                if archive.device_preferences && candidate.allow_lan {
                    let missing_lan: Vec<&str> = candidate
                        .lan_listen_interfaces
                        .iter()
                        .map(String::as_str)
                        .filter(|iface| !active_ifaces.contains(*iface))
                        .collect();
                    if !missing_lan.is_empty() {
                        warnings.push(format!(
                            "局域网共享监听网卡（{}）当前在本机未检测到，恢复后请在设置中重新选择监听网卡。",
                            missing_lan.join("、")
                        ));
                    }
                }
                if archive.device_preferences {
                    let missing_exclude: Vec<&str> = candidate
                        .tun
                        .exclude_interfaces
                        .iter()
                        .map(String::as_str)
                        .filter(|iface| !active_ifaces.contains(*iface))
                        .collect();
                    if !missing_exclude.is_empty() {
                        warnings.push(format!(
                            "TUN 排除网卡（{}）当前在本机未检测到，恢复后请在设置中检查。",
                            missing_exclude.join("、")
                        ));
                    }
                    let missing_include: Vec<&str> = candidate
                        .tun
                        .include_interfaces
                        .iter()
                        .map(String::as_str)
                        .filter(|iface| !active_ifaces.contains(*iface))
                        .collect();
                    if !missing_include.is_empty() {
                        warnings.push(format!(
                            "TUN 仅接管网卡（{}）当前在本机未检测到，恢复后请在设置中检查。",
                            missing_include.join("、")
                        ));
                    }
                }
                let mut missing_node_ifaces = std::collections::BTreeSet::new();
                let mut missing_node_names = Vec::new();
                for node in candidate.nodes.iter().filter(|n| candidate.node_available(n)) {
                    if let Some(iface) = candidate.effective_node_interface(node) {
                        if !active_ifaces.contains(iface) {
                            missing_node_ifaces.insert(iface.to_string());
                            missing_node_names.push(node.name.clone());
                        }
                    }
                }
                if !missing_node_names.is_empty() {
                    let sample = if missing_node_names.len() > 3 {
                        format!(
                            "{} 等 {} 个节点",
                            missing_node_names[..3].join("、"),
                            missing_node_names.len()
                        )
                    } else {
                        missing_node_names.join("、")
                    };
                    let iface_list = missing_node_ifaces.into_iter().collect::<Vec<_>>().join("、");
                    warnings.push(format!(
                        "{sample} 绑定的出站网卡（{iface_list}）当前在本机未检测到，恢复后可在节点页设置本机网卡映射（不影响云同步）。"
                    ));
                }
                let mut missing_rule_ifaces = std::collections::BTreeSet::new();
                let mut missing_rule_count = 0usize;
                for rule in candidate.rules.iter().filter(|r| r.enabled) {
                    if let Some(iface) = candidate.effective_rule_interface(rule) {
                        if !active_ifaces.contains(iface) {
                            missing_rule_count += 1;
                            missing_rule_ifaces.insert(iface.to_string());
                        }
                    }
                }
                if !missing_rule_ifaces.is_empty() {
                    let list = missing_rule_ifaces.into_iter().collect::<Vec<_>>().join("、");
                    warnings.push(format!(
                        "{missing_rule_count} 条启用规则指定的出站网卡（{list}）当前在本机未检测到，恢复后可在规则页设置本机网卡映射（不影响云同步）。"
                    ));
                }
            }
        }
        warnings.push(format!(
            "完整备份 {:.2} / 12 MiB；当前 TUN 请求 {} / 8 MiB",
            capacity.backup_bytes as f64 / 1048576.0,
            capacity
                .tun_bytes
                .map(|n| format!("{:.2}", n as f64 / 1048576.0))
                .unwrap_or_else(|| "待连接校验".into())
        ));
        warnings.push("恢复后不会自动连接；节点将在本机重新核验。".into());
        let preview = RestorePreview {
            token: token.clone(),
            created_at: archive.created_at,
            subscriptions: archive.config.subscriptions.len(),
            nodes: archive.config.nodes.len(),
            rules: archive.config.rules.len(),
            current_subscriptions: current_sub_count,
            current_nodes: current_node_count,
            current_rules: current_rule_count,
            device_preferences: archive.device_preferences,
            warnings,
            source: source.clone(),
        };
        *self.pending_restore.lock().await = Some(PendingRestore {
            token,
            archive,
            baseline: baseline_hash,
            source,
            cloud,
        });
        Ok(Some(preview))
    }
    pub async fn apply_restore(self: &Arc<Self>, token: String) -> Result<ActionResult> {
        let _guard = self.lock_config_after_background_scan().await?;
        self.ensure_not_scanning().await?;
        let _sync_guard = self
            .sync_operation
            .try_lock()
            .map_err(|_| anyhow::anyhow!("同步进行中，请稍后恢复配置"))?;
        ensure!(
            !self.connection.lock().await.starting,
            "正在建立连接，请稍候"
        );
        let pending = self
            .pending_restore
            .lock()
            .await
            .clone()
            .context("恢复预览已过期，请重新选择备份")?;
        ensure!(pending.token == token, "恢复预览不匹配");
        let old = self.data.read().await.clone();
        ensure!(
            full_config_hash(&old) == pending.baseline,
            "预览后本机配置已变化，请重新预览以免覆盖新修改"
        );
        let mut next = pending.archive.config;
        if !pending.archive.device_preferences {
            next.connection_mode = old.connection_mode;
            next.allow_lan = old.allow_lan;
            next.lan_listen_interfaces = old.lan_listen_interfaces.clone();
            next.lan_allowed_ips = old.lan_allowed_ips.clone();
            next.proxy_port = old.proxy_port;
            next.dns_enhanced = old.dns_enhanced;
            next.dns = old.dns.clone();
            next.tun = old.tun.clone();
            next.ipv6_enabled = old.ipv6_enabled;
            next.default_outbound_interface = old.default_outbound_interface.clone();
            next.direct_interface_overrides = old.direct_interface_overrides.clone();
            next.rule_interface_overrides = old.rule_interface_overrides.clone();
            next.close_connections_on_switch = old.close_connections_on_switch;
            next.silent_start = old.silent_start;
            next.auto_connect = old.auto_connect;
            next.system_proxy_bypass = old.system_proxy_bypass.clone();
            next.core_auto_check = old.core_auto_check;
            next.core_auto_update = old.core_auto_update;
            next.maintenance = old.maintenance.clone();
        }
        for (id, bytes) in &pending.archive.attachments {
            storage::atomic_write(
                &self.data_dir.join("attachments").join(id),
                &STANDARD.decode(bytes)?,
            )
            .await?;
        }
        for node in &mut next.nodes {
            rewrite_files(
                &mut node.proxy,
                &self.data_dir,
                &pending.archive.attachments,
            )?;
            node.geo = None;
            node.latency_ms = None;
            node.checked_at = None;
            node.probe_error = None;
        }
        if !next.nodes.is_empty() {
            self.validate_complete_nodes(&next.nodes).await?;
        }
        let prior_dns_outbounds = next.dns.policy_outbounds.len();
        next.normalize();
        let dropped_dns_outbounds = prior_dns_outbounds.saturating_sub(next.dns.policy_outbounds.len());
        let own_tun = self.own_tun_interface_names().await;
        crate::tun::validate_network_invariants(&next, &own_tun)?;
        self.check_capacity(&next).await?;
        if self.connection.lock().await.connected {
            self.disconnect_locked().await?;
        }
        let restored_theme = next.theme;
        *self.data.write().await = next;
        if let Err(error) = self.persist().await {
            *self.data.write().await = old;
            let _ = self.persist().await;
            return Err(error.context("恢复写入失败，已保留原配置"));
        }
        *self.pending_restore.lock().await = None;
        self.apply_native_theme(restored_theme)?;
        let sync_warning = self.sync_after_restore(pending.cloud).await.err();
        if let Some(error) = &sync_warning {
            self.report_restore_sync_error(error).await;
        }
        drop(_guard);
        if self
            .data
            .read()
            .await
            .nodes
            .iter()
            .any(|node| node.needs_geo_verification())
        {
            let _ = self.start_scan(None).await;
        }
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some(format!(
                "已恢复{}，原配置已保留快照{}{}",
                pending.source,
                if dropped_dns_outbounds > 0 {
                    format!("；已自动清除 {dropped_dns_outbounds} 条失效的本机 DNS 出口绑定")
                } else {
                    String::new()
                },
                sync_warning
                    .map(|e| format!("；同步记录保存失败，请重新同步：{e}"))
                    .unwrap_or_default()
            )),
        })
    }
    pub async fn snapshots(&self) -> Result<Vec<SnapshotView>> {
        let dir = self.data_dir.join("snapshots");
        let mut result = Vec::new();
        let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
            return Ok(result);
        };
        while let Some(entry) = entries.next_entry().await? {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.ends_with(".json") {
                continue;
            }
            let meta = entry.metadata().await?;
            result.push(SnapshotView {
                name,
                size: meta.len(),
                created_at: meta.modified()?.into(),
            });
        }
        result.sort_by(|a, b| b.name.cmp(&a.name));
        Ok(result)
    }
    pub async fn preview_snapshot(&self, name: String) -> Result<RestorePreview> {
        ensure!(
            self.snapshots().await?.iter().any(|s| s.name == name),
            "快照不存在"
        );
        let mut config: StoredState = serde_json::from_slice(
            &tokio::fs::read(self.data_dir.join("snapshots").join(name)).await?,
        )?;
        config.normalize();
        ensure!(
            config.version <= DATA_VERSION,
            "快照由更新版本创建，请更新 Vela"
        );
        self.stage_restore(
            archive(&config, true, false, Vec::new(), &self.runtime_dir)?,
            "自动快照".into(),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestDir, config};

    #[test]
    fn legacy_backup_restores_attachments_and_reexports_as_vela_without_hash_changes() {
        // Captured from the previous implementation, not generated by this reader.
        let bytes = include_bytes!("../test-data/legacy-pinroute.prbackup");
        let archived = decrypt(bytes, "legacy-fixture-password").unwrap();
        let dir = TestDir::new();
        assert_eq!(
            config_hash(&archived.config, dir.path()),
            archived.content_hash
        );
        assert!(
            archived.config.nodes[0].proxy["certificate"]
                .as_str()
                .unwrap()
                .starts_with("$pinroute-file:")
        );
        let mut restored = archived.config.clone();
        std::fs::create_dir(dir.path().join("attachments")).unwrap();
        for (id, value) in &archived.attachments {
            std::fs::write(
                dir.path().join("attachments").join(id),
                STANDARD.decode(value).unwrap(),
            )
            .unwrap();
        }
        rewrite_files(
            &mut restored.nodes[0].proxy,
            dir.path(),
            &archived.attachments,
        )
        .unwrap();
        assert_eq!(config_hash(&restored, dir.path()), archived.content_hash);
        let next = archive(&restored, false, true, vec![], dir.path()).unwrap();
        assert_eq!(next.content_hash, archived.content_hash);
        assert!(
            next.config.nodes[0].proxy["certificate"]
                .as_str()
                .unwrap()
                .starts_with("$vela-file:")
        );
        let encoded = encrypt(&next, "next-fixture-password").unwrap();
        let mut envelope: Envelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(envelope.format, "Vela");
        let decoded = decrypt(&encoded, "next-fixture-password").unwrap();
        assert_eq!(decoded.attachments, archived.attachments);
        envelope.format = "PinRoute".into();
        assert!(
            decrypt(
                &serde_json::to_vec(&envelope).unwrap(),
                "next-fixture-password"
            )
            .is_err(),
            "format identity must be authenticated"
        );
    }

    #[test]
    fn encrypted_backup_authenticates_password_and_content() {
        let config = config();
        let archive = archive(&config, false, true, vec![], Path::new(".")).unwrap();
        let bytes = encrypt(&archive, "test-password").unwrap();
        assert_eq!(
            serde_json::from_slice::<Envelope>(&bytes).unwrap().format,
            "Vela"
        );
        assert!(!String::from_utf8_lossy(&bytes).contains("test-secret"));
        let decoded = decrypt(&bytes, "test-password").unwrap();
        assert_eq!(decoded.config.nodes[0].proxy, archive.config.nodes[0].proxy);
        assert!(
            decrypt(&bytes, "wrong-password")
                .unwrap_err()
                .to_string()
                .contains("密码错误")
        );
        let mut envelope: Envelope = serde_json::from_slice(&bytes).unwrap();
        let mut ciphertext = STANDARD.decode(&envelope.ciphertext).unwrap();
        ciphertext[0] ^= 1;
        envelope.ciphertext = STANDARD.encode(ciphertext);
        assert!(decrypt(&serde_json::to_vec(&envelope).unwrap(), "test-password").is_err());
        assert!(encrypt(&archive, "short").is_err());
    }

    #[test]
    fn plain_backup_needs_no_password_and_encrypted_backup_still_does() {
        let archive = archive(&config(), false, true, vec![], Path::new(".")).unwrap();
        let plain = encrypt_plain(&archive).unwrap();
        assert!(String::from_utf8_lossy(&plain).contains("\"version\":0"));
        let (decoded, was_plain) = decode(&plain, None).unwrap();
        assert!(was_plain);
        assert_eq!(decoded.revision, archive.revision);
        let (decoded, was_plain) = decode(&plain, Some("ignored")).unwrap();
        assert!(was_plain);
        assert_eq!(decoded.revision, archive.revision);

        let encrypted = encrypt(&archive, "test-password").unwrap();
        assert!(
            decode(&encrypted, None)
                .unwrap_err()
                .to_string()
                .contains("请输入备份密码")
        );
        let (decoded, was_plain) = decode(&encrypted, Some("test-password")).unwrap();
        assert!(!was_plain);
        assert_eq!(decoded.revision, archive.revision);
    }

    #[test]
    fn archive_rejects_broken_references_future_schemas_and_false_node_summaries() {
        let good = archive(&config(), false, false, vec![], Path::new(".")).unwrap();
        let mut bad = good.clone();
        bad.config.version = DATA_VERSION + 1;
        assert!(validate_archive(&bad).is_err());
        let mut bad = good.clone();
        bad.config.nodes[0].server = "other.example".into();
        assert!(
            validate_archive(&bad)
                .unwrap_err()
                .to_string()
                .contains("摘要")
        );
        let mut bad = good.clone();
        bad.config.region_pins.insert("US".into(), "missing".into());
        assert!(validate_archive(&bad).is_err());
        let mut bad = good.clone();
        bad.config.nodes[0].subscription_id = Some("missing".into());
        assert!(validate_archive(&bad).is_err());
        let mut bad = good.clone();
        bad.parents.push(bad.revision.clone());
        assert!(validate_archive(&bad).is_err());
        let mut bad = good;
        bad.config.nodes.push(bad.config.nodes[0].clone());
        assert!(validate_archive(&bad).is_err());
    }

    #[test]
    fn packaged_files_are_verified_and_keep_the_same_sync_hash_after_restore() {
        let dir = TestDir::new();
        let cert = dir.path().join("certificate.pem");
        std::fs::write(&cert, b"test certificate").unwrap();
        let mut data = config();
        data.nodes[0].proxy["certificate"] = serde_yaml::Value::String("./certificate.pem".into());
        data.nodes[0].proxy["plugin-opts"] =
            serde_yaml::from_str("nested:\n  certificate: ./certificate.pem\n").unwrap();
        let archived = archive(&data, false, true, vec![], dir.path()).unwrap();
        assert_eq!(archived.attachments.len(), 1);
        validate_archive(&archived).unwrap();
        let mut restored = archived.config.clone();
        for (id, value) in &archived.attachments {
            std::fs::create_dir_all(dir.path().join("attachments")).unwrap();
            std::fs::write(
                dir.path().join("attachments").join(id),
                STANDARD.decode(value).unwrap(),
            )
            .unwrap();
        }
        rewrite_files(
            &mut restored.nodes[0].proxy,
            dir.path(),
            &archived.attachments,
        )
        .unwrap();
        assert_eq!(
            config_hash(&restored, dir.path()),
            config_hash(&data, dir.path())
        );
        assert_eq!(
            restored.nodes[0].proxy["certificate"],
            restored.nodes[0].proxy["plugin-opts"]["nested"]["certificate"]
        );
        crate::node_files::inline(&mut restored.nodes[0].proxy, dir.path()).unwrap();
        assert_eq!(
            restored.nodes[0].proxy["certificate"].as_str(),
            Some("test certificate")
        );
        let mut bad = archived.clone();
        bad.attachments.clear();
        assert!(validate_archive(&bad).is_err());
        let mut bad = archived;
        *bad.attachments.values_mut().next().unwrap() = STANDARD.encode("changed");
        assert!(validate_archive(&bad).is_err());
        let unpackaged = archive(&data, false, false, vec![], dir.path()).unwrap();
        assert!(!unpackaged.warnings.is_empty());
    }

    #[test]
    fn runtime_cache_and_device_settings_do_not_create_cloud_revisions() {
        let mut data = config();
        let original = config_hash(&data, Path::new("."));
        data.nodes[0].latency_ms = Some(100);
        data.nodes[0].probe_error = Some("offline".into());
        data.nodes[0].checked_at = Some(Utc::now());
        data.allow_lan = true;
        data.proxy_port = 17990;
        data.ipv6_enabled = true;
        data.connection_mode = crate::models::ConnectionMode::Tun;
        assert_eq!(config_hash(&data, Path::new(".")), original);
        let portable = portable_config(&data, false);
        assert_eq!(portable.proxy_port, 7890);
        assert_eq!(portable_config(&data, true).proxy_port, 17990);
        assert!(!portable.allow_lan && portable.nodes[0].checked_at.is_none());
        data.nodes[0].proxy["password"] = serde_yaml::Value::String("new-secret".into());
        assert_ne!(config_hash(&data, Path::new(".")), original);
    }
}

#[cfg(test)]
mod audit_additional {
    use super::*;

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core"]
    async fn complete_restore_uses_real_mihomo_and_discards_broken_old_nodes() {
        let dir = crate::test_support::TestDir::new();
        let mut old = crate::test_support::config();
        old.nodes[0].name = "Broken".into();
        old.nodes[0].proxy["name"] = "Broken".into();
        old.nodes[0].proxy["certificate"] = dir
            .path()
            .join("deleted.pem")
            .to_string_lossy()
            .to_string()
            .into();
        let app = crate::test_support::app(dir.path(), old.clone());
        app.persist().await.unwrap();
        let mut good = crate::test_support::config();
        good.nodes[0].subscription_id = Some("restored-source".into());
        good.nodes[0].manual = false;
        good.subscriptions.push(
            serde_json::from_value(serde_json::json!({
                "id":"restored-source", "name":"restored", "url":null, "createdAt":Utc::now(),
                "updatedAt":null, "nodeCount":1, "lastError":null, "enabled":false,
            }))
            .unwrap(),
        );
        // The old import-as-merge validator actually fails on the missing old file.
        assert!(
            app.validate_imported_nodes(&good.nodes)
                .await
                .unwrap_err()
                .to_string()
                .contains("Broken")
        );
        let bytes = encrypt(
            &archive(&good, false, true, vec![], dir.path()).unwrap(),
            "audit-password",
        )
        .unwrap();
        let preview = app
            .stage_restore(
                decrypt(&bytes, "audit-password").unwrap(),
                "integration fixture".into(),
            )
            .await
            .unwrap();
        app.apply_restore(preview.token).await.unwrap();
        let loaded = storage::load_state(dir.path()).await.unwrap();
        assert_eq!(loaded.nodes.len(), 1);
        assert_eq!(loaded.nodes[0].id, good.nodes[0].id);
        assert!(!app.scan.lock().await.running);
        assert_eq!(app.snapshots().await.unwrap().len(), 1);
    }

    #[test]
    fn archive_limits_allow_many_sources_and_reject_oversize_before_export() {
        let mut data = StoredState::default();
        for i in 0..201 {
            data.subscriptions.push(
                serde_json::from_value(serde_json::json!({
                    "id":format!("source-{i}"), "name":"source", "url":null,
                    "createdAt":Utc::now(), "updatedAt":null, "nodeCount":0, "lastError":null,
                }))
                .unwrap(),
            );
        }
        let mut backup = archive(&data, false, false, vec![], Path::new(".")).unwrap();
        let bytes = encrypt(&backup, "audit-password").unwrap();
        assert_eq!(
            decrypt(&bytes, "audit-password")
                .unwrap()
                .config
                .subscriptions
                .len(),
            201
        );
        backup.config.subscriptions[0].content = Some("x".repeat(MAX_ARCHIVE / 2));
        assert!(
            encrypt(&backup, "audit-password")
                .unwrap_err()
                .to_string()
                .contains("12 MB")
        );
    }

    #[test]
    fn audit_generated_backup_must_be_restorable_with_multiple_subscriptions() {
        let mut state = crate::test_support::config();
        let original = state.nodes.remove(0);
        for (source_id, count) in [("source-a", 1000), ("source-b", 1001)] {
            state.subscriptions.push(
                serde_json::from_value(serde_json::json!({
                    "id": source_id, "name": source_id, "url": null,
                    "createdAt": Utc::now(), "updatedAt": null,
                    "nodeCount": count, "lastError": null
                }))
                .unwrap(),
            );
            for i in 0..count {
                let mut node = original.clone();
                node.id = format!("{source_id}-{i}");
                node.name = node.id.clone();
                node.proxy["name"] = node.name.clone().into();
                node.subscription_id = Some(source_id.into());
                node.manual = false;
                state.nodes.push(node);
            }
        }
        let archive = archive(&state, false, false, vec![], Path::new(".")).unwrap();
        let encrypted = encrypt(&archive, "audit-password").unwrap();
        let result = decrypt(&encrypted, "audit-password");
        assert!(
            result.is_ok(),
            "export succeeded but restore rejected it: {:?}",
            result.err()
        );
    }

    #[tokio::test]
    async fn apply_restore_without_device_preferences_preserves_auto_connect_and_bypass() {
        let dir = crate::test_support::TestDir::new();
        let mut local = crate::test_support::config();
        local.nodes.clear();
        local.auto_connect = true;
        local.system_proxy_bypass = crate::system_proxy::SystemProxyBypassPreferences {
            use_defaults: true,
            custom_entries: vec!["*.corp.internal".into()],
        };
        let app = crate::test_support::app(dir.path(), local.clone());

        let mut remote = crate::test_support::config();
        remote.nodes.clear();
        remote.auto_connect = false;
        remote.system_proxy_bypass = Default::default();
        let arc = archive(&remote, false, false, vec![], dir.path()).unwrap();
        let preview = app
            .stage_restore(arc, "test-backup".into())
            .await
            .unwrap();
        app.apply_restore(preview.token).await.unwrap();

        let restored = app.data.read().await;
        assert!(restored.auto_connect, "local auto_connect must be preserved");
        assert_eq!(
            restored.system_proxy_bypass.custom_entries,
            vec!["*.corp.internal"]
        );
    }

    #[tokio::test]
    async fn direct_node_and_default_interface_backup_and_restore_preview() {
        let dir = crate::test_support::TestDir::new();
        let mut local = crate::test_support::config();
        local.default_outbound_interface = Some("en0".into());
        local.direct_interface_overrides.insert("n1".into(), "en1".into());
        let app = crate::test_support::app(dir.path(), local);

        assert!(portable_config(&*app.data.read().await, false)
            .default_outbound_interface
            .is_none());
        assert!(portable_config(&*app.data.read().await, false)
            .direct_interface_overrides
            .is_empty());
        assert_eq!(
            portable_config(&*app.data.read().await, true)
                .default_outbound_interface
                .as_deref(),
            Some("en0")
        );

        let mut remote = crate::test_support::config();
        remote.nodes.clear();
        remote.nodes.push(crate::models::ManagedNode {
            id: "direct-lan".into(),
            name: "LAN Direct".into(),
            protocol: "direct".into(),
            server: String::new(),
            port: 0,
            subscription_id: None,
            manual: true,
            proxy: serde_yaml::from_str(
                "name: LAN Direct\ntype: direct\ninterface-name: missing-nic-xyz-999",
            )
            .unwrap(),
            geo: None,
            latency_ms: None,
            checked_at: None,
            probe_error: None,
        });
        let arc = archive(&remote, false, false, vec![], dir.path()).unwrap();
        let preview = app.stage_restore(arc, "direct-backup".into()).await.unwrap();
        assert!(
            preview
                .warnings
                .iter()
                .any(|w| w.contains("missing-nic-xyz-999")),
            "expected missing NIC warning, got {:?}",
            preview.warnings
        );
        app.apply_restore(preview.token).await.unwrap();
        let restored = app.data.read().await;
        assert_eq!(
            restored.default_outbound_interface.as_deref(),
            Some("en0"),
            "device-local default outbound interface must survive non-device restore"
        );
        assert!(restored.nodes.iter().any(|n| n.id == "direct-lan"));
    }

    #[test]
    fn validate_archive_rejects_own_tun_and_control_chars_in_nic_fields() {
        let dir = crate::test_support::TestDir::new();
        let direct_node = crate::models::ManagedNode {
            id: "direct-1".into(),
            name: "LAN Direct".into(),
            protocol: "direct".into(),
            server: String::new(),
            port: 0,
            subscription_id: None,
            manual: true,
            proxy: serde_yaml::from_str("name: LAN Direct\ntype: direct\ninterface-name: en5")
                .unwrap(),
            geo: None,
            latency_ms: None,
            checked_at: None,
            probe_error: None,
        };

        // 1. default_outbound_interface own-TUN & control char
        let mut cfg = crate::test_support::config();
        let mut arc = archive(&cfg, false, false, vec![], dir.path()).unwrap();
        arc.config.default_outbound_interface = Some("vela0".into());
        assert!(validate_archive(&arc).is_err());

        arc.config.default_outbound_interface = Some("en0\n".into());
        assert!(validate_archive(&arc).is_err());

        // 2. direct_interface_overrides own-TUN & control char
        cfg.nodes.push(direct_node.clone());
        let mut arc = archive(&cfg, false, false, vec![], dir.path()).unwrap();
        arc.config
            .direct_interface_overrides
            .insert("direct-1".into(), "vela0".into());
        assert!(validate_archive(&arc).is_err());

        arc.config
            .direct_interface_overrides
            .insert("direct-1".into(), "en5\t".into());
        assert!(validate_archive(&arc).is_err());

        // 3. direct node interface-name own-TUN & control char
        let mut cfg = crate::test_support::config();
        let mut bad_direct = direct_node.clone();
        bad_direct.proxy =
            serde_yaml::from_str("name: LAN Direct\ntype: direct\ninterface-name: vela0").unwrap();
        cfg.nodes.push(bad_direct);
        let arc = archive(&cfg, false, false, vec![], dir.path()).unwrap();
        assert!(validate_archive(&arc).is_err());

        let mut cfg = crate::test_support::config();
        let mut bad_direct = direct_node;
        bad_direct.proxy =
            serde_yaml::from_str("name: LAN Direct\ntype: direct\ninterface-name: \"en5\\n\"")
                .unwrap();
        cfg.nodes.push(bad_direct);
        let arc = archive(&cfg, false, false, vec![], dir.path()).unwrap();
        assert!(validate_archive(&arc).is_err());
    }

    #[tokio::test]
    async fn device_local_node_and_rule_overrides_keep_hash_stable_and_warn_on_missing_nics() {
        let dir = crate::test_support::TestDir::new();
        let mut local = crate::test_support::config();
        local.nodes[0].proxy["interface-name"] = serde_yaml::Value::String("en-remote-node".into());
        local.rules.push(crate::models::RouteRule {
            id: "r-sync".into(),
            match_type: crate::models::MatchType::DomainSuffix,
            value: "sync.example".into(),
            target: crate::models::RuleTarget {
                kind: crate::models::TargetKind::Direct,
                value: None,
            },
            outbound_interface: Some("en-remote-rule".into()),
            enabled: true,
            no_resolve: None,
            subscription_id: None,
        });
        let base_hash = config_hash(&local, dir.path());

        let mut with_overrides = local.clone();
        with_overrides
            .direct_interface_overrides
            .insert(local.nodes[0].id.clone(), crate::models::INTERFACE_OVERRIDE_DEFAULT.into());
        with_overrides
            .rule_interface_overrides
            .insert("r-sync".into(), "en0".into());
        assert_eq!(config_hash(&with_overrides, dir.path()), base_hash);
        assert!(portable_config(&with_overrides, false).direct_interface_overrides.is_empty());
        assert!(portable_config(&with_overrides, false).rule_interface_overrides.is_empty());

        // Validation rejects invalid rule_interface_overrides & direct-node __default__.
        let mut bad_arc = archive(&local, false, false, vec![], dir.path()).unwrap();
        bad_arc.config.rule_interface_overrides.insert("r-sync".into(), "vela0".into());
        assert!(validate_archive(&bad_arc).is_err());
        bad_arc.config.rule_interface_overrides.insert("r-sync".into(), "en0\n".into());
        assert!(validate_archive(&bad_arc).is_err());
        bad_arc.config.rule_interface_overrides.insert("missing-rule".into(), "en0".into());
        assert!(validate_archive(&bad_arc).is_err());

        // Non-device restore preserves local overrides and LAN sharing prefs, and warns about missing non-direct node + rule NICs.
        let mut device_state = local.clone();
        device_state.rule_interface_overrides.insert("r-sync".into(), "en-local-rule".into());
        device_state.lan_listen_interfaces = vec!["en0".into()];
        device_state.lan_allowed_ips = vec!["192.168.1.0/24".into()];
        let app = crate::test_support::app(dir.path(), device_state);
        let remote_arc = archive(&local, false, false, vec![], dir.path()).unwrap();
        let preview = app.stage_restore(remote_arc, "cloud".into()).await.unwrap();
        assert!(preview.warnings.iter().any(|w| w.contains("en-remote-node")), "{:?}", preview.warnings);
        assert!(preview.warnings.iter().any(|w| w.contains("en-local-rule")), "{:?}", preview.warnings);
        app.apply_restore(preview.token).await.unwrap();
        let restored = app.data.read().await;
        assert_eq!(
            restored.rule_interface_overrides.get("r-sync").map(String::as_str),
            Some("en-local-rule")
        );
        assert_eq!(restored.lan_listen_interfaces, vec!["en0".to_string()]);
        assert_eq!(restored.lan_allowed_ips, vec!["192.168.1.0/24".to_string()]);

        // Device restore warns on missing default_outbound_interface, lan_listen_interfaces, and tun interface filters.
        let mut dev_remote = local.clone();
        dev_remote.default_outbound_interface = Some("missing-default-999".into());
        dev_remote.allow_lan = true;
        dev_remote.lan_listen_interfaces = vec!["missing-lan-999".into()];
        dev_remote.tun.exclude_interfaces = vec!["missing-tun-ex-999".into()];
        let dev_arc = archive(&dev_remote, true, false, vec![], dir.path()).unwrap();
        let dev_preview = app.stage_restore(dev_arc, "device-backup".into()).await.unwrap();
        assert!(dev_preview.warnings.iter().any(|w| w.contains("missing-default-999")), "{:?}", dev_preview.warnings);
        assert!(dev_preview.warnings.iter().any(|w| w.contains("missing-lan-999")), "{:?}", dev_preview.warnings);
        assert!(dev_preview.warnings.iter().any(|w| w.contains("missing-tun-ex-999")), "{:?}", dev_preview.warnings);

        // validate_archive rejects invalid lan_listen_interfaces / lan_allowed_ips even when allow_lan=false.
        let mut bad_lan_iface = local.clone();
        bad_lan_iface.allow_lan = false;
        bad_lan_iface.lan_listen_interfaces = vec!["en0\n".into()];
        let mut bad_arc = archive(&bad_lan_iface, true, false, vec![], dir.path()).unwrap();
        bad_arc.config.lan_listen_interfaces = vec!["en0\n".into()];
        assert!(validate_archive(&bad_arc).is_err());

        bad_arc.config.lan_listen_interfaces = vec!["vela0".into()];
        assert!(validate_archive(&bad_arc).is_err());

        bad_arc.config.lan_listen_interfaces.clear();
        bad_arc.config.lan_allowed_ips = vec!["not-a-cidr".into()];
        assert!(validate_archive(&bad_arc).is_err());
    }
}
