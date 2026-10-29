use crate::core_manager::{self, CoreResolution};
use crate::local_core::LocalCore;
use crate::mihomo_api::ControllerInfo;
use crate::models::{
    AppSnapshot, ConnectionState, CoreStatus, GeoInfo, NodeView, RegionView, ScanState,
    StoredState, SubscriptionTrafficView, SubscriptionView,
};
use crate::storage;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16};
use tauri::{AppHandle, Manager};
use tokio::sync::{Mutex, RwLock};

pub struct AppState {
    pub inner: Arc<AppInner>,
}

pub struct AppInner {
    pub data_dir: PathBuf,
    pub resource_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub data: RwLock<StoredState>,
    pub scan: Mutex<ScanState>,
    pub connection: Mutex<ConnectionState>,
    pub config_apply: Mutex<()>,
    pub local_core: std::sync::Mutex<Option<LocalCore>>,
    pub runtime_controller: std::sync::Mutex<Option<ControllerInfo>>,
    pub direct_exit: std::sync::Mutex<Option<GeoInfo>>,
    pub helper_token: String,
    pub core: std::sync::RwLock<CoreRuntime>,
    pub core_user_dir: PathBuf,
    pub core_check_running: AtomicBool,
    pub core_install_running: AtomicBool,
    pub scan_cancel: AtomicBool,
    pub heartbeat_running: AtomicBool,
    pub exit_check_running: AtomicBool,
    pub scan_resume_connection: AtomicBool,
    pub runtime_proxy_port: AtomicU16,
}

pub struct CoreRuntime {
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    pub source: String,
    pub latest_version: Option<String>,
    pub checked_at: Option<DateTime<Utc>>,
    pub error: Option<String>,
}

impl AppState {
    pub fn new(app: &AppHandle) -> Result<Self> {
        let data_dir = app.path().app_data_dir().context("无法确定应用数据目录")?;
        migrate_legacy_data(&data_dir)?;
        let resource_dir = app.path().resource_dir().context("无法确定应用资源目录")?;
        std::fs::create_dir_all(&data_dir)?;
        storage::restrict_dir(&data_dir)?;
        let runtime_dir = data_dir.join("runtime");
        std::fs::create_dir_all(&runtime_dir)?;
        storage::restrict_dir(&runtime_dir)?;
        clear_stale_probe_files(&runtime_dir);
        crate::local_core::cleanup_stale(&runtime_dir);
        let mut startup_warning = crate::system_proxy::restore(&data_dir)
            .err()
            .map(|error| format!("启动时清理系统代理失败：{error}"));
        let data = tauri::async_runtime::block_on(storage::load_state(&data_dir))?;
        let helper_token =
            tauri::async_runtime::block_on(storage::load_or_create_token(&data_dir))?;
        let core_resolution = core_manager::resolve_core(&data_dir, &resource_dir);
        if let Some(warning) = core_resolution.warning.as_ref() {
            startup_warning = Some(match startup_warning {
                Some(existing) => format!("{existing}；{warning}"),
                None => warning.clone(),
            });
        }
        if core_resolution.path.is_none() {
            tracing_note("Mihomo core not found in app resources");
        }
        let core_user_dir = core_manager::user_core_dir(&data_dir);
        Ok(Self {
            inner: Arc::new(AppInner {
                data_dir,
                resource_dir,
                runtime_dir,
                data: RwLock::new(data),
                scan: Mutex::new(ScanState::default()),
                connection: Mutex::new(ConnectionState {
                    warning: startup_warning,
                    ..ConnectionState::default()
                }),
                config_apply: Mutex::new(()),
                local_core: std::sync::Mutex::new(None),
                runtime_controller: std::sync::Mutex::new(None),
                direct_exit: std::sync::Mutex::new(None),
                helper_token,
                core: std::sync::RwLock::new(CoreRuntime {
                    path: core_resolution.path,
                    version: core_resolution.version,
                    source: core_resolution.source,
                    latest_version: None,
                    checked_at: None,
                    error: core_resolution.warning,
                }),
                core_user_dir,
                core_check_running: AtomicBool::new(false),
                core_install_running: AtomicBool::new(false),
                scan_cancel: AtomicBool::new(false),
                heartbeat_running: AtomicBool::new(false),
                exit_check_running: AtomicBool::new(false),
                scan_resume_connection: AtomicBool::new(false),
                runtime_proxy_port: AtomicU16::new(0),
            }),
        })
    }
}

fn migrate_legacy_data(data_dir: &std::path::Path) -> Result<()> {
    let Some(parent) = data_dir.parent() else {
        return Ok(());
    };
    let legacy_dir = parent.join("app.pinroute.desktop");
    if !legacy_dir.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(data_dir)?;
    for name in ["state.json", "helper-token", "system-proxy-backup.json"] {
        let source = legacy_dir.join(name);
        let destination = data_dir.join(name);
        if source.is_file() && !destination.exists() {
            std::fs::copy(&source, &destination)?;
            storage::restrict_file(&destination)?;
        }
    }
    Ok(())
}

fn clear_stale_probe_files(runtime_dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(runtime_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("probe-") && (name.ends_with(".yaml") || name.ends_with(".log")) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

impl AppInner {
    pub async fn persist(&self) -> Result<()> {
        let state = self.data.read().await.clone();
        storage::save_state(&self.data_dir, &state).await
    }

    pub async fn snapshot(&self) -> AppSnapshot {
        let data = self.data.read().await;
        let scan = self.scan.lock().await.clone();
        let connection = self.connection.lock().await.clone();
        let direct_exit = self.direct_exit.lock().unwrap().clone();
        self.snapshot_from(&data, scan, connection, direct_exit)
    }

    pub fn core_path(&self) -> Option<PathBuf> {
        self.core.read().unwrap().path.clone()
    }

    pub fn core_version(&self) -> Option<String> {
        self.core.read().unwrap().version.clone()
    }

    pub fn update_core_resolution(&self, resolution: CoreResolution) {
        let mut core = self.core.write().unwrap();
        core.path = resolution.path;
        core.version = resolution.version;
        core.source = resolution.source;
        core.error = resolution.warning;
    }

    fn core_status(&self, data: &StoredState) -> CoreStatus {
        let core = self.core.read().unwrap();
        let current = core.version.as_deref();
        CoreStatus {
            available: core.path.as_ref().is_some_and(|path| path.is_file()),
            version: core.version.clone(),
            path: core
                .path
                .as_ref()
                .map(|path| path.to_string_lossy().to_string()),
            source: core.source.clone(),
            user_dir: self.core_user_dir.to_string_lossy().to_string(),
            binary_name: core_manager::binary_name().to_string(),
            latest_version: core.latest_version.clone(),
            update_available: core
                .latest_version
                .as_deref()
                .is_some_and(|latest| core_manager::is_newer_version(current, latest)),
            checked_at: core.checked_at,
            last_error: core.error.clone(),
            auto_check: data.core_auto_check,
            auto_update: data.core_auto_update,
        }
    }

    fn snapshot_from(
        &self,
        data: &StoredState,
        scan: ScanState,
        connection: ConnectionState,
        direct_exit: Option<GeoInfo>,
    ) -> AppSnapshot {
        let lan_endpoint = if data.allow_lan {
            connection
                .proxy_port
                .and_then(|port| crate::core::lan_ipv4().map(|address| format!("{address}:{port}")))
        } else {
            None
        };
        let subscription_names: HashMap<&str, &str> = data
            .subscriptions
            .iter()
            .map(|source| (source.id.as_str(), source.name.as_str()))
            .collect();
        let nodes = data
            .nodes
            .iter()
            .map(|node| {
                let country_code = node
                    .geo
                    .as_ref()
                    .map(|geo| geo.country_code.to_ascii_uppercase());
                let region_pinned = country_code.as_ref().is_some_and(|code| {
                    data.region_pins.get(code).is_some_and(|id| id == &node.id)
                });
                NodeView {
                    id: node.id.clone(),
                    name: node.name.clone(),
                    protocol: node.protocol.clone(),
                    server: node.server.clone(),
                    port: node.port,
                    manual: node.manual,
                    subscription_id: node.subscription_id.clone(),
                    subscription_name: node
                        .subscription_id
                        .as_deref()
                        .and_then(|id| subscription_names.get(id))
                        .map(|value| (*value).to_string()),
                    geo: node.geo.clone(),
                    latency_ms: node.latency_ms,
                    checked_at: node.checked_at,
                    probe_error: node.probe_error.clone(),
                    selected: region_pinned
                        && country_code.as_deref() == data.selected_region.as_deref(),
                    region_pinned,
                }
            })
            .collect::<Vec<_>>();

        let mut region_nodes: BTreeMap<String, Vec<&crate::models::ManagedNode>> = BTreeMap::new();
        for node in &data.nodes {
            if let Some(geo) = &node.geo {
                region_nodes
                    .entry(geo.country_code.to_ascii_uppercase())
                    .or_default()
                    .push(node);
            }
        }
        let regions = region_nodes
            .into_iter()
            .map(|(code, nodes)| {
                let fastest = nodes
                    .iter()
                    .min_by_key(|node| node.latency_ms.unwrap_or(u32::MAX));
                let pinned = data
                    .region_pins
                    .get(&code)
                    .and_then(|node_id| nodes.iter().find(|node| node.id == *node_id));
                RegionView {
                    selected: data.selected_region.as_deref() == Some(code.as_str()),
                    code,
                    node_count: nodes.len(),
                    best_latency_ms: fastest.and_then(|node| node.latency_ms),
                    fastest_node_id: fastest.map(|node| node.id.clone()),
                    fastest_node_name: fastest.map(|node| node.name.clone()),
                    pinned_node_id: pinned.map(|node| node.id.clone()),
                    pinned_node_name: pinned.map(|node| node.name.clone()),
                }
            })
            .collect::<Vec<_>>();

        let subscriptions = data
            .subscriptions
            .iter()
            .map(|source| {
                let traffic = source.usage.as_ref().map(|usage| {
                    let used_bytes = usage.upload_bytes.saturating_add(usage.download_bytes);
                    let total_bytes = (usage.total_bytes > 0).then_some(usage.total_bytes);
                    SubscriptionTrafficView {
                        upload_bytes: usage.upload_bytes,
                        download_bytes: usage.download_bytes,
                        used_bytes,
                        total_bytes,
                        remaining_bytes: total_bytes.map(|total| total.saturating_sub(used_bytes)),
                        expires_at: usage.expires_at,
                        updated_at: usage.updated_at,
                    }
                });
                SubscriptionView {
                    id: source.id.clone(),
                    name: source.name.clone(),
                    url: source.url.clone(),
                    node_count: data
                        .nodes
                        .iter()
                        .filter(|node| node.subscription_id.as_deref() == Some(source.id.as_str()))
                        .count(),
                    created_at: source.created_at,
                    updated_at: source.updated_at,
                    last_error: source.last_error.clone(),
                    import_rules: source.import_rules,
                    rule_count: source.rule_count,
                    rule_import_note: source.rule_import_note.clone(),
                    traffic,
                }
            })
            .collect::<Vec<_>>();

        let rule_count = data.rules.len();
        let enabled_rule_count = data.rules.iter().filter(|rule| rule.enabled).count();
        let subscription_rule_count = data
            .rules
            .iter()
            .filter(|rule| rule.subscription_id.is_some())
            .count();
        let core = self.core_status(data);
        AppSnapshot {
            version: env!("CARGO_PKG_VERSION").to_string(),
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            data_dir: self.data_dir.to_string_lossy().to_string(),
            subscriptions,
            nodes,
            regions,
            rule_count,
            enabled_rule_count,
            local_rule_count: rule_count.saturating_sub(subscription_rule_count),
            subscription_rule_count,
            selected_region: data.selected_region.clone(),
            fallback: data.fallback,
            direct_only: data.direct_only,
            global_proxy: data.global_proxy,
            connection_mode: data.connection_mode,
            allow_lan: data.allow_lan,
            lan_endpoint,
            scan,
            connection,
            core_available: core.available,
            core_version: core.version.clone(),
            core,
            direct_exit,
            dns_enhanced: data.dns_enhanced,
            ipv6_enabled: data.ipv6_enabled,
            theme: data.theme,
        }
    }
}

fn tracing_note(message: &str) {
    eprintln!("[pinroute] {message}");
}

#[cfg(test)]
mod tests {
    use super::migrate_legacy_data;

    #[test]
    fn migrates_legacy_application_data() {
        let root = std::env::temp_dir().join(format!(
            "pinroute-migration-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let legacy = root.join("app.pinroute.desktop");
        let current = root.join("app.pinroute.client");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("state.json"), br#"{"version":1}"#).unwrap();
        std::fs::write(legacy.join("helper-token"), "token").unwrap();

        migrate_legacy_data(&current).unwrap();

        assert_eq!(
            std::fs::read(current.join("state.json")).unwrap(),
            br#"{"version":1}"#
        );
        assert_eq!(
            std::fs::read_to_string(current.join("helper-token")).unwrap(),
            "token"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
