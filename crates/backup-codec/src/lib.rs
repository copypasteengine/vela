//! Shared, bounded Vela v1 archive encryption. Callers validate their own schema.
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use anyhow::{Context, Result, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;
pub const MAX_ARCHIVE: usize = 24 * 1024 * 1024;
const AAD: &[u8] = b"Vela encrypted configuration v1";
const LEGACY_AAD: &[u8] = b"PinRoute encrypted configuration v1";
#[derive(Serialize, Deserialize)]
pub struct Envelope {
    pub format: String,
    pub version: u32,
    pub salt: String,
    pub nonce: String,
    pub ciphertext: String,
}
fn derive(password: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(65536, 3, 1, Some(32)).map_err(|_| anyhow::anyhow!("加密参数无效"))?,
    )
    .hash_password_into(password.as_bytes(), salt, &mut *key)
    .map_err(|_| anyhow::anyhow!("无法生成加密密钥"))?;
    Ok(key)
}
pub fn encrypt<T: Serialize>(archive: &T, password: &str) -> Result<Vec<u8>> {
    ensure!(password.chars().count() >= 8, "备份密码至少 8 位");
    let plain = Zeroizing::new(serde_json::to_vec(archive)?);
    ensure!(plain.len() <= MAX_ARCHIVE / 2, "配置包超过 12 MB");
    let salt: [u8; 16] = rand::random();
    let nonce: [u8; 12] = rand::random();
    let key = derive(password, &salt)?;
    let encrypted = Aes256Gcm::new_from_slice(&*key)
        .map_err(|_| anyhow::anyhow!("无法初始化加密"))?
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &plain,
                aad: AAD,
            },
        )
        .map_err(|_| anyhow::anyhow!("配置加密失败"))?;
    Ok(serde_json::to_vec(&Envelope {
        format: "Vela".into(),
        version: 1,
        salt: STANDARD.encode(salt),
        nonce: STANDARD.encode(nonce),
        ciphertext: STANDARD.encode(encrypted),
    })?)
}
pub fn decrypt<T: serde::de::DeserializeOwned>(bytes: &[u8], password: &str) -> Result<T> {
    ensure!(bytes.len() <= MAX_ARCHIVE, "配置包超过大小限制");
    let envelope: Envelope = serde_json::from_slice(bytes).context("不是有效的 Vela 加密备份")?;
    let aad = match (envelope.format.as_str(), envelope.version) {
        ("Vela", 1) => AAD,
        ("PinRoute", 1) => LEGACY_AAD,
        _ => anyhow::bail!("备份版本不兼容，请更新 Vela"),
    };
    let salt = STANDARD.decode(envelope.salt).context("备份格式损坏")?;
    let nonce = STANDARD.decode(envelope.nonce).context("备份格式损坏")?;
    ensure!(salt.len() == 16 && nonce.len() == 12, "备份格式损坏");
    let ciphertext = STANDARD
        .decode(envelope.ciphertext)
        .context("备份格式损坏")?;
    let key = derive(password, &salt)?;
    let plain = Zeroizing::new(
        Aes256Gcm::new_from_slice(&*key)
            .map_err(|_| anyhow::anyhow!("无法解密"))?
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &ciphertext,
                    aad,
                },
            )
            .map_err(|_| anyhow::anyhow!("密码错误或备份已被修改"))?,
    );
    ensure!(plain.len() <= MAX_ARCHIVE / 2, "配置包超过 12 MB");
    let archive: T = serde_json::from_slice(&plain).context("备份内容损坏")?;
    Ok(archive)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_authentication() {
        let value = serde_json::json!({"config":{"nodes":[]}});
        let bytes = encrypt(&value, "password123").unwrap();
        assert_eq!(
            decrypt::<serde_json::Value>(&bytes, "password123").unwrap(),
            value
        );
        assert!(decrypt::<serde_json::Value>(&bytes, "incorrect").is_err());
        let mut envelope: Envelope = serde_json::from_slice(&bytes).unwrap();
        envelope.format = "PinRoute".into();
        assert!(
            decrypt::<serde_json::Value>(&serde_json::to_vec(&envelope).unwrap(), "password123")
                .is_err()
        );
    }
    #[test]
    fn rejects_unbounded_and_invalid_inputs() {
        assert!(decrypt::<serde_json::Value>(&vec![0; MAX_ARCHIVE + 1], "x").is_err());
        assert!(encrypt(&true, "short").is_err());
        assert!(
            decrypt::<serde_json::Value>(
                br#"{"format":"Vela","version":1,"salt":"","nonce":"","ciphertext":""}"#,
                "password123"
            )
            .is_err()
        );
    }
}
