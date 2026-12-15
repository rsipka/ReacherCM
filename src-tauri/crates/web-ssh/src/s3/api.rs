//! `WebS3`: an S3 session in the web app's file browser. It answers the
//! file browser as `WebSftp` does (realpath, list, download, upload, mkdir,
//! remove, rename), plus a share link (`presign`), and fails connecting
//! with the app's codes (`S3_UNTRUSTED_CERT:`, `S3_LOGIN_REFUSED:`,
//! `S3_SECRET_NEEDED`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use base64::Engine as _;
use js_sys::{Function, Promise, Uint8Array};
use md5::Digest as _;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use super::shared::{self, need_bucket, split, Address, S3Error};
use super::sign;
use crate::https::{Https, HttpsError, Request, Response, Security};
use crate::js_err;
use crate::timer::now_ms;

const UNTRUSTED_CERT: &str = "S3_UNTRUSTED_CERT:";
const LOGIN_REFUSED: &str = "S3_LOGIN_REFUSED:";
const SECRET_NEEDED: &str = "S3_SECRET_NEEDED";

/// How long one request may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// Files up to this size go up in one request; larger ones in parts.
const SINGLE_PUT_MAX: usize = 16 * 1024 * 1024;
const PART_SIZE: usize = 16 * 1024 * 1024;
/// A download is read in ranges of this size (the progress moves with it).
const RANGE: u64 = 8 * 1024 * 1024;
/// The most a download may hold in memory (the file browser's own limit):
/// checked on the size HEAD gives, since the object may have grown since
/// it was listed.
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
/// The most objects one folder listing reads.
const MAX_LIST: usize = 100_000;
/// The most objects a folder delete or rename takes on.
const MAX_TREE: usize = 100_000;

fn err(e: S3Error) -> JsValue {
    js_err(match e {
        S3Error::UntrustedCert(fp) => format!("{UNTRUSTED_CERT}{fp}"),
        S3Error::Login(m) => format!("{LOGIN_REFUSED}{m}"),
        other => other.to_string(),
    })
}

/// The session's settings as the page hands them over.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    host: String,
    #[serde(default)]
    port: u16,
    #[serde(default)]
    http: bool,
    #[serde(default)]
    region: Option<String>,
    #[serde(default)]
    path_style: Option<bool>,
    #[serde(default)]
    bucket: Option<String>,
    #[serde(default)]
    access_key: String,
    #[serde(default)]
    secret_key: String,
    /// Certificate fingerprints the session and this browser trust.
    #[serde(default)]
    trusted: Vec<String>,
}

/// One file browser row, as `WebSftp.list` gives it.
#[derive(Serialize)]
struct Entry {
    name: String,
    dir: bool,
    link: bool,
    size: u64,
    mtime: Option<u64>,
    permissions: Option<u32>,
}

fn entry(name: &str, dir: bool, size: u64, mtime: u64) -> Entry {
    Entry { name: name.to_string(), dir, link: false, size, mtime: (mtime > 0).then_some(mtime), permissions: None }
}

struct Conn {
    addr: Address,
    port: u16,
    opener: Function,
    plain: bool,
    trusted: Vec<String>,
    /// A server per host name: virtual-hosted buckets are hosts of their own.
    servers: RefCell<HashMap<String, Rc<Https>>>,
    region: RefCell<String>,
    access_key: String,
    secret_key: String,
    bucket: Option<String>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.secret_key);
    }
}

fn net_error(e: HttpsError) -> S3Error {
    match e {
        HttpsError::UntrustedCert(fp) => S3Error::UntrustedCert(fp),
        HttpsError::Timeout => S3Error::Other("The store did not answer in time".into()),
        HttpsError::Other(m) => S3Error::Other(format!("Could not reach the store: {m}")),
    }
}

/// `YYYYMMDDTHHMMSSZ`, now.
fn amz_date() -> String {
    chrono::DateTime::from_timestamp_millis(now_ms() as i64).unwrap_or_default().format("%Y%m%dT%H%M%SZ").to_string()
}

/// What HEAD says about an object.
struct Head {
    size: u64,
    etag: Option<String>,
}

/// `Content-Range: bytes first-last/total` as numbers.
fn content_range(value: Option<&str>) -> Option<(u64, u64, u64)> {
    let rest = value?.trim().strip_prefix("bytes ")?;
    let (span, total) = rest.split_once('/')?;
    let (first, last) = span.split_once('-')?;
    Some((first.trim().parse().ok()?, last.trim().parse().ok()?, total.trim().parse().ok()?))
}

fn q(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

impl Conn {
    fn region(&self) -> String {
        self.region.borrow().clone()
    }

    /// The server a request for `bucket` goes to.
    fn server(&self, bucket: Option<&str>) -> Rc<Https> {
        let name = match bucket {
            Some(b) if self.addr.virtual_host(b) => format!("{b}.{}", self.addr.host_lower),
            _ => self.addr.host_lower.clone(),
        };
        if let Some(s) = self.servers.borrow().get(&name) {
            return s.clone();
        }
        let port = match self.port {
            0 if self.plain => 80,
            0 => 443,
            p => p,
        };
        let security = if self.plain { Security::Plain } else { Security::Pinned { trusted: self.trusted.clone(), client: None } };
        let mut https = Https::secured(&name, port, self.opener.clone(), security);
        if name != self.addr.host_lower {
            https = https.dialing(&name);
        }
        let https = Rc::new(https);
        self.servers.borrow_mut().insert(name, https.clone());
        https
    }

    async fn send_once(&self, method: &'static str, bucket: Option<&str>, key: &str, query: &[(String, String)], body: Option<&[u8]>, headers: &[(&str, String)]) -> Result<Response, S3Error> {
        let (host, path) = self.addr.target(bucket, key);
        let qs = sign::canonical_query(query);
        let payload = match body {
            Some(b) => sign::sha256_hex(b),
            None => sign::EMPTY_SHA256.to_string(),
        };
        let date = amz_date();
        let mut signed: Vec<(String, String)> = vec![("host".into(), host), ("x-amz-content-sha256".into(), payload.clone()), ("x-amz-date".into(), date.clone())];
        for (k, v) in headers {
            signed.push((k.to_ascii_lowercase(), v.clone()));
        }
        let pairs: Vec<(&str, &str)> = signed.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let region = self.region();
        let creds = sign::Credentials { access_key: &self.access_key, secret_key: &self.secret_key, region: &region };
        let auth = sign::authorization(&creds, method, &path, &qs, &pairs, &payload, &date);
        let mut out_headers = signed.clone();
        out_headers.push(("authorization".into(), auth));
        let target = if qs.is_empty() { path } else { format!("{path}?{qs}") };
        let req = Request { method, target, headers: out_headers, body: body.map(<[u8]>::to_vec) };
        self.server(bucket).send(&req, REQUEST_TIMEOUT).await.map_err(net_error)
    }

    /// A signed request; a store that names another region for the bucket
    /// gets it once more, signed for that one. Fails on an error answer.
    async fn send(&self, method: &'static str, bucket: Option<&str>, key: &str, query: &[(String, String)], body: Option<&[u8]>, headers: &[(&str, String)]) -> Result<Response, S3Error> {
        shared::check_key(key)?;
        let mut retried = false;
        loop {
            let response = self.send_once(method, bucket, key, query, body, headers).await?;
            if response.is_success() {
                return Ok(response);
            }
            let text = String::from_utf8_lossy(&response.body).into_owned();
            let (code, message) = shared::error_parts(&text);
            if !retried {
                if let Some(region) = shared::other_region(&code, &text, &self.region()) {
                    *self.region.borrow_mut() = region;
                    retried = true;
                    continue;
                }
            }
            return Err(self.addr.explain(response.status, &code, &message, bucket, key, &self.region()));
        }
    }

    async fn text(&self, method: &'static str, bucket: Option<&str>, key: &str, query: &[(String, String)], body: Option<&[u8]>, headers: &[(&str, String)]) -> Result<String, S3Error> {
        let r = self.send(method, bucket, key, query, body, headers).await?;
        Ok(String::from_utf8_lossy(&r.body).into_owned())
    }

    async fn check(&self) -> Result<(), S3Error> {
        match &self.bucket {
            Some(b) => self.send("GET", Some(b), "", &q(&[("list-type", "2"), ("max-keys", "1")]), None, &[]).await.map(|_| ()),
            None => self.send("GET", None, "", &[], None, &[]).await.map(|_| ()),
        }
    }

    fn home(&self) -> String {
        match &self.bucket {
            Some(b) => format!("/{b}"),
            None => "/".into(),
        }
    }

    async fn page(&self, bucket: &str, prefix: &str, delimiter: bool, token: Option<&str>) -> Result<shared::Page, S3Error> {
        let body = self.text("GET", Some(bucket), "", &shared::list_query(prefix, delimiter, token), None, &[]).await?;
        Ok(shared::parse_page(&body))
    }

    async fn list(&self, path: &str) -> Result<Vec<Entry>, S3Error> {
        let (bucket, key) = split(path);
        let Some(bucket) = bucket else {
            let body = self.text("GET", None, "", &[], None, &[]).await?;
            return Ok(shared::parse_buckets(&body).into_iter().map(|(name, made)| entry(&name, true, 0, made)).collect());
        };
        let prefix = if key.is_empty() { String::new() } else { format!("{key}/") };
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let page = self.page(&bucket, &prefix, true, token.as_deref()).await?;
            for p in page.prefixes {
                let name = shared::name_under(&prefix, &p);
                if !name.is_empty() {
                    out.push(entry(name, true, 0, 0));
                }
            }
            for (k, size, time) in page.objects {
                // The folder's own marker object.
                if k == prefix {
                    continue;
                }
                out.push(entry(&k[prefix.len().min(k.len())..], false, size, time));
            }
            token = page.next;
            if token.is_none() || out.len() >= MAX_LIST {
                return Ok(out);
            }
        }
    }

    /// Every key under `prefix` (which ends in `/`).
    async fn tree(&self, bucket: &str, prefix: &str) -> Result<Vec<String>, S3Error> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let page = self.page(bucket, prefix, false, token.as_deref()).await?;
            out.extend(page.objects.into_iter().map(|(k, _, _)| k));
            token = page.next;
            if out.len() > MAX_TREE {
                return Err(S3Error::Other(format!("{prefix} holds more than {MAX_TREE} objects; too many to do at once")));
            }
            if token.is_none() {
                return Ok(out);
            }
        }
    }

    /// The object's size, or None when there is no object of that key.
    async fn head(&self, bucket: &str, key: &str) -> Result<Option<Head>, S3Error> {
        match self.send("HEAD", Some(bucket), key, &[], None, &[]).await {
            Ok(r) => Ok(Some(Head {
                size: r.header("content-length").and_then(|l| l.trim().parse().ok()).unwrap_or(0),
                etag: r.header("etag").map(str::to_string).filter(|e| !e.is_empty()),
            })),
            Err(S3Error::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn put(&self, bucket: &str, key: &str, data: &[u8]) -> Result<(), S3Error> {
        self.send("PUT", Some(bucket), key, &[], Some(data), &[]).await.map(|_| ())
    }

    async fn mkdir(&self, path: &str) -> Result<(), S3Error> {
        let (bucket, key) = split(path);
        let bucket = need_bucket(bucket, "A folder")?;
        if key.is_empty() {
            if !shared::valid_bucket(&bucket) {
                return Err(S3Error::Other("A bucket name is 3 to 63 lower-case letters, digits, dots and hyphens".into()));
            }
            let body = shared::create_bucket_body(&self.region());
            return self.send("PUT", Some(&bucket), "", &[], body.as_deref().map(str::as_bytes), &[]).await.map(|_| ());
        }
        self.put(&bucket, &format!("{key}/"), &[]).await
    }

    async fn delete_keys(&self, bucket: &str, keys: &[String]) -> Result<(), S3Error> {
        for chunk in keys.chunks(1000) {
            let body = shared::delete_body(chunk);
            let md5 = base64::engine::general_purpose::STANDARD.encode(md5::Md5::digest(body.as_bytes()));
            let headers = [("content-md5", md5), ("content-type", "application/xml".to_string())];
            let answer = self.text("POST", Some(bucket), "", &q(&[("delete", "")]), Some(body.as_bytes()), &headers).await?;
            if let Some(e) = shared::delete_failure(&answer) {
                return Err(e);
            }
        }
        Ok(())
    }

    /// Delete the object `path` or, with `dir`, the folder `path/` and all
    /// under it. S3 can hold an object `a` beside objects under `a/`: each
    /// is only ever taken for what the row showed.
    async fn remove(&self, path: &str, dir: bool) -> Result<(), S3Error> {
        let (bucket, key) = split(path);
        let bucket = need_bucket(bucket, "Deleting")?;
        if key.is_empty() {
            return self.send("DELETE", Some(&bucket), "", &[], None, &[]).await.map(|_| ());
        }
        if !dir {
            return self.send("DELETE", Some(&bucket), &key, &[], None, &[]).await.map(|_| ());
        }
        let keys = self.tree(&bucket, &format!("{key}/")).await?;
        self.delete_keys(&bucket, &keys).await
    }

    async fn copy(&self, from_bucket: &str, from: &str, to_bucket: &str, to: &str) -> Result<(), S3Error> {
        let headers = [("x-amz-copy-source", shared::copy_source(from_bucket, from))];
        let answer = self.text("PUT", Some(to_bucket), to, &[], None, &headers).await?;
        match shared::copy_failure(&answer, from) {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Rename the object `from` or, with `dir`, the folder `from/` (each
    /// object under it), never both (see `remove`).
    async fn rename(&self, from: &str, to: &str, dir: bool) -> Result<(), S3Error> {
        let (fb, fk, tb, tk) = shared::check_rename(from, to)?;
        let mut moved = Vec::new();
        if !dir {
            if self.head(&fb, &fk).await?.is_some() {
                self.copy(&fb, &fk, &tb, &tk).await?;
                moved.push(fk.clone());
            }
        } else {
            let prefix = format!("{fk}/");
            for k in self.tree(&fb, &prefix).await? {
                let dest = format!("{tk}/{}", &k[prefix.len()..]);
                self.copy(&fb, &k, &tb, &dest).await?;
                moved.push(k);
            }
        }
        if moved.is_empty() {
            return Err(S3Error::NotFound(format!("{from} does not exist")));
        }
        self.delete_keys(&fb, &moved).await
    }

    async fn download(&self, path: &str, progress: Option<&Function>) -> Result<Vec<u8>, S3Error> {
        let (bucket, key) = split(path);
        let bucket = need_bucket(bucket, "Downloading")?;
        let head = self.head(&bucket, &key).await?.ok_or_else(|| S3Error::NotFound(format!("{path} does not exist")))?;
        let total = head.size;
        if total > MAX_DOWNLOAD {
            return Err(S3Error::Other(format!("{path} is larger than {} MiB, too large to download in the browser; use the app", MAX_DOWNLOAD / (1024 * 1024))));
        }
        // Every range from the very object measured: If-Match on its ETag (a
        // replaced object then fails with 412 instead of mixing two). No
        // versionId: that would need s3:GetObjectVersion as well.
        let changed = || S3Error::Other(format!("{path} changed while it was downloading; download it again"));
        let tell = |done: u64| {
            if let Some(f) = progress {
                let _ = f.call2(&JsValue::NULL, &JsValue::from_f64(done as f64), &JsValue::from_f64(total as f64));
            }
        };
        tell(0);
        let mut out = Vec::with_capacity(total as usize);
        while (out.len() as u64) < total || (total == 0 && out.is_empty()) {
            if total == 0 {
                break;
            }
            let start = out.len() as u64;
            let end = (start + RANGE).min(total) - 1;
            let mut headers = vec![("range", format!("bytes={start}-{end}"))];
            if let Some(etag) = &head.etag {
                headers.push(("if-match", etag.clone()));
            }
            let r = match self.send("GET", Some(&bucket), &key, &[], None, &headers).await {
                Ok(r) => r,
                Err(e) if e.to_string().contains("412 Precondition Failed") => return Err(changed()),
                Err(e) => return Err(e),
            };
            if let (Some(want), Some(got)) = (&head.etag, r.header("etag")) {
                if got != want {
                    return Err(changed());
                }
            }
            if r.status == 200 {
                // The whole object (a store without ranges).
                out = r.body;
                break;
            }
            if content_range(r.header("content-range")) != Some((start, start + r.body.len() as u64 - 1, total)) || r.body.is_empty() {
                return Err(S3Error::Other(format!("{path}: the store did not send bytes {start}-{end} of {total} as asked")));
            }
            out.extend_from_slice(&r.body);
            tell(out.len() as u64);
        }
        if out.len() as u64 != total {
            return Err(S3Error::Other(format!("{path}: expected {total} bytes, received {}", out.len())));
        }
        tell(total);
        Ok(out)
    }

    async fn upload(&self, path: &str, data: &[u8], progress: Option<&Function>) -> Result<(), S3Error> {
        let (bucket, key) = split(path);
        let bucket = need_bucket(bucket, "Uploading")?;
        if key.is_empty() {
            return Err(S3Error::Other("Files go inside a bucket, not beside the buckets".into()));
        }
        let total = data.len() as f64;
        let tell = |done: usize| {
            if let Some(f) = progress {
                let _ = f.call2(&JsValue::NULL, &JsValue::from_f64(done as f64), &JsValue::from_f64(total));
            }
        };
        tell(0);
        if data.len() <= SINGLE_PUT_MAX {
            self.put(&bucket, &key, data).await?;
            tell(data.len());
            return Ok(());
        }
        let started = self.text("POST", Some(&bucket), &key, &q(&[("uploads", "")]), None, &[]).await?;
        let upload_id = super::xml::text(&started, "UploadId")
            .filter(|u| !u.is_empty())
            .ok_or_else(|| S3Error::Other("The store did not start a multipart upload".into()))?;
        let result = async {
            let mut parts = Vec::new();
            let mut sent = 0;
            for (i, chunk) in data.chunks(PART_SIZE).enumerate() {
                let number = i as u32 + 1;
                let query = q(&[("partNumber", &number.to_string()), ("uploadId", &upload_id)]);
                let r = self.send("PUT", Some(&bucket), &key, &query, Some(chunk), &[]).await?;
                parts.push((number, r.header("etag").unwrap_or_default().to_string()));
                sent += chunk.len();
                tell(sent);
            }
            let body = shared::complete_body(&parts);
            let answer = self.text("POST", Some(&bucket), &key, &q(&[("uploadId", &upload_id)]), Some(body.as_bytes()), &[]).await?;
            if answer.contains("<Error>") {
                return Err(S3Error::Other(format!("The store did not finish the upload: {}", super::xml::text(&answer, "Message").unwrap_or_default())));
            }
            Ok(())
        }
        .await;
        if result.is_err() {
            let _ = self.send("DELETE", Some(&bucket), &key, &q(&[("uploadId", &upload_id)]), None, &[]).await;
        }
        result
    }

    /// A link anyone can download `path` with for `expires` seconds.
    fn presign(&self, path: &str, expires: u32) -> Result<String, S3Error> {
        let (bucket, key) = split(path);
        let bucket = need_bucket(bucket, "A link")?;
        if key.is_empty() {
            return Err(S3Error::Other("A link is for a file, not a bucket".into()));
        }
        let (host, target) = self.addr.target(Some(&bucket), &key);
        let region = self.region();
        let creds = sign::Credentials { access_key: &self.access_key, secret_key: &self.secret_key, region: &region };
        let query = sign::presigned_query(&creds, &host, &target, expires.clamp(1, 604_800), &amz_date());
        Ok(format!("{}://{host}{target}?{query}", self.addr.scheme))
    }
}

/// One S3 store, its keys checked.
#[wasm_bindgen]
pub struct WebS3(Rc<Conn>);

#[wasm_bindgen]
impl WebS3 {
    /// Connect to the store described by `session` (JSON: host, port, http,
    /// region, pathStyle, bucket, accessKey, secretKey, trusted) and check
    /// the keys. `opener` gives a new connection: `(host?) =>
    /// Promise<WebTcp>`, to the session's host unless another is named (a
    /// virtual-hosted bucket's). `secret` typed in now wins over the saved one.
    pub fn connect(session: String, opener: Function, secret: Option<String>) -> Promise {
        future_to_promise(async move {
            let session: Session = serde_json::from_str(&session).map_err(js_err)?;
            let secret_key = secret.filter(|s| !s.is_empty()).unwrap_or_else(|| session.secret_key.clone());
            if secret_key.is_empty() {
                return Err(js_err(SECRET_NEEDED));
            }
            if session.access_key.trim().is_empty() {
                return Err(err(S3Error::Login("The access key and secret key are both needed".into())));
            }
            let addr = Address::new(&session.host, session.port, session.http, session.path_style);
            let region = session.region.clone().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).unwrap_or_else(|| shared::region_of(&addr.host_lower));
            let conn = Conn {
                addr,
                port: session.port,
                opener,
                plain: session.http,
                trusted: session.trusted.clone(),
                servers: RefCell::new(HashMap::new()),
                region: RefCell::new(region),
                access_key: session.access_key.trim().to_string(),
                secret_key,
                bucket: session.bucket.clone().map(|b| b.trim().to_string()).filter(|b| !b.is_empty()),
            };
            conn.check().await.map_err(err)?;
            Ok(WebS3(Rc::new(conn)).into())
        })
    }

    /// Where the browser opens: `.` is the session's bucket, or the list of
    /// buckets; any other path is itself.
    pub fn realpath(&self, path: String) -> Promise {
        let home = self.0.home();
        future_to_promise(async move { Ok(JsValue::from_str(if path == "." || path.is_empty() { &home } else { &path })) })
    }

    /// A folder's entries: buckets at `/`, else folders and objects.
    pub fn list(&self, path: String) -> Promise {
        let conn = self.0.clone();
        future_to_promise(async move {
            let list = conn.list(&path).await.map_err(err)?;
            let text = serde_json::to_string(&list).map_err(js_err)?;
            js_sys::JSON::parse(&text)
        })
    }

    /// Nothing here is a link to a folder.
    #[wasm_bindgen(js_name = isDir)]
    pub fn is_dir(&self, _path: String) -> Promise {
        future_to_promise(async { Ok(JsValue::FALSE) })
    }

    /// An object's bytes; `onProgress(done, total)` as they come.
    pub fn download(&self, path: String, on_progress: Option<Function>) -> Promise {
        let conn = self.0.clone();
        future_to_promise(async move {
            let data = conn.download(&path, on_progress.as_ref()).await.map_err(err)?;
            Ok(Uint8Array::from(&data[..]).into())
        })
    }

    /// Store `data` as `path`; large files go up in parts.
    pub fn upload(&self, path: String, data: Vec<u8>, on_progress: Option<Function>) -> Promise {
        let conn = self.0.clone();
        future_to_promise(async move {
            conn.upload(&path, &data, on_progress.as_ref()).await.map_err(err)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// A bucket at the root, else a folder (an empty `key/` object).
    pub fn mkdir(&self, path: String) -> Promise {
        let conn = self.0.clone();
        future_to_promise(async move {
            conn.mkdir(&path).await.map_err(err)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// An object; a folder and all below it; or, at the root, an empty bucket.
    pub fn remove(&self, path: String, dir: bool) -> Promise {
        let conn = self.0.clone();
        future_to_promise(async move {
            conn.remove(&path, dir).await.map_err(err)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Rename or move an object, or with `dir` a folder (copied, then the
    /// old deleted).
    pub fn rename(&self, from: String, to: String, dir: bool) -> Promise {
        let conn = self.0.clone();
        future_to_promise(async move {
            conn.rename(&from, &to, dir).await.map_err(err)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// A link that downloads `path` without keys for `expires` seconds.
    pub fn presign(&self, path: String, expires: u32) -> Result<String, JsValue> {
        self.0.presign(&path, expires).map_err(err)
    }

    /// Drop the open connections.
    pub fn close(&self) -> Promise {
        for s in self.0.servers.borrow().values() {
            s.close();
        }
        future_to_promise(async { Ok(JsValue::UNDEFINED) })
    }
}

#[cfg(test)]
mod tests {
    use super::content_range;

    #[test]
    fn reads_content_range() {
        assert_eq!(content_range(Some("bytes 0-99/1000")), Some((0, 99, 1000)));
        assert_eq!(content_range(Some("bytes */1000")), None);
        assert_eq!(content_range(None), None);
    }
}
