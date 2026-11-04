//! Measure actual serialized envelopes; node count is deliberately unrestricted.
use crate::models::{ConnectionMode, DefaultExitMode, StoredState};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capacity {
    pub backup_bytes: usize,
    pub backup_limit: usize,
    pub tun_bytes: Option<usize>,
    pub tun_limit: usize,
    pub warnings: Vec<String>,
}
pub fn measure(data: &StoredState, file_base: &Path) -> Result<Capacity> {
    let archive = crate::backup::archive(data, true, true, Vec::new(), file_base)?;
    let backup_bytes = serde_json::to_vec(&archive)?.len();
    let mut warnings = archive.warnings;
    let mut candidate = data.clone();
    // Import previews can precede geographic verification. Use the same blocked
    // region behavior as the running core; include every enabled node.
    candidate.block_unavailable_regions = true;
    if candidate.selected_region.is_none() {
        candidate.default_exit_mode = DefaultExitMode::Auto;
    }
    let runtime = crate::config::build_runtime_config_with_controller(
        &candidate,
        47801,
        true,
        47802,
        &"x".repeat(64),
        47803,
        file_base,
    );
    let tun_bytes = match runtime {
        Ok(runtime) => Some(
            serde_json::to_vec(&vela_ipc::HelperRequest {
                token: "x".repeat(64),
                command: vela_ipc::HelperCommand::Start {
                    config: crate::core_readiness::CoreReadiness::capacity_config(
                        &crate::core::ProbeRoute::capacity_config(&runtime.yaml)?,
                    )?,
                },
            })?
            .len(),
        ),
        Err(error) => {
            warnings.push(format!("TUN 容量暂无法计算：{error}；连接前将重新校验"));
            None
        }
    };
    if tun_bytes.is_some_and(|n| n > vela_ipc::MAX_HELPER_REQUEST_BYTES) {
        warnings.push("当前启用配置超过 TUN 助手 8 MiB 上限，请减少启用资源或使用系统代理".into());
    }
    Ok(Capacity {
        backup_bytes,
        backup_limit: crate::backup::MAX_ARCHIVE / 2,
        tun_bytes,
        tun_limit: vela_ipc::MAX_HELPER_REQUEST_BYTES,
        warnings,
    })
}
impl Capacity {
    pub fn validate(&self, mode: ConnectionMode) -> Result<()> {
        ensure!(
            self.backup_bytes <= self.backup_limit,
            "完整配置及附件需要 {:.2} MiB，超过备份/同步的 12 MiB 上限；请删除不用的资源或拆分订阅",
            self.backup_bytes as f64 / 1048576.0
        );
        ensure!(
            mode != ConnectionMode::Tun || self.tun_bytes.is_none_or(|n| n <= self.tun_limit),
            "完整 TUN 请求需要 {:.2} MiB，超过助手 8 MiB 上限；请减少启用资源或切换系统代理后保存",
            self.tun_bytes.unwrap_or_default() as f64 / 1048576.0
        );
        Ok(())
    }
}
impl crate::state::AppInner {
    pub(crate) async fn check_capacity(&self, data: &StoredState) -> Result<Capacity> {
        let data = data.clone();
        let dir = self.runtime_dir.clone();
        tokio::task::spawn_blocking(move || {
            let report = measure(&data, &dir)?;
            report.validate(data.connection_mode)?;
            Ok(report)
        })
        .await
        .context("配置容量检查任务失败")?
    }
}
