use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_CUSTOM_ENTRIES: usize = 128;
pub const MAX_ENTRY_LEN: usize = 253;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SystemProxyBypassPreferences {
    pub use_defaults: bool,
    #[serde(default)]
    pub custom_entries: Vec<String>,
}

impl Default for SystemProxyBypassPreferences {
    fn default() -> Self {
        Self {
            use_defaults: true,
            custom_entries: Vec::new(),
        }
    }
}

impl SystemProxyBypassPreferences {
    pub fn is_default(&self) -> bool {
        self.use_defaults && self.custom_entries.is_empty()
    }

    pub fn normalized(mut self) -> Result<Self> {
        let mut seen = HashSet::new();
        let mut clean = Vec::new();
        for raw in self.custom_entries {
            let entry = raw.trim();
            if entry.is_empty() {
                continue;
            }
            validate_bypass_entry(entry)?;
            let key = entry.to_ascii_lowercase();
            if seen.insert(key) {
                clean.push(entry.to_string());
            }
        }
        anyhow::ensure!(
            clean.len() <= MAX_CUSTOM_ENTRIES,
            "内网直连名单最多支持 {MAX_CUSTOM_ENTRIES} 条自定义项"
        );
        self.custom_entries = clean;
        Ok(self)
    }

    pub fn macos_domains(&self) -> Vec<String> {
        let defaults: &[&str] = if self.use_defaults {
            &[
                "localhost",
                "127.0.0.1",
                "::1",
                "10.0.0.0/8",
                "172.16.0.0/12",
                "192.168.0.0/16",
                "169.254.0.0/16",
                "*.local",
            ]
        } else {
            &[]
        };
        merge_entries(defaults, &self.custom_entries)
    }

    #[cfg(any(target_os = "windows", test))]
    pub fn windows_override(&self) -> Option<String> {
        let defaults: &[&str] = if self.use_defaults {
            &[
                "localhost",
                "127.*",
                "10.*",
                "172.16.*",
                "172.17.*",
                "172.18.*",
                "172.19.*",
                "172.20.*",
                "172.21.*",
                "172.22.*",
                "172.23.*",
                "172.24.*",
                "172.25.*",
                "172.26.*",
                "172.27.*",
                "172.28.*",
                "172.29.*",
                "172.30.*",
                "172.31.*",
                "192.168.*",
                "169.254.*",
                "*.local",
                "<local>",
            ]
        } else {
            &[]
        };
        let entries = merge_entries(defaults, &self.custom_entries);
        (!entries.is_empty()).then(|| entries.join(";"))
    }

    #[cfg(any(target_os = "linux", test))]
    pub fn linux_ignore_hosts_gvariant(&self) -> String {
        let defaults: &[&str] = if self.use_defaults {
            &[
                "localhost",
                "127.0.0.0/8",
                "::1",
                "10.0.0.0/8",
                "172.16.0.0/12",
                "192.168.0.0/16",
                "169.254.0.0/16",
                "*.local",
            ]
        } else {
            &[]
        };
        let entries = merge_entries(defaults, &self.custom_entries);
        if entries.is_empty() {
            return "@as []".into();
        }
        let body = entries
            .into_iter()
            .map(|entry| format!("'{entry}'"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("[{body}]")
    }
}

fn merge_entries(defaults: &[&str], custom: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in defaults
        .iter()
        .copied()
        .chain(custom.iter().map(String::as_str))
    {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_ascii_lowercase()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub fn validate_bypass_entry(entry: &str) -> Result<()> {
    if entry.is_empty() || entry.len() > MAX_ENTRY_LEN {
        bail!("直连条目长度无效：{entry}");
    }
    if entry.eq_ignore_ascii_case("<local>") {
        return Ok(());
    }
    if entry.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, ';' | '\'' | '"' | ',' | '\\' | '$' | '`' | '<' | '>')
    }) {
        bail!("直连条目包含非法字符：{entry}");
    }
    if entry.parse::<std::net::IpAddr>().is_ok() || entry.parse::<ipnet::IpNet>().is_ok() {
        return Ok(());
    }
    if entry.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '*' | ':' | '/')
    }) {
        return Ok(());
    }
    bail!("直连条目格式不正确：{entry}（支持域名、*.后缀、IP/CIDR 或 <local>）")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_deduplicates_and_formats_cross_platform_bypass_lists() {
        let prefs = SystemProxyBypassPreferences {
            use_defaults: true,
            custom_entries: vec![
                " *.corp.internal ".into(),
                "localhost".into(),
                "10.20.0.0/16".into(),
                "*.CORP.INTERNAL".into(),
            ],
        }
        .normalized()
        .unwrap();
        assert_eq!(
            prefs.custom_entries,
            vec!["*.corp.internal", "localhost", "10.20.0.0/16"]
        );
        let win = prefs.windows_override().unwrap();
        assert!(win.contains("localhost;127.*") && win.contains("*.corp.internal") && win.contains("<local>"));
        assert_eq!(win.matches("localhost").count(), 1);
        let linux = prefs.linux_ignore_hosts_gvariant();
        assert!(linux.starts_with("['localhost'") && linux.contains("'*.corp.internal'"));
        let mac = prefs.macos_domains();
        assert!(mac.contains(&"*.corp.internal".to_string()));
        assert!(mac.contains(&"192.168.0.0/16".to_string()));
    }

    #[test]
    fn rejects_shell_or_registry_injection_characters() {
        for bad in ["a;b", "a'b", "foo bar", "corp.com\nbar", "a,b", "$(id)"] {
            assert!(validate_bypass_entry(bad).is_err(), "{bad} should fail");
        }
        assert!(validate_bypass_entry("<local>").is_ok());
        assert!(validate_bypass_entry("*.corp.example.com").is_ok());
        assert!(validate_bypass_entry("10.0.0.0/8").is_ok());
        assert!(validate_bypass_entry("::1").is_ok());
    }

    #[test]
    fn empty_custom_without_defaults_produces_empty_platform_values() {
        let prefs = SystemProxyBypassPreferences {
            use_defaults: false,
            custom_entries: vec![],
        };
        assert_eq!(prefs.windows_override(), None);
        assert_eq!(prefs.linux_ignore_hosts_gvariant(), "@as []");
        assert!(prefs.macos_domains().is_empty());
    }
}
