use crate::model::Store;
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};
pub fn private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("缺少父目录")?;
    if !parent.exists() {
        private_dir(parent)?;
    }
    ensure!(parent.is_dir(), "父路径不是文件夹");
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn load(root: &Path) -> Result<Store> {
    private_dir(root)?;
    let path = root.join("environments.json");
    if !path.exists() {
        return Ok(Store {
            version: 1,
            ..Store::default()
        });
    }
    ensure!(
        fs::metadata(&path)?.len() <= 24 * 1024 * 1024,
        "环境配置超过限制"
    );
    let value: Store =
        serde_json::from_slice(&fs::read(path)?).context("环境配置损坏，原文件已保留")?;
    ensure!(value.version == 1, "环境配置版本不兼容");
    let mut ids = std::collections::HashSet::new();
    for p in &value.environments {
        p.validate()?;
        ensure!(ids.insert(&p.id), "环境 ID 重复");
    }
    Ok(value)
}
pub fn save(root: &Path, store: &Store) -> Result<()> {
    atomic_write(
        &root.join("environments.json"),
        &serde_json::to_vec_pretty(store)?,
    )
}
pub fn environment_dir(root: &Path, id: &str) -> Result<PathBuf> {
    uuid::Uuid::parse_str(id)?;
    Ok(root.join("environments").join(id))
}
