use anyhow::{Context, Result, ensure};

// Enforce the decoded body limit while streaming, including chunked and gzip
// responses whose Content-Length is missing or refers to compressed bytes.
pub async fn limited_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    ensure!(
        response
            .content_length()
            .is_none_or(|size| size <= limit as u64),
        "返回内容过大"
    );
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.context("读取网络内容中断")? {
        ensure!(chunk.len() <= limit - body.len(), "返回内容过大");
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn chunked_responses_cannot_bypass_the_body_limit() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 1024];
            socket.read(&mut request).await.unwrap();
            socket.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n4\r\n1234\r\n4\r\n5678\r\n0\r\n\r\n").await.unwrap();
        });
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://{address}"))
            .send()
            .await
            .unwrap();
        assert!(
            limited_body(response, 7)
                .await
                .unwrap_err()
                .to_string()
                .contains("过大")
        );
        server.await.unwrap();
    }
}
