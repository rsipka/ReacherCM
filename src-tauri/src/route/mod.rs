//! A session's way to its server ("Connect through"): a WireGuard tunnel,
//! SOCKS or HTTP proxies and saved SSH sessions as jump hosts, in the order
//! the user put them, each step reached through the ones before it.
//!
//! A [`Dialer`] is such a chain, ready to use. Every kind of session takes
//! what fits its client:
//! - a stream ([`Dialer::dial`]): SSH, Telnet, FTP, MQTT;
//! - a port on 127.0.0.1 that relays to one address ([`forward`]): RDP,
//!   VNC, SPICE, WinBox, Kubernetes;
//! - a SOCKS5 proxy on 127.0.0.1 ([`socks`]): web windows and the HTTP
//!   clients of BMC and S3.
//!
//! Which steps a saved session takes, and the building of a chain from
//! them, is in [`session`].

pub mod link;
pub mod session;
pub mod socks;
#[cfg(test)]
mod tests;

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::ssh::client::HeadlessConnection;
use crate::state::ProxyConfig;

/// What a route's connection is: any byte stream.
pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// A connection made through a route.
pub type Stream = Box<dyn Io>;

/// How long a proxy may take to answer its handshake.
const PROXY_TIMEOUT: Duration = Duration::from_secs(20);

/// How long a plain TCP connection may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// A chain of steps to dial through. Cheap to clone; the SSH logins it
/// holds stay open while any clone, or any stream dialed through it, lives.
#[derive(Clone)]
pub struct Dialer(Arc<Leg>);

enum Leg {
    /// Straight from this computer.
    Direct,
    /// A WireGuard profile's tunnel, which must be up.
    Wireguard(String),
    /// A proxy, reached through `before`.
    Proxy { before: Dialer, proxy: ProxyConfig },
    /// A logged in SSH server that opens the connections (direct-tcpip).
    Ssh { ssh: HeadlessConnection, name: String },
    /// A Reacher Link agent that opens the connections in its network.
    Link(crate::state::RouteLink),
}

impl std::fmt::Debug for Dialer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}

impl Dialer {
    pub(crate) fn has_agent_pin(&self) -> bool {
        match self.0.as_ref() {
            Leg::Ssh { ssh, .. } => ssh.has_agent_pin,
            Leg::Proxy { before, .. } => before.has_agent_pin(),
            Leg::Direct | Leg::Wireguard(_) | Leg::Link(_) => false,
        }
    }

    pub fn direct() -> Self {
        Self(Arc::new(Leg::Direct))
    }

    pub fn wireguard(id: impl Into<String>) -> Self {
        Self(Arc::new(Leg::Wireguard(id.into())))
    }

    /// Through `proxy`, which is reached through this.
    pub fn proxy(self, proxy: ProxyConfig) -> Self {
        Self(Arc::new(Leg::Proxy { before: self, proxy }))
    }

    /// Through an SSH login; `name` is the session's, for messages.
    pub(crate) fn ssh(ssh: HeadlessConnection, name: impl Into<String>) -> Self {
        Self(Arc::new(Leg::Ssh { ssh, name: name.into() }))
    }

    /// Through a Reacher Link agent; the first step of a route.
    pub fn link(link: crate::state::RouteLink) -> Self {
        Self(Arc::new(Leg::Link(link)))
    }

    pub fn is_direct(&self) -> bool {
        matches!(*self.0, Leg::Direct)
    }

    /// The WireGuard profile, when the whole route is that tunnel alone.
    pub fn wireguard_only(&self) -> Option<&str> {
        match &*self.0 {
            Leg::Wireguard(id) => Some(id),
            _ => None,
        }
    }

    /// The WireGuard tunnel the route starts in, if it does.
    pub fn first_wireguard(&self) -> Option<&str> {
        match &*self.0 {
            Leg::Wireguard(id) => Some(id),
            Leg::Proxy { before, .. } => before.first_wireguard(),
            Leg::Direct | Leg::Ssh { .. } | Leg::Link(_) => None,
        }
    }

    /// Keeps the WireGuard tunnel the route starts in on while the result
    /// lives, for a session that leaves its connections idle in between
    /// (an SSH login keeps its own connection open, so needs none).
    pub async fn hold(&self) -> Option<crate::wireguard::manager::Hold> {
        crate::wireguard::manager::hold(self.first_wireguard()?).await
    }

    /// The steps for the log: "WireGuard x → SOCKS5 proxy p:1080 → SSH s".
    /// No credentials.
    pub fn describe(&self) -> String {
        match &*self.0 {
            Leg::Direct => "direct".into(),
            Leg::Wireguard(id) => format!("WireGuard {id}"),
            Leg::Proxy { before, proxy } => {
                let this = format!("{} proxy {}", proxy.proxy_type.to_uppercase(), host_port(&proxy.host, proxy.port));
                if before.is_direct() { this } else { format!("{} → {this}", before.describe()) }
            }
            Leg::Ssh { name, .. } => format!("SSH {name}"),
            Leg::Link(l) => format!("Reacher Link {}", if l.name.is_empty() { &l.agent } else { &l.name }),
        }
    }

    /// A connection to `host:port` through the whole chain.
    pub fn dial<'a>(&'a self, host: &'a str, port: u16) -> Pin<Box<dyn Future<Output = io::Result<Stream>> + Send + 'a>> {
        Box::pin(async move {
            match &*self.0 {
                Leg::Direct => {
                    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::TcpStream::connect((host, port)))
                        .await
                        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, format!("{} did not answer", host_port(host, port))))??;
                    let _ = tcp.set_nodelay(true);
                    Ok(Box::new(tcp) as Stream)
                }
                Leg::Wireguard(id) => Ok(Box::new(crate::wireguard::dial(id, host, port).await?) as Stream),
                Leg::Proxy { before, proxy } => {
                    let to_proxy = before.dial(&proxy.host, proxy.port).await.map_err(|e| {
                        io::Error::new(e.kind(), format!("Proxy {}: {e}", host_port(&proxy.host, proxy.port)))
                    })?;
                    tokio::time::timeout(PROXY_TIMEOUT, through_proxy(to_proxy, proxy, host, port))
                        .await
                        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, format!("Proxy {} did not answer", host_port(&proxy.host, proxy.port))))?
                }
                Leg::Ssh { ssh, name } => {
                    let channel = {
                        let handle = ssh.handle.lock().await;
                        handle.channel_open_direct_tcpip(host, port as u32, "127.0.0.1", 0).await
                    }
                    .map_err(|e| {
                        io::Error::new(io::ErrorKind::ConnectionRefused, format!("SSH {name} could not open a connection to {}: {e}", host_port(host, port)))
                    })?;
                    // The stream keeps the login open: the channel ends with it.
                    Ok(Box::new(Kept { inner: Box::new(channel.into_stream()), _keep: self.clone() }) as Stream)
                }
                Leg::Link(l) => {
                    let name = if l.name.is_empty() { l.agent.as_str() } else { l.name.as_str() };
                    link::dial(&l.server, &l.agent, name, host, port).await
                }
            }
        })
    }
}

/// `host:port`, with brackets around an IPv6 address.
pub(crate) fn host_port(host: &str, port: u16) -> String {
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// Ask `proxy`, on a connection already made to it, for one to `host:port`.
pub(crate) async fn through_proxy(s: Stream, proxy: &ProxyConfig, host: &str, port: u16) -> io::Result<Stream> {
    let fail = |e: tokio_socks::Error| io::Error::other(format!("{} proxy: {e}", proxy.proxy_type.to_uppercase()));
    let user = proxy.username.as_deref().filter(|u| !u.is_empty());
    match proxy.proxy_type.to_ascii_lowercase().as_str() {
        "socks5" => {
            let s = match (user, proxy.password.as_deref()) {
                (Some(u), Some(p)) => tokio_socks::tcp::Socks5Stream::connect_with_password_and_socket(s, (host, port), u, p).await,
                _ => tokio_socks::tcp::Socks5Stream::connect_with_socket(s, (host, port)).await,
            }
            .map_err(fail)?;
            Ok(Box::new(s))
        }
        "socks4" => {
            let s = match user {
                Some(u) => tokio_socks::tcp::Socks4Stream::connect_with_userid_and_socket(s, (host, port), u).await,
                None => tokio_socks::tcp::Socks4Stream::connect_with_socket(s, (host, port)).await,
            }
            .map_err(fail)?;
            Ok(Box::new(s))
        }
        "http" => http_connect(s, proxy, host, port).await,
        other => Err(io::Error::new(io::ErrorKind::InvalidInput, format!("Unknown proxy type: {other}"))),
    }
}

/// HTTP CONNECT. The answer is read up to its blank line and no further,
/// so nothing the server sends right after is lost.
async fn http_connect(mut s: Stream, proxy: &ProxyConfig, host: &str, port: u16) -> io::Result<Stream> {
    let target = host_port(host, port);
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let (Some(u), Some(p)) = (proxy.username.as_deref().filter(|u| !u.is_empty()), proxy.password.as_deref()) {
        let creds = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, format!("{u}:{p}"));
        req.push_str(&format!("Proxy-Authorization: Basic {creds}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).await?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "HTTP proxy: answer too long"));
        }
        if s.read(&mut byte).await? == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "HTTP proxy closed the connection"));
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head);
    let status = text.lines().next().unwrap_or("").trim().to_string();
    let ok = status.split_whitespace().nth(1).is_some_and(|code| code.starts_with('2'));
    if ok {
        Ok(s)
    } else {
        Err(io::Error::new(io::ErrorKind::ConnectionRefused, format!("HTTP proxy refused: {status}")))
    }
}

/// A stream that keeps its route's logins open while it lives.
struct Kept {
    inner: Stream,
    _keep: Dialer,
}

impl AsyncRead for Kept {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Kept {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// What an open connection keeps for its route (a local port, a SOCKS
/// proxy): cloned with the connect parameters that carry it, released with
/// the last clone.
#[derive(Clone)]
pub struct Held(#[allow(dead_code, reason = "only kept, never read")] Arc<dyn std::any::Any + Send + Sync>);

impl Held {
    pub fn new<T: Send + Sync + 'static>(t: T) -> Self {
        Self(Arc::new(t))
    }
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

/// A port on 127.0.0.1 that relays every connection to `host:port` through
/// `route`. Dropping it closes the port; a WireGuard tunnel's own forward
/// (the route is that tunnel alone) stays with the tunnel, as before.
pub(crate) async fn forward(route: &Dialer, host: &str, port: u16) -> io::Result<crate::db::conn::Forward> {
    if let Some(wg) = route.wireguard_only() {
        return crate::wireguard::forward(wg, host, port).await.map(crate::db::conn::Forward::borrowed);
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let local = listener.local_addr()?.port();
    let dialer = route.clone();
    let target = host.to_string();
    let task = tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let dialer = dialer.clone();
            let target = target.clone();
            tokio::spawn(async move {
                let _ = client.set_nodelay(true);
                match dialer.dial(&target, port).await {
                    Ok(mut remote) => {
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut remote).await;
                    }
                    Err(e) => tracing::warn!("Forward to {} through {} failed: {e}", host_port(&target, port), dialer.describe()),
                }
            });
        }
    });
    tracing::info!("Forwarding 127.0.0.1:{local} to {} through {}", host_port(host, port), route.describe());
    Ok(crate::db::conn::Forward::routed(local, task, route.clone()))
}

/// A SOCKS5 proxy on 127.0.0.1 (no login, CONNECT only) whose connections
/// go through a route. While it lives, the WireGuard tunnel the route
/// starts in stays on; dropping it closes the port.
pub struct Socks {
    pub port: u16,
    task: Option<JoinHandle<()>>,
    _hold: Option<crate::wireguard::manager::Hold>,
}

impl Drop for Socks {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

pub async fn socks(route: &Dialer) -> io::Result<Socks> {
    if let Some(wg) = route.wireguard_only() {
        let port = crate::wireguard::socks(wg).await?;
        return Ok(Socks { port, task: None, _hold: route.hold().await });
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let local = listener.local_addr()?.port();
    let dialer = route.clone();
    let task = tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let dialer = dialer.clone();
            tokio::spawn(async move {
                let result = socks::serve(client, |host, port| {
                    let dialer = dialer.clone();
                    async move { dialer.dial(&host, port).await }
                })
                .await;
                if let Err(e) = result {
                    tracing::debug!("SOCKS connection through {} ended: {e}", dialer.describe());
                }
            });
        }
    });
    tracing::info!("SOCKS proxy on 127.0.0.1:{local} through {}", route.describe());
    Ok(Socks { port: local, task: Some(task), _hold: route.hold().await })
}
