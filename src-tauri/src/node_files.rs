//! File references share the same base directory in probes, runtime and backups.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_yaml::Value;
use sha2::Digest;
use std::{
    io::Read,
    path::{Path, PathBuf},
};

pub const MAX_FILE: u64 = 4 * 1024 * 1024;

pub(crate) fn attachment_id(text: &str) -> Option<&str> {
    text.strip_prefix("$vela-file:")
        .or_else(|| text.strip_prefix("$pinroute-file:"))
}

pub fn is_reference(text: &str) -> bool {
    if text.contains(['\n', '\r'])
        || text.starts_with("-----BEGIN")
        || attachment_id(text).is_some()
        || (text.len() == 44 && STANDARD.decode(text).is_ok_and(|bytes| bytes.len() == 32))
    {
        return false;
    }
    text.starts_with('/')
        || text.starts_with("./")
        || text.starts_with("../")
        || text.starts_with("~/")
        || text.starts_with("~\\")
        || text.starts_with(".\\")
        || text.starts_with("..\\")
        || windows_absolute(text)
        || [".pem", ".crt", ".cer", ".key"]
            .iter()
            .any(|extension| text.to_ascii_lowercase().ends_with(extension))
}

fn windows_absolute(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.starts_with("\\\\")
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
}

pub fn resolve(text: &str, base: &Path) -> Result<PathBuf> {
    ensure!(
        !windows_absolute(text) || cfg!(windows),
        "文件引用来自 Windows，请重新指定本机文件：{text}"
    );
    let path = if text.starts_with("~/") || text.starts_with("~\\") {
        #[cfg(windows)]
        let home = std::env::var_os("USERPROFILE");
        #[cfg(not(windows))]
        let home = std::env::var_os("HOME");
        PathBuf::from(home.context("无法确定用户目录，请使用完整文件路径")?).join(&text[2..])
    } else {
        PathBuf::from(text)
    };
    Ok(if path.is_absolute() {
        path
    } else {
        base.join(path)
    })
}

pub fn read(text: &str, base: &Path) -> Result<Vec<u8>> {
    let path = resolve(text, base)?;
    let file = std::fs::File::open(&path)
        .with_context(|| format!("无法读取引用文件：{}", path.display()))?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "引用路径不是文件：{}", path.display());
    ensure!(
        metadata.len() <= MAX_FILE,
        "引用文件超过 4 MB：{}",
        path.display()
    );
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_FILE,
        "引用文件超过 4 MB：{}",
        path.display()
    );
    Ok(bytes)
}

pub fn visit(value: &mut Value, handler: &mut impl FnMut(&mut String) -> Result<()>) -> Result<()> {
    visit_fields(value, false, handler)
}

/// Like [`visit`], but also passes `$vela-file:` attachment references so a
/// restore preview can inline them before measuring capacity.
pub fn visit_all(
    value: &mut Value,
    handler: &mut impl FnMut(&mut String) -> Result<()>,
) -> Result<()> {
    visit_fields(value, true, handler)
}

fn visit_fields(
    value: &mut Value,
    include_attachments: bool,
    handler: &mut impl FnMut(&mut String) -> Result<()>,
) -> Result<()> {
    fn field(
        value: &mut Value,
        include_attachments: bool,
        handler: &mut impl FnMut(&mut String) -> Result<()>,
    ) -> Result<()> {
        match value {
            Value::String(text)
                if is_reference(text) || (include_attachments && attachment_id(text).is_some()) =>
            {
                handler(text)
            }
            Value::Sequence(items) => {
                for item in items {
                    field(item, include_attachments, handler)?;
                }
                Ok(())
            }
            _ => visit_fields(value, include_attachments, handler),
        }
    }
    match value {
        Value::Mapping(map) => {
            for (key, value) in map {
                if matches!(key.as_str(), Some("certificate" | "private-key" | "ca")) {
                    field(value, include_attachments, handler)?;
                } else {
                    visit_fields(value, include_attachments, handler)?;
                }
            }
        }
        Value::Sequence(items) => {
            for item in items {
                visit_fields(item, include_attachments, handler)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn inline(proxy: &mut Value, base: &Path) -> Result<()> {
    visit(proxy, &mut |text| {
        *text = String::from_utf8(read(text, base)?)
            .context("证书和密钥文件必须使用 UTF-8 / PEM 格式")?;
        Ok(())
    })
}

pub fn contains_reference(value: &Value) -> bool {
    let mut copy = value.clone();
    let mut found = false;
    let _ = visit(&mut copy, &mut |_| {
        found = true;
        Ok(())
    });
    found
}

/// Move user-selected certificate paths into the managed attachment store so
/// later backups and cloud sync only ever read files this app wrote.
pub fn adopt(proxy: &mut Value, data_dir: &Path) -> Result<()> {
    let directory = data_dir.join("attachments");
    std::fs::create_dir_all(&directory).context("无法创建附件目录")?;
    crate::storage::restrict_dir(&directory)?;
    visit(proxy, &mut |text| {
        let bytes = read(text, data_dir)?;
        let id = format!("{:x}", sha2::Sha256::digest(&bytes));
        let path = directory.join(&id);
        if !path.is_file() {
            std::fs::write(&path, &bytes).context("无法保存引用的证书文件")?;
            crate::storage::restrict_file(&path)?;
        }
        *text = path.to_string_lossy().into_owned();
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDir;

    #[test]
    fn file_references_cover_platform_paths_and_keep_inline_keys() {
        for path in [
            "/tmp/cert",
            "C:\\Users\\test\\cert.pem",
            "D:/cert.pem",
            "\\\\server\\share\\key",
            "~/cert.pem",
            "./cert",
            "../cert",
            "cert.pem",
        ] {
            assert!(is_reference(path), "{path}");
        }
        for text in [
            "-----BEGIN CERTIFICATE-----\nPEM\n-----END CERTIFICATE-----",
            "abc/def+BASE64=",
            "$vela-file:abc",
            "$pinroute-file:abc",
            "fixture-key",
        ] {
            assert!(!is_reference(text), "{text}");
        }
        // WireGuard keys may start with '/', but are inline 32-byte keys.
        assert!(!is_reference(&STANDARD.encode([255; 32])));
        if !cfg!(windows) {
            assert!(resolve("C:\\Users\\test\\cert.pem", Path::new(".")).is_err());
        }
        let dir = TestDir::new();
        std::fs::write(
            dir.path().join("client.pem"),
            "-----BEGIN CERTIFICATE-----\nfixture",
        )
        .unwrap();
        let mut value: Value = serde_yaml::from_str("certificate: ./client.pem\nxhttp-opts:\n  download-settings:\n    certificate: client.pem\nprivate-key: abc/def+BASE64=\n").unwrap();
        inline(&mut value, dir.path()).unwrap();
        assert_eq!(
            value["certificate"],
            value["xhttp-opts"]["download-settings"]["certificate"]
        );
        assert!(
            value["certificate"]
                .as_str()
                .unwrap()
                .starts_with("-----BEGIN")
        );
        assert_eq!(value["private-key"].as_str(), Some("abc/def+BASE64="));
        let file = std::fs::File::create(dir.path().join("large.pem")).unwrap();
        file.set_len(MAX_FILE + 1).unwrap();
        assert!(
            read("large.pem", dir.path())
                .unwrap_err()
                .to_string()
                .contains("4 MB")
        );
        assert!(
            read("missing.pem", dir.path())
                .unwrap_err()
                .to_string()
                .contains("无法读取")
        );
    }

    #[test]
    fn adopted_references_live_only_in_the_managed_attachment_store() {
        let dir = TestDir::new();
        let cert = dir.path().join("outside.pem");
        std::fs::write(&cert, "-----BEGIN CERTIFICATE-----\nfixture").unwrap();
        let mut value: Value = serde_yaml::from_str(&format!(
            "certificate: {}\nprivate-key: abc/def+BASE64=\n",
            cert.display()
        ))
        .unwrap();
        adopt(&mut value, dir.path()).unwrap();
        let stored = value["certificate"].as_str().unwrap();
        assert!(stored.starts_with(&dir.path().join("attachments").to_string_lossy().to_string()));
        assert_eq!(
            std::fs::read_to_string(stored).unwrap(),
            std::fs::read_to_string(&cert).unwrap()
        );
        assert_eq!(value["private-key"].as_str(), Some("abc/def+BASE64="));
    }
}
