use crate::state::AppInner;
use anyhow::Result;
use serde_json::{Value, json};

// Export uses a small vocabulary, never regex replacement over arbitrary log
// messages. Unknown text, node names, paths and credentials cannot pass through.
fn event_summaries(lines: &[String]) -> Vec<Value> {
    let timestamp = regex::Regex::new(r#"(?:^\[|^time=")([^\]" ]+)"#).unwrap();
    let mut source = "runtime";
    lines
        .iter()
        .filter_map(|line| {
            match line.as_str() {
                "— 连接与网络事件 —" => {
                    source = "network";
                    return None;
                }
                "— 系统代理内核 —" => {
                    source = "core";
                    return None;
                }
                "— TUN 助手 —" => {
                    source = "helper";
                    return None;
                }
                _ => {}
            }
            let lower = line.to_ascii_lowercase();
            let severity = if lower.contains("error") || line.contains("失败") {
                "error"
            } else if lower.contains("warn") || line.contains("暂缓") {
                "warning"
            } else {
                "info"
            };
            let category = if lower.contains("timeout") || line.contains("超时") {
                "timeout"
            } else if lower.contains("certificate") || lower.contains("tls") {
                "tls"
            } else if lower.contains("dns") {
                "dns"
            } else if lower.contains("bind") || line.contains("端口") {
                "listener"
            } else if line.contains("暂停线路") {
                "node-paused"
            } else if line.contains("核验") {
                "verification"
            } else if line.contains("连接") || lower.contains("connect") {
                "connection"
            } else {
                "runtime"
            };
            let at = timestamp
                .captures(line)
                .and_then(|c| chrono::DateTime::parse_from_rfc3339(&c[1]).ok())
                .map(|t| t.to_rfc3339());
            Some(json!({"time":at,"source":source,"severity":severity,"category":category}))
        })
        .collect()
}
impl AppInner {
    pub async fn diagnostic_report(&self) -> Value {
        let logs = self.helper_logs().await;
        let events = event_summaries(logs.as_ref().map(Vec::as_slice).unwrap_or_default());
        let data = self.data.read().await;
        let configuration = json!({"subscriptions":data.subscriptions.len(),"nodes":data.nodes.len(),"rules":data.rules.len(),"dnsEnhanced":data.dns_enhanced,"ipv6":data.ipv6_enabled});
        let mode = data.connection_mode;
        drop(data);
        let connection = self.connection.lock().await.clone();
        json!({
            "schema":1, "createdAt":chrono::Utc::now(), "version":env!("CARGO_PKG_VERSION"),
            "platform":format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            "connection":{"connected":connection.connected,"starting":connection.starting,"helperInstalled":connection.helper_installed,"mode":mode},
            "configuration":configuration,
            "logsUnavailable":logs.is_err(), "events":events,
            "scope":"Only version, platform, feature status, counts and categorized event times. Original log messages and user configuration are excluded."
        })
    }
    pub async fn export_diagnostics(&self) -> Result<Option<String>> {
        let report = self.diagnostic_report().await;
        let Some(file) = rfd::AsyncFileDialog::new()
            .set_title("导出脱敏诊断报告")
            .set_file_name("PinRoute-diagnostics.json")
            .add_filter("JSON", &["json"])
            .save_file()
            .await
        else {
            return Ok(None);
        };
        crate::storage::atomic_write(file.path(), &serde_json::to_vec_pretty(&report)?).await?;
        Ok(Some(file.path().to_string_lossy().into_owned()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostic_export_cannot_include_arbitrary_log_secrets() {
        let lines = vec!["— 连接与网络事件 —".into(), "[2026-11-03T10:00:00+08:00] 暂停线路 private-node：timeout https://private.example/sub?token=secret /Users/private 192.0.2.1 password=hidden".into(), "time=\"2026-11-03T10:01:00+08:00\" level=error msg=\"tls hidden-key\"".into()];
        let result = event_summaries(&lines);
        assert_eq!(result[0]["category"], "timeout");
        assert_eq!(result[0]["time"], "2026-11-03T10:00:00+08:00");
        assert_eq!(result[1]["severity"], "error");
        let exported = serde_json::to_string(&result).unwrap();
        for secret in ["private", "token", "secret", "hidden", "192.0.2.1", "Users"] {
            assert!(!exported.contains(secret));
        }
    }
}
