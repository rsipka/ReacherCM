//! TLS to a server whose certificate the page judges (RDP, VNC with
//! encryption): any certificate is taken and handed back, the way the app
//! asks about one it does not know. The handshake must still be signed by
//! that certificate's key.

use std::sync::{Arc, Mutex};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use sha2::Digest as _;
use tokio_rustls::client::TlsStream;

use crate::tcp::BoxIo;

pub(crate) type Tls = TlsStream<BoxIo>;

/// TLS to the server, accepting any certificate (the page decides about
/// it, as the app does); the certificate comes back. `fallback` is the name
/// to give when `server_name` is not one.
pub(crate) async fn tls(io: BoxIo, server_name: &str, fallback: &'static str) -> std::io::Result<(Tls, Vec<u8>)> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(std::io::Error::other)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCertificate { seen: seen.clone(), provider }))
        .with_no_client_auth();
    // RDP's CredSSP binds to this TLS session; resumption would break it.
    config.resumption = rustls::client::Resumption::disabled();
    let name = rustls::pki_types::ServerName::try_from(server_name.to_string())
        .unwrap_or_else(|_| rustls::pki_types::ServerName::try_from(fallback).expect("static name"));
    let stream = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, io)
        .await
        .map_err(|e| std::io::Error::other(format!("TLS: {e}")))?;
    let certificate = std::mem::take(&mut *seen.lock().unwrap());
    if certificate.is_empty() {
        return Err(std::io::Error::other("the server sent no certificate"));
    }
    Ok((stream, certificate))
}

/// A certificate's SHA-256 as the app saves trusted ones (`AB:CD:..`).
pub(crate) fn hex_fingerprint(der: &[u8]) -> String {
    sha2::Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

/// Takes any certificate and keeps it for the page to decide on; the
/// handshake must still be signed by that certificate's key.
#[derive(Debug)]
struct AnyCertificate {
    seen: Arc<Mutex<Vec<u8>>>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        *self.seen.lock().unwrap() = end_entity.to_vec();
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}
