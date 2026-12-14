//! VeNCrypt against a fake server that does the server's half, over an
//! in-memory pipe for the steps before and after TLS (the whole of it over
//! TCP and TLS is in `vencrypt_tls_tests.rs`). The web app's crate runs
//! these too.

use super::*;
use tokio::io::duplex;

/// The server's half up to TLS: offers `types` and `subtypes`; returns the
/// subtype the client chose.
pub(crate) async fn fake_server_before_tls<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S, types: &[u8], subtypes: &[u32]) -> u32 {
    s.write_all(RFB_38).await.unwrap();
    let mut version = [0u8; 12];
    s.read_exact(&mut version).await.unwrap();
    assert_eq!(&version, RFB_38);
    s.write_all(&[types.len() as u8]).await.unwrap();
    s.write_all(types).await.unwrap();
    assert_eq!(s.read_u8().await.unwrap(), VENCRYPT);
    s.write_all(&[0, 2]).await.unwrap();
    let mut theirs = [0u8; 2];
    s.read_exact(&mut theirs).await.unwrap();
    assert_eq!(theirs, [0, 2]);
    s.write_all(&[0, subtypes.len() as u8]).await.unwrap();
    for t in subtypes {
        s.write_all(&t.to_be_bytes()).await.unwrap();
    }
    let chosen = s.read_u32().await.unwrap();
    s.write_all(&[1]).await.unwrap();
    chosen
}

#[test]
fn versions_from_3_8_on() {
    assert!(at_least_38(b"RFB 003.008\n"));
    assert!(at_least_38(b"RFB 003.889\n"));
    assert!(at_least_38(b"RFB 004.001\n"));
    assert!(!at_least_38(b"RFB 003.007\n"));
    assert!(!at_least_38(b"RFB 003.003\n"));
    assert!(!at_least_38(b"HTTP/1.1 400"));
}

#[test]
fn subtypes_in_the_servers_order() {
    assert_eq!(choose(&[X509_VNC, X509_NONE], false), Ok(X509_VNC));
    assert_eq!(choose(&[TLS_VNC, X509_NONE, X509_VNC], false), Ok(X509_NONE));
    assert_eq!(choose(&[X509_PLAIN, X509_VNC], true), Ok(X509_PLAIN));
    // Without a user name, Plain is passed over.
    assert_eq!(choose(&[X509_PLAIN, X509_VNC], false), Ok(X509_VNC));
}

#[test]
fn what_cannot_be_used_says_why() {
    assert!(choose(&[X509_PLAIN], false).unwrap_err().contains("user name"));
    assert!(choose(&[TLS_NONE, TLS_VNC], true).unwrap_err().contains("anonymous TLS"));
    assert!(choose(&[263, 264], true).unwrap_err().contains("[263, 264]"));
}

#[test]
fn plain_login_message() {
    let msg = plain_message("ann", "pw").unwrap();
    assert_eq!(&msg[..], &[0, 0, 0, 3, 0, 0, 0, 2, b'a', b'n', b'n', b'p', b'w']);
}

#[tokio::test]
async fn agrees_on_a_subtype() {
    let (mut client, mut server) = duplex(4096);
    let srv = tokio::spawn(async move { fake_server_before_tls(&mut server, &[2, 19], &[TLS_VNC, X509_VNC]).await });
    assert_eq!(before_tls(&mut client, false).await, Ok(X509_VNC));
    assert_eq!(srv.await.unwrap(), X509_VNC);
}

#[tokio::test]
async fn a_server_without_vencrypt_is_refused() {
    let (mut client, mut server) = duplex(4096);
    tokio::spawn(async move {
        server.write_all(RFB_38).await.unwrap();
        let mut version = [0u8; 12];
        server.read_exact(&mut version).await.unwrap();
        server.write_all(&[2, 1, 2]).await.unwrap();
        // Held open until the client gives up.
        let _ = server.read_u8().await;
    });
    let err = before_tls(&mut client, false).await.unwrap_err();
    assert!(err.contains("does not offer VeNCrypt"), "{err}");
}

#[tokio::test]
async fn x509_vnc_hands_the_password_to_vnc_rs() {
    let (mut client, _server) = duplex(64);
    assert_eq!(after_tls(&mut client, X509_VNC, "", "pw").await, Ok(apple::hand_over(VNC_AUTH)));
}

async fn after_plain(result: &[u8]) -> (Result<Prelude, String>, Vec<u8>) {
    let (mut client, mut server) = duplex(4096);
    let result = result.to_vec();
    let srv = tokio::spawn(async move {
        let ulen = server.read_u32().await.unwrap() as usize;
        let plen = server.read_u32().await.unwrap() as usize;
        let mut creds = vec![0u8; ulen + plen];
        server.read_exact(&mut creds).await.unwrap();
        server.write_all(&result).await.unwrap();
        creds
    });
    let out = after_tls(&mut client, X509_PLAIN, "ann", "secret").await;
    (out, srv.await.unwrap())
}

#[tokio::test]
async fn x509_plain_logs_in() {
    let (out, creds) = after_plain(&[0, 0, 0, 0]).await;
    assert_eq!(out, apple::logged_in());
    assert_eq!(creds, b"annsecret");
}

#[tokio::test]
async fn x509_plain_wrong_password_with_reason() {
    let (out, _) = after_plain(&[0, 0, 0, 1, 0, 0, 0, 6, b'd', b'e', b'n', b'i', b'e', b'd']).await;
    assert_eq!(out.unwrap_err(), "Wrong VNC user name or password: denied");
}
