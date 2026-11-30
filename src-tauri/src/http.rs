//! Every HTTP client Reach makes starts from [`client_builder`].
//!
//! reqwest checks certificates with the operating system's verifier. Android's
//! needs a Java component started from the activity, which Reach does not
//! ship, so there the client trusts the Mozilla root set compiled into the
//! app instead, the same roots the database drivers use.

pub fn client_builder() -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder();
    #[cfg(target_os = "android")]
    let builder = builder.tls_certs_only(
        webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .filter_map(|der| reqwest::Certificate::from_der(der).ok()),
    );
    builder
}

/// A client with no settings of its own.
pub fn client() -> reqwest::Client {
    client_builder().build().unwrap_or_default()
}

/// Enforce the limit while streaming, including responses without a length.
pub(crate) async fn bounded_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, &'static str> {
    if response.content_length().is_some_and(|size| size > limit as u64) {
        return Err("Sync response exceeds the size limit");
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Sync download was interrupted")? {
        if chunk.len() > limit - data.len() {
            return Err("Sync response exceeds the size limit");
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

pub(crate) trait SyncJson {
    async fn sync_json<T: serde::de::DeserializeOwned>(self) -> Result<T, &'static str>;
}

impl SyncJson for reqwest::Response {
    async fn sync_json<T: serde::de::DeserializeOwned>(self) -> Result<T, &'static str> {
        let bytes = bounded_body(self, 2 << 20).await?;
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Sync response")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn sync_body_limit_counts_chunks_without_content_length() {
        for limit in [3, 4] {
            let chunks = futures_util::stream::iter([Ok::<_, std::io::Error>("ab"), Ok("cd")]);
            let response = ::http::Response::new(reqwest::Body::wrap_stream(chunks)).into();
            let result = bounded_body(response, limit).await;
            if limit == 4 {
                assert_eq!(result.unwrap(), b"abcd");
            } else {
                assert!(result.is_err());
            }
        }
    }
}
