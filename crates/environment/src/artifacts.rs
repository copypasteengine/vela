//! Verified, bounded component staging. A digest must come from a trusted release manifest.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}
pub fn download(a: &Artifact, target: &Path, cancel: &AtomicBool) -> Result<()> {
    ensure!(
        a.url.starts_with("https://")
            && a.sha256.len() == 64
            && a.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
        "组件来源或校验值无效"
    );
    ensure!(
        a.size > 0 && a.size <= 16 * 1024 * 1024 * 1024,
        "组件大小超出限制"
    );
    crate::storage::private_dir(target.parent().context("组件目录无效")?)?;
    let staging = target.with_extension(format!("{}.download", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(1800))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()?;
        let mut response = client.get(&a.url).send()?.error_for_status()?;
        ensure!(
            response.url().scheme() == "https",
            "组件下载禁止降级为 HTTP"
        );
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staging)?;
        let mut count = 0u64;
        let mut hash = Sha256::new();
        let mut buf = [0u8; 65536];
        loop {
            ensure!(!cancel.load(Ordering::Relaxed), "下载已取消");
            let n = response.read(&mut buf)?;
            if n == 0 {
                break;
            }
            count += n as u64;
            ensure!(count <= a.size, "组件下载超过清单大小");
            hash.update(&buf[..n]);
            file.write_all(&buf[..n])?;
        }
        ensure!(
            count == a.size && format!("{:x}", hash.finalize()).eq_ignore_ascii_case(&a.sha256),
            "组件校验失败，原组件保留"
        );
        file.sync_all()?;
        drop(file);
        ensure!(!target.exists(), "版本目录已存在，请使用新版本目录");
        std::fs::rename(&staging, target)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(staging);
    }
    result
}
