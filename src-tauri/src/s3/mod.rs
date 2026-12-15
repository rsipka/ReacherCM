//! S3 sessions: buckets and objects of Amazon S3 or any S3-compatible store
//! (MinIO, Cloudflare R2, Backblaze B2, Wasabi, Ceph, Garage…), shown in
//! the full-pane file manager the way an FTP session's files are. The
//! `sftp_*` commands send a connection id that belongs to one of these here
//! (see `ipc::sftp_commands`), so the file manager needs no S3 of its own.
//!
//! Paths are `/bucket/key`: the root lists the buckets, and a key's `/`
//! separated prefixes are its folders. A folder made here is an empty
//! object named `prefix/`, as the AWS console makes them.
//!
//! Requests are signed with AWS Signature Version 4 (`sign`), so no SDK is
//! needed, over our own TLS with certificate pinning for self-signed
//! stores.

pub mod ops;
pub mod shared;
pub mod sign;
pub mod xml;

pub use shared::{encode_key, region_of, split, valid_bucket, S3Error};

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How long reaching the store may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a store may stay silent within one answer.
const READ_TIMEOUT: Duration = Duration::from_secs(120);

/// An S3 session's own settings. The access key is the session's user
/// name, the secret key its password.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct S3Options {
    /// The region requests are signed for; from the host name unless set
    /// (`s3.<region>.amazonaws.com`, …), else `us-east-1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// `host/bucket` addresses (true) or `bucket.host` (false); unset:
    /// `bucket.host` on Amazon, `host/bucket` elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_style: Option<bool>,
    /// The bucket the file manager opens in; keys that may not list all
    /// buckets need one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
    /// Plain HTTP, for a store on this computer or network (MinIO on 9000).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub http: bool,
    /// SHA-256 fingerprints of certificates this session trusts although
    /// the system does not. Changed only by answering the prompt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub certs: Vec<String>,
}

impl S3Options {
    pub fn is_empty(&self) -> bool {
        *self == S3Options::default()
    }
}

/// What a connect needs.
pub struct Params {
    pub host: String,
    pub port: u16,
    pub http: bool,
    pub region: Option<String>,
    pub path_style: Option<bool>,
    pub bucket: Option<String>,
    pub access_key: String,
    pub secret_key: String,
    pub trusted: Vec<String>,
    /// A local SOCKS port into the session's route ("Connect through").
    pub socks: Option<u16>,
}

/// The login is wiped from memory when the connect is done with it.
impl Drop for Params {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.secret_key);
    }
}

/// One open S3 session.
pub struct S3Conn {
    http: reqwest::Client,
    addr: shared::Address,
    region: Mutex<String>,
    pub bucket: Option<String>,
    access_key: String,
    secret_key: String,
    refused: crate::ftp::tls::RefusedSlot,
    /// The local SOCKS proxy `socks` named, kept while the session is open.
    _route: Option<crate::route::Socks>,
}

/// A request's body: bytes in memory, signed by their hash.
pub enum Body {
    Empty,
    Bytes(bytes::Bytes),
}

impl S3Conn {
    pub fn new(p: &Params) -> Result<Self, S3Error> {
        if p.access_key.trim().is_empty() || p.secret_key.is_empty() {
            return Err(S3Error::Login("The access key and secret key are both needed".into()));
        }
        let (tls, refused) = crate::ftp::tls::pinning_config(&p.trusted).map_err(S3Error::Other)?;
        let http = crate::http::client_builder().tls_backend_preconfigured(tls).connect_timeout(CONNECT_TIMEOUT).read_timeout(READ_TIMEOUT);
        let http = match p.socks {
            Some(port) => http.proxy(reqwest::Proxy::all(format!("socks5h://127.0.0.1:{port}")).map_err(|e| S3Error::Other(e.to_string()))?),
            None => http.no_proxy(),
        };
        // A redirect would need signing again for another host.
        let http = http.redirect(reqwest::redirect::Policy::none()).build().map_err(|e| S3Error::Other(format!("HTTPS setup failed: {e}")))?;
        let addr = shared::Address::new(&p.host, p.port, p.http, p.path_style);
        let region = p.region.clone().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).unwrap_or_else(|| region_of(&addr.host_lower));
        Ok(S3Conn {
            http,
            addr,
            region: Mutex::new(region),
            bucket: p.bucket.clone().map(|b| b.trim().to_string()).filter(|b| !b.is_empty()),
            access_key: p.access_key.trim().to_string(),
            secret_key: p.secret_key.clone(),
            refused,
            _route: None,
        })
    }

    /// Keep the local SOCKS proxy `Params::socks` named while this is open.
    pub(crate) fn keep_route(mut self, socks: Option<crate::route::Socks>) -> Self {
        self._route = socks;
        self
    }

    fn region(&self) -> String {
        self.region.lock().map(|r| r.clone()).unwrap_or_else(|_| "us-east-1".into())
    }

    fn net_error(&self, e: reqwest::Error) -> S3Error {
        if let Some(fp) = self.refused.lock().ok().and_then(|mut r| r.take()) {
            return S3Error::UntrustedCert(fp);
        }
        let mut msg = e.to_string();
        let mut src = std::error::Error::source(&e);
        while let Some(s) = src {
            msg = format!("{msg}: {s}");
            src = s.source();
        }
        if e.is_timeout() {
            return S3Error::Other(format!("The store did not answer in time ({msg})"));
        }
        S3Error::Other(format!("Could not reach the store: {msg}"))
    }

    /// Send a signed request; a store that names another region for the
    /// bucket gets it once more, signed for that one. Fails on an error
    /// answer, with its code and message.
    pub async fn send(
        &self,
        method: reqwest::Method,
        bucket: Option<&str>,
        key: &str,
        query: &[(String, String)],
        body: Body,
        headers: &[(&str, String)],
    ) -> Result<reqwest::Response, S3Error> {
        shared::check_key(key)?;
        let bytes = match body {
            Body::Empty => None,
            Body::Bytes(b) => Some(b),
        };
        let mut retried = false;
        loop {
            let response = self.send_once(method.clone(), bucket, key, query, bytes.clone(), headers).await?;
            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            let text = response.text().await.unwrap_or_default();
            let (code, message) = shared::error_parts(&text);
            if !retried {
                if let Some(region) = shared::other_region(&code, &text, &self.region()) {
                    if let Ok(mut r) = self.region.lock() {
                        *r = region;
                    }
                    retried = true;
                    continue;
                }
            }
            return Err(self.addr.explain(status.as_u16(), &code, &message, bucket, key, &self.region()));
        }
    }

    async fn send_once(
        &self,
        method: reqwest::Method,
        bucket: Option<&str>,
        key: &str,
        query: &[(String, String)],
        body: Option<bytes::Bytes>,
        headers: &[(&str, String)],
    ) -> Result<reqwest::Response, S3Error> {
        let (host, path) = self.addr.target(bucket, key);
        let q = sign::canonical_query(query);
        let payload = match &body {
            Some(b) => sign::sha256_hex(b),
            None => sign::EMPTY_SHA256.to_string(),
        };
        let amz_date = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let mut signed: Vec<(String, String)> = vec![("host".into(), host.clone()), ("x-amz-content-sha256".into(), payload.clone()), ("x-amz-date".into(), amz_date.clone())];
        for (k, v) in headers {
            signed.push((k.to_ascii_lowercase(), v.clone()));
        }
        let pairs: Vec<(&str, &str)> = signed.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let region = self.region();
        let creds = sign::Credentials { access_key: &self.access_key, secret_key: &self.secret_key, region: &region };
        let auth = sign::authorization(&creds, method.as_str(), &path, &q, &pairs, &payload, &amz_date);
        let url = if q.is_empty() { format!("{}://{host}{path}", self.addr.scheme) } else { format!("{}://{host}{path}?{q}", self.addr.scheme) };
        let mut request = self.http.request(method, &url).header("authorization", auth);
        for (k, v) in &signed {
            if k != "host" {
                request = request.header(k.as_str(), v.as_str());
            }
        }
        if let Some(b) = body {
            request = request.body(b);
        }
        request.send().await.map_err(|e| self.net_error(e))
    }

    /// A link anyone can download `bucket/key` with for `expires` seconds.
    pub fn presign(&self, bucket: &str, key: &str, expires: u32) -> String {
        let (host, path) = self.addr.target(Some(bucket), key);
        let amz_date = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let region = self.region();
        let creds = sign::Credentials { access_key: &self.access_key, secret_key: &self.secret_key, region: &region };
        let q = sign::presigned_query(&creds, &host, &path, expires, &amz_date);
        format!("{}://{host}{path}?{q}", self.addr.scheme)
    }

    /// Check the keys: list the buckets, or the session's bucket.
    pub async fn check(&self) -> Result<(), S3Error> {
        match &self.bucket {
            Some(b) => {
                let q = vec![("list-type".to_string(), "2".to_string()), ("max-keys".to_string(), "1".to_string())];
                self.send(reqwest::Method::GET, Some(b), "", &q, Body::Empty, &[]).await.map(|_| ())
            }
            None => self.send(reqwest::Method::GET, None, "", &[], Body::Empty, &[]).await.map(|_| ()),
        }
    }

    /// Where the file manager opens.
    pub fn home(&self) -> String {
        match &self.bucket {
            Some(b) => format!("/{b}"),
            None => "/".into(),
        }
    }
}

/// The open S3 sessions, by connection id.
#[derive(Default)]
pub struct S3Manager {
    conns: std::sync::Mutex<HashMap<String, Arc<S3Conn>>>,
}

impl S3Manager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: &str) -> Option<Arc<S3Conn>> {
        self.conns.lock().ok()?.get(id).cloned()
    }

    pub fn insert(&self, id: String, conn: S3Conn) {
        if let Ok(mut m) = self.conns.lock() {
            m.insert(id, Arc::new(conn));
        }
    }

    pub fn remove(&self, id: &str) -> Option<Arc<S3Conn>> {
        self.conns.lock().ok()?.remove(id)
    }
}

#[cfg(test)]
#[path = "mock_tests.rs"]
mod mock_tests;
