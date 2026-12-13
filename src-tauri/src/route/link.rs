//! Reacher Link: a connection through an agent that runs inside the target's
//! network and keeps an outbound connection to the Sync server's hub.
//!
//! 1. The signed-in Sync account asks for a pass to `host:port` through the
//!    agent. The server signs it only for a member with two-factor sign-in
//!    who may use the agent, and only for a target its rules allow.
//! 2. A WebSocket to the hub carries the pass; the hub pairs it with a
//!    connection from the agent.
//! 3. Inside it, TLS 1.3 to the agent, pinned to the agent's Ed25519 key as
//!    the server registered it: the hub only forwards ciphertext.
//! 4. The pass again, now to the agent, which checks it itself and opens
//!    the connection to the target.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{ready, Context, Poll};
use std::time::Duration;

use base64::Engine;
use futures_util::{Sink, Stream as _};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use super::{Io, Stream};

/// The name and protocol the agent's TLS answers to.
const AGENT_NAME: &str = "reacher-link-agent";
const ALPN: &[u8] = b"reacher-link/1";
/// How long the hub, the agent and the target together may take.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);
/// The DER prefix of an Ed25519 SubjectPublicKeyInfo (RFC 8410).
const ED25519_SPKI_PREFIX: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];

fn other(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}

/// A connection to `host:port` through the agent `agent`, with a pass from
/// the account signed in to the Sync server `server`.
pub(crate) async fn dial(server: &str, agent: &str, name: &str, host: &str, port: u16) -> io::Result<Stream> {
    tokio::time::timeout(OPEN_TIMEOUT, open(server, agent, host, port))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, format!("Reacher Link agent {name} did not answer in time")))?
        .map_err(|e| io::Error::new(e.kind(), format!("Reacher Link agent {name}: {e}")))
}

async fn open(server: &str, agent: &str, host: &str, port: u16) -> io::Result<Stream> {
    let pass = crate::ipc::sync_account_commands::link_pass(server, agent, host, port)
        .await
        .map_err(|key| other(refusal_text(key)))?;
    open_with(&pass, host, port).await
}

/// The hub and agent part of [`open`], with a pass already given.
async fn open_with(pass: &crate::ipc::sync_account_commands::LinkPass, host: &str, port: u16) -> io::Result<Stream> {
    let key = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(pass.agent_public_key.trim_end_matches('='))
        .ok()
        .filter(|k| k.len() == 32)
        .ok_or_else(|| other("the Sync server sent an invalid agent key"))?;
    let hub = hub_connection(&pass.hub_url, &pass.pass).await?;
    let mut tls = agent_tls(hub, &key).await?;
    tls.write_all(format!("{}\n", serde_json::json!({ "pass": pass.pass })).as_bytes()).await?;
    tls.flush().await?;
    let line = read_line(&mut tls).await?;
    #[derive(serde::Deserialize)]
    struct Answer {
        #[serde(default)]
        ok: bool,
        #[serde(default)]
        error: String,
    }
    let answer: Answer = serde_json::from_slice(&line).map_err(|_| other("the agent sent an invalid answer"))?;
    if !answer.ok {
        return Err(io::Error::new(io::ErrorKind::ConnectionRefused, agent_refusal(&answer.error, host, port)));
    }
    Ok(Box::new(tls))
}

/// Text for a refusal key from the Sync server, for logs and error dialogs
/// that show route errors as they are.
fn refusal_text(key: &str) -> String {
    match key {
        "reacher_link.error_two_factor" => "turn on two-factor sign-in or add a passkey for your Sync account to use Reacher Link".into(),
        "reacher_link.error_access" => "your Sync account may not use this agent".into(),
        "reacher_link.error_target" => "the agent's rules do not allow this address and port".into(),
        "reacher_link.error_not_linked" => "the agent is not linked yet".into(),
        "reacher_link.error_unavailable" => "the Sync server does not offer Reacher Link".into(),
        "sync_account.error_revoked" => "sign in to your Sync account again".into(),
        "sync_account.busy" => "the Sync account is busy; try again".into(),
        _ => "the Sync server could not give a pass".into(),
    }
}

fn agent_refusal(code: &str, host: &str, port: u16) -> String {
    let target = super::host_port(host, port);
    match code {
        "target_not_allowed" => format!("the agent does not allow {target}"),
        "account_not_allowed" => "the agent no longer lets your account connect".into(),
        "target_unreachable" => format!("the agent could not reach {target}"),
        "pass_rejected" => "the agent refused the pass".into(),
        _ => "the agent refused the connection".into(),
    }
}

fn hub_refusal(code: &str) -> &'static str {
    match code {
        "agent_offline" => "the agent is offline",
        "agent_busy" => "the agent is busy; try again",
        "agent_did_not_answer" => "the agent did not answer",
        "pass_rejected" | "pass_used" => "the hub refused the pass",
        _ => "the hub refused the connection",
    }
}

/// Up to the first newline; the agent's answer is one short JSON line.
async fn read_line(s: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    loop {
        let byte = s.read_u8().await.map_err(|_| other("the agent closed the connection"))?;
        if byte == b'\n' {
            return Ok(line);
        }
        if line.len() >= 8 << 10 {
            return Err(other("the agent's answer is too long"));
        }
        line.push(byte);
    }
}

/// A WebSocket to `{hub_url}/v1/connect`, carrying the pass, as a stream.
async fn hub_connection(hub_url: &str, pass: &str) -> io::Result<WsIo<Box<dyn Io>>> {
    let url = reqwest::Url::parse(&format!("{}/v1/connect", hub_url.trim_end_matches('/'))).map_err(|_| other("the Sync server sent an invalid hub address"))?;
    let secure = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => return Err(other("the Sync server sent an invalid hub address")),
    };
    let host = url.host_str().ok_or_else(|| other("the Sync server sent an invalid hub address"))?.trim_matches(['[', ']']).to_string();
    let port = url.port_or_known_default().unwrap_or(443);
    let tcp = tokio::time::timeout(Duration::from_secs(15), tokio::net::TcpStream::connect((host.as_str(), port)))
        .await
        .map_err(|_| other(format!("the hub at {} did not answer", super::host_port(&host, port))))?
        .map_err(|e| other(format!("could not reach the hub at {}: {e}", super::host_port(&host, port))))?;
    let _ = tcp.set_nodelay(true);
    let stream: Box<dyn Io> = if secure {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| other(e.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let name = ServerName::try_from(host.clone()).map_err(|_| other("the hub address is not a host name TLS can check"))?;
        let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(name, tcp)
            .await
            .map_err(|e| other(format!("TLS to the hub failed: {e}")))?;
        Box::new(tls)
    } else {
        Box::new(tcp)
    };
    let mut ws_url = url.clone();
    let _ = ws_url.set_scheme(if secure { "wss" } else { "ws" });
    let mut request = ws_url.as_str().into_client_request().map_err(|e| other(e.to_string()))?;
    request.headers_mut().insert(
        "Authorization",
        format!("Link-Pass {pass}").parse().map_err(|_| other("the Sync server sent an invalid pass"))?,
    );
    let (ws, _) = tokio_tungstenite::client_async(request, stream).await.map_err(|e| match e {
        tokio_tungstenite::tungstenite::Error::Http(response) => {
            let code = response
                .body()
                .as_deref()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok())
                .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
                .unwrap_or_default();
            other(hub_refusal(&code))
        }
        other_error => other(format!("hub connection: {other_error}")),
    })?;
    Ok(WsIo { ws, buf: Vec::new(), pos: 0 })
}

/// TLS 1.3 to the agent, which must hold `key`.
async fn agent_tls<S: AsyncRead + AsyncWrite + Unpin>(hub: S, key: &[u8]) -> io::Result<tokio_rustls::client::TlsStream<S>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| other(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedAgent { key: key.to_vec(), provider }))
        .with_no_client_auth();
    config.alpn_protocols = vec![ALPN.to_vec()];
    let name = ServerName::try_from(AGENT_NAME).expect("static name");
    tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, hub)
        .await
        .map_err(|e| other(format!("the agent's identity could not be verified ({e})")))
}

/// Accepts only a handshake signed by the agent's registered Ed25519 key
/// (the certificate must also name it). Names and dates do not matter:
/// the key is the agent's identity.
#[derive(Debug)]
struct PinnedAgent {
    key: Vec<u8>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl PinnedAgent {
    fn spki(&self) -> Vec<u8> {
        let mut spki = ED25519_SPKI_PREFIX.to_vec();
        spki.extend_from_slice(&self.key);
        spki
    }
}

pub(super) fn holds_key(cert: &[u8], spki: &[u8]) -> bool {
    cert.windows(spki.len()).any(|w| w == spki)
}

impl ServerCertVerifier for PinnedAgent {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if holds_key(end_entity.as_ref(), &self.spki()) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("not the agent's registered key".into()))
        }
    }

    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("the agent must use TLS 1.3".into()))
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        if dss.scheme != SignatureScheme::ED25519 {
            return Err(rustls::Error::General("the agent must sign with Ed25519".into()));
        }
        // Checked against the pinned key itself, not the certificate's: a
        // certificate can carry the key's bytes anywhere (an extension, a
        // name), so finding them there proves nothing on its own.
        let _ = cert;
        let spki = self.spki();
        rustls::crypto::verify_tls13_signature_with_raw_key(
            message,
            &rustls::pki_types::SubjectPublicKeyInfoDer::from(spki.as_slice()),
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
}

/// A WebSocket's binary messages as a byte stream.
pub(crate) struct WsIo<S> {
    ws: WebSocketStream<S>,
    buf: Vec<u8>,
    pos: usize,
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for WsIo<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, out: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        loop {
            if self.pos < self.buf.len() {
                let n = out.remaining().min(self.buf.len() - self.pos);
                let start = self.pos;
                out.put_slice(&self.buf[start..start + n]);
                self.pos += n;
                return Poll::Ready(Ok(()));
            }
            match ready!(Pin::new(&mut self.ws).poll_next(cx)) {
                Some(Ok(Message::Binary(data))) => {
                    self.buf = data.to_vec();
                    self.pos = 0;
                }
                Some(Ok(Message::Close(_))) | None => return Poll::Ready(Ok(())),
                Some(Ok(_)) => {}
                Some(Err(e)) => return Poll::Ready(Err(io::Error::other(e))),
            }
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for WsIo<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        ready!(Pin::new(&mut self.ws).poll_ready(cx)).map_err(io::Error::other)?;
        Pin::new(&mut self.ws).start_send(Message::Binary(data.to_vec().into())).map_err(io::Error::other)?;
        Poll::Ready(Ok(data.len()))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.ws).poll_flush(cx).map_err(io::Error::other)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.ws).poll_close(cx).map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_key_is_found_only_in_its_certificate() {
        let key = [7u8; 32];
        let mut cert = vec![0x30, 0x82, 0x01, 0x00];
        cert.extend_from_slice(&ED25519_SPKI_PREFIX);
        cert.extend_from_slice(&key);
        cert.extend_from_slice(&[0xa3, 0x00]);
        let verifier = PinnedAgent { key: key.to_vec(), provider: Arc::new(rustls::crypto::ring::default_provider()) };
        assert!(holds_key(&cert, &verifier.spki()));
        let other = PinnedAgent { key: vec![8u8; 32], provider: verifier.provider.clone() };
        assert!(!holds_key(&cert, &other.spki()));
    }

    /// A relay that holds the agent's key only as bytes in its certificate
    /// (here in an extension) must not pass for the agent: the handshake has
    /// to be signed by the pinned key itself. Certificates made with Go's
    /// crypto/x509, as the agent makes its own.
    #[tokio::test]
    async fn only_the_pinned_key_completes_the_handshake() {
        use base64::engine::general_purpose::STANDARD as B64;
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
        const AGENT_PUB: &str = "O2onvM62pC1io6jQKm8Nc2UyFXcd4kOmOsBIoYtZ2ik=";
        const AGENT_CERT: &str = "MIIBCzCBvqADAgECAgEBMAUGAytlcDAdMRswGQYDVQQDExJyZWFjaGVyLWxpbmstYWdlbnQwIBcNNzAwMTAxMDAwMDAwWhgPMjEwMDAxMDEwMDAwMDBaMB0xGzAZBgNVBAMTEnJlYWNoZXItbGluay1hZ2VudDAqMAUGAytlcAMhADtqJ7zOtqQtYqOo0CpvDXNlMhV3HeJDpjrASKGLWdopoyEwHzAdBgNVHREEFjAUghJyZWFjaGVyLWxpbmstYWdlbnQwBQYDK2VwA0EAhzRwp4gSi7od2KiabnjJElkhTDIuuba7pN0Isr5HWqUVOg2eko6042UO/5pFTBFp9BUIHfetnggBIjHUprZAAw==";
        const AGENT_KEY: &str = "MC4CAQAwBQYDK2VwBCIEIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        const FAKE_CERT: &str = "MIIBRjCB+aADAgECAgEBMAUGAytlcDAdMRswGQYDVQQDExJyZWFjaGVyLWxpbmstYWdlbnQwIBcNNzAwMTAxMDAwMDAwWhgPMjEwMDAxMDEwMDAwMDBaMB0xGzAZBgNVBAMTEnJlYWNoZXItbGluay1hZ2VudDAqMAUGAytlcAMhAM7MFQfcHd1ylZUcKQiI8JWtuQRNG3PWlubfBl1oO9T8o1wwWjAdBgNVHREEFjAUghJyZWFjaGVyLWxpbmstYWdlbnQwOQYJKwYBBAGGjR8BBCwwKjAFBgMrZXADIQA7aie8zrakLWKjqNAqbw1zZTIVdx3iQ6Y6wEihi1naKTAFBgMrZXADQQDWjOjtyxAuKOUGSubeMn04UgI9F330xnWLvcCGjJQwXu0Vtl6k5aWGlJ43gCuVi6IKJgIQB65p88nirU2h7pMF";
        const FAKE_KEY: &str = "MC4CAQAwBQYDK2VwBCIEIAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        async fn handshake(cert: &str, key: &str) -> io::Result<()> {
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut server = rustls::ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![CertificateDer::from(B64.decode(cert).unwrap())],
                    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(B64.decode(key).unwrap())),
                )
                .unwrap();
            server.alpn_protocols = vec![ALPN.to_vec()];
            let (client_io, server_io) = tokio::io::duplex(64 << 10);
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
            let serving = tokio::spawn(async move {
                if let Ok(mut tls) = acceptor.accept(server_io).await {
                    let _ = tls.write_all(b"x").await;
                }
            });
            let result = agent_tls(client_io, &B64.decode(AGENT_PUB).unwrap()).await.map(|_| ());
            serving.abort();
            result
        }
        handshake(AGENT_CERT, AGENT_KEY).await.expect("the real agent was refused");
        assert!(holds_key(&B64.decode(FAKE_CERT).unwrap(), &PinnedAgent {
            key: B64.decode(AGENT_PUB).unwrap(),
            provider: Arc::new(rustls::crypto::ring::default_provider()),
        }.spki()));
        assert!(handshake(FAKE_CERT, FAKE_KEY).await.is_err(), "a certificate that only embeds the agent's key was accepted");
    }

    /// Against a real hub and agent from the Sync server's code: set
    /// REACHER_LINK_TEST to a JSON object with pass, hub_url,
    /// agent_public_key, host and port, for an echo server as the target.
    #[tokio::test]
    #[ignore = "needs a running Reacher Link hub and agent"]
    async fn connects_through_a_real_hub_and_agent() {
        let Ok(raw) = std::env::var("REACHER_LINK_TEST") else { return };
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let pass: crate::ipc::sync_account_commands::LinkPass = serde_json::from_value(v.clone()).unwrap();
        let host = v["host"].as_str().unwrap();
        let port = v["port"].as_u64().unwrap() as u16;
        let mut s = open_with(&pass, host, port).await.unwrap();
        s.write_all(b"hello through the agent").await.unwrap();
        s.flush().await.unwrap();
        let mut back = [0u8; 23];
        s.read_exact(&mut back).await.unwrap();
        assert_eq!(&back, b"hello through the agent");
        // The pass works once.
        let refused = open_with(&pass, host, port).await.err().expect("a used pass was accepted");
        assert!(refused.to_string().contains("pass"), "{refused}");
    }
}
