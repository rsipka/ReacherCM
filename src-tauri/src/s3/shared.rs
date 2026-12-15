//! The network-free part of S3 sessions: addresses, paths, error answers
//! and the XML that goes back and forth. The app's client (`super`) and the
//! web app's (`src-tauri/crates/web-ssh/src/s3.rs`, which builds this file
//! in) both use it, so they read and name things the same way.

use super::{sign, xml};

#[derive(Debug)]
pub enum S3Error {
    /// The store's certificate is trusted by neither the system nor the
    /// session: its fingerprint.
    UntrustedCert(String),
    /// The store refused the keys.
    Login(String),
    /// Not there (404).
    NotFound(String),
    Cancelled,
    Other(String),
}

impl std::fmt::Display for S3Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            S3Error::UntrustedCert(fp) => write!(f, "The store's certificate is not trusted ({fp})"),
            S3Error::Cancelled => f.write_str("Transfer cancelled"),
            S3Error::Login(m) | S3Error::NotFound(m) | S3Error::Other(m) => f.write_str(m),
        }
    }
}

/// The region a store's host name says (`s3.<region>.amazonaws.com`, …),
/// else `us-east-1`.
pub fn region_of(host: &str) -> String {
    let labels: Vec<&str> = host.split('.').collect();
    if host.ends_with(".r2.cloudflarestorage.com") {
        return "auto".into();
    }
    if labels.len() >= 4 && labels[0] == "s3" && labels[1] != "dualstack" {
        return labels[1].to_string();
    }
    if labels.len() >= 4 && labels[0] == "s3" && labels[1] == "dualstack" {
        return labels[2].to_string();
    }
    if labels.len() >= 3 && labels[0].starts_with("s3-") {
        return labels[0]["s3-".len()..].to_string();
    }
    "us-east-1".into()
}

/// The `/`-encoded path of a key, with `.` and `..` segments escaped so no
/// URL handling folds them away.
pub fn encode_key(key: &str) -> String {
    key.split('/')
        .map(|seg| if seg == "." || seg == ".." { seg.replace('.', "%2E") } else { sign::encode(seg, false) })
        .collect::<Vec<_>>()
        .join("/")
}

/// `/bucket/a/b` as its bucket and key; the root has neither.
pub fn split(path: &str) -> (Option<String>, String) {
    let p = path.trim_matches('/');
    if p.is_empty() {
        return (None, String::new());
    }
    match p.split_once('/') {
        Some((b, k)) => (Some(b.to_string()), k.trim_end_matches('/').to_string()),
        None => (Some(p.to_string()), String::new()),
    }
}

pub fn valid_bucket(b: &str) -> bool {
    (3..=63).contains(&b.len()) && b.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.') && !b.starts_with(['-', '.'])
}

/// Web addresses fold `.` and `..` (even written %2E), so such a key would
/// reach another object: refused.
pub fn check_key(key: &str) -> Result<(), S3Error> {
    if key.split('/').any(|s| s == "." || s == "..") {
        return Err(S3Error::Other(format!("Names \".\" and \"..\" cannot be used in S3 here: {key}")));
    }
    Ok(())
}

/// The `<Code>` and `<Message>` of an S3 error answer.
pub fn error_parts(body: &str) -> (String, String) {
    (xml::text(body, "Code").unwrap_or_default(), xml::text(body, "Message").unwrap_or_default())
}

/// A store that names another region for the bucket: that region, to sign
/// the request for once more.
pub fn other_region(code: &str, body: &str, current: &str) -> Option<String> {
    if !matches!(code, "AuthorizationHeaderMalformed" | "PermanentRedirect" | "IllegalLocationConstraintException") {
        return None;
    }
    xml::text(body, "Region").filter(|r| !r.is_empty() && r != current)
}

/// Where a store is and how its buckets are addressed.
pub struct Address {
    pub scheme: &'static str,
    /// `host[:port]`, as requests name it.
    pub authority: String,
    pub host_lower: String,
    pub path_style: Option<bool>,
}

impl Address {
    pub fn new(host: &str, port: u16, http: bool, path_style: Option<bool>) -> Self {
        let host = host.trim().trim_end_matches('/');
        let host = host.strip_prefix("https://").or_else(|| host.strip_prefix("http://")).unwrap_or(host).to_ascii_lowercase();
        let scheme = if http { "http" } else { "https" };
        let default_port = if http { 80 } else { 443 };
        let bracketed = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.clone() };
        let authority = if port == 0 || port == default_port { bracketed } else { format!("{bracketed}:{port}") };
        Address { scheme, authority, host_lower: host, path_style }
    }

    pub fn virtual_host(&self, bucket: &str) -> bool {
        match self.path_style {
            Some(path) => !path,
            None => self.host_lower.ends_with(".amazonaws.com") && !bucket.contains('.'),
        }
    }

    /// The Host a request is signed for and its encoded path.
    pub fn target(&self, bucket: Option<&str>, key: &str) -> (String, String) {
        match bucket {
            None => (self.authority.clone(), "/".into()),
            Some(b) if self.virtual_host(b) => (format!("{b}.{}", self.authority), format!("/{}", encode_key(key))),
            Some(b) if key.is_empty() => (self.authority.clone(), format!("/{}", sign::encode(b, false))),
            Some(b) => (self.authority.clone(), format!("/{}/{}", sign::encode(b, false), encode_key(key))),
        }
    }

    /// An error answer, said plainly.
    pub fn explain(&self, status: u16, code: &str, message: &str, bucket: Option<&str>, key: &str, region: &str) -> S3Error {
        let what = match bucket {
            Some(b) if key.is_empty() => b.to_string(),
            Some(b) => format!("{b}/{key}"),
            None => self.authority.clone(),
        };
        let status_text = status_text(status);
        match code {
            "InvalidAccessKeyId" => S3Error::Login("The store does not know that access key".into()),
            "SignatureDoesNotMatch" => S3Error::Login("The secret key is wrong".into()),
            "RequestTimeTooSkewed" => S3Error::Other("This computer's clock is too far off for the store".into()),
            "NoSuchBucket" => S3Error::NotFound(format!("The bucket {} does not exist", bucket.unwrap_or_default())),
            "NoSuchKey" => S3Error::NotFound(format!("{what} does not exist")),
            "AccessDenied" | "AllAccessDisabled" => S3Error::Other(format!("Access denied to {what}{}", if message.is_empty() { String::new() } else { format!(": {message}") })),
            "BucketNotEmpty" => S3Error::Other(format!("The bucket {what} is not empty")),
            "AuthorizationHeaderMalformed" | "PermanentRedirect" => S3Error::Other(format!("The bucket is in another region than {region}: set its region")),
            _ if status == 404 => S3Error::NotFound(format!("{what} does not exist")),
            _ if status == 403 && code.is_empty() => S3Error::Other(format!("Access denied to {what}")),
            "" => S3Error::Other(format!("The store answered {status_text} for {what}")),
            other => S3Error::Other(format!("The store answered {status_text} ({other}{}) for {what}", if message.is_empty() { String::new() } else { format!(": {message}") })),
        }
    }
}

/// A status as `403 Forbidden`.
fn status_text(status: u16) -> String {
    let reason = match status {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        411 => "Length Required",
        412 => "Precondition Failed",
        416 => "Range Not Satisfiable",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    };
    if reason.is_empty() { status.to_string() } else { format!("{status} {reason}") }
}

/// A listing's `LastModified` / `CreationDate`, as seconds since 1970.
pub fn modified(text: Option<String>) -> u64 {
    text.and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok()).map(|d| d.timestamp().max(0) as u64).unwrap_or(0)
}

/// One page of keys (key, size, modified) and folders under a prefix.
pub struct Page {
    pub objects: Vec<(String, u64, u64)>,
    pub prefixes: Vec<String>,
    pub next: Option<String>,
}

/// The query of a ListObjectsV2 page; `delimiter` `/` for one level, none
/// for everything below.
pub fn list_query(prefix: &str, delimiter: bool, token: Option<&str>) -> Vec<(String, String)> {
    let mut query: Vec<(String, String)> = vec![("list-type".into(), "2".into()), ("encoding-type".into(), "url".into()), ("prefix".into(), prefix.into())];
    if delimiter {
        query.push(("delimiter".into(), "/".into()));
    }
    if let Some(t) = token {
        query.push(("continuation-token".into(), t.into()));
    }
    query
}

/// A ListObjectsV2 answer.
pub fn parse_page(body: &str) -> Page {
    let url = xml::text(body, "EncodingType").is_some_and(|e| e.eq_ignore_ascii_case("url"));
    let decode = |s: String| if url { xml::url_decode(&s) } else { s };
    let objects = xml::blocks(body, "Contents")
        .into_iter()
        .filter_map(|c| Some((decode(xml::text(c, "Key")?), xml::text(c, "Size").and_then(|s| s.parse().ok()).unwrap_or(0), modified(xml::text(c, "LastModified")))))
        .collect();
    let prefixes = xml::blocks(body, "CommonPrefixes").into_iter().filter_map(|c| xml::text(c, "Prefix").map(decode)).collect();
    let truncated = xml::text(body, "IsTruncated").is_some_and(|t| t == "true");
    let next = if truncated { xml::text(body, "NextContinuationToken").filter(|t| !t.is_empty()) } else { None };
    Page { objects, prefixes, next }
}

/// A ListBuckets answer: each bucket's name and when it was made.
pub fn parse_buckets(body: &str) -> Vec<(String, u64)> {
    xml::blocks(body, "Bucket")
        .into_iter()
        .filter_map(|b| Some((xml::text(b, "Name")?, modified(xml::text(b, "CreationDate")))))
        .collect()
}

/// The body of a CreateBucket outside `us-east-1` (which takes none).
pub fn create_bucket_body(region: &str) -> Option<String> {
    (region != "us-east-1").then(|| {
        format!(
            "<CreateBucketConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><LocationConstraint>{}</LocationConstraint></CreateBucketConfiguration>",
            xml::escape(region)
        )
    })
}

/// The body of a DeleteObjects of up to a thousand keys.
pub fn delete_body(keys: &[String]) -> String {
    let mut body = String::from("<Delete xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Quiet>true</Quiet>");
    for k in keys {
        body.push_str(&format!("<Object><Key>{}</Key></Object>", xml::escape(k)));
    }
    body.push_str("</Delete>");
    body
}

/// The first key a DeleteObjects answer says it could not delete.
pub fn delete_failure(answer: &str) -> Option<S3Error> {
    let err = xml::blocks(answer, "Error").into_iter().next()?;
    let key = xml::text(err, "Key").unwrap_or_default();
    let msg = xml::text(err, "Message").or_else(|| xml::text(err, "Code")).unwrap_or_default();
    Some(S3Error::Other(format!("Could not delete {key}: {msg}")))
}

/// The `x-amz-copy-source` of an object.
pub fn copy_source(bucket: &str, key: &str) -> String {
    format!("/{}/{}", sign::encode(bucket, false), encode_key(key))
}

/// A copy can fail after its 200.
pub fn copy_failure(answer: &str, from: &str) -> Option<S3Error> {
    answer.contains("<Error>").then(|| {
        let (code, msg) = error_parts(answer);
        S3Error::Other(format!("Could not copy {from}: {code} {msg}"))
    })
}

/// The body that finishes a multipart upload of these (number, ETag) parts.
pub fn complete_body(parts: &[(u32, String)]) -> String {
    let mut body = String::from("<CompleteMultipartUpload xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">");
    for (n, etag) in parts {
        body.push_str(&format!("<Part><PartNumber>{n}</PartNumber><ETag>{}</ETag></Part>", xml::escape(etag)));
    }
    body.push_str("</CompleteMultipartUpload>");
    body
}

/// A rename's check: no bucket renames, no folder into itself.
pub fn check_rename(from: &str, to: &str) -> Result<(String, String, String, String), S3Error> {
    let (fb, fk) = split(from);
    let (tb, tk) = split(to);
    let need = |b: Option<String>| b.ok_or_else(|| S3Error::Other("Renaming needs a bucket: open one first".into()));
    let (fb, tb) = (need(fb)?, need(tb)?);
    if fk.is_empty() || tk.is_empty() {
        return Err(S3Error::Other("A bucket cannot be renamed".into()));
    }
    if fb == tb && (tk == fk || tk.starts_with(&format!("{fk}/"))) {
        return Err(S3Error::Other("A folder cannot be moved into itself".into()));
    }
    Ok((fb, fk, tb, tk))
}

/// The bucket of a path, or why one is needed.
pub fn need_bucket(bucket: Option<String>, what: &str) -> Result<String, S3Error> {
    bucket.ok_or_else(|| S3Error::Other(format!("{what} needs a bucket: open one first")))
}

/// The name a folder's listing shows for a key or prefix under `prefix`.
pub fn name_under<'a>(prefix: &str, full: &'a str) -> &'a str {
    full[prefix.len().min(full.len())..].trim_end_matches('/')
}
