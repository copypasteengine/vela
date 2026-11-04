//! Bounded decoder for Mihomo MRS v1 (zstd + breadth-first domain trie / IP ranges).
//! Format reference: MetaCubeX/mihomo rules/provider/mrs_reader.go and component/*/*_bin.go.
use crate::rule_resources::Behavior;
use anyhow::{Context, Result, ensure};
use std::io::Read;
const MAX_DECODED: usize = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 200_000;
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        ensure!(n <= self.0.len(), "MRS 数据截断或长度无效");
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn number(&mut self) -> Result<usize> {
        let n = u64::from_be_bytes(self.take(8)?.try_into()?);
        ensure!(n <= MAX_DECODED as u64, "MRS 长度字段过大");
        Ok(n as usize)
    }
    fn words(&mut self) -> Result<Vec<u64>> {
        let n = self.number()?;
        Ok(self
            .take(n.checked_mul(8).context("MRS 长度溢出")?)?
            .chunks_exact(8)
            .map(|b| u64::from_be_bytes(b.try_into().unwrap()))
            .collect())
    }
}
fn bit(words: &[u64], n: usize) -> bool {
    words.get(n / 64).is_some_and(|w| w & (1 << (n % 64)) != 0)
}
pub fn decode(bytes: &[u8], expected: &Behavior) -> Result<Vec<String>> {
    ensure!(
        !matches!(expected, Behavior::Classical),
        "MRS 仅支持 domain / ipcidr"
    );
    let mut decoder = zstd::stream::read::Decoder::new(bytes).context("MRS 不是有效 zstd 数据")?;
    decoder.window_log_max(25)?;
    let mut raw = Vec::new();
    decoder
        .take(MAX_DECODED as u64 + 1)
        .read_to_end(&mut raw)
        .context("MRS 解压失败")?;
    ensure!(raw.len() <= MAX_DECODED, "MRS 解压超过 32 MiB");
    parse(&raw, expected)
}
fn parse(raw: &[u8], expected: &Behavior) -> Result<Vec<String>> {
    let mut r = Reader(raw);
    ensure!(r.take(4)? == b"MRS\x01", "MRS 版本无效");
    let behavior = r.byte()?;
    ensure!(
        matches!(
            (behavior, expected),
            (0, Behavior::Domain) | (1, Behavior::Ipcidr)
        ),
        "MRS 与声明的规则类型不一致"
    );
    let count = r.number()?;
    ensure!(
        count > 0 && count <= MAX_ENTRIES,
        "MRS 条目为空或超过 200000 条"
    );
    let extra = r.number()?;
    r.take(extra)?;
    ensure!(r.byte()? == 1, "MRS 数据结构版本不支持");
    let mut output = Vec::new();
    if behavior == 0 {
        let leaves = r.words()?;
        let bitmap = r.words()?;
        let n = r.number()?;
        let labels = r.take(n)?;
        ensure!(
            n > 0 && leaves.len() <= (n + 64) / 64 && bitmap.len() <= (2 * n + 65) / 64,
            "MRS 域名树无效"
        );
        // Edges are serialized in breadth-first order. Each zero describes one
        // child; a one terminates the current node's children. No recursion.
        let mut parents = vec![0u32; n + 1];
        let mut depths = vec![0u8; n + 1];
        let mut cursor = 0;
        let mut child = 1;
        for node in 0..=n {
            ensure!(node < child, "MRS 包含不可达节点");
            loop {
                ensure!(cursor < bitmap.len() * 64, "MRS 域名树截断");
                let end = bit(&bitmap, cursor);
                cursor += 1;
                if end {
                    break;
                }
                ensure!(child <= n && depths[node] < 253, "MRS 域名树过深或边数无效");
                parents[child] = node as u32;
                depths[child] = depths[node] + 1;
                child += 1;
            }
            if bit(&leaves, node) {
                ensure!(
                    node > 0 && output.len() < MAX_ENTRIES,
                    "MRS 展开条目为空或超过 200000 条"
                );
                let mut name = Vec::with_capacity(depths[node] as usize);
                let mut p = node;
                while p > 0 {
                    name.push(labels[p - 1]);
                    p = parents[p] as usize;
                }
                let name = String::from_utf8(name).context("MRS 域名不是 UTF-8")?;
                // Internal '+' denotes subdomains only; an exact base domain
                // is a separate terminal. Preserve that distinction.
                output.push(name.strip_prefix('+').unwrap_or(&name).to_string());
            }
        }
        ensure!(child == n + 1, "MRS 域名树边数不匹配");
    } else {
        let ranges = r.number()?;
        ensure!(ranges > 0 && ranges <= MAX_ENTRIES, "MRS IP 段过多");
        for _ in 0..ranges {
            let a = u128::from_be_bytes(r.take(16)?.try_into()?);
            let b = u128::from_be_bytes(r.take(16)?.try_into()?);
            let v4 = a >> 32 == 0xffff;
            ensure!(a <= b && v4 == (b >> 32 == 0xffff), "MRS IP 范围无效");
            let width = if v4 { 32u32 } else { 128 };
            let mut start = if v4 { a & 0xffffffff } else { a };
            let end = if v4 { b & 0xffffffff } else { b };
            loop {
                let aligned = start.trailing_zeros().min(width);
                let remaining = if end - start == u128::MAX {
                    128
                } else {
                    127 - (end - start + 1).leading_zeros()
                };
                let bits = aligned.min(remaining);
                let prefix = width - bits;
                ensure!(output.len() < MAX_ENTRIES, "MRS IP 展开超过 200000 条");
                output.push(if v4 {
                    format!("{}/{prefix}", std::net::Ipv4Addr::from(start as u32))
                } else {
                    format!("{}/{prefix}", std::net::Ipv6Addr::from(start))
                });
                if bits == 128 {
                    break;
                }
                let Some(next) = start.checked_add(1u128 << bits) else {
                    break;
                };
                if next > end {
                    break;
                }
                start = next;
            }
        }
    }
    ensure!(
        r.0.is_empty() && !output.is_empty(),
        "MRS 包含额外数据或没有规则"
    );
    ensure!(
        output.iter().map(String::len).sum::<usize>() <= 12 * 1024 * 1024,
        "MRS 展开超过 12 MiB"
    );
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn decodes_actual_mihomo_domain_and_ipv4_ipv6_rulesets() {
        let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/bin")
            .join(crate::core_manager::binary_name());
        for (behavior, name, input, expected) in [
            (
                Behavior::Domain,
                "domain",
                "+.example.com\nexact.example.org\n*.wild.example\n",
                vec![
                    ".example.com",
                    "example.com",
                    "exact.example.org",
                    "*.wild.example",
                ],
            ),
            (
                Behavior::Ipcidr,
                "ipcidr",
                "10.0.0.0/8\n192.168.0.0/16\n2001:db8::/32\n",
                vec!["10.0.0.0/8", "192.168.0.0/16", "2001:db8::/32"],
            ),
        ] {
            let dir = crate::test_support::TestDir::new();
            let source = dir.path().join("input.txt");
            let target = dir.path().join("output.mrs");
            std::fs::write(&source, input).unwrap();
            let out = crate::process::command(&core)
                .args(["convert-ruleset", name, "text"])
                .arg(&source)
                .arg(&target)
                .output()
                .await
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let bytes = std::fs::read(&target).unwrap();
            let mut payload = decode(&bytes, &behavior).unwrap();
            payload.sort();
            let mut expected = expected;
            expected.sort();
            assert_eq!(payload, expected);
            assert!(decode(&bytes, &Behavior::Classical).is_err());
            let resource = crate::rule_resources::Resource {
                name: name.into(),
                behavior,
                payload,
                url: None,
                format: Some("mrs".into()),
                updated_at: chrono::Utc::now(),
            };
            resource.validate().unwrap();
            let fixture = crate::test_support::HttpFixture::new(move |_| {
                crate::test_support::http_response("200 OK", "", &bytes)
            })
            .await;
            let app = crate::test_support::app(dir.path(), Default::default());
            app.add_rule_resource(serde_json::from_value(serde_json::json!({"name":name,"behavior":name,"format":"mrs","url":fixture.url()})).unwrap()).await.unwrap();
            let id = app.rule_resources().await[0].id.clone();
            app.refresh_rule_resource(id.clone()).await.unwrap();
            assert_eq!(
                app.data.read().await.rule_resources[&id].format.as_deref(),
                Some("mrs")
            );
            assert_eq!(
                app.data.read().await.rule_resources[&id].payload.len(),
                resource.payload.len()
            );
            let mut data = crate::test_support::config();
            data.default_exit_mode = crate::models::DefaultExitMode::Auto;
            data.rule_resources.insert("mrs".into(), resource);
            data.rules.push(serde_json::from_value(serde_json::json!({"id":"mrs-rule","matchType":"ruleSet","value":"mrs","enabled":true,"target":{"kind":"direct"}})).unwrap());
            let config =
                crate::config::build_runtime_config(&data, 17891, false, dir.path()).unwrap();
            crate::core::validate_config(&core, dir.path(), &config.yaml)
                .await
                .unwrap();
        }
    }
    #[test]
    fn rejects_truncation_invalid_lengths_and_expansion_bombs() {
        for size in 0..128 {
            assert!(decode(&vec![0xff; size], &Behavior::Domain).is_err());
        }
        let bomb = zstd::stream::encode_all(&vec![0; MAX_DECODED + 1][..], 1).unwrap();
        assert!(
            decode(&bomb, &Behavior::Domain)
                .unwrap_err()
                .to_string()
                .contains("32 MiB")
        );
        let mut raw = b"MRS\x01\x00".to_vec();
        raw.extend_from_slice(&1u64.to_be_bytes());
        raw.extend_from_slice(&u64::MAX.to_be_bytes());
        let bytes = zstd::stream::encode_all(raw.as_slice(), 1).unwrap();
        assert!(decode(&bytes, &Behavior::Domain).is_err());
    }
}
