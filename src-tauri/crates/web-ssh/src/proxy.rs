//! A proxy step of a route in the browser: on a byte connection already
//! made to a SOCKS5, SOCKS4 or HTTP proxy (through the Link agent, or
//! through an SSH hop), ask it for a connection to the next host. Speaks the
//! same as the app's `src-tauri/src/route` (SOCKS5 with or without a user
//! name and password, SOCKS4/4a, HTTP CONNECT with Basic login).

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};

use base64::Engine as _;
use js_sys::Promise;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;
use zeroize::Zeroizing;

use crate::js_err;
use crate::tcp::WebTcp;

fn bad(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn refused(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionRefused, message.into())
}

/// `host:port`, with brackets around an IPv6 address.
fn host_port(host: &str, port: u16) -> String {
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// Ask the proxy on `s` for `host:port`. `kind` is the app's proxy type:
/// `socks5`, `socks4` or `http`. After this, `s` carries the connection to
/// `host:port`.
pub(crate) async fn through<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    kind: &str,
    user: Option<&str>,
    password: Option<&str>,
    host: &str,
    port: u16,
) -> io::Result<()> {
    let user = user.filter(|u| !u.is_empty());
    match kind.to_ascii_lowercase().as_str() {
        "socks5" => socks5(s, user.zip(password), host, port).await,
        "socks4" => socks4(s, user, host, port).await,
        "http" => http_connect(s, user.zip(password), host, port).await,
        other => Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unknown proxy type: {other}"))),
    }
}

/// The address part of a SOCKS5 request: an IP as it is, else the name.
fn socks5_address(host: &str, port: u16) -> io::Result<Vec<u8>> {
    let host = host.trim_matches(['[', ']']);
    let mut out = Vec::new();
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        out.push(1);
        out.extend_from_slice(&ip.octets());
    } else if let Ok(ip) = host.parse::<Ipv6Addr>() {
        out.push(4);
        out.extend_from_slice(&ip.octets());
    } else {
        let name = host.as_bytes();
        let len = u8::try_from(name.len()).map_err(|_| bad("host name too long for SOCKS5"))?;
        out.push(3);
        out.push(len);
        out.extend_from_slice(name);
    }
    out.extend_from_slice(&port.to_be_bytes());
    Ok(out)
}

/// RFC 1928, CONNECT; RFC 1929 for a user name and password.
async fn socks5<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S, login: Option<(&str, &str)>, host: &str, port: u16) -> io::Result<()> {
    // No login, and user name/password when there is one.
    let greeting: &[u8] = if login.is_some() { &[5, 2, 0, 2] } else { &[5, 1, 0] };
    s.write_all(greeting).await?;
    s.flush().await?;
    let mut choice = [0u8; 2];
    s.read_exact(&mut choice).await?;
    if choice[0] != 5 {
        return Err(bad("not a SOCKS5 proxy"));
    }
    match (choice[1], login) {
        (0, _) => {}
        (2, Some((user, password))) => {
            let len = |v: &str| u8::try_from(v.len()).map_err(|_| bad("SOCKS5 user name or password too long"));
            let mut msg = Zeroizing::new(vec![1, len(user)?]);
            msg.extend_from_slice(user.as_bytes());
            msg.push(len(password)?);
            msg.extend_from_slice(password.as_bytes());
            s.write_all(&msg).await?;
            s.flush().await?;
            let mut status = [0u8; 2];
            s.read_exact(&mut status).await?;
            if status[1] != 0 {
                return Err(refused("the SOCKS5 proxy refused the user name or password"));
            }
        }
        (2, None) | (0xff, None) => return Err(refused("the SOCKS5 proxy wants a user name and password")),
        (0xff, Some(_)) => return Err(refused("the SOCKS5 proxy accepts none of the offered logins")),
        (other, _) => return Err(bad(format!("the SOCKS5 proxy chose an unknown login ({other})"))),
    }

    let mut request = vec![5, 1, 0];
    request.extend_from_slice(&socks5_address(host, port)?);
    s.write_all(&request).await?;
    s.flush().await?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).await?;
    if head[0] != 5 {
        return Err(bad("not a SOCKS5 proxy"));
    }
    if head[1] != 0 {
        let why = match head[1] {
            1 => "general failure",
            2 => "not allowed by its rules",
            3 => "network unreachable",
            4 => "host unreachable",
            5 => "connection refused",
            6 => "TTL expired",
            7 => "command not supported",
            8 => "address type not supported",
            _ => "unknown error",
        };
        return Err(refused(format!("the SOCKS5 proxy could not reach {}: {why}", host_port(host, port))));
    }
    // The bound address, which nobody needs, then the connection is ready.
    let skip = match head[3] {
        1 => 4,
        4 => 16,
        3 => usize::from(s.read_u8().await?),
        _ => return Err(bad("the SOCKS5 proxy sent an unknown address type")),
    };
    let mut rest = vec![0u8; skip + 2];
    s.read_exact(&mut rest).await?;
    Ok(())
}

/// SOCKS4, or SOCKS4a for a host name (the proxy looks it up).
async fn socks4<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S, user: Option<&str>, host: &str, port: u16) -> io::Result<()> {
    let mut request = vec![4, 1];
    request.extend_from_slice(&port.to_be_bytes());
    let ip = host.parse::<Ipv4Addr>().ok();
    match ip {
        Some(ip) => request.extend_from_slice(&ip.octets()),
        None if host.contains(':') => return Err(bad("SOCKS4 cannot reach IPv6 addresses")),
        None => request.extend_from_slice(&[0, 0, 0, 1]),
    }
    request.extend_from_slice(user.unwrap_or("").as_bytes());
    request.push(0);
    if ip.is_none() {
        request.extend_from_slice(host.as_bytes());
        request.push(0);
    }
    s.write_all(&request).await?;
    s.flush().await?;
    let mut answer = [0u8; 8];
    s.read_exact(&mut answer).await?;
    if answer[1] != 0x5a {
        return Err(refused(format!("the SOCKS4 proxy could not reach {} (code {})", host_port(host, port), answer[1])));
    }
    Ok(())
}

/// HTTP CONNECT. The answer is read up to its blank line and no further,
/// so nothing the server sends right after is lost.
async fn http_connect<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S, login: Option<(&str, &str)>, host: &str, port: u16) -> io::Result<()> {
    let target = host_port(host.trim_matches(['[', ']']), port);
    let mut request = Zeroizing::new(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n"));
    if let Some((user, password)) = login {
        let creds = Zeroizing::new(format!("{user}:{password}"));
        let encoded = Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(creds.as_bytes()));
        request.push_str(&format!("Proxy-Authorization: Basic {}\r\n", encoded.as_str()));
    }
    request.push_str("\r\n");
    s.write_all(request.as_bytes()).await?;
    s.flush().await?;
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return Err(bad("the HTTP proxy's answer is too long"));
        }
        let byte = s.read_u8().await.map_err(|_| io::Error::new(io::ErrorKind::UnexpectedEof, "the HTTP proxy closed the connection"))?;
        head.push(byte);
    }
    let text = String::from_utf8_lossy(&head);
    let status = text.lines().next().unwrap_or("").trim().to_string();
    if status.split_whitespace().nth(1).is_some_and(|code| code.starts_with('2')) {
        Ok(())
    } else {
        Err(refused(format!("the HTTP proxy refused: {status}")))
    }
}

#[wasm_bindgen]
impl WebTcp {
    /// Through the proxy this connection goes to (`kind` socks5, socks4 or
    /// http, with an optional login), a connection to `host:port`. `tcp`
    /// is used up; the new connection keeps what it ran through. `stop`
    /// ends a proxy that does not answer (see `stop.rs`).
    #[allow(clippy::too_many_arguments)]
    pub fn proxy(tcp: WebTcp, kind: String, username: Option<String>, password: Option<String>, host: String, port: u16, stop: Option<Promise>) -> Promise {
        let mut tcp = tcp;
        let io = tcp.io.take();
        let keep = tcp.keep.take();
        let password = password.map(Zeroizing::new);
        future_to_promise(async move {
            let mut io = io.ok_or_else(|| js_err("the connection is closed"))?;
            let asked = async {
                through(&mut io, &kind, username.as_deref(), password.as_ref().map(|p| p.as_str()), &host, port)
                    .await
                    .map_err(js_err)
            };
            crate::stop::guarded(asked, stop).await?;
            Ok(WebTcp { io: Some(io), keep, proxmox_console: false }.into())
        })
    }
}

#[cfg(test)]
#[path = "proxy_tests.rs"]
mod tests;
