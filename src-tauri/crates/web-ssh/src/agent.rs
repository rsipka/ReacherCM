//! A Reacher Link connection from the browser: WebSocket to the hub with the
//! pass, TLS 1.3 inside it pinned to the agent's registered Ed25519 key, then
//! the pass again to the agent. Mirrors `src-tauri/src/route/link.rs`.

use std::io;
use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::client::TlsStream;

use crate::ws::WsStream;

const AGENT_NAME: &str = "reacher-link-agent";
const ALPN: &[u8] = b"reacher-link/1";
/// The DER prefix of an Ed25519 SubjectPublicKeyInfo (RFC 8410).
const ED25519_SPKI_PREFIX: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];

pub(crate) type AgentStream = TlsStream<WsStream>;

fn other(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}

/// Open a connection to the pass's target through the agent.
pub(crate) async fn connect(hub_url: &str, pass: &str, agent_key: &[u8; 32]) -> io::Result<AgentStream> {
    let url = format!("{}/v1/connect", hub_url.trim_end_matches('/'))
        .replacen("https://", "wss://", 1)
        .replacen("http://", "ws://", 1);
    let protocol = format!("pass.{pass}");
    let ws = WsStream::connect(&url, &["reacher-link.v1", &protocol]).await?;

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| other(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedAgent { key: *agent_key, provider }))
        .with_no_client_auth();
    config.alpn_protocols = vec![ALPN.to_vec()];
    let name = ServerName::try_from(AGENT_NAME).expect("static name");
    let mut tls = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, ws)
        .await
        .map_err(|e| other(format!("the agent's identity could not be verified ({e})")))?;

    let line = format!("{}\n", serde_json_pass(pass));
    tls.write_all(line.as_bytes()).await?;
    tls.flush().await?;
    let mut answer = Vec::new();
    loop {
        let byte = tls.read_u8().await.map_err(|_| other("the agent closed the connection"))?;
        if byte == b'\n' {
            break;
        }
        if answer.len() >= 8 << 10 {
            return Err(other("the agent's answer is too long"));
        }
        answer.push(byte);
    }
    let answer = String::from_utf8_lossy(&answer);
    if answer.replace(' ', "").contains("\"ok\":true") {
        return Ok(tls);
    }
    let code = answer.split("\"error\":\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or("refused");
    Err(io::Error::new(io::ErrorKind::ConnectionRefused, format!("agent:{code}")))
}

/// `{"pass":"..."}`: a pass is base64url and a dot, nothing to escape.
fn serde_json_pass(pass: &str) -> String {
    let clean: String = pass.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).collect();
    format!("{{\"pass\":\"{clean}\"}}")
}

/// Accepts only a handshake signed by the agent's registered key.
#[derive(Debug)]
struct PinnedAgent {
    key: [u8; 32],
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl PinnedAgent {
    fn spki(&self) -> Vec<u8> {
        let mut spki = ED25519_SPKI_PREFIX.to_vec();
        spki.extend_from_slice(&self.key);
        spki
    }
}

impl ServerCertVerifier for PinnedAgent {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let spki = self.spki();
        if end_entity.as_ref().windows(spki.len()).any(|w| w == spki) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("not the agent's registered key".into()))
        }
    }

    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("the agent must use TLS 1.3".into()))
    }

    fn verify_tls13_signature(&self, message: &[u8], _: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        if dss.scheme != SignatureScheme::ED25519 {
            return Err(rustls::Error::General("the agent must sign with Ed25519".into()));
        }
        // The pinned key itself, never the certificate's: see the app's route/link.rs.
        let spki = self.spki();
        rustls::crypto::verify_tls13_signature_with_raw_key(
            message,
            &SubjectPublicKeyInfoDer::from(spki.as_slice()),
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }
}
