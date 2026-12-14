//! VeNCrypt in the app: the RFB steps of [`super::vencrypt`] around a TLS
//! connection whose certificate is checked as for FTPS and web sessions:
//! one the system trusts, or one whose fingerprint the session trusts (see
//! `crate::ftp::tls`).

use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

use super::apple::Prelude;
use super::vencrypt::{after_tls, before_tls};
use super::Security;

/// Why VeNCrypt failed: a certificate nobody trusts yet (its fingerprint),
/// or anything else (the message).
#[derive(Debug)]
pub(super) enum Error {
    Untrusted(String),
    Other(String),
}

impl From<String> for Error {
    fn from(m: String) -> Self {
        Self::Other(m)
    }
}

/// Do the RFB handshake as far as the desktop over `tcp`, inside TLS from
/// VeNCrypt on. Returns the TLS stream, what vnc-rs is to be shown first
/// (see [`super::apple::Shim`]) and how the connection is protected.
pub(super) async fn negotiate(
    mut tcp: TcpStream,
    tls: &crate::ftp::tls::Tls,
    username: &str,
    password: &str,
) -> Result<(TlsStream<TcpStream>, Prelude, Security), Error> {
    let subtype = before_tls(&mut tcp, !username.is_empty()).await?;
    let mut stream = match tls.connector.connect(tls.name.clone(), tcp).await {
        Ok(s) => s,
        Err(e) => {
            return Err(match tls.refused() {
                Some(fp) => Error::Untrusted(fp),
                None => Error::Other(format!("TLS with the VNC server failed: {e}")),
            });
        }
    };
    let protected = Security::vencrypt(stream.get_ref().1);
    let prelude = after_tls(&mut stream, subtype, username, password).await?;
    Ok((stream, prelude, protected))
}

#[cfg(test)]
#[path = "vencrypt_tls_tests.rs"]
mod tests;
