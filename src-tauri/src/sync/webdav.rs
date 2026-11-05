use super::{Dav, Index};
use anyhow::{bail, ensure, Context, Result};
use quick_xml::{events::Event, name::ResolveResult, reader::NsReader};
use reqwest::{header, Method, RequestBuilder, StatusCode};

#[derive(Debug)]
pub(super) enum IndexGuard {
    Missing,
    Etag(String),
    Unavailable,
}

const NO_WRITE_VALIDATOR: &str = "云端配置可读取，但服务没有提供有效的文件版本标记，暂时无法安全上传修改。云端原有配置未被覆盖；请更新或修复 WebDAV 服务后重试（需支持强 ETag 和条件写入）";

impl IndexGuard {
    pub(super) fn apply(self, request: RequestBuilder) -> Result<RequestBuilder> {
        match self {
            Self::Missing => Ok(request.header(header::IF_NONE_MATCH, "*")),
            Self::Etag(etag) => Ok(request.header(header::IF_MATCH, etag)),
            Self::Unavailable => bail!(NO_WRITE_VALIDATOR),
        }
    }
}

fn strong_etag(value: &str) -> Option<String> {
    let value = value.trim();
    let bytes = value.as_bytes();
    (bytes.len() >= 2
        && bytes.first() == Some(&b'"')
        && bytes.last() == Some(&b'"')
        && bytes[1..bytes.len() - 1]
            .iter()
            .all(|byte| *byte >= 0x21 && *byte != b'"' && *byte != 0x7f))
    .then(|| value.to_owned())
}

fn response_etag(response: &reqwest::Response) -> Option<String> {
    response
        .headers()
        .get(header::ETAG)?
        .to_str()
        .ok()
        .and_then(strong_etag)
}

impl Dav {
    // Reading and comparing content never requires a write validator.
    pub(super) async fn read_index(&self) -> Result<(Index, IndexGuard)> {
        self.fetch_index(None)
            .await?
            .context("云端索引读取冲突，请重试")
    }

    async fn fetch_index(&self, expected: Option<&str>) -> Result<Option<(Index, IndexGuard)>> {
        let mut request = self
            .request(Method::GET, self.index_name())?
            .header(header::CACHE_CONTROL, "no-cache, no-transform");
        if let Some(etag) = expected {
            request = request.header(header::IF_MATCH, etag);
        }
        let response = request.send().await.context("WebDAV 连接失败")?;
        if response.status() == StatusCode::PRECONDITION_FAILED && expected.is_some() {
            return Ok(None);
        }
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(expected
                .is_none()
                .then(|| (self.empty_index(), IndexGuard::Missing)));
        }
        ensure!(
            response.status().is_success(),
            "WebDAV 返回 HTTP {}",
            response.status()
        );
        let guard = response_etag(&response)
            .map(IndexGuard::Etag)
            .unwrap_or(IndexGuard::Unavailable);
        let index: Index =
            serde_json::from_slice(&Self::body(response).await?).context("WebDAV 索引格式损坏")?;
        ensure!(self.index_name() == "index.json" || index.history.is_some(), "云端历史设置缺失，请检查配置库是否完整");
        index.validate()?;
        Ok(Some((index, guard)))
    }

    pub(super) async fn writable_index(&self) -> Result<(Index, IndexGuard)> {
        for _ in 0..4 {
            let (index, guard) = self.read_index().await?;
            if !matches!(guard, IndexGuard::Unavailable) {
                return Ok((index, guard));
            }
            let etag = self.metadata_etag(self.index_name()).await?.context(NO_WRITE_VALIDATOR)?;
            // HEAD / PROPFIND may describe a newer revision than the first GET.
            // Re-read against that validator; never attach it to the stale body.
            let Some((current, guard)) = self.fetch_index(Some(&etag)).await? else {
                continue;
            };
            if matches!(&guard, IndexGuard::Etag(actual) if actual != &etag) {
                continue;
            }
            return Ok((current, IndexGuard::Etag(etag)));
        }
        bail!("云端索引持续变化，本次未更新索引，请稍后重新同步")
    }

    async fn metadata_etag(&self, name: &str) -> Result<Option<String>> {
        let response = self
            .request(Method::HEAD, name)?
            .header(header::CACHE_CONTROL, "no-cache, no-transform")
            .send()
            .await
            .context("读取 WebDAV 文件属性失败")?;
        if response.status().is_success() {
            if let Some(etag) = response_etag(&response) {
                return Ok(Some(etag));
            }
        } else if !matches!(
            response.status(),
            StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED | StatusCode::NOT_FOUND
        ) {
            bail!("读取 WebDAV 文件属性返回 HTTP {}", response.status());
        }
        let response = self.request(Method::from_bytes(b"PROPFIND")?, name)?
            .header("Depth", "0")
            .header(header::CACHE_CONTROL, "no-cache, no-transform")
            .header(header::CONTENT_TYPE, "application/xml; charset=utf-8")
            .body(r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:getetag/></d:prop></d:propfind>"#)
            .send().await.context("读取 WebDAV 版本属性失败")?;
        if matches!(
            response.status(),
            StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED | StatusCode::NOT_FOUND
        ) {
            return Ok(None);
        }
        ensure!(
            response.status().is_success(),
            "读取 WebDAV 版本属性返回 HTTP {}",
            response.status()
        );
        let body = Self::body(response).await?;
        ensure!(body.len() <= 256 * 1024, "WebDAV 文件属性响应过大");
        property_etag(&body, &self.base.join(name)?)
    }

    async fn test_file(&self, name: &str, expected: &[u8]) -> Result<Option<String>> {
        let response = self.request(Method::GET, name)?
            .header(header::CACHE_CONTROL, "no-cache, no-transform")
            .send().await.context("WebDAV 读取测试失败")?;
        ensure!(response.status().is_success(), "WebDAV 读取测试失败：HTTP {}", response.status());
        let etag = response_etag(&response);
        ensure!(Self::body(response).await? == expected, "WebDAV 测试文件内容不一致");
        match etag {
            Some(etag) => Ok(Some(etag)),
            None => self.metadata_etag(name).await,
        }
    }

    pub(super) async fn test_write_conditions(&self, name: &str, content: &str) -> Result<()> {
        let original_etag = self.test_file(name, content.as_bytes()).await?;
        for (header, value) in [
            (header::IF_NONE_MATCH, "*".to_owned()),
            (header::IF_MATCH, format!("\"vela-nonexistent-{}\"", uuid::Uuid::new_v4())),
        ] {
            let response = self.request(Method::PUT, name)?
                .header(header, value).body(content.to_owned()).send().await
                .context("WebDAV 条件写入测试失败")?;
            ensure!(response.status() == StatusCode::PRECONDITION_FAILED,
                "WebDAV 未正确执行条件写入，无法防止多设备互相覆盖；请更新或修复 WebDAV 服务后重试");
        }
        let etag = original_etag.context(
            "WebDAV 可以登录和读写文件，但没有提供有效的文件版本标记，无法安全更新已同步的配置。请更新或修复 WebDAV 服务后重试（需支持强 ETag 和条件写入）"
        )?;
        // Rejection of random validators alone does not prove that the server
        // can update an existing file, or reject a formerly valid revision.
        let updated = format!("Vela updated connection test {}", uuid::Uuid::new_v4());
        let response = self.request(Method::PUT, name)?
            .header(header::IF_MATCH, &etag).body(updated.clone()).send().await
            .context("WebDAV 更新测试失败")?;
        ensure!(response.status().is_success(),
            "WebDAV 可以创建文件，但无法安全更新已有文件：HTTP {}；请更新或修复 WebDAV 服务后重试", response.status());
        let next_etag = self.test_file(name, updated.as_bytes()).await?
            .context("WebDAV 更新文件后未提供有效的文件版本标记，请更新或修复 WebDAV 服务后重试")?;
        ensure!(etag != next_etag, "WebDAV 文件内容改变后版本标记未更新，无法防止设备间互相覆盖，请修复 WebDAV 服务后重试");
        let response = self.request(Method::PUT, name)?
            .header(header::IF_MATCH, etag).body(content.to_owned()).send().await
            .context("WebDAV 防覆盖测试失败")?;
        ensure!(response.status() == StatusCode::PRECONDITION_FAILED,
            "WebDAV 允许旧版本覆盖新文件，无法防止设备间互相覆盖，请修复 WebDAV 服务后重试");
        self.test_file(name, updated.as_bytes()).await?;
        Ok(())
    }
}

fn property_etag(bytes: &[u8], target: &url::Url) -> Result<Option<String>> {
    let mut reader = NsReader::from_reader(bytes);
    let mut path = Vec::<Vec<u8>>::new();
    let mut href = String::new();
    let mut status = String::new();
    let mut etag = String::new();
    let mut candidates = Vec::new();
    let mut found = None;
    loop {
        let (namespace, event) = reader
            .read_resolved_event()
            .context("WebDAV 属性响应不是有效 XML")?;
        let dav =
            matches!(namespace, ResolveResult::Bound(namespace) if namespace.as_ref() == b"DAV:");
        match event {
            Event::Start(element) => {
                path.push(if dav {
                    element.local_name().as_ref().to_vec()
                } else {
                    Vec::new()
                });
                ensure!(path.len() <= 16, "WebDAV 属性响应嵌套过深");
                let names: Vec<&[u8]> = path.iter().map(Vec::as_slice).collect();
                let destination = match names.as_slice() {
                    [b"multistatus", b"response", b"href"] => Some(&mut href),
                    [b"multistatus", b"response", b"propstat", b"status"] => Some(&mut status),
                    [b"multistatus", b"response", b"propstat", b"prop", b"getetag"] => {
                        Some(&mut etag)
                    }
                    _ => None,
                };
                if let Some(destination) = destination {
                    *destination = property_text(&mut reader)?;
                    path.pop();
                }
            }
            Event::End(_) => {
                let names: Vec<&[u8]> = path.iter().map(Vec::as_slice).collect();
                if names == [b"multistatus".as_slice(), b"response", b"propstat"] {
                    if status.split_whitespace().nth(1) == Some("200") {
                        if let Some(value) = strong_etag(&etag) {
                            candidates.push(value);
                        }
                    }
                    status.clear();
                    etag.clear();
                } else if names == [b"multistatus".as_slice(), b"response"] {
                    if target.join(&href).is_ok_and(|url| url == *target) && !href.is_empty() {
                        for candidate in candidates.drain(..) {
                            ensure!(
                                found.as_ref().is_none_or(|previous| previous == &candidate),
                                "WebDAV 返回了不一致的版本属性"
                            );
                            found = Some(candidate);
                        }
                    }
                    candidates.clear();
                    href.clear();
                }
                path.pop();
            }
            Event::DocType(_) => bail!("WebDAV 属性响应包含不支持的文档类型"),
            Event::Eof => break,
            _ => {}
        }
    }
    ensure!(path.is_empty(), "WebDAV 属性响应不完整");
    Ok(found)
}

fn property_text(reader: &mut NsReader<&[u8]>) -> Result<String> {
    let mut text = String::new();
    loop {
        match reader.read_event().context("WebDAV 属性内容损坏")? {
            Event::Text(value) => text.push_str(&value.decode()?),
            Event::CData(value) => text.push_str(&value.decode()?),
            Event::GeneralRef(value) => {
                let reference = format!("&{};", value.decode()?);
                text.push_str(&quick_xml::escape::unescape(&reference)?);
            }
            Event::Comment(_) => {}
            Event::End(_) => return Ok(text.trim().to_owned()),
            _ => bail!("WebDAV 属性内容不是有效文本"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(response: &str) -> Result<Option<String>> {
        property_etag(
            response.as_bytes(),
            &url::Url::parse("https://dav.example/library/index.json").unwrap(),
        )
    }

    fn response(href: &str, status: &str, etag: &str) -> String {
        format!("<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{href}</d:href><d:propstat><d:prop><d:getetag>{etag}</d:getetag></d:prop><d:status>HTTP/1.1 {status}</d:status></d:propstat></d:response></d:multistatus>")
    }

    #[test]
    fn only_strong_http_validators_can_guard_uploads() {
        for value in ["\"revision\"", "\"\"", " \"revision\" "] {
            assert_eq!(strong_etag(value).as_deref(), Some(value.trim()));
        }
        for value in [
            "",
            "revision",
            "W/\"revision\"",
            "\"a\"b\"",
            "\"a b\"",
            "\"a\nb\"",
            "\"a\u{7f}b\"",
        ] {
            assert!(strong_etag(value).is_none(), "{value:?}");
        }
    }

    #[test]
    fn dav_properties_support_namespaces_escaping_and_cdata() {
        for href in [
            "/library/index.json",
            "index.json",
            "https://dav.example/library/index.json",
        ] {
            for etag in [
                "&quot;rev&amp;1&quot;",
                "&#34;rev&#38;1&#34;",
                "<![CDATA[\"rev&1\"]]>",
            ] {
                let xml = response(href, "200 OK", etag);
                assert_eq!(parse(&xml).unwrap().as_deref(), Some("\"rev&1\""));
                let default_namespace = xml.replace("xmlns:d", "xmlns").replace("d:", "");
                assert_eq!(
                    parse(&default_namespace).unwrap().as_deref(),
                    Some("\"rev&1\"")
                );
            }
        }
    }

    #[test]
    fn dav_properties_ignore_other_resources_failed_properties_and_weak_etags() {
        for xml in [
            response("/library/other.json", "200 OK", "&quot;rev&quot;"),
            response(
                "https://other.example/library/index.json",
                "200 OK",
                "&quot;rev&quot;",
            ),
            response("/library/index.json", "404 Not Found", "&quot;rev&quot;"),
            response("/library/index.json", "200 OK", "W/&quot;rev&quot;"),
            response("/library/index.json", "200 OK", "rev"),
            response("/library/index.json", "200 OK", "&quot;rev&quot;")
                .replace("DAV:", "urn:other"),
        ] {
            assert!(parse(&xml).unwrap().is_none(), "{xml}");
        }
    }

    #[test]
    fn dav_properties_reject_conflicting_or_malformed_metadata() {
        let first = response("/library/index.json", "200 OK", "&quot;one&quot;");
        let second = response("/library/index.json", "200 OK", "&quot;two&quot;");
        let conflicting = first.replace("</d:multistatus>", "")
            + second
                .strip_prefix("<d:multistatus xmlns:d=\"DAV:\">")
                .unwrap();
        assert!(parse(&conflicting)
            .unwrap_err()
            .to_string()
            .contains("不一致"));
        for xml in [
            first.replace("</d:multistatus>", ""),
            first.replace("</d:response>", "</d:wrong>"),
            response("/library/index.json", "200 OK", "&unknown;"),
            response("/library/index.json", "200 OK", "<nested>\"rev\"</nested>"),
            format!("<!DOCTYPE multistatus>{first}"),
        ] {
            assert!(parse(&xml).is_err(), "{xml}");
        }
    }
}
