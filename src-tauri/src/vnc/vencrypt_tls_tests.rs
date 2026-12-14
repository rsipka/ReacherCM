//! VeNCrypt over real TCP and TLS, against a fake server.

use super::*;
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::vnc::apple;
use crate::vnc::vencrypt::tests::fake_server_before_tls;
use crate::vnc::vencrypt::X509_PLAIN;

const CERT: &[u8] = include_bytes!("../proxmox/testdata/cert.der");
const KEY: &[u8] = include_bytes!("../proxmox/testdata/key.der");
const FINGERPRINT: &str = "D0:D6:4D:85:26:A4:69:2B:1C:29:BA:7A:D8:C4:0A:E7:82:43:88:F1:DB:CB:00:EE:D3:F9:B6:0C:0B:0C:F3:67";

/// A VeNCrypt server offering X509Plain; returns its port and what it was
/// sent as the login.
async fn tls_server() -> (u16, tokio::task::JoinHandle<Option<Vec<u8>>>) {
    let certs = vec![CertificateDer::from(CERT.to_vec())];
    let key = PrivatePkcs8KeyDer::from(KEY.to_vec()).into();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(crate::tls::ring_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut tcp, _) = listener.accept().await.unwrap();
        assert_eq!(fake_server_before_tls(&mut tcp, &[19], &[X509_PLAIN]).await, X509_PLAIN);
        let mut tls = acceptor.accept(tcp).await.ok()?;
        let ulen = tls.read_u32().await.unwrap() as usize;
        let plen = tls.read_u32().await.unwrap() as usize;
        let mut creds = vec![0u8; ulen + plen];
        tls.read_exact(&mut creds).await.unwrap();
        tls.write_all(&[0, 0, 0, 0]).await.unwrap();
        tls.flush().await.unwrap();
        Some(creds)
    });
    (port, task)
}

async fn connect(port: u16, trusted: &[String]) -> Result<(TlsStream<TcpStream>, Prelude, Security), Error> {
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let tls = crate::ftp::tls::Tls::new("127.0.0.1", trusted).unwrap();
    negotiate(tcp, &tls, "ann", "secret").await
}

#[tokio::test]
async fn an_unknown_certificate_is_asked_about() {
    let (port, server) = tls_server().await;
    match connect(port, &[]).await {
        Err(Error::Untrusted(fp)) => assert_eq!(fp, FINGERPRINT),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert_eq!(server.await.unwrap(), None);
}

#[tokio::test]
async fn a_trusted_certificate_logs_in() {
    let (port, server) = tls_server().await;
    let (_stream, prelude, security) = connect(port, &[FINGERPRINT.to_string()]).await.unwrap();
    assert_eq!(prelude, apple::logged_in().unwrap());
    assert_eq!(security.kind, "vencrypt");
    assert!(security.protocol.is_some());
    assert_eq!(server.await.unwrap().as_deref(), Some(&b"annsecret"[..]));
}
