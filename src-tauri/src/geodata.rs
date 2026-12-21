use crate::{
    models::{ActionResult, MatchType},
    state::AppInner,
    storage,
};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAX_BYTES: usize = 128 * 1024 * 1024;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GeoUpdate {
    Changed,
    Unchanged,
    Cancelled,
}
pub const DEFAULT_URL: &str =
    "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.metadb";
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GeoPreferences {
    pub enabled: bool,
    pub auto_update: bool,
    pub url: String,
    pub via_proxy: bool,
}
impl Default for GeoPreferences {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_update: false,
            url: DEFAULT_URL.into(),
            via_proxy: false,
        }
    }
}
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GeoStatus {
    pub revision: u64,
    pub preferences: GeoPreferences,
    pub available: bool,
    pub busy: bool,
    pub received: u64,
    pub total: Option<u64>,
    pub database_type: Option<String>,
    pub built_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub size: u64,
    pub error: Option<String>,
    pub source: Option<String>,
    pub pending_apply: bool,
}
pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join("resources/Country.mmdb")
}

async fn database_matches(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    let mut file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if file.metadata().await?.len() != bytes.len() as u64 {
        return Ok(false);
    }
    // Keep comparison memory independent of the database size.
    let mut buffer = vec![0u8; 64 * 1024];
    for expected in bytes.chunks(buffer.len()) {
        match file.read_exact(&mut buffer[..expected.len()]).await {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(error) => return Err(error),
        }
        if &buffer[..expected.len()] != expected {
            return Ok(false);
        }
    }
    // Also reject a file that grew after the metadata check.
    Ok(file.read(&mut buffer[..1]).await? == 0)
}
pub fn inspect(bytes: &[u8]) -> Result<(String, Option<DateTime<Utc>>)> {
    if bytes.len() > MAX_BYTES {
        bail!("数据库超过 128 MB");
    }
    let db =
        maxminddb::Reader::from_source(bytes).context("文件不是有效的 MMDB / MetaDB 数据库")?;
    let kind = db.metadata.database_type.clone();
    if !["country", "city", "geoip", "metadb"]
        .iter()
        .any(|s| kind.to_ascii_lowercase().contains(s))
    {
        bail!("此数据库不包含受支持的 IP 归属国数据：{kind}");
    }
    Ok((
        kind,
        DateTime::from_timestamp(db.metadata.build_epoch as i64, 0),
    ))
}
impl AppInner {
    pub async fn geo_status(&self) -> GeoStatus {
        // Command responses and events can arrive out of order. Stamp each
        // snapshot while holding its locks so clients can discard older ones.
        let data = self.data.read().await;
        let mut status = self.geo_status.lock().await;
        status.revision += 1;
        let mut snapshot = status.clone();
        snapshot.preferences = data.geoip.clone();
        snapshot
    }
    async fn publish_geo(&self) {
        self.emit("vela://geo", self.geo_status().await);
    }
    pub async fn refresh_geo_metadata(&self) {
        self.invalidate_catalogue();
        let file = path(&self.data_dir);
        let result = tokio::fs::read(&file).await;
        let mut status = self.geo_status.lock().await;
        status.available = false;
        status.size = 0;
        status.database_type = None;
        status.built_at = None;
        if let Ok(bytes) = result {
            match inspect(&bytes) {
                Ok((kind, built)) => {
                    status.available = true;
                    status.size = bytes.len() as u64;
                    status.database_type = Some(kind);
                    status.built_at = built;
                    status.updated_at = std::fs::metadata(file)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .map(Into::into);
                }
                Err(e) => status.error = Some(e.to_string()),
            }
        }
    }
    pub async fn set_geo_preferences(
        self: &Arc<Self>,
        mut preferences: GeoPreferences,
    ) -> Result<ActionResult> {
        let trimmed = preferences.url.trim();
        preferences.url = if trimmed.is_empty() {
            DEFAULT_URL.to_string()
        } else {
            trimmed.to_string()
        };
        let url = url::Url::parse(&preferences.url).context("下载源网址无效")?;
        if !matches!(url.scheme(), "http" | "https") {
            bail!("下载源仅支持 HTTP / HTTPS");
        }
        let _guard = self.lock_config_after_background_scan().await?;
        if self.geo_status.lock().await.busy {
            bail!("数据库操作进行中，请先取消或等待完成");
        }
        let current = self.data.read().await.geoip.clone();
        if current.enabled == preferences.enabled {
            // Download preferences do not change live routing and must remain
            // editable when a required database has not been downloaded yet.
            self.data.write().await.geoip = preferences;
            if let Err(error) = self.persist().await {
                self.data.write().await.geoip = current;
                return Err(error);
            }
        } else {
            self.transact_routing_data_locked(|data| {
                data.geoip = preferences;
                Ok(())
            })
            .await?;
        }
        self.geo_status.lock().await.error = None;
        self.publish_geo().await;
        Ok(ActionResult {
            snapshot: self.snapshot().await,
            message: Some("GeoIP 设置已保存".into()),
        })
    }
    pub async fn require_geo_ready(&self, data: &crate::models::StoredState) -> Result<bool> {
        let needed = self.geo_required(data);
        if needed {
            inspect(&tokio::fs::read(path(&self.data_dir)).await?)?;
        }
        Ok(needed)
    }
    fn geo_required(&self, data: &crate::models::StoredState) -> bool {
        let paused = self.runtime_rule_pause_reasons(data);
        data.rules.iter().any(|r| {
            !paused.contains_key(&r.id)
                && (r.match_type == MatchType::GeoIp
                    || crate::rule_resources::key(r.match_type, &r.value)
                        .and_then(|key| data.rule_resources.get(&key))
                        .is_some_and(|r| r.needs_geoip()))
        })
    }
    pub async fn prepare_geo_runtime(
        &self,
        data: &crate::models::StoredState,
        tun: bool,
    ) -> Result<()> {
        if !self.geo_required(data) {
            return Ok(());
        }
        let bytes = tokio::fs::read(path(&self.data_dir)).await?;
        let runtime_path = self.runtime_dir.join("Country.mmdb");
        let runtime_current = tokio::fs::read(&runtime_path)
            .await
            .is_ok_and(|existing| existing == bytes);
        if !runtime_current {
            if let Err(error) = storage::atomic_write(&runtime_path, &bytes).await {
                // Windows keeps Country.mmdb open while the core runs. A live
                // core cannot re-read a replaced database anyway; keep the old
                // file and let the next connection apply the new one instead of
                // failing an otherwise valid rule or region change.
                if !(runtime_path.is_file()
                    && error.downcast_ref::<std::io::Error>().is_some_and(|io| {
                        io.kind() == std::io::ErrorKind::PermissionDenied
                            || matches!(io.raw_os_error(), Some(5 | 32 | 1224))
                    }))
                {
                    return Err(error);
                }
            }
        }
        if tun {
            use crate::sync_util::MutexExt;
            use base64::Engine;
            use sha2::{Digest, Sha256};
            use vela_ipc::HelperCommand;
            let digest = format!("{:x}", Sha256::digest(&bytes));
            if self
                .geo_uploaded
                .lock_recover()
                .as_deref()
                .is_some_and(|uploaded| uploaded == digest)
            {
                return Ok(());
            }
            for (index, part) in bytes.chunks(512 * 1024).enumerate() {
                crate::helper::request_async(
                    self.helper_token.clone(),
                    HelperCommand::GeoIpChunk {
                        data: base64::engine::general_purpose::STANDARD.encode(part),
                        offset: (index * 512 * 1024) as u64,
                        final_chunk: (index + 1) * 512 * 1024 >= bytes.len(),
                        sha256: digest.clone(),
                    },
                    Duration::from_secs(15),
                )
                .await?;
            }
            *self.geo_uploaded.lock_recover() = Some(digest);
        }
        Ok(())
    }
    pub async fn start_geo_download(self: &Arc<Self>) -> Result<GeoStatus> {
        {
            let mut status = self.geo_status.lock().await;
            if status.busy {
                bail!("下载正在进行");
            }
            status.busy = true;
            status.error = None;
            status.received = 0;
            status.total = None;
        }
        self.geo_cancel.store(false, Ordering::SeqCst);
        let inner = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let result = inner.download_geo().await;
            let _ = inner.finish_geo_update(result).await;
        });
        Ok(self.geo_status().await)
    }
    async fn download_geo(&self) -> Result<GeoUpdate> {
        let prefs = self.data.read().await.geoip.clone();
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(180))
            .connect_timeout(Duration::from_secs(20));
        if prefs.via_proxy {
            let connection = self.connection.lock().await;
            if !connection.connected {
                bail!("请先连接 Vela，或将下载通道改为直连");
            }
            let port = connection.proxy_port.context("当前代理端口不可用")?;
            builder = builder.proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))?);
        }
        let request = builder.build()?.get(&prefs.url).send();
        let mut response = tokio::select! { r = request => r.context("无法下载数据库，请检查下载源和通道")?, _ = self.geo_cancelled() => return Ok(GeoUpdate::Cancelled) };
        if !response.status().is_success() {
            bail!("下载服务器返回 HTTP {}", response.status());
        }
        let total = response.content_length();
        if total.is_some_and(|n| n > MAX_BYTES as u64) {
            bail!("数据库超过 128 MB");
        }
        self.geo_status.lock().await.total = total;
        let dir = self.data_dir.join("resources");
        tokio::fs::create_dir_all(&dir).await?;
        storage::restrict_dir(&dir)?;
        let temp = dir.join("geo-download.tmp");
        let result = async {
            let mut file = tokio::fs::File::create(&temp).await?; storage::restrict_file(&temp)?;
            let mut received = 0;
            let mut last_update = tokio::time::Instant::now() - Duration::from_secs(1);
            loop {
                let chunk = tokio::select! { c = response.chunk() => c.context("数据库下载中断")?, _ = self.geo_cancelled() => return Ok(GeoUpdate::Cancelled) };
                let Some(chunk) = chunk else { break; };
                received += chunk.len(); if received > MAX_BYTES { bail!("数据库超过 128 MB"); }
                file.write_all(&chunk).await?;
                self.geo_status.lock().await.received = received as u64;
                if last_update.elapsed() >= Duration::from_millis(100) { self.publish_geo().await; last_update = tokio::time::Instant::now(); }
            }
            file.sync_all().await?; drop(file);
            let update = self.save_geo_database(&tokio::fs::read(&temp).await?).await?;
            self.geo_status.lock().await.source = Some(prefs.url);
            Ok::<_, anyhow::Error>(update)
        }.await;
        let _ = tokio::fs::remove_file(&temp).await;
        result
    }
    async fn geo_cancelled(&self) {
        while !self.geo_cancel.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    pub async fn import_geo(&self) -> Result<GeoStatus> {
        {
            let mut status = self.geo_status.lock().await;
            if status.busy {
                bail!("请先结束当前数据库操作");
            }
            status.busy = true;
            status.error = None;
        }
        let result = async {
            let file = rfd::AsyncFileDialog::new()
                .set_title("导入 GeoIP 数据库")
                .add_filter("GeoIP 数据库", &["mmdb", "metadb"])
                .pick_file()
                .await;
            let Some(file) = file else {
                return Ok(GeoUpdate::Cancelled);
            };
            if tokio::fs::metadata(file.path()).await?.len() > MAX_BYTES as u64 {
                bail!("数据库超过 128 MB");
            }
            let bytes = tokio::fs::read(file.path()).await?;
            let update = self.save_geo_database(&bytes).await?;
            self.geo_status.lock().await.source = Some("本地导入".into());
            Ok::<_, anyhow::Error>(update)
        }
        .await;
        self.finish_geo_update(result).await?;
        Ok(self.geo_status().await)
    }

    async fn save_geo_database(&self, bytes: &[u8]) -> Result<GeoUpdate> {
        inspect(bytes)?;
        let target = path(&self.data_dir);
        if database_matches(&target, bytes).await? {
            // A successful check still refreshes the weekly update deadline;
            // otherwise an unchanged upstream file would be fetched hourly.
            tokio::fs::OpenOptions::new()
                .write(true)
                .open(&target)
                .await?
                .into_std()
                .await
                .set_modified(std::time::SystemTime::now())?;
            return Ok(GeoUpdate::Unchanged);
        }
        storage::atomic_write(&target, bytes).await?;
        Ok(GeoUpdate::Changed)
    }

    async fn finish_geo_update(&self, result: Result<GeoUpdate>) -> Result<()> {
        {
            let mut status = self.geo_status.lock().await;
            status.error = result.as_ref().err().map(ToString::to_string);
        }
        // A failed download, closing the import dialog, or receiving the same
        // database must leave live routing and its measurements untouched.
        if matches!(&result, Ok(GeoUpdate::Changed | GeoUpdate::Unchanged)) {
            self.refresh_geo_metadata().await;
        }
        if matches!(&result, Ok(GeoUpdate::Changed)) {
            self.activate_geo_update().await;
        }
        self.geo_status.lock().await.busy = false;
        self.publish_geo().await;
        result.map(|_| ())
    }

    async fn activate_geo_update(&self) {
        let _config = self.config_apply.lock().await;
        if !self.connection.lock().await.connected {
            self.geo_status.lock().await.pending_apply = false;
            return;
        }
        if self.scan.lock().await.running {
            self.geo_status.lock().await.pending_apply = true;
            return;
        }
        let result = self.reload_runtime_config().await;
        let mut status = self.geo_status.lock().await;
        status.pending_apply = result.is_err();
        if let Err(error) = result {
            status.error = Some(format!("数据库已保存，当前路由尚未启用新库：{error}"));
        } else if status
            .error
            .as_deref()
            .is_some_and(|error| error.starts_with("数据库已保存，当前路由尚未启用新库"))
        {
            status.error = None;
        }
    }

    pub fn start_geo_monitor(self: &Arc<Self>) {
        let inner = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            inner.refresh_geo_metadata().await;
            let mut next_download_check = tokio::time::Instant::now();
            loop {
                let prefs = inner.data.read().await.geoip.clone();
                let status = inner.geo_status().await;
                let stale = status
                    .updated_at
                    .is_none_or(|at| (Utc::now() - at).num_days() >= 7);
                if status.pending_apply && !status.busy {
                    inner.activate_geo_update().await;
                    inner.publish_geo().await;
                }
                if prefs.enabled
                    && prefs.auto_update
                    && stale
                    && !status.busy
                    && tokio::time::Instant::now() >= next_download_check
                {
                    next_download_check = tokio::time::Instant::now() + Duration::from_secs(3600);
                    let _ = inner.start_geo_download().await;
                }
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn database_comparison_checks_all_chunks_and_length() {
        let dir = crate::test_support::TestDir::new();
        let file = dir.path().join("database");
        let bytes = vec![42; 2 * 64 * 1024 + 7];
        assert!(!database_matches(&file, &bytes).await.unwrap());
        tokio::fs::write(&file, &bytes).await.unwrap();
        assert!(database_matches(&file, &bytes).await.unwrap());
        for index in [0, 64 * 1024, bytes.len() - 1] {
            let mut changed = bytes.clone();
            changed[index] ^= 1;
            assert!(!database_matches(&file, &changed).await.unwrap());
        }
        assert!(
            !database_matches(&file, &bytes[..bytes.len() - 1])
                .await
                .unwrap()
        );
        tokio::fs::write(&file, &bytes[..bytes.len() - 1])
            .await
            .unwrap();
        assert!(!database_matches(&file, &bytes).await.unwrap());
        tokio::fs::write(&file, b"").await.unwrap();
        assert!(database_matches(&file, b"").await.unwrap());
    }

    #[tokio::test]
    async fn failed_and_identical_downloads_do_not_schedule_a_core_reload() {
        use crate::test_support::{HttpFixture, TestDir, http_response};
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = requests.clone();
        let original = crate::test_support::country_database();
        let mut changed = original.clone();
        let offset = changed
            .windows(9)
            .position(|part| part == b"Vela test")
            .unwrap();
        changed[offset..offset + 9].copy_from_slice(b"Vela next");
        inspect(&changed).unwrap();
        let new_database = changed.clone();
        let server = HttpFixture::new(move |_| match count.fetch_add(1, Ordering::SeqCst) {
            0 => http_response("503 Service Unavailable", "", b"unavailable"),
            1 => http_response("200 OK", "", &original),
            _ => http_response("200 OK", "", &new_database),
        })
        .await;
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        app.save_geo_database(&crate::test_support::country_database())
            .await
            .unwrap();
        app.refresh_geo_metadata().await;
        app.data.write().await.geoip.url = server.url();
        app.connection.lock().await.connected = true;
        // A live scan defers activation. Its pending flag reveals whether the
        // real download completion path requested a reload, without touching
        // personal system proxy settings or starting a core for this fixture.
        app.scan.lock().await.running = true;
        for step in 0..3 {
            app.start_geo_download().await.unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                while app.geo_status.lock().await.busy {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            let status = app.geo_status().await;
            assert!(status.available);
            assert_eq!(status.pending_apply, step == 2);
            assert_eq!(status.error.is_some(), step == 0);
        }
        assert_eq!(std::fs::read(path(dir.path())).unwrap(), changed);
    }

    #[tokio::test]
    async fn cancelled_import_or_download_keeps_the_running_database() {
        let server = crate::test_support::HttpFixture::new(|_| {
            b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: keep-alive\r\n\r\npartial"
                .to_vec()
        })
        .await;
        let dir = crate::test_support::TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        let original = crate::test_support::country_database();
        app.save_geo_database(&original).await.unwrap();
        app.refresh_geo_metadata().await;
        app.connection.lock().await.connected = true;
        app.scan.lock().await.running = true;
        app.geo_status.lock().await.busy = true;
        app.finish_geo_update(Ok(GeoUpdate::Cancelled))
            .await
            .unwrap();
        let status = app.geo_status().await;
        assert!(!status.busy && !status.pending_apply && status.available);
        assert!(status.error.is_none());
        assert_eq!(std::fs::read(path(dir.path())).unwrap(), original);
        app.data.write().await.geoip.url = server.url();
        app.start_geo_download().await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while app.geo_status.lock().await.received == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            app.geo_cancel.store(true, Ordering::SeqCst);
            while app.geo_status.lock().await.busy {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let status = app.geo_status().await;
        assert!(status.error.is_none() && !status.pending_apply);
        assert_eq!(std::fs::read(path(dir.path())).unwrap(), original);
        assert!(!dir.path().join("resources/geo-download.tmp").exists());
    }

    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core and local HTTP sockets"]
    async fn first_import_without_geo_can_proxy_the_database_download_and_activate_rules() {
        use crate::{
            core::{ProbePorts, ProbeRoute},
            test_support::{HttpFixture, TestDir, http_response},
        };
        let upstream = HttpFixture::new(|request| {
            if request.lines().next().unwrap().contains("/database") {
                http_response("200 OK", "", &crate::test_support::country_database())
            } else {
                http_response("200 OK", "", b"bootstrap-proxy-works")
            }
        })
        .await;
        let dir = TestDir::new();
        let app = crate::test_support::app(dir.path(), Default::default());
        let content = format!(
            "proxies:\n  - {{name: Bootstrap, type: http, server: 127.0.0.1, port: {}}}\nrules:\n  - GEOIP,CN,DIRECT\n",
            upstream.port
        );
        let result = app
            .add_subscription(
                serde_json::from_value(serde_json::json!({"content":content,"importRules":true}))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(result.snapshot.subscriptions.len(), 1);
        assert_eq!(result.snapshot.rule_count, 1);
        assert!(!path(dir.path()).exists());
        app.cancel_scan().await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while app.scan.lock().await.running {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        {
            let mut data = app.data.write().await;
            data.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({"ip":"203.0.113.1","countryCode":"US","country":"US","source":"fixture","checkedAt":Utc::now()})).unwrap());
            data.nodes[0].probe_error = None;
            data.selected_region = Some("US".into());
            data.fallback = crate::models::DefaultFallback::Proxy;
            data.geoip.via_proxy = true;
            data.geoip.url = "http://download.example/database".into();
        }
        let state = app.effective_routing_state(&*app.data.read().await);
        assert!(
            app.runtime_rule_pause_reasons(&state)
                .values()
                .any(|reason| reason.contains("等待 GeoIP"))
        );
        app.prepare_geo_runtime(&state, false).await.unwrap();
        let ports = ProbePorts::allocate().unwrap();
        let exit_port = crate::core::allocate_local_port(ports.proxy_port).unwrap();
        let controller = crate::mihomo_api::ControllerInfo {
            port: ports.controller_port,
            secret: ports.secret.clone(),
        };
        let mut config = crate::config::build_runtime_config_with_controller(
            &state,
            ports.proxy_port,
            false,
            ports.controller_port,
            &ports.secret,
            exit_port,
            &app.runtime_dir,
        )
        .unwrap();
        assert!(!config.yaml.contains("GEOIP,CN"));
        let routes = ProbeRoute::allocate(
            &controller,
            &[ports.proxy_port, ports.controller_port, exit_port],
            4,
        )
        .unwrap();
        config.yaml = ProbeRoute::attach(&config.yaml, &routes).unwrap();
        let proxy_port = ports.proxy_port;
        let mut core = crate::local_core::LocalCore::start(
            &app.core_path().unwrap(),
            &app.runtime_dir,
            &config.yaml,
        )
        .unwrap();
        core.readiness.wait().await.unwrap();
        core.wait_until_ready(proxy_port).unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{proxy_port}")).unwrap())
            .build()
            .unwrap();
        let response = client
            .get("http://bootstrap.example/ready")
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body = response.text().await.unwrap();
        assert!(
            status.is_success() && body == "bootstrap-proxy-works",
            "bootstrap request returned {status}: {body:?}\n{}\n{}",
            config.yaml,
            std::fs::read_to_string(app.runtime_dir.join("local-core.log")).unwrap_or_default(),
        );
        app.runtime_proxy_port.store(proxy_port, Ordering::SeqCst);
        app.runtime_exit_probe_port
            .store(exit_port, Ordering::SeqCst);
        *app.runtime_controller.lock().unwrap() = Some(controller.clone());
        *app.runtime_probe_routes.lock().unwrap() = routes;
        {
            let mut connection = app.connection.lock().await;
            connection.connected = true;
            connection.proxy_port = Some(proxy_port);
        }
        app.start_geo_download().await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while app.geo_status.lock().await.busy || !path(dir.path()).exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        // Wait for the activation transaction, not just the download's final byte.
        let _guard = app.config_apply.lock().await;
        let rules: serde_json::Value = crate::mihomo_api::client()
            .unwrap()
            .get(format!("http://127.0.0.1:{}/rules", controller.port))
            .bearer_auth(controller.secret)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            rules["rules"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["type"] == "GeoIP"
                    && r["payload"]
                        .as_str()
                        .is_some_and(|v| v.eq_ignore_ascii_case("CN"))),
            "{rules}"
        );
        let error = app.geo_status.lock().await.error.clone();
        assert!(error.is_none(), "{error:?}");
        assert!(
            !app.runtime_rule_pause_reasons(&app.data.read().await.clone())
                .values()
                .any(|r| r.contains("GeoIP"))
        );
        drop(_guard);
        tokio::task::spawn_blocking(move || core.stop())
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn validates_country_database_and_rejects_damaged_or_wrong_files() {
        let bytes = crate::test_support::country_database();
        assert_eq!(inspect(&bytes).unwrap().0, "GeoIP2-Country");
        let reader = maxminddb::Reader::from_source(bytes).unwrap();
        let record: serde_json::Value = reader.lookup("8.8.8.8".parse().unwrap()).unwrap().unwrap();
        assert_eq!(record["country"]["iso_code"], "US");
        assert!(inspect(b"<html>server error</html>").is_err());
        assert!(inspect(&[]).is_err());
    }
    #[tokio::test]
    #[ignore = "requires the prepared Mihomo core"]
    async fn country_resource_and_geoip_rule_are_accepted_by_the_real_core() {
        let dir = crate::test_support::TestDir::new();
        tokio::fs::write(
            dir.path().join("Country.mmdb"),
            crate::test_support::country_database(),
        )
        .await
        .unwrap();
        let mut state = crate::test_support::config();
        state.nodes[0].geo = Some(serde_json::from_value(serde_json::json!({
            "ip":"203.0.113.1", "countryCode":"US", "country":"US", "city":null,
            "region":null, "asn":null, "organization":null, "source":"fixture", "checkedAt":Utc::now()
        })).unwrap());
        state.rules.push(crate::models::RouteRule {
            no_resolve: None,
            id: "geo".into(),
            match_type: MatchType::GeoIp,
            value: "US".into(),
            target: crate::models::RuleTarget {
                kind: crate::models::TargetKind::Direct,
                value: None,
            },
            outbound_interface: None,
            enabled: true,
            subscription_id: None,
        });
        let config = crate::config::build_runtime_config(&state, 17890, false, dir.path()).unwrap();
        let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/bin/mihomo");
        crate::core::validate_config(&core, dir.path(), &config.yaml)
            .await
            .unwrap();
    }
}
