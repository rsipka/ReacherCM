use super::*;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, BufReader};

fn get(target: &str) -> Request {
    Request { method: "GET", target: target.into(), headers: vec![("Cookie".into(), "a=b".into())], body: None }
}

/// Runs one exchange against a server that answers `answer` once the request came.
async fn run(req: Request, answer: &'static [u8]) -> (Result<(Response, bool), Exchange>, Vec<u8>) {
    let (client, mut server) = duplex(1 << 16);
    let mut conn = BufReader::new(client);
    let server = async move {
        let mut seen = vec![0; 4096];
        let n = server.read(&mut seen).await.unwrap();
        seen.truncate(n);
        server.write_all(answer).await.unwrap();
        seen
    };
    let (out, seen) = tokio::join!(exchange(&mut conn, "pve.example.com:8006", &req), server);
    (out, seen)
}

#[tokio::test]
async fn content_length_answers_keep_the_connection() {
    let (out, seen) = run(get("/api2/json/version"), b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"data\":null}").await;
    let (res, reusable) = out.unwrap();
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"{\"data\":null}");
    assert!(reusable);
    let seen = String::from_utf8(seen).unwrap();
    assert!(seen.starts_with("GET /api2/json/version HTTP/1.1\r\nHost: pve.example.com:8006\r\n"));
    assert!(seen.contains("Cookie: a=b\r\n"));
    assert!(seen.ends_with("\r\n\r\n"));
}

#[tokio::test]
async fn chunked_answers_and_reasons() {
    let (out, _) = run(
        get("/x"),
        b"HTTP/1.1 500 Permission check failed (/vms/100)\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"da\r\n7;x=1\r\nta\":1}\r\n0\r\nX-T: 1\r\n\r\n",
    )
    .await;
    let (res, reusable) = out.unwrap();
    assert_eq!(res.status, 500);
    assert_eq!(res.reason, "Permission check failed (/vms/100)");
    assert_eq!(res.json(), serde_json::json!({"data": 1}));
    assert!(reusable);
}

#[tokio::test]
async fn close_and_no_length_read_to_the_end() {
    let (out, _) = run(get("/x"), b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nhello").await;
    let (res, reusable) = out.unwrap();
    assert_eq!(res.body, b"hello");
    assert!(!reusable);
}

#[tokio::test]
async fn continue_is_skipped() {
    let (out, _) = run(get("/x"), b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 204 No Content\r\n\r\n").await;
    assert_eq!(out.unwrap().0.status, 204);
}

#[tokio::test]
async fn a_closed_connection_is_stale() {
    let (client, server) = duplex(1024);
    drop(server);
    let mut conn = BufReader::new(client);
    assert!(matches!(exchange(&mut conn, "h:1", &get("/")).await, Err(Exchange::Stale)));
}

#[test]
fn bodies_and_headers() {
    let req = Request {
        method: "POST",
        target: "/a".into(),
        headers: vec![("Content-Type".into(), "application/json".into()), ("Evil".into(), "x\r\nHost: other".into())],
        body: Some(b"{}".to_vec()),
    };
    let text = String::from_utf8(request_bytes("[fd00::1]:443", &req)).unwrap();
    assert!(text.contains("Host: [fd00::1]:443\r\n"));
    assert!(text.contains("Content-Length: 2\r\n"));
    assert!(!text.contains("Evil"));
    assert!(text.ends_with("\r\n\r\n{}"));
    let empty = Request { method: "POST", target: "/a".into(), headers: vec![], body: None };
    assert!(String::from_utf8(request_bytes("h:1", &empty)).unwrap().contains("Content-Length: 0\r\n"));
}

#[test]
fn authorities_and_encoding() {
    assert_eq!(authority("fd00::1", 8006), "[fd00::1]:8006");
    assert_eq!(authority("[fd00::1]", 8006), "[fd00::1]:8006");
    assert_eq!(authority("10.0.0.5", 443), "10.0.0.5:443");
    assert_eq!(encode("PVEVNC:ab+c/d="), "PVEVNC%3Aab%2Bc%2Fd%3D");
}

#[test]
fn only_reads_are_sent_twice() {
    assert!(is_safe("GET") && is_safe("HEAD"));
    for method in ["POST", "PUT", "PATCH", "DELETE"] {
        assert!(!is_safe(method), "{method}");
    }
}
