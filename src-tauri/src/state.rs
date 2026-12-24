use crate::core_manager::{self, CoreResolution};
use crate::local_core::LocalCore;
use crate::mihomo_api::ControllerInfo;
use crate::models::{
    AppSnapshot, ConnectionState, CoreStatus, GeoInfo, KernelLogEntry, KernelStatus, NodeView,
    RegionView, ScanState, StoredState, SubscriptionTrafficView, SubscriptionView,
};
use crate::storage;
use crate::sync_util::{MutexExt, RwLockExt};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{Mutex, RwLock};

pub struct AppState {
    pub inner: Arc<AppInner>,
}

pub struct AppInner {
    #[cfg(test)]
    pub network_fixture: Option<crate::network_diagnostics::NetworkDiagnostics>,
    pub network_events: crate::network_events::Events,
    pub app_handle: Option<AppHandle>,
    pub subscription_job: crate::operations::Operation,
    pub sync_credentials: Arc<crate::sync_credentials::SyncCredentials>,
    pub data_dir: PathBuf,
    pub resource_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub data: RwLock<StoredState>,
    pub snapshot_revision: AtomicU64,
    pub tray_revision: AtomicU64,
    pub tray_notify: tokio::sync::Notify,
    pub scan: Mutex<ScanState>,
    pub connection: Mutex<ConnectionState>,
    pub config_apply: Mutex<()>,
    pub subscription_refresh: Mutex<()>,
    pub verification_queue: Mutex<std::collections::VecDeque<String>>,
    pub verification_retry_after: Mutex<Option<tokio::time::Instant>>,
    pub maintenance_notify: tokio::sync::Notify,
    pub shutting_down: AtomicBool,
    pub exit_ready: AtomicBool,
    pub storage_write: Mutex<()>,
    pub geo_status: Mutex<crate::geodata::GeoStatus>,
    pub geo_cancel: AtomicBool,
    pub pending_connection_close: Mutex<HashMap<String, crate::connection_actions::ClosePlan>>,
    pub pending_subscription: Mutex<Option<crate::maintenance::PendingSubscription>>,
    pub pending_restore: Mutex<Option<crate::backup::PendingRestore>>,
    pub sync_settings: Mutex<crate::sync::SyncSettings>,
    pub sync_status: Mutex<crate::sync::SyncStatus>,
    pub sync_operation: Mutex<()>,
    pub sync_notify: tokio::sync::Notify,
    pub local_core: std::sync::Mutex<Option<LocalCore>>,
    pub runtime_controller: std::sync::Mutex<Option<ControllerInfo>>,
    pub runtime_readiness: std::sync::Mutex<Option<crate::core_readiness::CoreReadiness>>,
    pub runtime_probe_routes: std::sync::Mutex<Vec<crate::core::ProbeRoute>>,
    pub geo_uploaded: std::sync::Mutex<Option<String>>,
    pub controller_monitor: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub telemetry_demand: AtomicU16,
    pub telemetry_notify: tokio::sync::Notify,
    pub telemetry_store: Arc<crate::telemetry_store::TelemetryStore>,
    pub kernel_status: std::sync::Mutex<KernelStatus>,
    pub direct_exit: std::sync::Mutex<Option<GeoInfo>>,
    pub helper_token: String,
    pub core: std::sync::RwLock<CoreRuntime>,
    pub core_user_dir: PathBuf,
    pub core_check_running: AtomicBool,
    pub core_install_running: AtomicBool,
    pub scan_cancel: AtomicBool,
    pub heartbeat_revision: AtomicU64,
    pub connect_revision: AtomicU64,
    pub delay_test_running: AtomicBool,
    pub exit_check_lock: Mutex<()>,
    pub exit_check_revision: AtomicU64,
    pub node_probe_lock: Mutex<()>,
    pub node_probe_cancel: AtomicBool,
    pub node_probe_cancel_notify: tokio::sync::Notify,
    pub scan_resume_connection: AtomicBool,
    pub runtime_proxy_port: AtomicU16,
    pub runtime_exit_probe_port: AtomicU16,
    pub log_demand: AtomicBool,
    pub log_notify: tokio::sync::Notify,
    pub kernel_logs: std::sync::Mutex<VecDeque<KernelLogEntry>>,
    pub lan_ip_cache: std::sync::Mutex<Option<(Instant, String, Option<String>)>>,
    pub os_outbound_interface: std::sync::Mutex<Option<String>>,
    pub network_interfaces_cache:
        std::sync::Mutex<Option<(Instant, Vec<crate::network_interfaces::NetworkInterfaceView>)>>,
    pub cached_rules_revision: std::sync::Mutex<Option<(u64, String)>>,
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
    pub(crate) fn load_config(app: &AppHandle, data_dir: &std::path::Path) -> Result<StoredState> {
        let data = tauri::async_runtime::block_on(storage::load_state(data_dir))?;
        // The main window is still hidden. Restore its native theme before it
        // can be shown, including silent starts later opened from the tray.
        crate::theme::apply(app, data.theme)?;
        Ok(data)
    }

    pub fn new(app: &AppHandle) -> Result<Self> {
        let data_dir = app.path().app_data_dir().context("无法确定应用数据目录")?;
        let resource_dir = app.path().resource_dir().context("无法确定应用资源目录")?;
        std::fs::create_dir_all(&data_dir)?;
        storage::restrict_dir(&data_dir)?;
        let runtime_dir = data_dir.join("runtime");
        std::fs::create_dir_all(&runtime_dir)?;
        storage::restrict_dir(&runtime_dir)?;
        let _ = vela_runtime::logs::cleanup(
            &runtime_dir.join("local-core.log"),
            vela_runtime::logs::DEFAULT_POLICY,
        );
        clear_stale_probe_files(&runtime_dir);
        crate::local_core::cleanup_stale(&runtime_dir);
        let mut startup_warning = crate::system_proxy::restore(&data_dir)
            .err()
            .map(|error| format!("启动时清理系统代理失败：{error}"));
        // A crash or forced upgrade can stop the TUN core without running the
        // graceful shutdown path. Drop any Fake-IP answers cached by the
        // Windows DNS Client before the UI is shown.
        if !vela_runtime::flush_dns_cache() {
            let warning = "启动时刷新 Windows DNS 缓存失败，请在命令提示符运行 ipconfig /flushdns".to_string();
            startup_warning = Some(match startup_warning {
                Some(existing) => format!("{existing}；{warning}"),
                None => warning,
            });
        }
        let data = Self::load_config(app, &data_dir)?;
        let recovering = data_dir.join("recovery-notice.txt").exists();
        if let Ok(notice) = std::fs::read_to_string(data_dir.join("recovery-notice.txt")) {
            startup_warning = Some(notice);
        }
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
        let mut sync_settings = AppInner::load_sync(&data_dir);
        if recovering {
            if let Err(error) = tauri::async_runtime::block_on(crate::sync::pause_after_recovery(
                &data_dir,
                &mut sync_settings,
            )) {
                let detail = format!(
                    "自动同步已暂停；暂停设置尚未保存，下次启动将继续保护恢复配置：{error}"
                );
                startup_warning = Some(match startup_warning {
                    Some(existing) => format!("{existing}；{detail}"),
                    None => detail,
                });
            }
        }
        let core_user_dir = core_manager::user_core_dir(&data_dir);
        let telemetry_store = Arc::new(crate::telemetry_store::TelemetryStore::open(&data_dir));
        Ok(Self {
            inner: Arc::new(AppInner {
                #[cfg(test)]
                network_fixture: None,
                network_events: Default::default(),
                app_handle: Some(app.clone()),
                subscription_job: Default::default(),
                sync_credentials: Arc::new(Default::default()),
                data_dir,
                resource_dir,
                runtime_dir,
                data: RwLock::new(data),
                snapshot_revision: AtomicU64::new(0),
                tray_revision: AtomicU64::new(0),
                tray_notify: tokio::sync::Notify::new(),
                scan: Mutex::new(ScanState::default()),
                connection: Mutex::new(ConnectionState {
                    warning: startup_warning,
                    ..ConnectionState::default()
                }),
                config_apply: Mutex::new(()),
                subscription_refresh: Mutex::new(()),
                verification_queue: Mutex::new(Default::default()),
                verification_retry_after: Mutex::new(None),
                maintenance_notify: tokio::sync::Notify::new(),
                shutting_down: AtomicBool::new(false),
                exit_ready: AtomicBool::new(false),
                storage_write: Mutex::new(()),
                geo_status: Mutex::new(Default::default()),
                geo_cancel: AtomicBool::new(false),
                pending_restore: Mutex::new(None),
                pending_connection_close: Mutex::new(HashMap::new()),
                pending_subscription: Mutex::new(None),
                sync_settings: Mutex::new(sync_settings),
                sync_status: Mutex::new(Default::default()),
                sync_operation: Mutex::new(()),
                sync_notify: tokio::sync::Notify::new(),
                local_core: std::sync::Mutex::new(None),
                runtime_controller: std::sync::Mutex::new(None),
                runtime_readiness: std::sync::Mutex::new(None),
                runtime_probe_routes: std::sync::Mutex::new(Vec::new()),
                geo_uploaded: std::sync::Mutex::new(None),
                controller_monitor: std::sync::Mutex::new(None),
                telemetry_demand: AtomicU16::new(0),
                telemetry_notify: tokio::sync::Notify::new(),
                telemetry_store,
                kernel_status: std::sync::Mutex::new(KernelStatus::default()),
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
                heartbeat_revision: AtomicU64::new(0),
                connect_revision: AtomicU64::new(0),
                delay_test_running: AtomicBool::new(false),
                exit_check_lock: Mutex::new(()),
                exit_check_revision: AtomicU64::new(0),
                node_probe_lock: Mutex::new(()),
                node_probe_cancel: AtomicBool::new(false),
                node_probe_cancel_notify: tokio::sync::Notify::new(),
                scan_resume_connection: AtomicBool::new(false),
                runtime_proxy_port: AtomicU16::new(0),
                runtime_exit_probe_port: AtomicU16::new(0),
                log_demand: AtomicBool::new(false),
                log_notify: tokio::sync::Notify::new(),
                kernel_logs: std::sync::Mutex::new(VecDeque::new()),
                lan_ip_cache: std::sync::Mutex::new(None),
                os_outbound_interface: std::sync::Mutex::new(None),
                network_interfaces_cache: std::sync::Mutex::new(None),
                cached_rules_revision: std::sync::Mutex::new(None),
            }),
        })
    }
}

fn clear_stale_probe_files(runtime_dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(runtime_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("probe-") && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = std::fs::remove_dir_all(entry.path());
            continue;
        }
        if (name.starts_with("probe-") || name.starts_with("validate-"))
            && (name.ends_with(".yaml") || name.ends_with(".log"))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

impl AppInner {
    pub(crate) fn cached_lan_ipv4_for(
        &self,
        fake_ip_net: Option<ipnet::Ipv4Net>,
        listen_interfaces: &[String],
        default_outbound_interface: Option<&str>,
    ) -> Option<String> {
        const TTL: Duration = Duration::from_secs(5);
        let key = format!(
            "{:?}|{}|{}",
            fake_ip_net,
            listen_interfaces.join(","),
            default_outbound_interface.unwrap_or_default()
        );
        if let Some((captured_at, cached_key, value)) = self.lan_ip_cache.lock_recover().as_ref() {
            if captured_at.elapsed() < TTL && *cached_key == key {
                return value.clone();
            }
        }
        let fresh = crate::core::lan_ipv4_for_selection(
            fake_ip_net,
            listen_interfaces,
            default_outbound_interface,
        );
        *self.lan_ip_cache.lock_recover() = Some((Instant::now(), key, fresh.clone()));
        fresh
    }

    pub async fn lan_addresses(&self) -> Vec<crate::core::LanAddress> {
        let (allow_lan, listen_interfaces, default_outbound_interface) = {
            let data = self.data.read().await;
            (
                data.allow_lan,
                data.lan_listen_interfaces.clone(),
                data.default_outbound_interface.clone(),
            )
        };
        let interfaces = self.list_network_interfaces(false).await.unwrap_or_default();
        crate::core::lan_addresses_from_interfaces(
            &interfaces,
            &listen_interfaces,
            default_outbound_interface.as_deref(),
            allow_lan,
        )
    }

    pub(crate) fn invalidate_lan_ipv4_cache(&self) {
        *self.lan_ip_cache.lock_recover() = None;
        *self.network_interfaces_cache.lock_recover() = None;
    }

    pub(crate) fn cached_os_outbound_interface(&self) -> Option<String> {
        self.os_outbound_interface.lock_recover().clone()
    }

    pub(crate) fn set_cached_os_outbound_interface(&self, iface: Option<String>) {
        *self.os_outbound_interface.lock_recover() = iface;
    }

    fn lan_endpoint(
        &self,
        data: &StoredState,
        connection: &ConnectionState,
    ) -> Option<String> {
        if !data.allow_lan {
            return None;
        }
        let port = if connection.connected {
            connection.proxy_port.unwrap_or(data.proxy_port)
        } else {
            data.proxy_port
        };
        self.cached_lan_ipv4_for(
            Some(data.dns.effective_fake_ip_net()),
            &data.lan_listen_interfaces,
            data.default_outbound_interface.as_deref(),
        )
        .map(|address| format!("{address}:{port}"))
    }

    pub(crate) fn set_log_demand(&self, enabled: bool) {
        use tauri::Manager;
        let enabled = if self
            .app_handle
            .as_ref()
            .and_then(|app| app.get_webview_window("main"))
            .is_some_and(|window| !window.is_visible().unwrap_or(false))
        {
            false
        } else {
            enabled
        };
        if self.log_demand.swap(enabled, Ordering::SeqCst) != enabled {
            self.log_notify.notify_one();
        }
    }

    pub(crate) fn kernel_logs(&self) -> Vec<KernelLogEntry> {
        self.kernel_logs.lock_recover().iter().cloned().collect()
    }

    pub async fn export_node_share_link(
        &self,
        node_id: String,
    ) -> Result<crate::subscription::NodeShareExport> {
        let data = self.data.read().await;
        let node = data
            .node(&node_id)
            .ok_or_else(|| anyhow::anyhow!("节点不存在"))?;
        crate::subscription::export_node_share_link(node)
    }

    fn cached_rules_revision(
        &self,
        catalogue_revision: u64,
        data: &StoredState,
        paused: &HashMap<String, String>,
    ) -> String {
        if let Some((rev, cached)) = self.cached_rules_revision.lock_recover().as_ref() {
            if *rev == catalogue_revision {
                return cached.clone();
            }
        }
        let computed = rules_revision(data, paused);
        *self.cached_rules_revision.lock_recover() = Some((catalogue_revision, computed.clone()));
        computed
    }

    pub(crate) fn invalidate_catalogue(&self) {
        *self.cached_rules_revision.lock_recover() = None;
        let revision = self.tray_revision.fetch_add(1, Ordering::SeqCst) + 1;
        self.tray_notify.notify_one();
        self.emit("vela://state", revision);
    }

    pub async fn snapshot_update(
        &self,
        catalogue_revision: Option<u64>,
    ) -> crate::models::SnapshotUpdate {
        use crate::models::{LiveSnapshot, SnapshotUpdate};
        if catalogue_revision != Some(self.tray_revision.load(Ordering::SeqCst)) {
            return SnapshotUpdate::Full(self.snapshot().await);
        }
        let data = self.data.read().await;
        let scan = self.scan.lock().await;
        let connection = self.connection.lock().await;
        let core = self.core_status(&data);
        let pending_verifications = self.verification_queue.lock().await.len();
        let live = LiveSnapshot {
            revision: self.snapshot_revision.fetch_add(1, Ordering::SeqCst) + 1,
            scan: scan.clone(),
            connection: connection.clone(),
            direct_exit: self.direct_exit.lock_recover().clone(),
            pending_verifications,
            core_available: core.available,
            core_version: core.version.clone(),
            core,
            lan_endpoint: self.lan_endpoint(&data, &connection),
        };
        SnapshotUpdate::Live(live)
    }

    pub(crate) fn emit(&self, event: &str, payload: impl serde::Serialize + Clone) {
        if let Some(app) = &self.app_handle {
            let _ = app.emit(event, payload);
        }
    }

    pub async fn persist(&self) -> Result<()> {
        let _write = self.storage_write.lock().await;
        let state = self.data.read().await.clone();
        storage::save_state(&self.data_dir, &state).await?;
        self.sync_notify.notify_one();
        self.invalidate_catalogue();
        Ok(())
    }

    pub async fn snapshot(&self) -> AppSnapshot {
        let data = self.data.read().await;
        // Keep the guards until the snapshot is stamped. Concurrent snapshots
        // then have a consistent order even when their IPC replies are delayed.
        let scan = self.scan.lock().await;
        let connection = self.connection.lock().await;
        let direct_exit = self.direct_exit.lock_recover().clone();
        let mut snapshot = self.snapshot_from(&data, scan.clone(), connection.clone(), direct_exit);
        snapshot.pending_verifications = self.verification_queue.lock().await.len();
        snapshot
    }

    pub fn core_path(&self) -> Option<PathBuf> {
        self.core.read_recover().path.clone()
    }

    pub fn core_version(&self) -> Option<String> {
        self.core.read_recover().version.clone()
    }

    pub fn update_core_resolution(&self, resolution: CoreResolution) {
        let mut core = self.core.write_recover();
        core.path = resolution.path;
        core.version = resolution.version;
        core.source = resolution.source;
        core.error = resolution.warning;
        self.tray_revision.fetch_add(1, Ordering::SeqCst);
        self.tray_notify.notify_one();
    }

    fn core_status(&self, data: &StoredState) -> CoreStatus {
        let core = self.core.read_recover();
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
        let lan_endpoint = self.lan_endpoint(data, &connection);
        let stability_map = self.telemetry_store.stability_map();
        let probe_cache_map = self.telemetry_store.probe_cache_map();
        let subscription_names: HashMap<&str, &str> = data
            .subscriptions
            .iter()
            .map(|source| (source.id.as_str(), source.name.as_str()))
            .collect();
        let has_explicit_interfaces = data.nodes.iter().any(|node| {
            data.effective_node_interface(node).is_some() || node.proxy_interface_name().is_some()
        });
        let fake_ip_net = data.dns.effective_fake_ip_net();
        let active_interfaces = has_explicit_interfaces
            .then(|| crate::network_interfaces::active_interface_names(&[], Some(fake_ip_net)));
        let os_outbound_interface = self.cached_os_outbound_interface();
        let nodes = data
            .nodes
            .iter()
            .map(|node| {
                let pinned_region = data
                    .region_pins
                    .iter()
                    .find(|(_, id)| **id == node.id)
                    .map(|(code, _)| code.clone());
                let region_pinned = pinned_region.is_some();
                let interface_name = data.effective_node_interface(node).map(str::to_owned);
                let configured_interface_name = node.proxy_interface_name().map(str::to_owned);
                let interface_overridden = data.node_interface_overridden(node);
                let interface_online = interface_name.as_deref().and_then(|iface| {
                    active_interfaces
                        .as_ref()
                        .map(|active| active.contains(iface))
                });
                NodeView {
                    available: data.node_available(node),
                    id: node.id.clone(),
                    name: node.name.clone(),
                    protocol: node.protocol.clone(),
                    server: node.server.clone(),
                    port: node.port,
                    manual: node.manual,
                    dialer_proxy: node.proxy["dialer-proxy"]
                        .as_str()
                        .filter(|name| !name.is_empty() && *name != "DIRECT")
                        .map(str::to_owned),
                    subscription_id: node.subscription_id.clone(),
                    subscription_name: node
                        .subscription_id
                        .as_deref()
                        .and_then(|id| subscription_names.get(id))
                        .map(|value| (*value).to_string()),
                    geo: node.geo.clone(),
                    // Also hide stale latencies persisted by earlier versions.
                    latency_ms: node
                        .probe_error
                        .is_none()
                        .then_some(node.latency_ms)
                        .flatten(),
                    checked_at: node.checked_at,
                    probe_error: node.probe_error.clone(),
                    selected: !data.direct_only
                        && data.default_exit_mode == crate::models::DefaultExitMode::Region
                        && region_pinned
                        && pinned_region.as_deref() == data.selected_region.as_deref()
                        && data.node_available(node)
                        && node.probe_error.is_none()
                        && node.geo.as_ref().is_some_and(|geo| {
                            pinned_region
                                .as_deref()
                                .is_some_and(|code| geo.country_code.eq_ignore_ascii_case(code))
                        }),
                    region_pinned,
                    pinned_region,
                    interface_name,
                    configured_interface_name,
                    interface_overridden,
                    interface_online,
                    stability: (!node.is_direct())
                        .then(|| stability_map.get(&node.id).cloned())
                        .flatten(),
                    probe_cache: (!node.is_direct())
                        .then(|| probe_cache_map.get(&node.id).cloned())
                        .flatten(),
                }
            })
            .collect::<Vec<_>>();

        let mut region_nodes: BTreeMap<String, Vec<&crate::models::ManagedNode>> = BTreeMap::new();
        for node in data
            .nodes
            .iter()
            .filter(|node| !node.is_direct() && data.node_available(node) && node.probe_error.is_none())
        {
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
                    .and_then(|node_id| data.node(node_id));
                let pinned_node_unavailable = pinned.is_some()
                    && crate::config::pinned_node_for_region(data, &code).is_none();
                RegionView {
                    selected: data.default_exit_mode == crate::models::DefaultExitMode::Region
                        && data.selected_region.as_deref() == Some(code.as_str()),
                    code,
                    node_count: nodes.len(),
                    best_latency_ms: fastest.and_then(|node| node.latency_ms),
                    fastest_node_id: fastest.map(|node| node.id.clone()),
                    fastest_node_name: fastest.map(|node| node.name.clone()),
                    pinned_node_id: pinned.map(|node| node.id.clone()),
                    pinned_node_name: pinned.map(|node| node.name.clone()),
                    pinned_node_unavailable,
                }
            })
            .collect::<Vec<_>>();

        let mut pending_geo_by_source = HashMap::<&str, usize>::new();
        if data.geoip.enabled && !crate::geodata::path(&self.data_dir).is_file() {
            for rule in data
                .rules
                .iter()
                .filter(|r| r.enabled && r.match_type == crate::models::MatchType::GeoIp)
            {
                if let Some(source) = rule.subscription_id.as_deref() {
                    *pending_geo_by_source.entry(source).or_default() += 1;
                }
            }
        }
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
                    enabled: source.enabled,
                    auto_update: source.auto_update && source.url.is_some() && source.content.is_none(),
                    fetch_mode: source.fetch_mode,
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
                    rule_import_note: append_geoip_waiting_note(
                        source.rule_import_note.as_deref(),
                        pending_geo_by_source
                            .get(source.id.as_str())
                            .copied()
                            .unwrap_or(0),
                    ),
                    traffic,
                    checked_at: source.refresh.checked_at,
                    refresh_note: source.refresh.note.clone(),
                    node_filter: source.node_filter.clone(),
                }
            })
            .collect::<Vec<_>>();

        let rule_count = data.rules.len();
        let paused = self.runtime_rule_pause_reasons(data);
        let enabled_rule_count = data
            .rules
            .iter()
            .filter(|rule| !paused.contains_key(&rule.id))
            .count();
        let subscription_rule_count = data
            .rules
            .iter()
            .filter(|rule| rule.subscription_id.is_some())
            .count();
        let core = self.core_status(data);
        let catalogue_revision = self.tray_revision.load(Ordering::SeqCst);
        AppSnapshot {
            catalogue_revision,
            pending_verifications: 0,
            revision: self.snapshot_revision.fetch_add(1, Ordering::SeqCst) + 1,
            rules_revision: self.cached_rules_revision(catalogue_revision, data, &paused),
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
            default_exit_mode: data.default_exit_mode,
            selected_region_pin: (data.default_exit_mode == crate::models::DefaultExitMode::Region)
                .then(|| {
                    data.selected_region
                        .as_ref()
                        .and_then(|code| data.region_pins.get(code))
                        .cloned()
                })
                .flatten(),
            fallback: data.fallback,
            direct_only: data.direct_only,
            global_proxy: data.global_proxy,
            connection_mode: data.connection_mode,
            allow_lan: data.allow_lan,
            lan_listen_interfaces: data.lan_listen_interfaces.clone(),
            lan_allowed_ips: data.lan_allowed_ips.clone(),
            proxy_port: data.proxy_port,
            lan_endpoint,
            scan,
            connection,
            core_available: core.available,
            core_version: core.version.clone(),
            core,
            direct_exit,
            dns_enhanced: data.dns_enhanced,
            dns: data.dns.clone(),
            tun: data.tun.clone(),
            ipv6_enabled: data.ipv6_enabled,
            default_outbound_interface: data.default_outbound_interface.clone(),
            os_outbound_interface,
            close_connections_on_switch: data.close_connections_on_switch,
            auto_connect: data.auto_connect,
            system_proxy_bypass: data.system_proxy_bypass.clone(),
            routing_strategy: data.routing_strategy.clone(),
            theme: data.theme,
            maintenance: data.maintenance.clone(),
        }
    }
}

fn rules_revision(data: &StoredState, paused: &HashMap<String, String>) -> String {
    use sha2::{Digest, Sha256};
    // Hash only data that can change rule rows, their labels or effective state.
    // Sorting the pause map makes identical snapshots produce identical keys.
    let paused: BTreeMap<_, _> = paused.iter().collect();
    let sources = data
        .subscriptions
        .iter()
        .map(|s| (&s.id, &s.name, s.enabled))
        .collect::<Vec<_>>();
    let nodes = data
        .nodes
        .iter()
        .map(|n| {
            (
                &n.id,
                &n.name,
                &n.protocol,
                data.effective_node_interface(n),
                n.geo.as_ref().map(|g| &g.country_code),
            )
        })
        .collect::<Vec<_>>();
    format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(&data.rules, paused, sources, nodes))
                .expect("serializable rule state")
        )
    )
}

fn append_geoip_waiting_note(note: Option<&str>, waiting: usize) -> Option<String> {
    if waiting == 0 {
        return note.map(str::to_owned);
    }
    let suffix = format!("；{waiting} 条 IP 归属国规则等待数据库，可先连接代理再到设置下载");
    match note {
        Some(text) => match text.split_once('\n') {
            Some((summary, details)) => Some(format!("{summary}{suffix}\n{details}")),
            None => Some(format!("{text}{suffix}")),
        },
        None => Some(format!("规则已保留{suffix}")),
    }
}

fn tracing_note(message: &str) {
    eprintln!("[vela] {message}");
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn lan_address_snapshots_use_saved_port_offline_and_active_port_when_connected() {
        let dir = crate::test_support::TestDir::new();
        let mut config = crate::test_support::config();
        config.allow_lan = true;
        config.proxy_port = 17891;
        let app = crate::test_support::app(dir.path(), config);
        for (connected, listening, expected_port) in [
            (false, None, 17891),
            (true, Some(18901), 18901),
            (false, Some(18901), 17891),
        ] {
            {
                let mut connection = app.connection.lock().await;
                connection.connected = connected;
                connection.proxy_port = listening;
            }
            let expected = crate::core::lan_ipv4().map(|ip| format!("{ip}:{expected_port}"));
            let snapshot = app.snapshot().await;
            assert_eq!(snapshot.lan_endpoint, expected);
            let crate::models::SnapshotUpdate::Live(live) =
                app.snapshot_update(Some(snapshot.catalogue_revision)).await
            else {
                panic!("unchanged settings should produce a live update");
            };
            assert_eq!(
                live.lan_endpoint, expected,
                "live refresh must not clear the disconnected LAN address"
            );
        }
        app.data.write().await.allow_lan = false;
        assert!(app.snapshot().await.lan_endpoint.is_none());
    }

    #[test]
    fn rule_content_version_changes_without_count_changes_but_ignores_probe_latency() {
        let mut state = crate::test_support::config();
        state.rules.push(serde_json::from_value(serde_json::json!({
            "id":"r", "matchType":"domain", "value":"before.example", "target":{"kind":"direct"}, "enabled":true,
        })).unwrap());
        let revision = super::rules_revision(&state, &state.rule_pause_reasons());
        state.nodes[0].latency_ms = Some(45);
        assert_eq!(
            revision,
            super::rules_revision(&state, &state.rule_pause_reasons())
        );
        state.rules[0].value = "after.example".into();
        assert_ne!(
            revision,
            super::rules_revision(&state, &state.rule_pause_reasons())
        );
        let revision = super::rules_revision(&state, &state.rule_pause_reasons());
        state.rules[0].outbound_interface = Some("en5".into());
        assert_ne!(
            revision,
            super::rules_revision(&state, &state.rule_pause_reasons())
        );
        let revision = super::rules_revision(&state, &state.rule_pause_reasons());
        state.direct_only = true;
        assert_ne!(
            revision,
            super::rules_revision(&state, &state.rule_pause_reasons())
        );
    }

    #[test]
    fn geoip_waiting_note_appends_to_summary_line_before_details() {
        assert_eq!(super::append_geoip_waiting_note(Some("摘要\n明细 1"), 0).as_deref(), Some("摘要\n明细 1"));
        assert_eq!(
            super::append_geoip_waiting_note(None, 3).as_deref(),
            Some("规则已保留；3 条 IP 归属国规则等待数据库，可先连接代理再到设置下载")
        );
        assert_eq!(
            super::append_geoip_waiting_note(Some("导入 10 条"), 2).as_deref(),
            Some("导入 10 条；2 条 IP 归属国规则等待数据库，可先连接代理再到设置下载")
        );
        assert_eq!(
            super::append_geoip_waiting_note(Some("导入 10 条\n第 1 行明细\n第 2 行明细"), 4).as_deref(),
            Some("导入 10 条；4 条 IP 归属国规则等待数据库，可先连接代理再到设置下载\n第 1 行明细\n第 2 行明细")
        );
    }

    #[tokio::test]
    async fn pinned_region_unavailable_preserves_pin_identity_and_clears_selected_node() {
        let mut data = crate::test_support::config();
        let us_geo = crate::models::GeoInfo {
            ip: "198.51.100.10".into(),
            country_code: "US".into(),
            country: "United States".into(),
            city: None,
            region: None,
            asn: None,
            organization: None,
            source: "fixture".into(),
            checked_at: chrono::Utc::now(),
        };
        data.nodes[0].geo = Some(us_geo.clone());
        data.nodes[0].probe_error = None;
        let us_id = data.nodes[0].id.clone();
        let mut fallback = data.nodes[0].clone();
        fallback.id = "us-fallback".into();
        fallback.name = "US Fallback".into();
        data.nodes.push(fallback);
        data.default_exit_mode = crate::models::DefaultExitMode::Region;
        data.selected_region = Some("US".into());
        data.region_pins.insert("US".into(), us_id.clone());

        let dir = crate::test_support::TestDir::new();
        let app = crate::test_support::app(dir.path(), data);

        let healthy = app.snapshot().await;
        let us_region = healthy
            .regions
            .iter()
            .find(|region| region.code == "US")
            .expect("US region present");
        assert_eq!(us_region.pinned_node_id.as_deref(), Some(us_id.as_str()));
        assert!(!us_region.pinned_node_unavailable);
        assert!(healthy
            .nodes
            .iter()
            .find(|node| node.id == us_id)
            .is_some_and(|node| node.selected));

        {
            let mut data = app.data.write().await;
            if let Some(node) = data.nodes.iter_mut().find(|node| node.id == us_id) {
                node.probe_error = Some("出口地区已变化".into());
            }
        }
        app.invalidate_catalogue();
        let broken = app.snapshot().await;
        let us_region_broken = broken
            .regions
            .iter()
            .find(|region| region.code == "US")
            .expect("US region present when pinned node errored");
        assert_eq!(
            us_region_broken.pinned_node_id.as_deref(),
            Some(us_id.as_str())
        );
        assert!(us_region_broken.pinned_node_name.is_some());
        assert!(us_region_broken.pinned_node_unavailable);
        assert!(broken
            .nodes
            .iter()
            .find(|node| node.id == us_id)
            .is_some_and(|node| !node.selected));
    }
}
