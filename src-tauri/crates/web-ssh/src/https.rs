//! HTTPS in the web app: HTTP/1.1 over rustls, over a byte connection the
//! page opens (through a Reacher Link agent, or through SSH jump hosts).
//! What Proxmox, server management (Redfish) and later sessions talk.
//!
//! Certificates are checked as in the app (`src-tauri/src/ftp/tls.rs`,
//! built in here): one the public roots trust, or one whose SHA-256
//! fingerprint the session (or this browser) trusts. Any other fails the
//! connect before a byte of the request is sent, with its fingerprint, so
//! the page can ask about it.
//!
//! Connections are kept open between requests (a few at once), because
//! each new one costs a pass, the agent's TLS and the server's TLS.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use js_sys::{Function, Promise};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::tcp::{BoxIo, Keep, WebTcp};
use crate::timer::{now_ms, timeout};

pub(crate) type Tls = tokio_rustls::client::TlsStream<BoxIo>;
type Conn = BufReader<Tls>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// A connection unused for longer is not used again (servers close them).
const IDLE_MS: f64 = 4_000.0;
/// Connections at once to one server.
const PARALLEL: usize = 4;
/// The largest answer read.
const MAX_BODY: usize = 64 << 20;
const MAX_HEAD: usize = 64 << 10;

#[derive(Debug)]
pub(crate) enum HttpsError {
    /// A certificate nothing trusts: its fingerprint (`AB:CD:..`).
    UntrustedCert(String),
    Timeout,
    Other(String),
}

impl std::fmt::Display for HttpsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpsError::UntrustedCert(fp) => write!(f, "Untrusted certificate {fp}"),
            HttpsError::Timeout => f.write_str("The server did not answer in time"),
            HttpsError::Other(m) => f.write_str(m),
        }
    }
}

pub(crate) struct Request {
    pub method: &'static str,
    /// Path and query.
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

#[derive(Debug)]
pub(crate) struct Response {
    pub status: u16,
    /// The status line's reason, as the server wrote it.
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The body as JSON; nothing (or not JSON): null.
    pub fn json(&self) -> serde_json::Value {
        if self.body.iter().all(u8::is_ascii_whitespace) {
            return serde_json::Value::Null;
        }
        serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

struct Idle {
    conn: Conn,
    keep: Keep,
    at: f64,
}

/// One HTTPS server, reached through connections the page opens.
pub(crate) struct Https {
    /// The host as the certificate names it (no brackets).
    host: String,
    port: u16,
    /// `() => Promise<WebTcp>`: a new byte connection to the server.
    opener: Function,
    trusted: Vec<String>,
    idle: RefCell<Vec<Idle>>,
    slots: tokio::sync::Semaphore,
}

/// `host:port` for a URL or a Host header: an IPv6 address in brackets.
pub(crate) fn authority(host: &str, port: u16) -> String {
    let h = host.trim().trim_matches(['[', ']']);
    if h.contains(':') { format!("[{h}]:{port}") } else { format!("{h}:{port}") }
}

impl Https {
    pub fn new(host: &str, port: u16, opener: Function, trusted: Vec<String>) -> Self {
        Self {
            host: host.trim().trim_matches(['[', ']']).to_string(),
            port,
            opener,
            trusted,
            idle: RefCell::new(Vec::new()),
            slots: tokio::sync::Semaphore::new(PARALLEL),
        }
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn authority(&self) -> String {
        authority(&self.host, self.port)
    }

    /// A new byte connection from the page.
    async fn open_tcp(&self) -> Result<(BoxIo, Keep), HttpsError> {
        let promise: Promise = self
            .opener
            .call0(&JsValue::NULL)
            .map_err(|e| HttpsError::Other(js_message(&e)))?
            .dyn_into()
            .map_err(|_| HttpsError::Other("the page gave no connection".into()))?;
        let value = JsFuture::from(promise).await.map_err(|e| HttpsError::Other(js_message(&e)))?;
        let mut tcp = <WebTcp as wasm_bindgen::convert::TryFromJsValue>::try_from_js_value(value)
            .map_err(|_| HttpsError::Other("the page gave no connection".into()))?;
        let io = tcp.io.take().ok_or_else(|| HttpsError::Other("the connection is closed".into()))?;
        Ok((io, tcp.keep.take()))
    }

    /// A new TLS connection, its certificate checked.
    pub async fn dial(&self) -> Result<(Tls, Keep), HttpsError> {
        let work = async {
            let (io, keep) = self.open_tcp().await?;
            let (config, refused) = crate::ftp::tls::pinning_config(&self.trusted).map_err(HttpsError::Other)?;
            let name = rustls::pki_types::ServerName::try_from(self.host.clone())
                .map_err(|e| HttpsError::Other(format!("{}: {e}", self.host)))?;
            let tls = tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, io).await.map_err(|e| {
                match refused.lock().ok().and_then(|mut r| r.take()) {
                    Some(fp) => HttpsError::UntrustedCert(fp),
                    None => HttpsError::Other(format!("TLS: {e}")),
                }
            })?;
            Ok((tls, keep))
        };
        timeout(CONNECT_TIMEOUT, work).await.unwrap_or(Err(HttpsError::Timeout))
    }

    fn take_idle(&self) -> Option<Idle> {
        let now = now_ms();
        let mut idle = self.idle.borrow_mut();
        idle.retain(|i| now - i.at < IDLE_MS);
        idle.pop()
    }

    /// Send one request; `limit` is how long the answer may take.
    ///
    /// Only a read (GET, HEAD) is ever sent twice: when an idle connection
    /// the server already closed gives nothing back, it goes once more on a
    /// new one. Anything else may have been carried out by then (a power
    /// action, a reset), so it goes on a new connection of its own, and a
    /// request that got no answer says the outcome is unknown.
    pub async fn send(&self, req: &Request, limit: Duration) -> Result<Response, HttpsError> {
        let _slot = self.slots.acquire().await.map_err(|_| HttpsError::Other("closed".into()))?;
        let authority = self.authority();
        let safe = is_safe(req.method);
        let unknown = || HttpsError::Other(NO_REPLY.into());
        for _ in 0..2 {
            let idle = if safe { self.take_idle() } else { None };
            let (mut conn, keep, reused) = match idle {
                Some(i) => (i.conn, i.keep, true),
                None => {
                    let (tls, keep) = self.dial().await?;
                    (BufReader::new(tls), keep, false)
                }
            };
            match timeout(limit, exchange(&mut conn, &authority, req)).await {
                None if safe => return Err(HttpsError::Timeout),
                None => return Err(unknown()),
                Some(Ok((response, reusable))) => {
                    if reusable {
                        self.idle.borrow_mut().push(Idle { conn, keep, at: now_ms() });
                    }
                    return Ok(response);
                }
                Some(Err(Exchange::Stale)) if reused => continue,
                Some(Err(Exchange::Stale)) if safe => return Err(HttpsError::Other("the server closed the connection".into())),
                Some(Err(Exchange::Stale)) => return Err(unknown()),
                Some(Err(Exchange::Failed(m))) => return Err(HttpsError::Other(m)),
            }
        }
        Err(HttpsError::Other("the server closed the connection".into()))
    }

    /// Drop the open connections.
    pub fn close(&self) {
        self.idle.borrow_mut().clear();
    }
}

/// A request that changes something was sent and nothing came back.
pub(crate) const NO_REPLY: &str =
    "The request was sent but no answer came back, so it may or may not have been carried out. Check before trying again.";

/// Reads only: sending one twice changes nothing.
pub(crate) fn is_safe(method: &str) -> bool {
    matches!(method, "GET" | "HEAD")
}

pub(crate) fn js_message(e: &JsValue) -> String {
    if let Some(err) = e.dyn_ref::<js_sys::Error>() {
        return String::from(err.message());
    }
    e.as_string().unwrap_or_else(|| "the connection failed".into())
}

#[derive(Debug)]
pub(crate) enum Exchange {
    /// Nothing came back: the connection was closed before the request.
    Stale,
    Failed(String),
}

fn failed(e: impl std::fmt::Display) -> Exchange {
    Exchange::Failed(e.to_string())
}

/// The request as bytes.
pub(crate) fn request_bytes(authority: &str, req: &Request) -> Vec<u8> {
    let mut head = format!("{} {} HTTP/1.1\r\nHost: {authority}\r\n", req.method, req.target);
    let has = |name: &str| req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name));
    if !has("user-agent") {
        head.push_str("User-Agent: ReacherCM-web\r\n");
    }
    if !has("accept") {
        head.push_str("Accept: application/json\r\n");
    }
    for (k, v) in &req.headers {
        // A header can never end the line it is on.
        if k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n']) {
            continue;
        }
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    match &req.body {
        Some(b) => head.push_str(&format!("Content-Length: {}\r\n", b.len())),
        None if matches!(req.method, "POST" | "PUT" | "PATCH") => head.push_str("Content-Length: 0\r\n"),
        None => {}
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    if let Some(b) = &req.body {
        out.extend_from_slice(b);
    }
    out
}

/// Write `req` and read its answer; true: the connection can be used again.
pub(crate) async fn exchange<S: AsyncBufRead + AsyncWrite + Unpin>(conn: &mut S, authority: &str, req: &Request) -> Result<(Response, bool), Exchange> {
    if conn.write_all(&request_bytes(authority, req)).await.is_err() || conn.flush().await.is_err() {
        return Err(Exchange::Stale);
    }
    let mut first = true;
    loop {
        let (status, reason, headers) = read_head(conn, first).await?;
        first = false;
        // 100 Continue and the like: the real answer follows.
        if (100..200).contains(&status) && status != 101 {
            continue;
        }
        let get = |name: &str| headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
        let mut reusable = !get("connection").is_some_and(|c| c.to_ascii_lowercase().contains("close"));
        let body = if req.method == "HEAD" || status == 204 || status == 304 {
            Vec::new()
        } else if get("transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked")) {
            read_chunked(conn).await?
        } else if let Some(len) = get("content-length") {
            let len: usize = len.trim().parse().map_err(|_| failed("bad Content-Length"))?;
            if len > MAX_BODY {
                return Err(failed("the answer is too big"));
            }
            let mut body = vec![0; len];
            conn.read_exact(&mut body).await.map_err(failed)?;
            body
        } else {
            reusable = false;
            let mut body = Vec::new();
            (&mut *conn).take(MAX_BODY as u64 + 1).read_to_end(&mut body).await.map_err(failed)?;
            if body.len() > MAX_BODY {
                return Err(failed("the answer is too big"));
            }
            body
        };
        return Ok((Response { status, reason, headers, body }, reusable));
    }
}

async fn read_head<S: AsyncBufRead + Unpin>(conn: &mut S, first: bool) -> Result<(u16, String, Vec<(String, String)>), Exchange> {
    let mut head = Vec::new();
    loop {
        let before = head.len();
        let n = conn.read_until(b'\n', &mut head).await;
        match n {
            Ok(0) | Err(_) if first && head.is_empty() => return Err(Exchange::Stale),
            Ok(0) => return Err(failed("the server closed the connection")),
            Err(e) => return Err(failed(e)),
            Ok(_) => {}
        }
        if head.len() > MAX_HEAD {
            return Err(failed("the answer's header is too big"));
        }
        let line = &head[before..];
        if (line == b"\r\n" || line == b"\n") && before > 0 {
            break;
        }
    }
    let mut parsed = [httparse::EMPTY_HEADER; 128];
    let mut res = httparse::Response::new(&mut parsed);
    match res.parse(&head) {
        Ok(httparse::Status::Complete(_)) => {}
        _ => return Err(failed("not an HTTP answer")),
    }
    let status = res.code.ok_or_else(|| failed("not an HTTP answer"))?;
    let reason = res.reason.unwrap_or_default().to_string();
    let headers = res.headers.iter().map(|h| (h.name.to_string(), String::from_utf8_lossy(h.value).trim().to_string())).collect();
    Ok((status, reason, headers))
}

async fn read_chunked<S: AsyncBufRead + Unpin>(conn: &mut S) -> Result<Vec<u8>, Exchange> {
    let mut body = Vec::new();
    loop {
        let mut line = String::new();
        conn.read_line(&mut line).await.map_err(failed)?;
        let size = line.trim().split(';').next().unwrap_or_default();
        let size = usize::from_str_radix(size.trim(), 16).map_err(|_| failed("bad chunk"))?;
        if size == 0 {
            // Trailers, then the empty line.
            loop {
                let mut t = String::new();
                if conn.read_line(&mut t).await.map_err(failed)? == 0 || t.trim().is_empty() {
                    return Ok(body);
                }
            }
        }
        if body.len() + size > MAX_BODY {
            return Err(failed("the answer is too big"));
        }
        let start = body.len();
        body.resize(start + size, 0);
        conn.read_exact(&mut body[start..]).await.map_err(failed)?;
        let mut crlf = String::new();
        conn.read_line(&mut crlf).await.map_err(failed)?;
    }
}

/// `application/x-www-form-urlencoded` / query encoding of one value.
pub(crate) fn encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
#[path = "https_tests.rs"]
mod tests;
