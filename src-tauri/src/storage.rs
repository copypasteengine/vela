use anyhow::{Context, Result};
use std::path::Path;
use tokio::fs;

use crate::models::StoredState;

/// Atomically write a private file with restrictive permissions from creation.
pub fn write_private_sync(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path.parent().context("文件目录无效")?;
    if !parent.exists() {
        std::fs::create_dir_all(parent)?;
        restrict_dir(parent)?;
    }
    let temp = parent.join(format!(".vela-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        restrict_file(&temp)?;
        std::fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Atomically write a private file asynchronously with restrictive permissions from creation.
pub async fn write_private_async(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_write(path, bytes).await
}

pub async fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let parent = path.parent().context("文件目录无效")?;
    if !parent.exists() {
        fs::create_dir_all(parent).await?;
        restrict_dir(parent)?;
    }
    let temp = parent.join(format!(".vela-{}.tmp", uuid::Uuid::new_v4()));
    let result = async {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            options.mode(0o600);
        }
        let mut file = options.open(&temp).await?;
        file.write_all(bytes).await?;
        file.sync_all().await?;
        drop(file);
        restrict_file(&temp)?;
        fs::rename(&temp, path).await?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_file(&temp).await;
    }
    result
}

fn decode(bytes: &[u8]) -> Result<StoredState> {
    let mut state: StoredState = serde_json::from_slice(bytes).context("配置格式损坏")?;
    anyhow::ensure!(
        state.version <= crate::models::DATA_VERSION,
        "配置由更新版本创建，请先更新 Vela"
    );
    state.normalize();
    state.dns.validate()?;
    state.tun = state
        .tun
        .normalized_with_fake_ip(state.dns.effective_fake_ip_net())?;
    state.system_proxy_bypass = state.system_proxy_bypass.normalized()?;
    state.routing_strategy = state
        .routing_strategy
        .normalized()
        .map_err(|error| anyhow::anyhow!(error))?;
    crate::rule_resources::validate_all(&state.rule_resources)?;
    Ok(state)
}

pub async fn load_state(data_dir: &Path) -> Result<StoredState> {
    let path = data_dir.join("state.json");
    if !path.exists() {
        return Ok(StoredState::default());
    }
    let bytes = fs::read(&path).await.context("读取配置失败")?;
    let mut state = match decode(&bytes) {
        Ok(state) => state,
        Err(error) => {
            // A future schema is valid data, never replace it with an older snapshot.
            if serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|v| v["version"].as_u64())
                .is_some_and(|v| v > crate::models::DATA_VERSION as u64)
            {
                return Err(error);
            }
            let backup = fs::read(data_dir.join("state.last-good.json"))
                .await
                .ok()
                .and_then(|bytes| decode(&bytes).ok().map(|state| (bytes, state)));
            let damaged = data_dir.join(format!("state.damaged-{}.json", uuid::Uuid::new_v4()));
            fs::rename(&path, &damaged)
                .await
                .context("无法保留损坏配置，已停止恢复以保护原文件")?;
            if let Some((backup, state)) = backup {
                atomic_write(&path, &backup).await?;
                atomic_write(
                    &data_dir.join("recovery-notice.txt"),
                    "配置文件损坏，已恢复最近有效快照；原损坏文件已保留在数据目录。".as_bytes(),
                )
                .await?;
                state
            } else {
                atomic_write(&data_dir.join("recovery-notice.txt"), "配置文件损坏，未找到有效快照。已保留原文件，暂以空配置打开；请前往设置 → 数据与同步导入备份或恢复自动快照。".as_bytes()).await?;
                StoredState::default()
            }
        }
    };
    if let Ok(cache) = fs::read(data_dir.join("node-cache.json")).await {
        if let Ok(cache) =
            serde_json::from_slice::<std::collections::HashMap<String, serde_json::Value>>(&cache)
        {
            let signatures = crate::nodes::verification_signatures(&state.nodes);
            for node in &mut state.nodes {
                let Some(value) = cache.get(&node.id) else {
                    continue;
                };
                if signatures.get(&node.id).is_none()
                    || value["signature"].as_str() != signatures.get(&node.id).map(String::as_str)
                {
                    continue;
                }
                node.geo = serde_json::from_value(value["geo"].clone()).ok().flatten();
                node.latency_ms = serde_json::from_value(value["latencyMs"].clone())
                    .ok()
                    .flatten();
                node.checked_at = serde_json::from_value(value["checkedAt"].clone())
                    .ok()
                    .flatten();
                node.probe_error = serde_json::from_value(value["probeError"].clone())
                    .ok()
                    .flatten();
            }
        }
    }
    Ok(state)
}

pub async fn save_state(data_dir: &Path, state: &StoredState) -> Result<()> {
    let mut config = state.clone();
    let mut cache = std::collections::BTreeMap::new();
    let signatures = crate::nodes::verification_signatures(&state.nodes);
    for node in &mut config.nodes {
        cache.insert(node.id.clone(), serde_json::json!({"signature": signatures.get(&node.id), "geo": node.geo, "latencyMs": node.latency_ms, "checkedAt": node.checked_at, "probeError": node.probe_error}));
        node.geo = None;
        node.latency_ms = None;
        node.checked_at = None;
        node.probe_error = None;
    }
    let bytes = serde_json::to_vec_pretty(&config)?;
    let cache_path = data_dir.join("node-cache.json");
    let cache_bytes = serde_json::to_vec(&cache)?;
    if fs::read(&cache_path).await.ok().as_deref() != Some(cache_bytes.as_slice()) {
        atomic_write(&cache_path, &cache_bytes).await?;
    }
    let path = data_dir.join("state.json");
    let old = fs::read(&path).await.ok();
    if old.as_deref() == Some(&bytes) {
        return Ok(());
    }
    if let Some(old) = old.filter(|v| {
        decode(v).is_ok_and(|previous| {
            crate::backup::full_config_hash(&previous) != crate::backup::full_config_hash(&config)
        })
    }) {
        let dir = data_dir.join("snapshots");
        atomic_write(
            &dir.join(format!(
                "{}-{}.json",
                chrono::Utc::now().format("%Y%m%dT%H%M%S%.3f"),
                uuid::Uuid::new_v4()
            )),
            &old,
        )
        .await?;
        let mut entries = fs::read_dir(&dir).await?;
        let mut paths = Vec::new();
        while let Some(entry) = entries.next_entry().await? {
            if entry.file_name().to_string_lossy().ends_with(".json") {
                paths.push(entry.path());
            }
        }
        paths.sort();
        let remove = paths.len().saturating_sub(20);
        for path in paths.into_iter().take(remove) {
            fs::remove_file(path).await?;
        }
    }
    atomic_write(&path, &bytes).await?;
    // state.json is the commit point. A failed secondary copy must not report
    // a failed commit after the new state has already become durable.
    if let Err(error) = atomic_write(&data_dir.join("state.last-good.json"), &bytes).await {
        eprintln!("Vela: 无法更新恢复副本：{error}");
    }
    Ok(())
}

pub async fn load_or_create_token(data_dir: &Path) -> Result<String> {
    let path = data_dir.join("helper-token");
    if path.exists() {
        let value = fs::read_to_string(&path).await?.trim().to_string();
        if value.len() >= 32 {
            return Ok(value);
        }
    }
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    write_private_async(&path, token.as_bytes()).await?;
    Ok(token)
}

#[cfg(unix)]
pub fn restrict_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(not(unix))]
pub fn restrict_dir(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
pub fn restrict_file(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
pub fn restrict_file(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestDir, config};

    #[tokio::test]
    async fn changing_an_upstream_credential_invalidates_downstream_probe_caches() {
        let dir = TestDir::new();
        let mut data = config();
        let mut upstream = data.nodes[0].clone();
        upstream.id = "upstream".into();
        upstream.name = "Upstream".into();
        upstream.proxy["name"] = upstream.name.clone().into();
        data.nodes[0].proxy["dialer-proxy"] = upstream.name.clone().into();
        data.nodes[0].latency_ms = Some(42);
        data.nodes.push(upstream);
        save_state(dir.path(), &data).await.unwrap();
        assert_eq!(
            load_state(dir.path()).await.unwrap().nodes[0].latency_ms,
            Some(42)
        );
        let mut next = data.clone();
        next.nodes[1].proxy["password"] = "new-password".into();
        crate::nodes::invalidate_changed_verification(&data.nodes, &mut next.nodes);
        assert!(next.nodes[0].latency_ms.is_none());
        let path = dir.path().join("state.json");
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).await.unwrap()).unwrap();
        document["nodes"][1]["proxy"]["password"] = "new-password".into();
        fs::write(&path, serde_json::to_vec(&document).unwrap())
            .await
            .unwrap();
        assert!(
            load_state(dir.path()).await.unwrap().nodes[0]
                .latency_ms
                .is_none()
        );
    }

    #[tokio::test]
    async fn cache_roundtrip_binds_results_to_complete_connection_parameters() {
        let dir = TestDir::new();
        let mut data = config();
        data.nodes[0].latency_ms = Some(42);
        data.nodes[0].checked_at = Some(chrono::Utc::now());
        save_state(dir.path(), &data).await.unwrap();
        let document: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join("state.json")).await.unwrap())
                .unwrap();
        assert!(document["nodes"][0]["latencyMs"].is_null());
        assert_eq!(
            load_state(dir.path()).await.unwrap().nodes[0].latency_ms,
            Some(42)
        );
        let mut document = document;
        document["nodes"][0]["proxy"]["password"] = "changed".into();
        fs::write(
            dir.path().join("state.json"),
            serde_json::to_vec(&document).unwrap(),
        )
        .await
        .unwrap();
        let loaded = load_state(dir.path()).await.unwrap();
        assert!(loaded.nodes[0].latency_ms.is_none());
        assert_eq!(loaded.selected_region.as_deref(), Some("US"));
    }

    #[tokio::test]
    async fn snapshots_are_bounded_and_cache_updates_do_not_create_them() {
        let dir = TestDir::new();
        let mut data = config();
        data.subscriptions.push(
            serde_json::from_value(serde_json::json!({
                "id": "source", "name": "fixture", "url": "https://example.test/sub",
                "createdAt": chrono::Utc::now(), "nodeCount": 0
            }))
            .unwrap(),
        );
        save_state(dir.path(), &data).await.unwrap();
        data.nodes[0].latency_ms = Some(20);
        data.subscriptions[0].refresh.checked_at = Some(chrono::Utc::now());
        data.subscriptions[0].refresh.etag = Some("v1".into());
        data.subscriptions[0].last_error = Some("temporary network failure".into());
        save_state(dir.path(), &data).await.unwrap();
        assert!(!dir.path().join("snapshots").exists());
        assert_eq!(
            load_state(dir.path()).await.unwrap().subscriptions[0]
                .refresh
                .etag
                .as_deref(),
            Some("v1")
        );
        for i in 0..23 {
            data.nodes[0].proxy["password"] = format!("secret-{i}").into();
            save_state(dir.path(), &data).await.unwrap();
        }
        assert_eq!(
            std::fs::read_dir(dir.path().join("snapshots"))
                .unwrap()
                .count(),
            20
        );
        let last = load_state(dir.path()).await.unwrap();
        assert_eq!(last.nodes[0].proxy["password"].as_str(), Some("secret-22"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(dir.path().join("state.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[tokio::test]
    async fn corruption_recovers_last_good_and_retains_damaged_original() {
        let dir = TestDir::new();
        save_state(dir.path(), &config()).await.unwrap();
        fs::write(dir.path().join("state.json"), b"{broken")
            .await
            .unwrap();
        let recovered = load_state(dir.path()).await.unwrap();
        assert_eq!(recovered.nodes.len(), 1);
        assert!(std::fs::read_dir(dir.path()).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("state.damaged-")
        }));
        assert!(dir.path().join("recovery-notice.txt").exists());
    }

    #[tokio::test]
    async fn corruption_without_snapshot_opens_recovery_ui_and_future_schema_is_never_overwritten()
    {
        let dir = TestDir::new();
        fs::write(dir.path().join("state.json"), b"broken")
            .await
            .unwrap();
        assert!(load_state(dir.path()).await.unwrap().nodes.is_empty());
        assert!(dir.path().join("recovery-notice.txt").exists());
        let bytes =
            serde_json::to_vec(&serde_json::json!({"version": DATA_VERSION_FOR_TEST + 1})).unwrap();
        fs::write(dir.path().join("state.json"), &bytes)
            .await
            .unwrap();
        assert!(load_state(dir.path()).await.is_err());
        assert_eq!(
            fs::read(dir.path().join("state.json")).await.unwrap(),
            bytes
        );
    }
    const DATA_VERSION_FOR_TEST: u32 = crate::models::DATA_VERSION;
}
