//! A Proxmox console's websocket (`vncwebsocket`) in the web app, as the
//! app's `src-tauri/src/proxmox/ws.rs` opens it: the console login's
//! cookie, the "binary" subprotocol, kept alive with a ping (VNC) or
//! termproxy's own `2`.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::client::{Client, ProxmoxError, Ticket};
use crate::https::encode;
use crate::socket::{self, OpenError};
use crate::tcp::Keep;
use crate::timer::timeout;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keepalive {
    Ping,
    Termproxy,
}

/// The console's stream, and what it runs through.
pub struct WsLink {
    pub(crate) link: socket::WsLink,
    pub(crate) keep: Keep,
}

pub async fn open(client: &Client, login: &Ticket, path: &str, port: u16, ticket: &str, keepalive: Keepalive) -> Result<WsLink, ProxmoxError> {
    if !super::client::valid_path(path) || !path.ends_with("/vncwebsocket") {
        return Err(ProxmoxError::Other(format!("Not a console path: {path}")));
    }
    let target = format!("{path}?port={port}&vncticket={}", encode(ticket));
    let headers = [("Cookie", client.cookie(login)), ("Sec-WebSocket-Protocol", "binary".to_string())];
    let keepalive = match keepalive {
        Keepalive::Ping => socket::Keepalive::Ping,
        Keepalive::Termproxy => socket::Keepalive::Message(b"2".to_vec()),
    };
    let (link, keep) = socket::open(&client.https, &target, &headers, keepalive).await.map_err(|e| match e {
        OpenError::Https(crate::https::HttpsError::UntrustedCert(fp)) => ProxmoxError::UntrustedCert(fp),
        OpenError::Https(e) => ProxmoxError::Other(e.to_string()),
        OpenError::Status(401) => ProxmoxError::Login("The console login was refused".into()),
        OpenError::Status(code) => ProxmoxError::Status { code, message: "The console could not be opened".into() },
        OpenError::Other(m) => ProxmoxError::Other(format!("Console: {m}")),
    })?;
    Ok(WsLink { link, keep })
}

/// termproxy's login on its own socket: `user:ticket` and a newline, which
/// it answers with `OK`.
pub async fn termproxy_login(link: &mut WsLink, user: &str, ticket: &str) -> Result<(), ProxmoxError> {
    link.link
        .write_all(format!("{user}:{ticket}\n").as_bytes())
        .await
        .map_err(|e| ProxmoxError::Other(format!("Console: {e}")))?;
    let mut ok = [0u8; 2];
    timeout(LOGIN_TIMEOUT, link.link.read_exact(&mut ok))
        .await
        .ok_or_else(|| ProxmoxError::Other("The console did not answer in time".into()))?
        .map_err(|_| ProxmoxError::Login("The console refused the login".into()))?;
    if &ok != b"OK" {
        return Err(ProxmoxError::Login("The console refused the login".into()));
    }
    Ok(())
}

/// What the terminal types, as termproxy takes it: `0:<length>:<bytes>`.
pub fn term_input(data: &[u8]) -> Vec<u8> {
    let mut out = format!("0:{}:", data.len()).into_bytes();
    out.extend_from_slice(data);
    out
}

/// A new terminal size, as termproxy takes it: `1:<cols>:<rows>:`.
pub fn term_resize(cols: u16, rows: u16) -> Vec<u8> {
    format!("1:{cols}:{rows}:").into_bytes()
}
