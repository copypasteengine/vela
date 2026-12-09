use serde::{Deserialize, Serialize};

pub const MAX_HELPER_REQUEST_BYTES: usize = 8 * 1024 * 1024;

pub const HELPER_LABEL: &str = "app.vela.helper";
pub const HELPER_ADDRESS: &str = "127.0.0.1:47832";
/// Protocol suffix shared by all compatible ipc4 helper installations.
pub const HELPER_PROTOCOL_SUFFIX: &str = "-ipc4";
/// Independent TUN helper revision. Only bump when `helper/` or `crates/ipc/`
/// changes in a way that requires reinstalling the privileged service.
pub const HELPER_VERSION: &str = "4-ipc4";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelperRequest {
    pub token: String,
    #[serde(flatten)]
    pub command: HelperCommand,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum HelperCommand {
    Ping,
    Start {
        config: String,
    },
    Stop,
    Status,
    Heartbeat,
    GeoIpChunk {
        data: String,
        offset: u64,
        final_chunk: bool,
        sha256: String,
    },
    Logs {
        tail: Option<usize>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HelperResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<HelperStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logs: Option<Vec<String>>,
    pub version: String,
}

impl HelperResponse {
    pub fn ok(status: Option<HelperStatus>) -> Self {
        Self {
            ok: true,
            error: None,
            status,
            logs: None,
            version: HELPER_VERSION.to_string(),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(message.into()),
            status: None,
            logs: None,
            version: HELPER_VERSION.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HelperStatus {
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uptime_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tun_interfaces: Vec<String>,
    pub version: String,
}
