//! Proxy steps against fake proxies over an in-memory pipe.

use super::*;
use tokio::io::duplex;

#[tokio::test]
async fn socks5_without_login_by_name() {
    let (mut client, mut proxy) = duplex(1024);
    let server = tokio::spawn(async move {
        let mut greet = [0u8; 3];
        proxy.read_exact(&mut greet).await.unwrap();
        assert_eq!(greet, [5, 1, 0]);
        proxy.write_all(&[5, 0]).await.unwrap();
        let mut req = vec![0u8; 4 + 1 + 11 + 2];
        proxy.read_exact(&mut req).await.unwrap();
        assert_eq!(&req[..5], &[5, 1, 0, 3, 11]);
        assert_eq!(&req[5..16], b"example.com");
        assert_eq!(&req[16..], &22u16.to_be_bytes());
        proxy.write_all(&[5, 0, 0, 1, 10, 0, 0, 1, 0, 80]).await.unwrap();
        proxy.write_all(b"SSH-2.0-x\r\n").await.unwrap();
    });
    through(&mut client, "socks5", None, None, "example.com", 22).await.unwrap();
    let mut banner = [0u8; 11];
    client.read_exact(&mut banner).await.unwrap();
    assert_eq!(&banner, b"SSH-2.0-x\r\n");
    server.await.unwrap();
}

#[tokio::test]
async fn socks5_with_login_to_ipv6() {
    let (mut client, mut proxy) = duplex(1024);
    let server = tokio::spawn(async move {
        let mut greet = [0u8; 4];
        proxy.read_exact(&mut greet).await.unwrap();
        assert_eq!(greet, [5, 2, 0, 2]);
        proxy.write_all(&[5, 2]).await.unwrap();
        let mut login = [0u8; 1 + 1 + 3 + 1 + 6];
        proxy.read_exact(&mut login).await.unwrap();
        assert_eq!(&login, b"\x01\x03ann\x06secret");
        proxy.write_all(&[1, 0]).await.unwrap();
        let mut req = [0u8; 4 + 16 + 2];
        proxy.read_exact(&mut req).await.unwrap();
        assert_eq!(&req[..4], &[5, 1, 0, 4]);
        assert_eq!(req[19], 1);
        proxy.write_all(&[5, 0, 0, 4]).await.unwrap();
        proxy.write_all(&[0u8; 18]).await.unwrap();
    });
    through(&mut client, "SOCKS5", Some("ann"), Some("secret"), "[2001:db8::1]", 5900).await.unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn socks5_wrong_password_and_refusal() {
    let (mut client, mut proxy) = duplex(1024);
    tokio::spawn(async move {
        let mut greet = [0u8; 4];
        proxy.read_exact(&mut greet).await.unwrap();
        proxy.write_all(&[5, 2]).await.unwrap();
        let mut login = [0u8; 12];
        proxy.read_exact(&mut login).await.unwrap();
        proxy.write_all(&[1, 1]).await.unwrap();
    });
    let e = through(&mut client, "socks5", Some("ann"), Some("secret"), "example.com", 22).await.unwrap_err();
    assert!(e.to_string().contains("user name or password"), "{e}");

    let (mut client, mut proxy) = duplex(1024);
    tokio::spawn(async move {
        let mut greet = [0u8; 3];
        proxy.read_exact(&mut greet).await.unwrap();
        proxy.write_all(&[5, 0]).await.unwrap();
        let mut req = [0u8; 10];
        proxy.read_exact(&mut req).await.unwrap();
        proxy.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
    });
    let e = through(&mut client, "socks5", None, None, "10.0.0.5", 22).await.unwrap_err();
    assert!(e.to_string().contains("connection refused"), "{e}");

    // A proxy that wants a login, asked without one.
    let (mut client, mut proxy) = duplex(1024);
    tokio::spawn(async move {
        let mut greet = [0u8; 3];
        proxy.read_exact(&mut greet).await.unwrap();
        proxy.write_all(&[5, 0xff]).await.unwrap();
    });
    let e = through(&mut client, "socks5", None, None, "10.0.0.5", 22).await.unwrap_err();
    assert!(e.to_string().contains("wants a user name"), "{e}");
}

#[tokio::test]
async fn socks4a_by_name() {
    let (mut client, mut proxy) = duplex(1024);
    let server = tokio::spawn(async move {
        let mut req = vec![0u8; 8 + 4 + 12];
        proxy.read_exact(&mut req).await.unwrap();
        assert_eq!(&req[..8], &[4, 1, 0, 23, 0, 0, 0, 1]);
        assert_eq!(&req[8..12], b"bob\0");
        assert_eq!(&req[12..], b"example.com\0");
        proxy.write_all(&[0, 0x5a, 0, 0, 0, 0, 0, 0]).await.unwrap();
    });
    through(&mut client, "socks4", Some("bob"), None, "example.com", 23).await.unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn http_connect_with_login_keeps_what_follows() {
    let (mut client, mut proxy) = duplex(4096);
    let server = tokio::spawn(async move {
        let mut got = Vec::new();
        while !got.ends_with(b"\r\n\r\n") {
            got.push(proxy.read_u8().await.unwrap());
        }
        let text = String::from_utf8(got).unwrap();
        assert!(text.starts_with("CONNECT [2001:db8::2]:3389 HTTP/1.1\r\n"), "{text}");
        // ann:secret
        assert!(text.contains("Proxy-Authorization: Basic YW5uOnNlY3JldA==\r\n"), "{text}");
        // The answer and the server's first bytes in one write.
        proxy.write_all(b"HTTP/1.1 200 Connection established\r\nVia: p\r\n\r\nRFB 003.008\n").await.unwrap();
    });
    through(&mut client, "http", Some("ann"), Some("secret"), "2001:db8::2", 3389).await.unwrap();
    let mut first = [0u8; 12];
    client.read_exact(&mut first).await.unwrap();
    assert_eq!(&first, b"RFB 003.008\n");
    server.await.unwrap();
}

#[tokio::test]
async fn http_connect_refused() {
    let (mut client, mut proxy) = duplex(4096);
    tokio::spawn(async move {
        let mut got = Vec::new();
        while !got.ends_with(b"\r\n\r\n") {
            got.push(proxy.read_u8().await.unwrap());
        }
        proxy.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n").await.unwrap();
    });
    let e = through(&mut client, "http", None, None, "example.com", 22).await.unwrap_err();
    assert!(e.to_string().contains("407"), "{e}");
}

#[tokio::test]
async fn unknown_type_is_refused() {
    let (mut client, _proxy) = duplex(64);
    assert!(through(&mut client, "ftp", None, None, "example.com", 22).await.is_err());
}
