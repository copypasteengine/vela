use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_yaml::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    pub id: String,
    pub name: String,
    pub source: String,
    pub selected: String,
    pub proxies: Vec<Value>,
    #[serde(default)]
    pub attachments: BTreeMap<String, String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Native,
    VirtualMachine,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentProfile {
    pub id: String,
    pub name: String,
    pub mode: Mode,
    pub route_id: String,
    pub timezone: String,
    pub language: String,
    #[serde(default)]
    pub browser_path: String,
    #[serde(default)]
    pub workdir: String,
}
impl EnvironmentProfile {
    pub fn validate(&self) -> Result<()> {
        uuid::Uuid::parse_str(&self.id)?;
        ensure!(
            !self.name.trim().is_empty() && self.name.len() <= 160,
            "环境名称不能为空或超过 160 字节"
        );
        self.timezone
            .parse::<chrono_tz::Tz>()
            .map_err(|_| anyhow::anyhow!("请选择有效的 IANA 时区"))?;
        ensure!(
            !self.language.is_empty()
                && self.language.len() <= 35
                && self
                    .language
                    .split('-')
                    .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric())),
            "语言标记无效"
        );
        Ok(())
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    pub version: u32,
    pub routes: Vec<Route>,
    pub environments: Vec<EnvironmentProfile>,
    #[serde(default)]
    pub core_path: String,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    pub checked_at: String,
    pub ip: String,
    pub country: String,
    pub source: String,
    pub status: String,
    pub detail: String,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentSession {
    pub id: String,
    pub status: String,
    pub endpoint: Option<String>,
    pub browser_running: bool,
    pub terminal_running: bool,
    pub detail: String,
    pub observation: Option<Observation>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub name: String,
    pub status: String,
    pub detail: String,
}
pub fn capabilities() -> Vec<Capability> {
    [
        (
            "本机环境",
            "available",
            "独立浏览器目录与受管终端；不会更改系统代理。",
        ),
        (
            "本机网络约束",
            "limited",
            "代理入口不回退直连；忽略代理的本机程序不受此限制。",
        ),
        (
            "完整环境",
            "unverified",
            "仅保留网络配置原型；未提供可启动镜像，暂不开放。",
        ),
        (
            "设备信息模拟",
            "unverified",
            "Camoufox 实验适配尚未通过兼容性验收，不提供设备身份保证。",
        ),
    ]
    .into_iter()
    .map(|(name, status, detail)| Capability {
        name: name.into(),
        status: status.into(),
        detail: detail.into(),
    })
    .collect()
}
