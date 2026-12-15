//! MQTT sessions in the web app: the app's MQTT 3.1.1 packets
//! (`src-tauri/src/mqtt/codec.rs`, built in) over a connection through the
//! session's route, with TLS (certificate pinning, a client certificate)
//! and WebSocket transports as in the app. What arrives goes to the page
//! in batches, as the app's `mqtt-event-<id>` events, so the app's MQTT
//! page runs unchanged.

#[path = "../../../src/mqtt/codec.rs"]
#[allow(dead_code)]
mod codec;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use futures::channel::{mpsc, oneshot};
use futures::{SinkExt, StreamExt};
use js_sys::{Function, Promise};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{future_to_promise, spawn_local};

use codec::{Connect, Incoming, Publish};

use crate::https::open_from;
use crate::js_err;
use crate::tcp::{BoxIo, Keep};
use crate::timer::{now_ms, sleep, timeout};

const UNTRUSTED_CERT: &str = "MQTT_UNTRUSTED_CERT:";
const LOGIN_REFUSED: &str = "MQTT_LOGIN_REFUSED:";
const PASSWORD_NEEDED: &str = "MQTT_PASSWORD_NEEDED";

/// How long reaching the broker, TLS and its CONNACK may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a publish, subscribe or unsubscribe waits for its answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);
/// How often what arrived is handed to the page.
const BATCH_EVERY: Duration = Duration::from_millis(150);
/// A batch is handed over early at this many messages.
const BATCH_MAX: usize = 500;
/// The most of one payload the page gets; the size says how much more.
const PAYLOAD_SHOWN: usize = 256 * 1024;

/// The session as the page hands it over.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    host: String,
    port: u16,
    #[serde(default)]
    transport: Option<String>,
    #[serde(default)]
    ws_path: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    keep_alive: Option<u16>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    subscriptions: Vec<String>,
    #[serde(default)]
    client_cert: Option<String>,
    #[serde(default)]
    client_key: Option<String>,
    #[serde(default)]
    trusted: Vec<String>,
}

impl Drop for Session {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.password);
        if let Some(k) = &mut self.client_key {
            zeroize::Zeroize::zeroize(k);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transport {
    Tcp,
    Tls,
    Ws,
    Wss,
}

impl Transport {
    /// As the app reads it (`mqtt::Transport::parse`).
    fn parse(s: Option<&str>) -> Transport {
        match s.map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("tls") | Some("mqtts") | Some("ssl") => Transport::Tls,
            Some("ws") => Transport::Ws,
            Some("wss") => Transport::Wss,
            _ => Transport::Tcp,
        }
    }

    fn secure(self) -> bool {
        matches!(self, Transport::Tls | Transport::Wss)
    }
}

enum MqttError {
    UntrustedCert(String),
    LoginRefused(String),
    Other(String),
}

/// One message, as the app hands it to its page.
#[derive(Serialize)]
struct Received {
    topic: String,
    /// Base64, at most [`PAYLOAD_SHOWN`] bytes of it.
    payload: String,
    size: usize,
    qos: u8,
    retain: bool,
    time: i64,
}

/// What the connection tells the page (the app's `mqtt::Event`).
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Event {
    Messages { messages: Vec<Received> },
    Closed { error: Option<String> },
}

fn emit(on_event: &Function, event: &Event) {
    if let Ok(text) = serde_json::to_string(event) {
        if let Ok(value) = js_sys::JSON::parse(&text) {
            let _ = on_event.call1(&JsValue::NULL, &value);
        }
    }
}

enum Link {
    Raw(BoxIo),
    Ws(WebSocketStream<BoxIo>),
}

impl Link {
    /// More bytes onto `buf`; false once the connection closed. Safe to
    /// cancel: nothing is taken until it returns.
    async fn read(&mut self, buf: &mut Vec<u8>) -> Result<bool, String> {
        match self {
            Link::Raw(r) => {
                let mut chunk = [0u8; 16 * 1024];
                let n = r.read(&mut chunk).await.map_err(|e| format!("The connection failed: {e}"))?;
                buf.extend_from_slice(&chunk[..n]);
                Ok(n > 0)
            }
            Link::Ws(ws) => loop {
                match ws.next().await {
                    Some(Ok(Message::Binary(b))) => {
                        buf.extend_from_slice(&b);
                        return Ok(true);
                    }
                    Some(Ok(Message::Close(_))) | None => return Ok(false),
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => return Err(format!("The connection failed: {e}")),
                }
            },
        }
    }

    async fn send(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        let r = match self {
            Link::Raw(w) => async {
                w.write_all(&bytes).await?;
                w.flush().await
            }
            .await
            .map_err(|e| e.to_string()),
            Link::Ws(w) => w.send(Message::binary(bytes)).await.map_err(|e| e.to_string()),
        };
        r.map_err(|e| format!("The connection failed: {e}"))
    }

    async fn close(&mut self) {
        let _ = match self {
            Link::Raw(w) => w.shutdown().await.map_err(|e| e.to_string()),
            Link::Ws(w) => w.close(None).await.map_err(|e| e.to_string()),
        };
    }
}

/// A key and certificate chain from PEM text.
fn client_auth(cert: &str, key: &str) -> Result<crate::ftp::tls::ClientAuth, MqttError> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(cert.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|e| MqttError::Other(format!("The client certificate is not PEM: {e}")))?;
    if chain.is_empty() {
        return Err(MqttError::Other("The client certificate field holds no certificate".into()));
    }
    let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|e| MqttError::Other(format!("The client key is not a PEM private key: {e}")))?;
    Ok((chain, key))
}

/// Reach the broker through the route, then TLS, then a WebSocket.
async fn open_link(s: &Session, transport: Transport, opener: &Function) -> Result<(Link, Keep), MqttError> {
    let host = s.host.trim().trim_matches(['[', ']']).to_string();
    let (io, keep) = open_from(opener, None).await.map_err(|e| MqttError::Other(format!("{}:{}: {e}", s.host, s.port)))?;
    let stream: BoxIo = if transport.secure() {
        let auth = match (s.client_cert.as_deref().map(str::trim), s.client_key.as_deref().map(str::trim)) {
            (Some(c), Some(k)) if !c.is_empty() && !k.is_empty() => Some(client_auth(c, k)?),
            _ => None,
        };
        let (config, refused) = crate::ftp::tls::pinning_config_with(&s.trusted, auth).map_err(MqttError::Other)?;
        let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|e| MqttError::Other(format!("{host}: not a host name TLS can check ({e})")))?;
        let tls = tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, io).await.map_err(|e| match refused.lock().ok().and_then(|mut r| r.take()) {
            Some(fp) => MqttError::UntrustedCert(fp),
            None => MqttError::Other(format!("TLS failed: {e}")),
        })?;
        Box::new(tls)
    } else {
        io
    };
    match transport {
        Transport::Tcp | Transport::Tls => Ok((Link::Raw(stream), keep)),
        Transport::Ws | Transport::Wss => {
            let scheme = if transport == Transport::Wss { "wss" } else { "ws" };
            let authority = if host.contains(':') { format!("[{host}]") } else { host.clone() };
            let path = s.ws_path.clone().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).unwrap_or_else(|| "/mqtt".into());
            let path = if path.starts_with('/') { path } else { format!("/{path}") };
            let url = format!("{scheme}://{authority}:{}{path}", s.port);
            let mut req = url.as_str().into_client_request().map_err(|e| MqttError::Other(format!("{url}: {e}")))?;
            req.headers_mut().insert("Sec-WebSocket-Protocol", "mqtt".parse().expect("static header"));
            let (ws, _) = tokio_tungstenite::client_async(req, stream).await.map_err(|e| match e {
                tokio_tungstenite::tungstenite::Error::Http(r) => MqttError::Other(format!("The WebSocket was refused ({})", r.status())),
                other => MqttError::Other(format!("WebSocket: {other}")),
            })?;
            Ok((Link::Ws(ws), keep))
        }
    }
}

enum Command {
    Publish { publish: Publish, reply: oneshot::Sender<Result<(), String>> },
    Subscribe { filters: Vec<(String, u8)>, reply: oneshot::Sender<Result<Vec<u8>, String>> },
    Unsubscribe { filters: Vec<String>, reply: oneshot::Sender<Result<(), String>> },
    Close,
}

/// A client ID for a connect: `reachercm-` and eight random hex digits.
fn random_client_id() -> String {
    let n: u32 = rand::random();
    format!("reachercm-{n:08x}")
}

/// Connect and log in; then the connection runs on its own.
async fn connect(s: Session, opener: Function, on_event: Function) -> Result<(WebMqtt, String, Vec<String>), MqttError> {
    let transport = Transport::parse(s.transport.as_deref());
    let client_id = s.client_id.clone().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).unwrap_or_else(random_client_id);
    let keep_alive = s.keep_alive.filter(|k| *k > 0).unwrap_or(60);
    let filters: Vec<String> = {
        let list: Vec<String> = s.subscriptions.iter().map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).collect();
        if list.is_empty() { vec!["#".into()] } else { list }
    };
    let username = s.username.trim().to_string();
    let work = async {
        let (mut link, keep) = open_link(&s, transport, &opener).await?;
        let hello = codec::connect(&Connect {
            client_id: client_id.clone(),
            keep_alive,
            clean_session: true,
            username: Some(username.clone()).filter(|u| !u.is_empty()),
            password: Some(s.password.clone()).filter(|p| !p.is_empty() && !username.is_empty()),
        })
        .map_err(MqttError::Other)?;
        link.send(hello).await.map_err(MqttError::Other)?;
        let mut buf = Vec::new();
        loop {
            match codec::decode(&mut buf).map_err(|e| MqttError::Other(e.to_string()))? {
                Some(Incoming::ConnAck { code: 0, .. }) => return Ok((link, keep, buf)),
                Some(Incoming::ConnAck { code, .. }) => {
                    let why = format!("The broker refused the connection: {}", codec::connack_reason(code));
                    return Err(if code == 4 || code == 5 { MqttError::LoginRefused(why) } else { MqttError::Other(why) });
                }
                Some(_) => return Err(MqttError::Other("The broker did not answer the login".into())),
                None => {
                    if !link.read(&mut buf).await.map_err(MqttError::Other)? {
                        return Err(MqttError::Other("The broker closed the connection (is this an MQTT port, and the right transport?)".into()));
                    }
                }
            }
        }
    };
    let (mut link, keep, mut buf) = match timeout(CONNECT_TIMEOUT, work).await {
        Some(r) => r?,
        None => return Err(MqttError::Other(format!("{}:{} did not answer in time", s.host, s.port))),
    };

    let (commands, inbox) = mpsc::unbounded();
    let first: Vec<(String, u8)> = filters.iter().map(|f| (f.clone(), 1)).collect();
    spawn_local(async move {
        let _keep = keep;
        let mut run = Run::new(keep_alive);
        let error = match run.subscribe_first(&mut link, first).await {
            Ok(()) => run.run(&mut link, &mut buf, inbox, &on_event).await.err(),
            Err(e) => Some(e),
        };
        run.flush(&on_event);
        link.close().await;
        emit(&on_event, &Event::Closed { error });
    });
    Ok((WebMqtt { commands }, client_id, filters))
}

/// A connection's state while it runs.
struct Run {
    keep_alive_ms: f64,
    next_pkid: u16,
    last_sent: f64,
    ping_sent: Option<f64>,
    batch: Vec<Received>,
    publishes: HashMap<u16, oneshot::Sender<Result<(), String>>>,
    /// QoS 2 messages shown and acknowledged (PUBREC) whose PUBREL has not
    /// come yet: a resent PUBLISH with one of these ids is the same message.
    received_qos2: HashSet<u16>,
    subscribes: HashMap<u16, oneshot::Sender<Result<Vec<u8>, String>>>,
    unsubscribes: HashMap<u16, oneshot::Sender<Result<(), String>>>,
}

impl Run {
    fn new(keep_alive: u16) -> Self {
        Run {
            keep_alive_ms: f64::from(keep_alive.max(5)) * 1000.0,
            next_pkid: 0,
            last_sent: now_ms(),
            ping_sent: None,
            batch: Vec::new(),
            publishes: HashMap::new(),
            received_qos2: HashSet::new(),
            subscribes: HashMap::new(),
            unsubscribes: HashMap::new(),
        }
    }

    fn pkid(&mut self) -> u16 {
        self.next_pkid = self.next_pkid.wrapping_add(1).max(1);
        self.next_pkid
    }

    async fn send(&mut self, link: &mut Link, bytes: Vec<u8>) -> Result<(), String> {
        self.last_sent = now_ms();
        link.send(bytes).await
    }

    async fn subscribe_first(&mut self, link: &mut Link, filters: Vec<(String, u8)>) -> Result<(), String> {
        let filters: Vec<(String, u8)> = filters.into_iter().filter(|(f, _)| codec::valid_filter(f)).collect();
        if filters.is_empty() {
            return Ok(());
        }
        let id = self.pkid();
        let bytes = codec::subscribe(id, &filters)?;
        self.send(link, bytes).await
    }

    fn flush(&mut self, on_event: &Function) {
        if !self.batch.is_empty() {
            emit(on_event, &Event::Messages { messages: std::mem::take(&mut self.batch) });
        }
    }

    async fn run(&mut self, link: &mut Link, buf: &mut Vec<u8>, mut inbox: mpsc::UnboundedReceiver<Command>, on_event: &Function) -> Result<(), String> {
        let mut batch_tick = Box::pin(sleep(BATCH_EVERY));
        let mut ping_tick = Box::pin(sleep(Duration::from_secs(1)));
        loop {
            // What is already read first.
            while let Some(packet) = codec::decode(buf).map_err(|e| e.to_string())? {
                self.incoming(link, packet).await?;
                if self.batch.len() >= BATCH_MAX {
                    self.flush(on_event);
                }
            }
            enum Step {
                Read(Result<bool, String>),
                Cmd(Option<Command>),
                Batch,
                Ping,
            }
            let step = {
                let read = link.read(buf);
                tokio::pin!(read);
                tokio::select! {
                    more = &mut read => Step::Read(more),
                    cmd = inbox.next() => Step::Cmd(cmd),
                    _ = &mut batch_tick => Step::Batch,
                    _ = &mut ping_tick => Step::Ping,
                }
            };
            match step {
                Step::Read(more) => {
                    if !more? {
                        return Err("The broker closed the connection".into());
                    }
                }
                Step::Cmd(None) | Step::Cmd(Some(Command::Close)) => {
                    let _ = self.send(link, codec::disconnect()).await;
                    return Ok(());
                }
                Step::Cmd(Some(cmd)) => self.command(link, cmd).await?,
                Step::Batch => {
                    self.flush(on_event);
                    batch_tick = Box::pin(sleep(BATCH_EVERY));
                }
                Step::Ping => {
                    let now = now_ms();
                    if let Some(at) = self.ping_sent {
                        if now - at > self.keep_alive_ms {
                            return Err("The broker stopped answering".into());
                        }
                    } else if now - self.last_sent >= self.keep_alive_ms / 2.0 {
                        self.ping_sent = Some(now);
                        self.send(link, codec::pingreq()).await?;
                    }
                    ping_tick = Box::pin(sleep(Duration::from_secs(1)));
                }
            }
        }
    }

    async fn command(&mut self, link: &mut Link, cmd: Command) -> Result<(), String> {
        match cmd {
            Command::Publish { mut publish, reply } => {
                if publish.qos > 0 {
                    publish.pkid = self.pkid();
                }
                let bytes = match codec::publish(&publish) {
                    Ok(b) => b,
                    Err(e) => {
                        let _ = reply.send(Err(e));
                        return Ok(());
                    }
                };
                self.send(link, bytes).await?;
                if publish.qos == 0 {
                    let _ = reply.send(Ok(()));
                } else {
                    self.publishes.insert(publish.pkid, reply);
                }
            }
            Command::Subscribe { filters, reply } => {
                let id = self.pkid();
                match codec::subscribe(id, &filters) {
                    Ok(bytes) => {
                        self.send(link, bytes).await?;
                        self.subscribes.insert(id, reply);
                    }
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                }
            }
            Command::Unsubscribe { filters, reply } => {
                let id = self.pkid();
                match codec::unsubscribe(id, &filters) {
                    Ok(bytes) => {
                        self.send(link, bytes).await?;
                        self.unsubscribes.insert(id, reply);
                    }
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                }
            }
            Command::Close => {}
        }
        Ok(())
    }

    async fn incoming(&mut self, link: &mut Link, packet: Incoming) -> Result<(), String> {
        match packet {
            Incoming::Publish(p) => {
                match p.qos {
                    1 => self.send(link, codec::ack(codec::PUBACK, p.pkid)).await?,
                    2 => {
                        self.send(link, codec::ack(codec::PUBREC, p.pkid)).await?;
                        // Shown once: a resend before PUBREL is a duplicate.
                        if !self.received_qos2.insert(p.pkid) {
                            return Ok(());
                        }
                    }
                    _ => {}
                }
                let shown = &p.payload[..p.payload.len().min(PAYLOAD_SHOWN)];
                self.batch.push(Received {
                    payload: base64::engine::general_purpose::STANDARD.encode(shown),
                    size: p.payload.len(),
                    topic: p.topic,
                    qos: p.qos,
                    retain: p.retain,
                    time: now_ms() as i64,
                });
            }
            Incoming::PubRel(id) => {
                self.received_qos2.remove(&id);
                self.send(link, codec::ack(codec::PUBCOMP, id)).await?
            }
            Incoming::PubAck(id) | Incoming::PubComp(id) => {
                if let Some(r) = self.publishes.remove(&id) {
                    let _ = r.send(Ok(()));
                }
            }
            Incoming::PubRec(id) => self.send(link, codec::ack(codec::PUBREL, id)).await?,
            Incoming::SubAck { pkid, codes } => {
                if let Some(r) = self.subscribes.remove(&pkid) {
                    let _ = r.send(Ok(codes));
                }
            }
            Incoming::UnsubAck(id) => {
                if let Some(r) = self.unsubscribes.remove(&id) {
                    let _ = r.send(Ok(()));
                }
            }
            Incoming::PingResp => self.ping_sent = None,
            Incoming::ConnAck { .. } => return Err("The broker sent a second CONNACK".into()),
        }
        Ok(())
    }
}

/// One open MQTT session.
#[wasm_bindgen]
pub struct WebMqtt {
    commands: mpsc::UnboundedSender<Command>,
}

const CLOSED: &str = "The MQTT session is closed; reconnect it";

async fn ask<T>(commands: mpsc::UnboundedSender<Command>, make: impl FnOnce(oneshot::Sender<Result<T, String>>) -> Command) -> Result<T, JsValue> {
    let (tx, rx) = oneshot::channel();
    commands.unbounded_send(make(tx)).map_err(|_| js_err(CLOSED))?;
    match timeout(ANSWER_TIMEOUT, rx).await {
        Some(Ok(r)) => r.map_err(js_err),
        Some(Err(_)) => Err(js_err(CLOSED)),
        None => Err(js_err("The broker did not answer in time")),
    }
}

#[wasm_bindgen]
impl WebMqtt {
    /// Connect to the broker described by `session` (JSON: host, port,
    /// transport, wsPath, clientId, keepAlive, username, password,
    /// subscriptions, clientCert, clientKey, trusted) through `opener`
    /// (`() => Promise<WebTcp>`). `onEvent` hears the app's MQTT events
    /// (`{type:'messages',messages}` / `{type:'closed',error}`). Resolves to
    /// `{ mqtt, clientId, filters }`; fails with the app's codes.
    pub fn connect(session: String, opener: Function, on_event: Function, password: Option<String>) -> Promise {
        future_to_promise(async move {
            let mut s: Session = serde_json::from_str(&session).map_err(js_err)?;
            let typed = password.as_ref().is_some_and(|p| !p.is_empty());
            if let Some(p) = password.filter(|p| !p.is_empty()) {
                s.password = p;
            }
            let no_password = s.password.is_empty();
            let (mqtt, client_id, filters) = connect(s, opener, on_event).await.map_err(|e| {
                js_err(match e {
                    MqttError::UntrustedCert(fp) => format!("{UNTRUSTED_CERT}{fp}"),
                    MqttError::LoginRefused(_) if !typed && no_password => PASSWORD_NEEDED.into(),
                    MqttError::LoginRefused(m) => format!("{LOGIN_REFUSED}{m}"),
                    MqttError::Other(m) => m,
                })
            })?;
            let out = js_sys::Object::new();
            let _ = js_sys::Reflect::set(&out, &"mqtt".into(), &mqtt.into());
            let _ = js_sys::Reflect::set(&out, &"clientId".into(), &client_id.into());
            let list = js_sys::Array::new();
            for f in filters {
                list.push(&f.into());
            }
            let _ = js_sys::Reflect::set(&out, &"filters".into(), &list);
            Ok(out.into())
        })
    }

    /// Publish `payload` (base64) to a topic.
    pub fn publish(&self, topic: String, payload: String, qos: u8, retain: bool) -> Promise {
        let commands = self.commands.clone();
        future_to_promise(async move {
            if !codec::valid_topic(&topic) {
                return Err(js_err("A topic to publish to has no + or #"));
            }
            if qos > 2 {
                return Err(js_err("QoS is 0, 1 or 2"));
            }
            let payload = base64::engine::general_purpose::STANDARD.decode(payload.trim()).map_err(|e| js_err(format!("Not base64: {e}")))?;
            let publish = Publish { topic, payload, qos, retain, dup: false, pkid: 0 };
            ask(commands, |reply| Command::Publish { publish, reply }).await?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Subscribe; the QoS granted per filter (128: refused).
    pub fn subscribe(&self, filters: Vec<String>, qos: u8) -> Promise {
        let commands = self.commands.clone();
        future_to_promise(async move {
            if filters.is_empty() {
                return Ok(js_sys::Array::new().into());
            }
            if let Some(bad) = filters.iter().find(|f| !codec::valid_filter(f)) {
                return Err(js_err(format!("Not a valid topic filter: {bad}")));
            }
            let filters = filters.into_iter().map(|f| (f, qos.min(2))).collect();
            let codes = ask(commands, |reply| Command::Subscribe { filters, reply }).await?;
            let out = js_sys::Array::new();
            for c in codes {
                out.push(&JsValue::from(c));
            }
            Ok(out.into())
        })
    }

    pub fn unsubscribe(&self, filters: Vec<String>) -> Promise {
        let commands = self.commands.clone();
        future_to_promise(async move {
            if filters.is_empty() {
                return Ok(JsValue::UNDEFINED);
            }
            ask(commands, |reply| Command::Unsubscribe { filters, reply }).await?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// End the session (a DISCONNECT, then the connection closes).
    pub fn close(&self) {
        let _ = self.commands.unbounded_send(Command::Close);
    }
}
