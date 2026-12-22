use crate::models::TrafficRankingItem;
use crate::node_probe::{NodeSpeedResult, NodeUnlockResult, ServiceUnlockItem};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Duration as ChronoDuration, Local, TimeZone, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const DB_FILE_NAME: &str = "telemetry.db";
const SCHEMA_VERSION: i32 = 1;
const DEFAULT_RETENTION_DAYS: u16 = 90;
const MIN_RETENTION_DAYS: u16 = 7;
const MAX_RETENTION_DAYS: u16 = 365;
const SAMPLE_RETENTION_DAYS: i64 = 14;
const MEMORY_SAMPLE_WINDOW_SECS: i64 = 7 * 86_400;
const MAX_MEMORY_SAMPLES_PER_NODE: usize = 2048;
const CHANNEL_CAPACITY: usize = 4096;
const BATCH_FLUSH_COUNT: usize = 64;
const BATCH_FLUSH_INTERVAL: Duration = Duration::from_secs(30);
const PRUNE_INTERVAL: Duration = Duration::from_secs(6 * 3600);
const TOP_RANKING_LIMIT: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SampleKind {
    Scan,
    Delay,
    ExitProbe,
    Speed,
}

impl SampleKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scan => "scan",
            Self::Delay => "delay",
            Self::ExitProbe => "exit_probe",
            Self::Speed => "speed",
        }
    }

    fn from_str(raw: &str) -> Self {
        match raw {
            "scan" => Self::Scan,
            "delay" => Self::Delay,
            "exit_probe" => Self::ExitProbe,
            "speed" => Self::Speed,
            _ => Self::Delay,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StabilityGrade {
    Steady,
    Fluctuating,
    Unstable,
}

#[derive(Debug, Clone)]
pub struct SampleRecord {
    pub ts: i64,
    pub kind: SampleKind,
    pub ok: bool,
    pub latency_ms: Option<u32>,
    pub error_kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeStabilitySummary {
    pub sample_count_24h: u32,
    pub success_count_24h: u32,
    pub uptime_pct_24h: Option<f32>,
    pub uptime_pct_7d: Option<f32>,
    pub p50_latency_ms: Option<u32>,
    pub jitter_ms: Option<u32>,
    pub score: Option<u8>,
    pub grade: Option<StabilityGrade>,
    pub consecutive_failures: u32,
    pub last_sample_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedSpeedProbe {
    pub download_mbps: f64,
    pub bytes_read: u64,
    pub elapsed_ms: u64,
    pub tested_at: DateTime<Utc>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedUnlockProbe {
    pub checked_at: DateTime<Utc>,
    pub services: Vec<ServiceUnlockItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedNodeProbe {
    pub speed: Option<CachedSpeedProbe>,
    pub unlock: Option<CachedUnlockProbe>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeHealthBucket {
    pub hour_start: DateTime<Utc>,
    pub total: u32,
    pub ok: u32,
    pub avg_latency_ms: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyTrafficPoint {
    pub day: String,
    pub upload_bytes: u64,
    pub download_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficHistoryReport {
    pub days: u32,
    pub total_upload: u64,
    pub total_download: u64,
    pub daily: Vec<DailyTrafficPoint>,
    pub processes: Vec<TrafficRankingItem>,
    pub hosts: Vec<TrafficRankingItem>,
    pub nodes: Vec<TrafficRankingItem>,
    pub subscriptions: Vec<TrafficRankingItem>,
    #[serde(default)]
    pub interfaces: Vec<TrafficRankingItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelemetryStorageStats {
    pub db_bytes: u64,
    pub retention_days: u16,
    pub sample_count: u64,
    pub probe_cache_count: u64,
    pub traffic_day_count: u64,
}

#[derive(Default)]
struct TelemetryReadCache {
    recent_samples: HashMap<String, Vec<SampleRecord>>,
    probes: HashMap<String, CachedNodeProbe>,
}

struct PendingSample {
    ts: i64,
    node_id: String,
    kind: SampleKind,
    ok: bool,
    latency_ms: Option<u32>,
    error_kind: Option<String>,
}

struct PendingSpeed {
    node_id: String,
    probe: CachedSpeedProbe,
}

struct PendingUnlock {
    node_id: String,
    probe: CachedUnlockProbe,
    unlock_json: String,
}

struct PendingTraffic {
    upload_bytes: u64,
    download_bytes: u64,
    conn_count: u64,
    label: String,
}

enum WriteOp {
    Sample(PendingSample),
    NodeSpeed(PendingSpeed),
    NodeUnlock(PendingUnlock),
    TrafficDelta {
        day: String,
        scope_kind: String,
        scope_key: String,
        label: String,
        upload_bytes: u64,
        download_bytes: u64,
        conn_count: u64,
    },
    SetRetention(u16, mpsc::SyncSender<Result<()>>),
    ClearAll(mpsc::SyncSender<Result<()>>),
    QueryHealthTimeline {
        node_id: String,
        hours: u32,
        reply: mpsc::SyncSender<Result<Vec<NodeHealthBucket>>>,
    },
    QueryTrafficHistory {
        days: u32,
        reply: mpsc::SyncSender<Result<TrafficHistoryReport>>,
    },
    QueryStorageStats {
        reply: mpsc::SyncSender<Result<TelemetryStorageStats>>,
    },
    Flush(mpsc::SyncSender<()>),
    Shutdown(mpsc::SyncSender<()>),
}

pub struct TelemetryStore {
    db_path: PathBuf,
    cache: Arc<RwLock<TelemetryReadCache>>,
    sender: SyncSender<WriteOp>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl TelemetryStore {
    pub fn open(data_dir: &Path) -> Self {
        let db_path = data_dir.join(DB_FILE_NAME);
        let cache = Arc::new(RwLock::new(TelemetryReadCache::default()));

        let conn = match open_and_migrate_with_recovery(&db_path) {
            Ok(conn) => conn,
            Err(err) => {
                eprintln!("[vela] failed to open telemetry.db ({err:#}); falling back to in-memory store");
                open_in_memory_fallback()
            }
        };

        let retention_days = conn
            .as_ref()
            .map(load_retention_days)
            .unwrap_or(DEFAULT_RETENTION_DAYS);

        if let Some(conn) = conn.as_ref() {
            let now_ts = Utc::now().timestamp();
            let _ = prune_old_rows(conn, now_ts, retention_days);
            if let Ok(hydrated) = hydrate_cache(conn, now_ts) {
                if let Ok(mut guard) = cache.write() {
                    *guard = hydrated;
                }
            }
        }

        let (sender, receiver) = mpsc::sync_channel::<WriteOp>(CHANNEL_CAPACITY);
        let db_path_worker = db_path.clone();
        let worker = std::thread::Builder::new()
            .name("vela-telemetry-db".into())
            .spawn(move || writer_loop(conn, db_path_worker, retention_days, receiver))
            .ok();

        Self {
            db_path,
            cache,
            sender,
            worker: Mutex::new(worker),
        }
    }

    pub fn record_sample(
        &self,
        node_id: &str,
        kind: SampleKind,
        ok: bool,
        latency_ms: Option<u32>,
        error_detail: Option<&str>,
    ) {
        let node_id = node_id.trim();
        if node_id.is_empty() {
            return;
        }
        let now_ts = Utc::now().timestamp();
        let error_kind = if ok {
            None
        } else {
            error_detail.map(classify_error)
        };
        let record = SampleRecord {
            ts: now_ts,
            kind,
            ok,
            latency_ms: ok.then_some(latency_ms).flatten(),
            error_kind: error_kind.clone(),
        };

        if let Ok(mut cache) = self.cache.write() {
            let cutoff = now_ts - MEMORY_SAMPLE_WINDOW_SECS;
            let list = cache
                .recent_samples
                .entry(node_id.to_string())
                .or_default();
            list.push(record);
            list.retain(|item| item.ts >= cutoff);
            if list.len() > MAX_MEMORY_SAMPLES_PER_NODE {
                let excess = list.len() - MAX_MEMORY_SAMPLES_PER_NODE;
                list.drain(..excess);
            }
        }

        let _ = self.sender.try_send(WriteOp::Sample(PendingSample {
            ts: now_ts,
            node_id: node_id.to_string(),
            kind,
            ok,
            latency_ms: ok.then_some(latency_ms).flatten(),
            error_kind,
        }));
    }

    pub fn record_speed(&self, result: &NodeSpeedResult) {
        if result.cancelled || result.error.is_some() {
            return;
        }
        let Some(download_mbps) = result.download_mbps else {
            return;
        };
        let node_id = result.node_id.trim();
        if node_id.is_empty() {
            return;
        }
        let probe = CachedSpeedProbe {
            download_mbps,
            bytes_read: result.bytes_read,
            elapsed_ms: result.elapsed_ms,
            tested_at: result.tested_at,
            source: result.source.clone(),
        };
        if let Ok(mut cache) = self.cache.write() {
            cache
                .probes
                .entry(node_id.to_string())
                .or_default()
                .speed = Some(probe.clone());
        }
        let _ = self.sender.try_send(WriteOp::NodeSpeed(PendingSpeed {
            node_id: node_id.to_string(),
            probe,
        }));
    }

    pub fn record_unlock(&self, result: &NodeUnlockResult) {
        let node_id = result.node_id.trim();
        if node_id.is_empty() || result.services.is_empty() {
            return;
        }
        let Ok(unlock_json) = serde_json::to_string(&result.services) else {
            return;
        };
        let probe = CachedUnlockProbe {
            checked_at: result.checked_at,
            services: result.services.clone(),
        };
        if let Ok(mut cache) = self.cache.write() {
            cache
                .probes
                .entry(node_id.to_string())
                .or_default()
                .unlock = Some(probe.clone());
        }
        let _ = self.sender.try_send(WriteOp::NodeUnlock(PendingUnlock {
            node_id: node_id.to_string(),
            probe,
            unlock_json,
        }));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_traffic_delta(
        &self,
        day: &str,
        scope_kind: &str,
        scope_key: &str,
        label: &str,
        upload_bytes: u64,
        download_bytes: u64,
        conn_count: u64,
    ) {
        if upload_bytes == 0 && download_bytes == 0 && conn_count == 0 {
            return;
        }
        if day.trim().is_empty() || scope_kind.trim().is_empty() || scope_key.trim().is_empty() {
            return;
        }
        let _ = self.sender.try_send(WriteOp::TrafficDelta {
            day: day.to_string(),
            scope_kind: scope_kind.to_string(),
            scope_key: scope_key.to_string(),
            label: label.to_string(),
            upload_bytes,
            download_bytes,
            conn_count,
        });
    }

    pub fn stability_map(&self) -> HashMap<String, NodeStabilitySummary> {
        let now_ts = Utc::now().timestamp();
        let cutoff = now_ts - MEMORY_SAMPLE_WINDOW_SECS;
        if let Ok(cache) = self.cache.read() {
            return cache
                .recent_samples
                .iter()
                .filter_map(|(id, list)| {
                    let has_recent = list.iter().any(|s| s.ts >= cutoff);
                    has_recent.then(|| (id.clone(), compute_stability(list, now_ts)))
                })
                .collect();
        }
        HashMap::new()
    }

    pub fn stability_for(&self, node_id: &str) -> Option<NodeStabilitySummary> {
        let now_ts = Utc::now().timestamp();
        if let Ok(cache) = self.cache.read() {
            return cache
                .recent_samples
                .get(node_id)
                .map(|list| compute_stability(list, now_ts));
        }
        None
    }

    pub fn probe_cache_map(&self) -> HashMap<String, CachedNodeProbe> {
        self.cache
            .read()
            .map(|c| c.probes.clone())
            .unwrap_or_default()
    }

    pub fn probe_cache_for(&self, node_id: &str) -> Option<CachedNodeProbe> {
        self.cache
            .read()
            .ok()
            .and_then(|c| c.probes.get(node_id).cloned())
    }

    pub fn node_health_timeline(
        &self,
        node_id: &str,
        hours: u32,
    ) -> Result<Vec<NodeHealthBucket>> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.sender
            .send(WriteOp::QueryHealthTimeline {
                node_id: node_id.to_string(),
                hours: hours.clamp(1, 168),
                reply: tx,
            })
            .map_err(|_| anyhow::anyhow!("遥测存储后台线程已停止"))?;
        rx.recv().context("等待健康时间线查询结果失败")?
    }

    pub fn traffic_history(&self, days: u32) -> Result<TrafficHistoryReport> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.sender
            .send(WriteOp::QueryTrafficHistory {
                days: days.clamp(1, MAX_RETENTION_DAYS as u32),
                reply: tx,
            })
            .map_err(|_| anyhow::anyhow!("遥测存储后台线程已停止"))?;
        rx.recv().context("等待流量历史查询结果失败")?
    }

    pub fn storage_stats(&self) -> Result<TelemetryStorageStats> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.sender
            .send(WriteOp::QueryStorageStats { reply: tx })
            .map_err(|_| anyhow::anyhow!("遥测存储后台线程已停止"))?;
        rx.recv().context("等待统计存储信息失败")?
    }

    pub fn set_retention_days(&self, days: u16) -> Result<()> {
        ensure!(
            (MIN_RETENTION_DAYS..=MAX_RETENTION_DAYS).contains(&days),
            "统计保留天数应在 {MIN_RETENTION_DAYS} 至 {MAX_RETENTION_DAYS} 天之间"
        );
        let (tx, rx) = mpsc::sync_channel(1);
        self.sender
            .send(WriteOp::SetRetention(days, tx))
            .map_err(|_| anyhow::anyhow!("遥测存储后台线程已停止"))?;
        rx.recv().context("等待保存保留天数失败")?
    }

    pub fn clear_all(&self) -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.sender
            .send(WriteOp::ClearAll(tx))
            .map_err(|_| anyhow::anyhow!("遥测存储后台线程已停止"))?;
        rx.recv().context("等待清空统计数据失败")??;
        if let Ok(mut cache) = self.cache.write() {
            cache.recent_samples.clear();
            cache.probes.clear();
        }
        Ok(())
    }

    pub fn flush_sync(&self) {
        let (tx, rx) = mpsc::sync_channel(1);
        if self.sender.send(WriteOp::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(3));
        }
    }

    pub fn shutdown(&self) {
        let (tx, rx) = mpsc::sync_channel(1);
        if self.sender.send(WriteOp::Shutdown(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(3));
        }
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }
}

impl Drop for TelemetryStore {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(handle) = guard.take() {
                let (tx, rx) = mpsc::sync_channel(1);
                if self.sender.try_send(WriteOp::Shutdown(tx)).is_ok() {
                    let _ = rx.recv_timeout(Duration::from_secs(2));
                }
                let _ = handle.join();
            }
        }
    }
}

pub fn local_day_key(now: DateTime<Local>) -> String {
    now.format("%Y-%m-%d").to_string()
}

pub(crate) fn classify_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("取消") || lower.contains("cancel") {
        "cancelled".into()
    } else if lower.contains("timeout") || lower.contains("超时") || lower.contains("timed out") {
        "timeout".into()
    } else if lower.contains("dns") || lower.contains("resolve") || lower.contains("解析") {
        "dns".into()
    } else if lower.contains("tls")
        || lower.contains("ssl")
        || lower.contains("handshake")
        || lower.contains("cert")
    {
        "tls".into()
    } else if lower.contains("reset")
        || lower.contains("refused")
        || lower.contains("eof")
        || lower.contains("broken pipe")
    {
        "reset".into()
    } else if lower.contains("unreachable") || lower.contains("拦截") || lower.contains("reject")
    {
        "unreachable".into()
    } else {
        "error".into()
    }
}

pub fn compute_stability(samples: &[SampleRecord], now_ts: i64) -> NodeStabilitySummary {
    let cutoff_24h = now_ts - 86_400;
    let cutoff_7d = now_ts - 7 * 86_400;
    let cutoff_2h = now_ts - 7_200;

    let mut samples_24h: Vec<(usize, &SampleRecord)> = samples
        .iter()
        .enumerate()
        .filter(|(_, s)| s.ts >= cutoff_24h)
        .collect();
    // Sort chronologically so consecutive failure counting from the tail is deterministic.
    samples_24h.sort_by(|(idx_a, a), (idx_b, b)| a.ts.cmp(&b.ts).then_with(|| idx_a.cmp(idx_b)));

    let samples_7d: Vec<&SampleRecord> = samples.iter().filter(|s| s.ts >= cutoff_7d).collect();
    let sample_count_24h = samples_24h.len() as u32;
    let success_count_24h = samples_24h.iter().filter(|(_, s)| s.ok).count() as u32;

    let uptime_pct_24h =
        (sample_count_24h > 0).then(|| (success_count_24h as f32 / sample_count_24h as f32) * 100.0);
    let uptime_pct_7d = (!samples_7d.is_empty()).then(|| {
        let ok_7d = samples_7d.iter().filter(|s| s.ok).count();
        (ok_7d as f32 / samples_7d.len() as f32) * 100.0
    });

    let mut latencies: Vec<u32> = samples_24h
        .iter()
        .filter(|(_, s)| s.ok)
        .filter_map(|(_, s)| s.latency_ms)
        .collect();
    latencies.sort_unstable();

    let p50_latency_ms = percentile_u32(&latencies, 0.50);
    let p95_latency_ms = percentile_u32(&latencies, 0.95);
    let jitter_ms = p50_latency_ms.zip(p95_latency_ms).map(|(p50, p95)| p95.saturating_sub(p50));

    let consecutive_failures = samples_24h
        .iter()
        .rev()
        .take_while(|(_, s)| !s.ok)
        .count() as u32;

    let last_sample_at = samples
        .iter()
        .map(|s| s.ts)
        .max()
        .and_then(|ts| Utc.timestamp_opt(ts, 0).single());

    let (score, grade) = if sample_count_24h < 3 {
        (None, None)
    } else {
        let mut total_w = 0.0_f64;
        let mut ok_w = 0.0_f64;
        for (_, s) in &samples_24h {
            let w = if s.ts >= cutoff_2h { 1.5 } else { 1.0 };
            total_w += w;
            if s.ok {
                ok_w += w;
            }
        }
        let weighted_uptime = if total_w > 0.0 { ok_w / total_w } else { 0.0 };

        let latency_quality: Option<f64> = match (p50_latency_ms, jitter_ms) {
            (Some(p50), Some(jitter)) => {
                let p50_factor = if p50 <= 120 {
                    1.0
                } else if p50 >= 1000 {
                    0.2
                } else {
                    1.0 - ((f64::from(p50) - 120.0) / 880.0) * 0.8
                };
                let jitter_factor = if jitter <= 30 {
                    1.0
                } else if jitter >= 300 {
                    0.1
                } else {
                    1.0 - ((f64::from(jitter) - 30.0) / 270.0) * 0.9
                };
                Some(0.55 * p50_factor + 0.45 * jitter_factor)
            }
            _ => None,
        };

        let streak_quality = match consecutive_failures {
            0 => 1.0,
            1 => 0.75,
            2 => 0.40,
            _ => 0.0,
        };

        let raw_score = match latency_quality {
            Some(lq) => (0.50 * weighted_uptime + 0.25 * lq + 0.25 * streak_quality) * 100.0,
            None if success_count_24h > 0 => {
                (0.67 * weighted_uptime + 0.33 * streak_quality) * 100.0
            }
            None => (0.50 * weighted_uptime + 0.25 * streak_quality) * 100.0,
        };
        let clamped = raw_score.round().clamp(0.0, 100.0) as u8;
        let grade = if clamped >= 85 {
            StabilityGrade::Steady
        } else if clamped >= 60 {
            StabilityGrade::Fluctuating
        } else {
            StabilityGrade::Unstable
        };
        (Some(clamped), Some(grade))
    };

    NodeStabilitySummary {
        sample_count_24h,
        success_count_24h,
        uptime_pct_24h,
        uptime_pct_7d,
        p50_latency_ms,
        jitter_ms,
        score,
        grade,
        consecutive_failures,
        last_sample_at,
    }
}

fn percentile_u32(sorted: &[u32], q: f64) -> Option<u32> {
    if sorted.is_empty() {
        return None;
    }
    if sorted.len() == 1 {
        return Some(sorted[0]);
    }
    let pos = (sorted.len() - 1) as f64 * q.clamp(0.0, 1.0);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    if lo == hi {
        Some(sorted[lo])
    } else {
        let frac = pos - lo as f64;
        let interp = f64::from(sorted[lo]) * (1.0 - frac) + f64::from(sorted[hi]) * frac;
        Some(interp.round() as u32)
    }
}

fn open_and_migrate_with_recovery(db_path: &Path) -> Result<Option<Connection>> {
    match open_and_migrate(db_path) {
        Ok(conn) => Ok(Some(conn)),
        Err(first_err) => {
            if db_path.exists() {
                let corrupt_path = db_path.with_extension("db.corrupt");
                let _ = std::fs::remove_file(&corrupt_path);
                let _ = std::fs::rename(db_path, &corrupt_path);
            }
            for suffix in ["-wal", "-shm"] {
                let sidecar = PathBuf::from(format!("{}{}", db_path.display(), suffix));
                let _ = std::fs::remove_file(sidecar);
            }
            open_and_migrate(db_path)
                .map(Some)
                .with_context(|| format!("initial open failed: {first_err:#}"))
        }
    }
}

fn open_and_migrate(db_path: &Path) -> Result<Connection> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(db_path)?;
    let _ = crate::storage::restrict_file(db_path);
    configure_and_migrate(&conn)?;
    Ok(conn)
}

fn open_in_memory_fallback() -> Option<Connection> {
    let Ok(conn) = Connection::open_in_memory() else {
        return None;
    };
    if configure_and_migrate(&conn).is_err() {
        return None;
    }
    Some(conn)
}

fn configure_and_migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA busy_timeout = 3000;
        PRAGMA temp_store = MEMORY;
        ",
    )?;
    let user_version: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if user_version < SCHEMA_VERSION {
        conn.execute_batch(
            "
            BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS node_samples (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts INTEGER NOT NULL,
                node_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                ok INTEGER NOT NULL,
                latency_ms INTEGER,
                error_kind TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_node_samples_node_ts ON node_samples(node_id, ts);
            CREATE INDEX IF NOT EXISTS idx_node_samples_ts ON node_samples(ts);
            CREATE TABLE IF NOT EXISTS node_probe_cache (
                node_id TEXT PRIMARY KEY,
                download_mbps REAL,
                speed_bytes INTEGER,
                speed_elapsed_ms INTEGER,
                speed_tested_at INTEGER,
                speed_source TEXT,
                unlock_json TEXT,
                unlock_checked_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS traffic_daily (
                day TEXT NOT NULL,
                scope_kind TEXT NOT NULL,
                scope_key TEXT NOT NULL,
                label TEXT NOT NULL,
                upload_bytes INTEGER NOT NULL DEFAULT 0,
                download_bytes INTEGER NOT NULL DEFAULT 0,
                conn_count INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (day, scope_kind, scope_key)
            );
            CREATE INDEX IF NOT EXISTS idx_traffic_daily_scope_day ON traffic_daily(scope_kind, day);
            PRAGMA user_version = 1;
            COMMIT;
            ",
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES ('traffic_retention_days', ?1)",
            params![DEFAULT_RETENTION_DAYS.to_string()],
        )?;
    }
    Ok(())
}

fn load_retention_days(conn: &Connection) -> u16 {
    conn.query_row(
        "SELECT value FROM meta WHERE key = 'traffic_retention_days'",
        [],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|v| v.parse::<u16>().ok())
    .map(|v| v.clamp(MIN_RETENTION_DAYS, MAX_RETENTION_DAYS))
    .unwrap_or(DEFAULT_RETENTION_DAYS)
}

fn prune_old_rows(conn: &Connection, now_ts: i64, retention_days: u16) -> Result<()> {
    let sample_cutoff = now_ts - SAMPLE_RETENTION_DAYS * 86_400;
    let day_cutoff = (Local::now().date_naive()
        - ChronoDuration::days(i64::from(retention_days.saturating_sub(1))))
    .format("%Y-%m-%d")
    .to_string();
    conn.execute("DELETE FROM node_samples WHERE ts < ?1", params![sample_cutoff])?;
    conn.execute("DELETE FROM traffic_daily WHERE day < ?1", params![day_cutoff])?;
    Ok(())
}

fn hydrate_cache(conn: &Connection, now_ts: i64) -> Result<TelemetryReadCache> {
    let mut cache = TelemetryReadCache::default();
    let sample_cutoff = now_ts - MEMORY_SAMPLE_WINDOW_SECS;

    let mut stmt = conn.prepare(
        "SELECT node_id, ts, kind, ok, latency_ms, error_kind
         FROM node_samples
         WHERE ts >= ?1
         ORDER BY ts ASC, id ASC",
    )?;
    let rows = stmt.query_map(params![sample_cutoff], |row| {
        let node_id: String = row.get(0)?;
        let ts: i64 = row.get(1)?;
        let kind: String = row.get(2)?;
        let ok_int: i64 = row.get(3)?;
        let latency_ms: Option<i64> = row.get(4)?;
        let error_kind: Option<String> = row.get(5)?;
        Ok((
            node_id,
            SampleRecord {
                ts,
                kind: SampleKind::from_str(&kind),
                ok: ok_int != 0,
                latency_ms: latency_ms.and_then(|v| u32::try_from(v).ok()),
                error_kind,
            },
        ))
    })?;
    for row in rows {
        let (node_id, sample) = row?;
        cache.recent_samples.entry(node_id).or_default().push(sample);
    }
    for list in cache.recent_samples.values_mut() {
        if list.len() > MAX_MEMORY_SAMPLES_PER_NODE {
            let excess = list.len() - MAX_MEMORY_SAMPLES_PER_NODE;
            list.drain(..excess);
        }
    }

    let mut probe_stmt = conn.prepare(
        "SELECT node_id, download_mbps, speed_bytes, speed_elapsed_ms, speed_tested_at,
                speed_source, unlock_json, unlock_checked_at
         FROM node_probe_cache",
    )?;
    let probe_rows = probe_stmt.query_map([], |row| {
        let node_id: String = row.get(0)?;
        let download_mbps: Option<f64> = row.get(1)?;
        let speed_bytes: Option<i64> = row.get(2)?;
        let speed_elapsed_ms: Option<i64> = row.get(3)?;
        let speed_tested_at: Option<i64> = row.get(4)?;
        let speed_source: Option<String> = row.get(5)?;
        let unlock_json: Option<String> = row.get(6)?;
        let unlock_checked_at: Option<i64> = row.get(7)?;
        Ok((
            node_id,
            download_mbps,
            speed_bytes,
            speed_elapsed_ms,
            speed_tested_at,
            speed_source,
            unlock_json,
            unlock_checked_at,
        ))
    })?;
    for row in probe_rows {
        let (
            node_id,
            download_mbps,
            speed_bytes,
            speed_elapsed_ms,
            speed_tested_at,
            speed_source,
            unlock_json,
            unlock_checked_at,
        ) = row?;

        let speed = match (download_mbps, speed_tested_at.and_then(|ts| Utc.timestamp_opt(ts, 0).single())) {
            (Some(mbps), Some(tested_at)) => Some(CachedSpeedProbe {
                download_mbps: mbps,
                bytes_read: speed_bytes.unwrap_or(0).max(0) as u64,
                elapsed_ms: speed_elapsed_ms.unwrap_or(0).max(0) as u64,
                tested_at,
                source: speed_source.unwrap_or_default(),
            }),
            _ => None,
        };
        let unlock = match (
            unlock_json.and_then(|raw| serde_json::from_str::<Vec<ServiceUnlockItem>>(&raw).ok()),
            unlock_checked_at.and_then(|ts| Utc.timestamp_opt(ts, 0).single()),
        ) {
            (Some(services), Some(checked_at)) => Some(CachedUnlockProbe {
                checked_at,
                services,
            }),
            _ => None,
        };
        if speed.is_some() || unlock.is_some() {
            cache
                .probes
                .insert(node_id, CachedNodeProbe { speed, unlock });
        }
    }

    Ok(cache)
}

struct BatchBuffers {
    samples: Vec<PendingSample>,
    traffic: HashMap<(String, String, String), PendingTraffic>,
}

impl BatchBuffers {
    fn new() -> Self {
        Self {
            samples: Vec::new(),
            traffic: HashMap::new(),
        }
    }

    fn total_len(&self) -> usize {
        self.samples.len() + self.traffic.len()
    }

    fn is_empty(&self) -> bool {
        self.samples.is_empty() && self.traffic.is_empty()
    }

    fn push_traffic(
        &mut self,
        day: String,
        scope_kind: String,
        scope_key: String,
        label: String,
        upload_bytes: u64,
        download_bytes: u64,
        conn_count: u64,
    ) {
        let entry = self
            .traffic
            .entry((day, scope_kind, scope_key))
            .or_insert_with(|| PendingTraffic {
                upload_bytes: 0,
                download_bytes: 0,
                conn_count: 0,
                label: label.clone(),
            });
        entry.upload_bytes = entry.upload_bytes.saturating_add(upload_bytes);
        entry.download_bytes = entry.download_bytes.saturating_add(download_bytes);
        entry.conn_count = entry.conn_count.saturating_add(conn_count);
        if !label.is_empty() {
            entry.label = label;
        }
    }
}

fn flush_batches(conn: &mut Connection, buf: &mut BatchBuffers) -> Result<()> {
    if buf.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    if !buf.samples.is_empty() {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO node_samples (ts, node_id, kind, ok, latency_ms, error_kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for s in &buf.samples {
            stmt.execute(params![
                s.ts,
                s.node_id,
                s.kind.as_str(),
                i64::from(s.ok),
                s.latency_ms.map(i64::from),
                s.error_kind,
            ])?;
        }
    }
    if !buf.traffic.is_empty() {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO traffic_daily
                (day, scope_kind, scope_key, label, upload_bytes, download_bytes, conn_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(day, scope_kind, scope_key) DO UPDATE SET
                label = CASE WHEN excluded.label != '' THEN excluded.label ELSE traffic_daily.label END,
                upload_bytes = traffic_daily.upload_bytes + excluded.upload_bytes,
                download_bytes = traffic_daily.download_bytes + excluded.download_bytes,
                conn_count = traffic_daily.conn_count + excluded.conn_count",
        )?;
        for ((day, scope_kind, scope_key), t) in &buf.traffic {
            stmt.execute(params![
                day,
                scope_kind,
                scope_key,
                t.label,
                i64::try_from(t.upload_bytes).unwrap_or(i64::MAX),
                i64::try_from(t.download_bytes).unwrap_or(i64::MAX),
                i64::try_from(t.conn_count).unwrap_or(i64::MAX),
            ])?;
        }
    }
    tx.commit()?;
    buf.samples.clear();
    buf.traffic.clear();
    Ok(())
}

fn upsert_speed(conn: &Connection, speed: &PendingSpeed) -> Result<()> {
    conn.execute(
        "INSERT INTO node_probe_cache
            (node_id, download_mbps, speed_bytes, speed_elapsed_ms, speed_tested_at, speed_source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(node_id) DO UPDATE SET
            download_mbps = excluded.download_mbps,
            speed_bytes = excluded.speed_bytes,
            speed_elapsed_ms = excluded.speed_elapsed_ms,
            speed_tested_at = excluded.speed_tested_at,
            speed_source = excluded.speed_source",
        params![
            speed.node_id,
            speed.probe.download_mbps,
            i64::try_from(speed.probe.bytes_read).unwrap_or(i64::MAX),
            i64::try_from(speed.probe.elapsed_ms).unwrap_or(i64::MAX),
            speed.probe.tested_at.timestamp(),
            speed.probe.source,
        ],
    )?;
    Ok(())
}

fn upsert_unlock(conn: &Connection, unlock: &PendingUnlock) -> Result<()> {
    conn.execute(
        "INSERT INTO node_probe_cache (node_id, unlock_json, unlock_checked_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(node_id) DO UPDATE SET
            unlock_json = excluded.unlock_json,
            unlock_checked_at = excluded.unlock_checked_at",
        params![
            unlock.node_id,
            unlock.unlock_json,
            unlock.probe.checked_at.timestamp(),
        ],
    )?;
    Ok(())
}

fn query_health_timeline_db(
    conn: &Connection,
    node_id: &str,
    hours: u32,
) -> Result<Vec<NodeHealthBucket>> {
    let now_ts = Utc::now().timestamp();
    let current_hour = now_ts.div_euclid(3600) * 3600;
    let start_hour = current_hour - (i64::from(hours) - 1) * 3600;

    let mut stmt = conn.prepare(
        "SELECT (ts / 3600) * 3600 AS hour_bucket,
                COUNT(*) AS total,
                SUM(ok) AS ok_count,
                AVG(CASE WHEN ok = 1 THEN latency_ms ELSE NULL END) AS avg_lat
         FROM node_samples
         WHERE node_id = ?1 AND ts >= ?2
         GROUP BY hour_bucket",
    )?;
    let mut map: HashMap<i64, (u32, u32, Option<u32>)> = HashMap::new();
    let rows = stmt.query_map(params![node_id, start_hour], |row| {
        let bucket_ts: i64 = row.get(0)?;
        let total: i64 = row.get(1)?;
        let ok: Option<i64> = row.get(2)?;
        let avg_lat: Option<f64> = row.get(3)?;
        Ok((
            bucket_ts,
            total.max(0) as u32,
            ok.unwrap_or(0).max(0) as u32,
            avg_lat.map(|v| v.round().max(0.0) as u32),
        ))
    })?;
    for row in rows {
        let (ts, total, ok, avg_lat) = row?;
        map.insert(ts, (total, ok, avg_lat));
    }

    let mut out = Vec::with_capacity(hours as usize);
    for idx in 0..hours {
        let hour_ts = start_hour + i64::from(idx) * 3600;
        let hour_start = Utc
            .timestamp_opt(hour_ts, 0)
            .single()
            .unwrap_or_else(Utc::now);
        let (total, ok, avg_latency_ms) = map.get(&hour_ts).copied().unwrap_or((0, 0, None));
        out.push(NodeHealthBucket {
            hour_start,
            total,
            ok,
            avg_latency_ms,
        });
    }
    Ok(out)
}

fn query_traffic_history_db(conn: &Connection, days: u32) -> Result<TrafficHistoryReport> {
    let today = Local::now().date_naive();
    let start_day = today - ChronoDuration::days(i64::from(days.saturating_sub(1)));
    let start_str = start_day.format("%Y-%m-%d").to_string();
    let end_str = today.format("%Y-%m-%d").to_string();

    let mut day_totals: HashMap<String, (u64, u64)> = HashMap::new();
    let mut total_stmt = conn.prepare(
        "SELECT day, upload_bytes, download_bytes
         FROM traffic_daily
         WHERE scope_kind = 'total' AND day >= ?1 AND day <= ?2",
    )?;
    let total_rows = total_stmt.query_map(params![start_str, end_str], |row| {
        let day: String = row.get(0)?;
        let up: i64 = row.get(1)?;
        let down: i64 = row.get(2)?;
        Ok((day, up.max(0) as u64, down.max(0) as u64))
    })?;
    for row in total_rows {
        let (day, up, down) = row?;
        let entry = day_totals.entry(day).or_insert((0, 0));
        entry.0 = entry.0.saturating_add(up);
        entry.1 = entry.1.saturating_add(down);
    }

    let mut total_upload = 0_u64;
    let mut total_download = 0_u64;
    let mut daily = Vec::with_capacity(days as usize);
    for offset in 0..days {
        let d = start_day + ChronoDuration::days(i64::from(offset));
        let key = d.format("%Y-%m-%d").to_string();
        let (up, down) = day_totals.get(&key).copied().unwrap_or((0, 0));
        total_upload = total_upload.saturating_add(up);
        total_download = total_download.saturating_add(down);
        daily.push(DailyTrafficPoint {
            day: key,
            upload_bytes: up,
            download_bytes: down,
        });
    }

    let processes = query_scope_ranking(conn, "process", &start_str, &end_str)?;
    let hosts = query_scope_ranking(conn, "host", &start_str, &end_str)?;
    let nodes = query_scope_ranking(conn, "node", &start_str, &end_str)?;
    let subscriptions = query_scope_ranking(conn, "subscription", &start_str, &end_str)?;
    let interfaces = query_scope_ranking(conn, "interface", &start_str, &end_str)?;

    Ok(TrafficHistoryReport {
        days,
        total_upload,
        total_download,
        daily,
        processes,
        hosts,
        nodes,
        subscriptions,
        interfaces,
    })
}

fn query_scope_ranking(
    conn: &Connection,
    scope_kind: &str,
    start_day: &str,
    end_day: &str,
) -> Result<Vec<TrafficRankingItem>> {
    let mut stmt = conn.prepare(
        "SELECT scope_key,
                MAX(label) AS best_label,
                SUM(upload_bytes) AS up,
                SUM(download_bytes) AS down,
                SUM(conn_count) AS conns
         FROM traffic_daily
         WHERE scope_kind = ?1 AND day >= ?2 AND day <= ?3
         GROUP BY scope_key
         ORDER BY (SUM(upload_bytes) + SUM(download_bytes)) DESC, SUM(conn_count) DESC, best_label ASC
         LIMIT ?4",
    )?;
    let rows = stmt.query_map(
        params![scope_kind, start_day, end_day, TOP_RANKING_LIMIT as i64],
        |row| {
            let key: String = row.get(0)?;
            let label: String = row.get(1)?;
            let upload = row.get::<_, i64>(2)?.max(0) as u64;
            let download = row.get::<_, i64>(3)?.max(0) as u64;
            let connection_count = row.get::<_, i64>(4)?.max(0) as u64;
            Ok(TrafficRankingItem {
                key: key.clone(),
                label: if label.is_empty() { key } else { label },
                upload,
                download,
                total: upload.saturating_add(download),
                connection_count,
                active_count: 0,
            })
        },
    )?;
    let mut items = Vec::new();
    for row in rows {
        items.push(row?);
    }
    Ok(items)
}

fn query_storage_stats_db(
    conn: &Connection,
    db_path: &Path,
    retention_days: u16,
) -> Result<TelemetryStorageStats> {
    let sample_count: i64 =
        conn.query_row("SELECT COUNT(*) FROM node_samples", [], |row| row.get(0))?;
    let probe_cache_count: i64 =
        conn.query_row("SELECT COUNT(*) FROM node_probe_cache", [], |row| row.get(0))?;
    let traffic_day_count: i64 = conn.query_row(
        "SELECT COUNT(DISTINCT day) FROM traffic_daily",
        [],
        |row| row.get(0),
    )?;
    let mut db_bytes = std::fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{}{}", db_path.display(), suffix));
        db_bytes = db_bytes.saturating_add(std::fs::metadata(sidecar).map(|m| m.len()).unwrap_or(0));
    }
    Ok(TelemetryStorageStats {
        db_bytes,
        retention_days,
        sample_count: sample_count.max(0) as u64,
        probe_cache_count: probe_cache_count.max(0) as u64,
        traffic_day_count: traffic_day_count.max(0) as u64,
    })
}

fn writer_loop(
    mut conn: Option<Connection>,
    db_path: PathBuf,
    mut retention_days: u16,
    receiver: mpsc::Receiver<WriteOp>,
) {
    let mut buffers = BatchBuffers::new();
    let mut last_flush = Instant::now();
    let mut last_prune = Instant::now();

    loop {
        let wait = if buffers.is_empty() {
            BATCH_FLUSH_INTERVAL
        } else {
            BATCH_FLUSH_INTERVAL.saturating_sub(last_flush.elapsed())
        };

        let op = match receiver.recv_timeout(wait) {
            Ok(op) => Some(op),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(c) = conn.as_mut() {
                    let _ = flush_batches(c, &mut buffers);
                }
                break;
            }
        };

        if let Some(op) = op {
            match op {
                WriteOp::Sample(sample) => buffers.samples.push(sample),
                WriteOp::TrafficDelta {
                    day,
                    scope_kind,
                    scope_key,
                    label,
                    upload_bytes,
                    download_bytes,
                    conn_count,
                } => {
                    buffers.push_traffic(
                        day,
                        scope_kind,
                        scope_key,
                        label,
                        upload_bytes,
                        download_bytes,
                        conn_count,
                    );
                }
                WriteOp::NodeSpeed(speed) => {
                    if let Some(c) = conn.as_mut() {
                        let _ = flush_batches(c, &mut buffers);
                        let _ = upsert_speed(c, &speed);
                    }
                    last_flush = Instant::now();
                }
                WriteOp::NodeUnlock(unlock) => {
                    if let Some(c) = conn.as_mut() {
                        let _ = flush_batches(c, &mut buffers);
                        let _ = upsert_unlock(c, &unlock);
                    }
                    last_flush = Instant::now();
                }
                WriteOp::SetRetention(days, reply) => {
                    let res = match conn.as_mut() {
                        Some(c) => {
                            let _ = flush_batches(c, &mut buffers);
                            retention_days = days;
                            c.execute(
                                "INSERT INTO meta (key, value) VALUES ('traffic_retention_days', ?1)
                                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                                params![days.to_string()],
                            )
                            .map_err(anyhow::Error::from)
                            .and_then(|_| prune_old_rows(c, Utc::now().timestamp(), retention_days))
                        }
                        None => Ok(()),
                    };
                    last_flush = Instant::now();
                    let _ = reply.send(res);
                }
                WriteOp::ClearAll(reply) => {
                    buffers.samples.clear();
                    buffers.traffic.clear();
                    let res = match conn.as_mut() {
                        Some(c) => {
                            let res = c
                                .execute_batch(
                                    "BEGIN IMMEDIATE;
                                     DELETE FROM node_samples;
                                     DELETE FROM node_probe_cache;
                                     DELETE FROM traffic_daily;
                                     COMMIT;",
                                )
                                .map_err(anyhow::Error::from);
                            if res.is_ok() {
                                let _ = c.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);");
                            }
                            res
                        }
                        None => Ok(()),
                    };
                    last_flush = Instant::now();
                    let _ = reply.send(res);
                }
                WriteOp::QueryHealthTimeline {
                    node_id,
                    hours,
                    reply,
                } => {
                    let res = match conn.as_mut() {
                        Some(c) => {
                            let _ = flush_batches(c, &mut buffers);
                            query_health_timeline_db(c, &node_id, hours)
                        }
                        None => Ok(Vec::new()),
                    };
                    last_flush = Instant::now();
                    let _ = reply.send(res);
                }
                WriteOp::QueryTrafficHistory { days, reply } => {
                    let res = match conn.as_mut() {
                        Some(c) => {
                            let _ = flush_batches(c, &mut buffers);
                            query_traffic_history_db(c, days)
                        }
                        None => Ok(TrafficHistoryReport {
                            days,
                            total_upload: 0,
                            total_download: 0,
                            daily: Vec::new(),
                            processes: Vec::new(),
                            hosts: Vec::new(),
                            nodes: Vec::new(),
                            subscriptions: Vec::new(),
                            interfaces: Vec::new(),
                        }),
                    };
                    last_flush = Instant::now();
                    let _ = reply.send(res);
                }
                WriteOp::QueryStorageStats { reply } => {
                    let res = match conn.as_mut() {
                        Some(c) => {
                            let _ = flush_batches(c, &mut buffers);
                            query_storage_stats_db(c, &db_path, retention_days)
                        }
                        None => Ok(TelemetryStorageStats {
                            db_bytes: 0,
                            retention_days,
                            sample_count: 0,
                            probe_cache_count: 0,
                            traffic_day_count: 0,
                        }),
                    };
                    last_flush = Instant::now();
                    let _ = reply.send(res);
                }
                WriteOp::Flush(reply) => {
                    if let Some(c) = conn.as_mut() {
                        let _ = flush_batches(c, &mut buffers);
                    }
                    last_flush = Instant::now();
                    let _ = reply.send(());
                }
                WriteOp::Shutdown(reply) => {
                    if let Some(c) = conn.as_mut() {
                        let _ = flush_batches(c, &mut buffers);
                        let _ = c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
                    }
                    let _ = reply.send(());
                    break;
                }
            }
        }

        if buffers.total_len() >= BATCH_FLUSH_COUNT
            || (!buffers.is_empty() && last_flush.elapsed() >= BATCH_FLUSH_INTERVAL)
        {
            if let Some(c) = conn.as_mut() {
                let _ = flush_batches(c, &mut buffers);
            }
            last_flush = Instant::now();
        }

        if last_prune.elapsed() >= PRUNE_INTERVAL {
            if let Some(c) = conn.as_mut() {
                let _ = prune_old_rows(c, Utc::now().timestamp(), retention_days);
            }
            last_prune = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node_probe::ServiceUnlockStatus;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("vela-telemetry-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_sample(ts: i64, ok: bool, latency_ms: Option<u32>) -> SampleRecord {
        SampleRecord {
            ts,
            kind: SampleKind::Delay,
            ok,
            latency_ms,
            error_kind: (!ok).then(|| "timeout".into()),
        }
    }

    #[test]
    fn stability_requires_at_least_three_samples_for_score() {
        let now = 1_700_000_000;
        let samples = vec![make_sample(now - 60, true, Some(50)), make_sample(now - 30, true, Some(55))];
        let summary = compute_stability(&samples, now);
        assert_eq!(summary.sample_count_24h, 2);
        assert_eq!(summary.success_count_24h, 2);
        assert_eq!(summary.score, None);
        assert_eq!(summary.grade, None);
        assert_eq!(summary.p50_latency_ms, Some(53));
        assert_eq!(summary.jitter_ms, Some(2));
    }

    #[test]
    fn stability_grades_steady_fluctuating_and_unstable_nodes() {
        let now = 1_700_000_000;
        let steady = vec![
            make_sample(now - 300, true, Some(60)),
            make_sample(now - 200, true, Some(65)),
            make_sample(now - 100, true, Some(70)),
            make_sample(now - 30, true, Some(68)),
        ];
        let s_steady = compute_stability(&steady, now);
        assert!(s_steady.score.unwrap() >= 85, "{s_steady:?}");
        assert_eq!(s_steady.grade, Some(StabilityGrade::Steady));
        assert_eq!(s_steady.consecutive_failures, 0);

        let fluctuating = vec![
            make_sample(now - 500, true, Some(80)),
            make_sample(now - 400, false, None),
            make_sample(now - 300, true, Some(320)),
            make_sample(now - 200, true, Some(90)),
            make_sample(now - 100, true, Some(110)),
        ];
        let s_fluct = compute_stability(&fluctuating, now);
        assert_eq!(s_fluct.grade, Some(StabilityGrade::Fluctuating), "{s_fluct:?}");

        let unstable = vec![
            make_sample(now - 500, true, Some(90)),
            make_sample(now - 300, false, None),
            make_sample(now - 200, false, None),
            make_sample(now - 100, false, None),
        ];
        let s_unstable = compute_stability(&unstable, now);
        assert_eq!(s_unstable.consecutive_failures, 3);
        assert_eq!(s_unstable.grade, Some(StabilityGrade::Unstable), "{s_unstable:?}");
        assert!(s_unstable.score.unwrap() < 60, "{s_unstable:?}");
    }

    #[test]
    fn stability_weights_recent_two_hours_higher_than_older_samples() {
        let now = 1_700_000_000;
        // 2 old failures (20h ago) + 2 recent successes (10m ago)
        let recovering = vec![
            make_sample(now - 20 * 3600, false, None),
            make_sample(now - 19 * 3600, false, None),
            make_sample(now - 600, true, Some(80)),
            make_sample(now - 300, true, Some(82)),
        ];
        // 2 old successes (20h ago) + 2 recent failures (10m ago)
        let degrading = vec![
            make_sample(now - 20 * 3600, true, Some(80)),
            make_sample(now - 19 * 3600, true, Some(82)),
            make_sample(now - 600, false, None),
            make_sample(now - 300, false, None),
        ];
        let s_rec = compute_stability(&recovering, now);
        let s_deg = compute_stability(&degrading, now);
        assert!(s_rec.score.unwrap() > s_deg.score.unwrap(), "recovering={s_rec:?} degrading={s_deg:?}");
    }

    #[test]
    fn stability_does_not_penalize_successful_latency_less_samples() {
        let now = 1_700_000_000;
        let speed_only = vec![
            SampleRecord {
                ts: now - 300,
                kind: SampleKind::Speed,
                ok: true,
                latency_ms: None,
                error_kind: None,
            },
            SampleRecord {
                ts: now - 200,
                kind: SampleKind::Speed,
                ok: true,
                latency_ms: None,
                error_kind: None,
            },
            SampleRecord {
                ts: now - 100,
                kind: SampleKind::Speed,
                ok: true,
                latency_ms: None,
                error_kind: None,
            },
        ];
        let summary = compute_stability(&speed_only, now);
        assert_eq!(summary.grade, Some(StabilityGrade::Steady), "{summary:?}");
        assert!(summary.score.unwrap() >= 85, "{summary:?}");
    }

    #[test]
    fn persists_samples_probes_and_traffic_across_reopen() {
        let dir = TempDir::new();
        let today = local_day_key(Local::now());
        {
            let store = TelemetryStore::open(dir.path());
            for lat in [45, 50, 52, 48] {
                store.record_sample("node-1", SampleKind::Delay, true, Some(lat), None);
            }
            store.record_speed(&NodeSpeedResult {
                node_id: "node-1".into(),
                node_name: "US 01".into(),
                download_mbps: Some(88.5),
                bytes_read: 10_485_760,
                elapsed_ms: 950,
                tested_at: Utc::now(),
                source: "https://speed.cloudflare.com/__down".into(),
                cancelled: false,
                error: None,
            });
            store.record_unlock(&NodeUnlockResult {
                node_id: "node-1".into(),
                node_name: "US 01".into(),
                checked_at: Utc::now(),
                services: vec![ServiceUnlockItem {
                    service: "claude".into(),
                    label: "Claude".into(),
                    status: ServiceUnlockStatus::Unlocked,
                    region: Some("US".into()),
                    detail: "US".into(),
                    latency_ms: Some(120),
                }],
            });
            store.record_traffic_delta(&today, "total", "all", "total", 1000, 4000, 0);
            store.record_traffic_delta(&today, "process", "cursor", "Cursor", 400, 1600, 2);
            store.record_traffic_delta(&today, "node", "node-1", "US 01", 800, 3200, 3);
            store.flush_sync();
            store.shutdown();
        }

        let reopened = TelemetryStore::open(dir.path());
        let stab = reopened.stability_for("node-1").unwrap();
        assert_eq!(stab.sample_count_24h, 4);
        assert_eq!(stab.grade, Some(StabilityGrade::Steady));

        let cached = reopened.probe_cache_for("node-1").unwrap();
        assert_eq!(cached.speed.as_ref().map(|s| s.download_mbps), Some(88.5));
        assert_eq!(
            cached.unlock.as_ref().map(|u| u.services[0].service.as_str()),
            Some("claude")
        );

        let timeline = reopened.node_health_timeline("node-1", 24).unwrap();
        assert_eq!(timeline.len(), 24);
        assert_eq!(timeline.last().unwrap().total, 4);
        assert_eq!(timeline.last().unwrap().ok, 4);

        let report = reopened.traffic_history(7).unwrap();
        assert_eq!(report.daily.len(), 7);
        assert_eq!(report.total_upload, 1000);
        assert_eq!(report.total_download, 4000);
        assert_eq!(report.processes[0].label, "Cursor");
        assert_eq!(report.nodes[0].key, "node-1");
        assert_eq!(report.nodes[0].connection_count, 3);

        // Verify scope_kind = "interface" persists cleanly with zero schema change.
        reopened.record_traffic_delta(
            &local_day_key(Local::now()),
            "interface",
            "en5",
            "en5",
            123,
            456,
            2,
        );
        reopened.flush_sync();
        let report_with_nic = reopened.traffic_history(7).unwrap();
        assert_eq!(report_with_nic.interfaces.len(), 1);
        assert_eq!(report_with_nic.interfaces[0].label, "en5");
        assert_eq!(report_with_nic.interfaces[0].total, 579);
        assert_eq!(report_with_nic.interfaces[0].connection_count, 2);
    }

    #[test]
    fn prunes_expired_rows_and_clears_all() {
        let dir = TempDir::new();
        {
            let store = TelemetryStore::open(dir.path());
            assert!(store.set_retention_days(3).is_err());
            store.set_retention_days(14).unwrap();
            store.shutdown();
        }
        // Inject aged rows directly before opening to verify startup pruning.
        let conn = Connection::open(dir.path().join(DB_FILE_NAME)).unwrap();
        let old_ts = Utc::now().timestamp() - 20 * 86_400;
        let recent_ts = Utc::now().timestamp() - 3600;
        conn.execute(
            "INSERT INTO node_samples (ts, node_id, kind, ok, latency_ms) VALUES (?1, 'n1', 'delay', 1, 50)",
            params![old_ts],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO node_samples (ts, node_id, kind, ok, latency_ms) VALUES (?1, 'n1', 'delay', 1, 60)",
            params![recent_ts],
        )
        .unwrap();
        let old_day = (Local::now().date_naive() - ChronoDuration::days(30))
            .format("%Y-%m-%d")
            .to_string();
        let today = local_day_key(Local::now());
        conn.execute(
            "INSERT INTO traffic_daily (day, scope_kind, scope_key, label, upload_bytes, download_bytes, conn_count)
             VALUES (?1, 'total', 'all', 'total', 99, 99, 1)",
            params![old_day],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO traffic_daily (day, scope_kind, scope_key, label, upload_bytes, download_bytes, conn_count)
             VALUES (?1, 'total', 'all', 'total', 10, 20, 1)",
            params![today],
        )
        .unwrap();
        drop(conn);

        let store = TelemetryStore::open(dir.path());
        let stats = store.storage_stats().unwrap();
        assert_eq!(stats.retention_days, 14);
        assert_eq!(stats.sample_count, 1);
        assert_eq!(stats.traffic_day_count, 1);

        store.clear_all().unwrap();
        assert!(store.stability_for("n1").is_none());
        let stats_after = store.storage_stats().unwrap();
        assert_eq!(stats_after.sample_count, 0);
        assert_eq!(stats_after.traffic_day_count, 0);
    }

    #[test]
    fn recovers_from_corrupt_database_file() {
        let dir = TempDir::new();
        let db_path = dir.path().join(DB_FILE_NAME);
        std::fs::write(&db_path, b"not a valid sqlite file!").unwrap();

        let store = TelemetryStore::open(dir.path());
        assert!(dir.path().join("telemetry.db.corrupt").exists());
        store.record_sample("node-x", SampleKind::Scan, true, Some(77), None);
        store.flush_sync();
        assert_eq!(store.storage_stats().unwrap().sample_count, 1);
    }
}
