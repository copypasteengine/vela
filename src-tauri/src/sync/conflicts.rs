use crate::{backup, models::StoredState, storage};
use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};
use zeroize::Zeroizing;

// Match the local automatic configuration snapshot budget. Keep different
// local conflict contents, rather than a new full archive on every poll.
const KEEP: usize = 20;

pub(super) async fn preserve(
    dir: PathBuf,
    data: StoredState,
    file_base: PathBuf,
    password: Zeroizing<String>,
) -> Result<()> {
    let (path, bytes) = tokio::task::spawn_blocking(move || -> Result<_> {
        let archive = backup::archive(&data, false, true, Vec::new(), &file_base)?;
        let path = dir.join(format!("local-{}.velabackup", archive.content_hash));
        // Verify readability with the current key before reusing a copy. This
        // also repairs damaged copies and re-encrypts identical content after
        // a key change, without persisting a password-derived fingerprint.
        let reusable = std::fs::symlink_metadata(&path)
            .ok()
            .filter(|m| m.file_type().is_file() && m.len() <= backup::MAX_ARCHIVE as u64)
            .and_then(|_| std::fs::read(&path).ok())
            .and_then(|bytes| backup::decrypt(&bytes, &password).ok())
            .is_some_and(|saved| saved.content_hash == archive.content_hash);
        let bytes = if reusable {
            None
        } else {
            Some(backup::encrypt(&archive, &password)?)
        };
        Ok((path, bytes))
    })
    .await??;
    if let Some(bytes) = bytes {
        storage::atomic_write(&path, &bytes).await?;
    }
    // Prune only after the current configuration has a durable, readable copy.
    prune(path.parent().context("冲突备份目录无效")?, &path).await
}

async fn prune(dir: &Path, current: &Path) -> Result<()> {
    let mut entries = tokio::fs::read_dir(dir).await?;
    let mut copies = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("local-")
            || !name.ends_with(".velabackup")
            || !entry.file_type().await?.is_file()
            || entry.path() == current
        {
            continue;
        }
        // Include legacy timestamped copies so existing installations stop
        // accumulating their previously unbounded conflict archives as well.
        let modified = entry
            .metadata()
            .await?
            .modified()
            .unwrap_or(SystemTime::UNIX_EPOCH);
        copies.push((modified, entry.path()));
    }
    copies.sort_by(|a, b| b.cmp(a));
    for (_, path) in copies.into_iter().skip(KEEP - 1) {
        tokio::fs::remove_file(path)
            .await
            .context("当前冲突配置已保存，但旧的自动副本清理失败")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestDir, app, config};

    fn copies(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir.join("sync-conflicts"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "velabackup"))
            .collect()
    }

    #[tokio::test]
    async fn unchanged_conflict_reuses_the_encrypted_copy_and_changed_content_is_preserved() {
        let dir = TestDir::new();
        let app = app(dir.path(), config());
        app.preserve_sync_conflict().await.unwrap();
        let first = copies(dir.path()).pop().unwrap();
        let original = std::fs::read(&first).unwrap();
        for _ in 0..2 {
            app.preserve_sync_conflict().await.unwrap();
        }
        assert_eq!(copies(dir.path()).len(), 1);
        assert_eq!(std::fs::read(&first).unwrap(), original);
        app.data.write().await.rules.push(
            serde_json::from_value(serde_json::json!({
                "id":"local", "matchType":"domain", "value":"local.example",
                "target":{"kind":"direct"}, "enabled":true,
            }))
            .unwrap(),
        );
        app.preserve_sync_conflict().await.unwrap();
        assert_eq!(copies(dir.path()).len(), 2);
        assert_eq!(std::fs::read(first).unwrap(), original);
        assert_eq!(app.sync_status.lock().await.state, "conflict");
    }

    #[tokio::test]
    async fn retention_keeps_current_copy_and_reencrypts_it_after_key_change() {
        let dir = TestDir::new();
        let backups = dir.path().join("sync-conflicts");
        let data = config();
        preserve(
            backups.clone(),
            data.clone(),
            dir.path().into(),
            Zeroizing::new("old-password".into()),
        )
        .await
        .unwrap();
        let current = copies(dir.path()).pop().unwrap();
        let original = std::fs::read(&current).unwrap();
        for index in 0..KEEP + 2 {
            std::fs::write(
                backups.join(format!("local-20260101T0000{index:02}.000.velabackup")),
                &original,
            )
            .unwrap();
        }
        // Unrelated files and directories in the folder must never be pruned.
        std::fs::write(backups.join("notes.txt"), "keep").unwrap();
        std::fs::create_dir(backups.join("local-directory.velabackup")).unwrap();
        preserve(
            backups.clone(),
            data.clone(),
            dir.path().into(),
            Zeroizing::new("old-password".into()),
        )
        .await
        .unwrap();
        assert_eq!(copies(dir.path()).len(), KEEP);
        assert_eq!(std::fs::read(&current).unwrap(), original);
        assert!(backups.join("notes.txt").exists());
        assert!(backups.join("local-directory.velabackup").is_dir());
        preserve(
            backups,
            data,
            dir.path().into(),
            Zeroizing::new("new-password".into()),
        )
        .await
        .unwrap();
        let rewritten = std::fs::read(current).unwrap();
        assert_ne!(rewritten, original);
        assert!(backup::decrypt(&rewritten, "new-password").is_ok());
        assert_eq!(copies(dir.path()).len(), KEEP);
    }
}
