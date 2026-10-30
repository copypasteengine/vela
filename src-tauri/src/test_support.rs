use crate::{manual::parsed_from_config, models::StoredState, nodes::build_manual_node};
use std::path::{Path, PathBuf};

pub struct TestDir(PathBuf);
impl TestDir {
    pub fn new() -> Self {
        let path = std::env::temp_dir().join(format!("pinroute-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn config() -> StoredState {
    let proxy = serde_yaml::from_str("name: Test\ntype: ss\nserver: example.com\nport: 443\ncipher: aes-128-gcm\npassword: test-secret\n").unwrap();
    let node = build_manual_node(parsed_from_config(proxy).unwrap(), &[], None);
    StoredState {
        nodes: vec![node],
        selected_region: Some("US".into()),
        ..Default::default()
    }
}

// A complete, synthetic MMDB: one search node, every address resolves to US.
// Generated here so tests do not depend on a downloaded database or user data.
pub fn country_database() -> Vec<u8> {
    fn text(out: &mut Vec<u8>, value: &str) {
        assert!(value.len() < 29);
        out.push(0x40 | value.len() as u8);
        out.extend_from_slice(value.as_bytes());
    }
    fn num(out: &mut Vec<u8>, value: u32) {
        out.push(0xc4);
        out.extend_from_slice(&value.to_be_bytes());
    }
    let mut bytes = vec![0, 0, 17, 0, 0, 17];
    bytes.extend_from_slice(&[0; 16]);
    bytes.push(0xe1);
    text(&mut bytes, "country");
    bytes.push(0xe1);
    text(&mut bytes, "iso_code");
    text(&mut bytes, "US");
    bytes.extend_from_slice(b"\xab\xcd\xefMaxMind.com");
    bytes.push(0xe9);
    for (key, value) in [
        ("binary_format_major_version", 2),
        ("binary_format_minor_version", 0),
        ("build_epoch", 1_700_000_000),
        ("ip_version", 4),
        ("node_count", 1),
        ("record_size", 24),
    ] {
        text(&mut bytes, key);
        num(&mut bytes, value);
    }
    text(&mut bytes, "database_type");
    text(&mut bytes, "GeoIP2-Country");
    text(&mut bytes, "description");
    bytes.push(0xe1);
    text(&mut bytes, "en");
    text(&mut bytes, "PinRoute test");
    text(&mut bytes, "languages");
    bytes.extend_from_slice(&[1, 4]);
    text(&mut bytes, "en");
    bytes
}
