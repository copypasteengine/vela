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
use tauri::Emitter;
use tokio::io::AsyncWriteExt;

const MAX_BYTES: usize = 128 * 1024 * 1024;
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
}
pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join("resources/Country.mmdb")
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
        let _ = self
            .app_handle
            .emit("pinroute://geo", self.geo_status().await);
    }
    pub async fn refresh_geo_metadata(&self) {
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
        preferences: GeoPreferences,
    ) -> Result<ActionResult> {
        let url = url::Url::parse(&preferences.url).context("下载源网址无效")?;
        if !matches!(url.scheme(), "http" | "https") {
            bail!("下载源仅支持 HTTP / HTTPS");
        }
        let _guard = self.config_apply.lock().await;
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
        let paused = data.rule_pause_reasons();
        let needed = data
            .rules
            .iter()
            .any(|r| r.match_type == MatchType::GeoIp && !paused.contains_key(&r.id));
        if needed && !path(&self.data_dir).is_file() {
            bail!(
                "IP 归属国规则需要 GeoIP 数据库。请在设置 → 网络与资源中下载或导入；也可关闭 GeoIP，明确暂停相关规则。"
            );
        }
        if needed {
            inspect(&tokio::fs::read(path(&self.data_dir)).await?)?;
        }
        Ok(needed)
    }
    pub async fn prepare_geo_runtime(
        &self,
        data: &crate::models::StoredState,
        tun: bool,
    ) -> Result<()> {
        if !self.require_geo_ready(data).await? {
            return Ok(());
        }
        let bytes = tokio::fs::read(path(&self.data_dir)).await?;
        storage::atomic_write(&self.runtime_dir.join("Country.mmdb"), &bytes).await?;
        if tun {
            use base64::Engine;
            use pinroute_ipc::HelperCommand;
            use sha2::{Digest, Sha256};
            let digest = format!("{:x}", Sha256::digest(&bytes));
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
            if let Err(e) = result {
                inner.geo_status.lock().await.error = Some(e.to_string());
            }
            inner.geo_status.lock().await.busy = false;
            inner.refresh_geo_metadata().await;
            inner.publish_geo().await;
        });
        Ok(self.geo_status().await)
    }
    async fn download_geo(&self) -> Result<()> {
        let prefs = self.data.read().await.geoip.clone();
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(180))
            .connect_timeout(Duration::from_secs(20));
        if prefs.via_proxy {
            let connection = self.connection.lock().await;
            if !connection.connected {
                bail!("请先连接 PinRoute，或将下载通道改为直连");
            }
            let port = connection.proxy_port.context("当前代理端口不可用")?;
            builder = builder.proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))?);
        }
        let request = builder.build()?.get(&prefs.url).send();
        let mut response = tokio::select! { r = request => r.context("无法下载数据库，请检查下载源和通道")?, _ = self.geo_cancelled() => bail!("下载已取消") };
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
                let chunk = tokio::select! { c = response.chunk() => c.context("数据库下载中断")?, _ = self.geo_cancelled() => bail!("下载已取消") };
                let Some(chunk) = chunk else { break; };
                received += chunk.len(); if received > MAX_BYTES { bail!("数据库超过 128 MB"); }
                file.write_all(&chunk).await?;
                self.geo_status.lock().await.received = received as u64;
                if last_update.elapsed() >= Duration::from_millis(100) { self.publish_geo().await; last_update = tokio::time::Instant::now(); }
            }
            file.sync_all().await?; drop(file);
            inspect(&tokio::fs::read(&temp).await?)?;
            tokio::fs::rename(&temp, path(&self.data_dir)).await?;
            self.geo_status.lock().await.source = Some(prefs.url);
            Ok::<(), anyhow::Error>(())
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
                return Ok(());
            };
            if tokio::fs::metadata(file.path()).await?.len() > MAX_BYTES as u64 {
                bail!("数据库超过 128 MB");
            }
            let bytes = tokio::fs::read(file.path()).await?;
            inspect(&bytes)?;
            storage::atomic_write(&path(&self.data_dir), &bytes).await?;
            self.geo_status.lock().await.source = Some("本地导入".into());
            Ok::<_, anyhow::Error>(())
        }
        .await;
        {
            let mut status = self.geo_status.lock().await;
            status.busy = false;
            status.error = result.as_ref().err().map(ToString::to_string);
        }
        self.refresh_geo_metadata().await;
        self.publish_geo().await;
        result?;
        Ok(self.geo_status().await)
    }
    pub fn start_geo_monitor(self: &Arc<Self>) {
        let inner = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            inner.refresh_geo_metadata().await;
            loop {
                let prefs = inner.data.read().await.geoip.clone();
                let status = inner.geo_status().await;
                let stale = status
                    .updated_at
                    .is_none_or(|at| (Utc::now() - at).num_days() >= 7);
                if prefs.enabled && prefs.auto_update && stale && !status.busy {
                    let _ = inner.start_geo_download().await;
                }
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            id: "geo".into(),
            match_type: MatchType::GeoIp,
            value: "US".into(),
            target: crate::models::RuleTarget {
                kind: crate::models::TargetKind::Direct,
                value: None,
            },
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
