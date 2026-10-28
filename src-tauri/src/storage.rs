use anyhow::{Context, Result};
use std::path::Path;
use tokio::fs;

use crate::models::StoredState;

pub async fn load_state(data_dir: &Path) -> Result<StoredState> {
    let path = data_dir.join("state.json");
    if !path.exists() {
        return Ok(StoredState::default());
    }
    let bytes = fs::read(&path)
        .await
        .with_context(|| format!("读取配置失败：{}", path.display()))?;
    let mut state: StoredState = serde_json::from_slice(&bytes)
        .with_context(|| format!("解析配置失败：{}", path.display()))?;
    state.normalize();
    Ok(state)
}

pub async fn save_state(data_dir: &Path, state: &StoredState) -> Result<()> {
    fs::create_dir_all(data_dir).await?;
    let path = data_dir.join("state.json");
    let temp = data_dir.join(format!("state.json.{}.tmp", uuid::Uuid::new_v4()));
    let bytes = serde_json::to_vec_pretty(state)?;
    fs::write(&temp, bytes).await?;
    restrict_file(&temp)?;
    fs::rename(&temp, &path).await?;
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
    fs::write(&path, &token).await?;
    restrict_file(&path)?;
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
