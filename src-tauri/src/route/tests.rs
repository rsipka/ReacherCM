use super::*;
use crate::state::{AuthMethod, RouteStep, SessionConfig, SessionKind};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A server that sends back what it gets, on 127.0.0.1.
async fn echo() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = c.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

/// A SOCKS5 proxy (no login) going straight, from this module's own server.
async fn socks5_proxy() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((c, _)) = l.accept().await {
            tokio::spawn(socks::serve(c, |host, port| async move { TcpStream::connect((host.as_str(), port)).await }));
        }
    });
    port
}

/// An HTTP CONNECT proxy that wants `user:pass`, and tells how often it was
/// used.
async fn http_proxy() -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let used = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = used.clone();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            let count = count.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if c.read(&mut b).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(b[0]);
                }
                let text = String::from_utf8_lossy(&head).to_string();
                let auth = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, "user:pass");
                if !text.contains(&format!("Proxy-Authorization: Basic {auth}")) {
                    let _ = c.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n").await;
                    return;
                }
                let target = text.split_whitespace().nth(1).unwrap().to_string();
                let Ok(mut up) = TcpStream::connect(target).await else {
                    let _ = c.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
                    return;
                };
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // The answer and the first bytes of the tunnel in one write:
                // nothing after the blank line may be lost.
                let _ = c.write_all(b"HTTP/1.1 200 Connection established\r\nVia: test\r\n\r\n").await;
                let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
            });
        }
    });
    (port, used)
}

fn proxy(kind: &str, port: u16, login: Option<(&str, &str)>) -> ProxyConfig {
    ProxyConfig {
        proxy_type: kind.into(),
        host: "127.0.0.1".into(),
        port,
        username: login.map(|l| l.0.to_string()),
        password: login.map(|l| l.1.to_string()),
        password_ref: None,
    }
}

async fn round_trip(mut s: Stream) {
    s.write_all(b"hello through the route").await.unwrap();
    let mut back = [0u8; 23];
    s.read_exact(&mut back).await.unwrap();
    assert_eq!(&back, b"hello through the route");
}

#[tokio::test]
async fn dials_through_chained_proxies() {
    let target = echo().await;
    let s5 = socks5_proxy().await;
    let (http, used) = http_proxy().await;
    // SOCKS5, then the HTTP proxy reached through it, then the server.
    let route = Dialer::direct().proxy(proxy("socks5", s5, None)).proxy(proxy("http", http, Some(("user", "pass"))));
    round_trip(route.dial("127.0.0.1", target).await.unwrap()).await;
    assert_eq!(used.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(route.describe().contains("SOCKS5 proxy 127.0.0.1") && route.describe().contains("→ HTTP proxy"));
}

#[tokio::test]
async fn http_proxy_refusal_is_reported() {
    let target = echo().await;
    let (http, _) = http_proxy().await;
    let route = Dialer::direct().proxy(proxy("http", http, Some(("user", "wrong"))));
    let err = route.dial("127.0.0.1", target).await.err().expect("refused");
    assert!(err.to_string().contains("407"), "{err}");
}

#[tokio::test]
async fn forward_and_socks_go_through_the_route() {
    let target = echo().await;
    let s5 = socks5_proxy().await;
    let route = Dialer::direct().proxy(proxy("socks5", s5, None));

    let fwd = forward(&route, "127.0.0.1", target).await.unwrap();
    round_trip(Box::new(TcpStream::connect(("127.0.0.1", fwd.port)).await.unwrap())).await;

    let local = socks(&route).await.unwrap();
    let through = tokio_socks::tcp::Socks5Stream::connect(("127.0.0.1", local.port), ("127.0.0.1", target)).await.unwrap();
    round_trip(Box::new(through)).await;

    // Closed with its owner.
    let port = fwd.port;
    drop(fwd);
    tokio::task::yield_now().await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

#[test]
fn ipv6_addresses_are_bracketed() {
    assert_eq!(host_port("2001:db8::1", 22), "[2001:db8::1]:22");
    assert_eq!(host_port("host.example", 22), "host.example:22");
}

fn session(kind: SessionKind) -> SessionConfig {
    serde_json::from_value(serde_json::json!({
        "id": "s1", "name": "n", "host": "server.example", "port": 3389, "username": "u",
        "auth_method": { "type": "Password", "password": null }, "folder_id": null, "tags": [],
        "kind": serde_json::to_value(kind).unwrap(),
    }))
    .unwrap()
}

#[test]
fn a_route_is_stored_as_tagged_steps() {
    let v = serde_json::json!([
        { "type": "wireguard", "id": "office" },
        { "type": "proxy", "proxy_type": "socks5", "host": "proxy.example", "port": 1080 },
        { "type": "ssh", "session_id": "bastion" }
    ]);
    let steps: Vec<RouteStep> = serde_json::from_value(v.clone()).unwrap();
    assert!(matches!(&steps[1], RouteStep::Proxy(p) if p.port == 1080));
    assert_eq!(serde_json::to_value(&steps).unwrap(), v);
}

#[test]
fn tidy_keeps_a_usable_route() {
    let mut s = session(SessionKind::Rdp);
    s.route = Some(serde_json::from_value(serde_json::json!([
        { "type": "proxy", "proxy_type": "SOCKS5", "host": " proxy.example ", "port": 1080, "username": "" },
        // WireGuard only first: its UDP cannot go through a proxy.
        { "type": "wireguard", "id": "office" },
        { "type": "ssh", "session_id": "s1" },
        { "type": "ssh", "session_id": "" },
        { "type": "proxy", "proxy_type": "http", "host": "", "port": 8080 },
        { "type": "ssh", "session_id": "bastion" }
    ]))
    .unwrap());
    s.tidy_route();
    let steps = s.route.clone().unwrap();
    assert_eq!(steps.len(), 2);
    assert!(matches!(&steps[0], RouteStep::Proxy(p) if p.host == "proxy.example" && p.proxy_type == "socks5" && p.username.is_none()));
    assert!(matches!(&steps[1], RouteStep::Ssh { session_id } if session_id == "bastion"));

    s.route = Some(Vec::new());
    s.tidy_route();
    assert!(s.route.is_none());

    let mut serial = session(SessionKind::Serial);
    serial.route = steps.into();
    serial.tidy_route();
    assert!(serial.route.is_none());
}

#[test]
fn steps_come_from_the_route_or_what_older_builds_saved() {
    use super::session::{own_steps, steps_for, via_ids};
    let mut vnc = session(SessionKind::Vnc);
    vnc.via_session_id = Some("bastion".into());
    vnc.wireguard_id = Some("office".into());
    assert!(matches!(own_steps(&vnc).as_slice(), [RouteStep::Ssh { session_id }] if session_id == "bastion"));
    assert_eq!(via_ids(&vnc), ["bastion"]);

    let mut rdp = session(SessionKind::Rdp);
    // An RDP session's via_session_id was never its own: it decides nothing.
    rdp.via_session_id = Some("bastion".into());
    rdp.wireguard_id = Some("office".into());
    assert!(matches!(own_steps(&rdp).as_slice(), [RouteStep::Wireguard { id }] if id == "office"));
    assert!(via_ids(&rdp).is_empty());

    // A route wins over both.
    rdp.route = Some(vec![RouteStep::Wireguard { id: "lab".into() }, RouteStep::Ssh { session_id: "jump".into() }]);
    assert!(matches!(own_steps(&rdp).as_slice(), [RouteStep::Wireguard { id }, RouteStep::Ssh { .. }] if id == "lab"));
    assert_eq!(via_ids(&rdp), ["jump"]);
    assert_eq!(steps_for(&rdp, "server.example", 3389).len(), 2);
    // Not the session's address: no route.
    assert!(steps_for(&rdp, "elsewhere.example", 3389).is_empty());

    // An SSH session's older route is the SSH code's own.
    let mut ssh = session(SessionKind::Ssh);
    ssh.wireguard_id = Some("office".into());
    assert!(own_steps(&ssh).is_empty());
}

#[test]
fn a_route_is_part_of_what_was_approved() {
    use crate::ipc::session_commands::approval_context;
    let mut s = session(SessionKind::Rdp);
    let none = approval_context(&s);
    s.route = Some(vec![RouteStep::Proxy(proxy("socks5", 1080, Some(("u", "secret"))))]);
    let with = approval_context(&s);
    assert_ne!(none, with);
    // The proxy's password is not where the login goes.
    if let Some(RouteStep::Proxy(p)) = s.route.as_mut().and_then(|r| r.first_mut()) {
        p.password = Some("other".into());
    }
    assert_eq!(approval_context(&s), with);
    if let Some(RouteStep::Proxy(p)) = s.route.as_mut().and_then(|r| r.first_mut()) {
        p.host = "attacker.example".into();
    }
    assert_ne!(approval_context(&s), with);
}

#[test]
fn an_rdp_sessions_file_manager_goes_its_way() {
    use super::session::{is_main, steps_for};
    use crate::ipc::ssh_commands::wireguard_route;
    let mut rdp = session(SessionKind::Rdp);
    rdp.route = Some(vec![RouteStep::Ssh { session_id: "jump".into() }]);
    // SFTP on the files port (22 unless set) takes the RDP session's route.
    assert!(is_main(&rdp, "server.example", 22));
    assert_eq!(steps_for(&rdp, "server.example", 22).len(), 1);
    // Another port of that host is not the session's.
    assert!(!is_main(&rdp, "server.example", 2222));
    assert!(steps_for(&rdp, "server.example", 2222).is_empty());

    // A WireGuard tunnel saved before Connect through.
    rdp.route = None;
    rdp.wireguard_id = Some("office".into());
    assert_eq!(wireguard_route(&rdp, "server.example", 22), Some("office"));
    assert_eq!(wireguard_route(&rdp, "server.example", 2222), None);

    // An SSH session's other port is not its main address.
    let ssh = session(SessionKind::Ssh);
    assert!(!is_main(&ssh, "server.example", 22));
}

#[test]
fn a_devops_items_route_keeps_proxy_passwords_out_of_the_window() {
    let mut stored = vec![
        RouteStep::Wireguard { id: "wg".into() },
        RouteStep::Proxy(proxy("socks5", 1080, Some(("u", "secret")))),
        RouteStep::Ssh { session_id: "jump".into() },
    ];
    session::tidy(&mut stored, None);
    assert_eq!(stored.len(), 3);
    let shown = session::without_secrets(&stored);
    assert!(matches!(&shown[1], RouteStep::Proxy(p) if p.password.is_none()));
    // Saved back unchanged: the stored password stays.
    let mut back = shown.clone();
    session::keep_secrets(&mut back, &stored);
    assert_eq!(back, stored);
    // Another proxy, or another user, does not get it.
    let mut other = vec![RouteStep::Proxy(proxy("socks5", 1081, Some(("u", ""))))];
    session::keep_secrets(&mut other, &stored);
    assert!(matches!(&other[0], RouteStep::Proxy(p) if p.password.is_none()));
    assert_eq!(session::ssh_ids(&stored), vec!["jump".to_string()]);
}

#[test]
fn tidy_drops_a_late_tunnel_and_empty_steps() {
    let mut steps = vec![
        RouteStep::Ssh { session_id: "".into() },
        RouteStep::Proxy(proxy("SOCKS5", 1080, None)),
        RouteStep::Wireguard { id: "wg".into() },
    ];
    session::tidy(&mut steps, None);
    assert_eq!(steps.len(), 1);
    assert!(matches!(&steps[0], RouteStep::Proxy(p) if p.proxy_type == "socks5"));
}

#[test]
fn a_typed_in_jump_is_a_step_of_its_own() {
    let jump: RouteStep = serde_json::from_value(serde_json::json!({
        "type": "jump", "host": " [fd00::1] ", "port": 22, "username": "admin",
        "auth_method": { "type": "Password", "password": "pw" }
    }))
    .unwrap();
    let mut steps = vec![
        RouteStep::Wireguard { id: "wg".into() },
        jump,
        serde_json::from_value(serde_json::json!({ "type": "jump", "host": "", "port": 22, "username": "x", "auth_method": { "type": "Agent" } })).unwrap(),
    ];
    session::tidy(&mut steps, None);
    assert_eq!(steps.len(), 2);
    let RouteStep::Jump(j) = &steps[1] else { panic!("not a jump") };
    assert_eq!(j.host, "fd00::1");
    assert_eq!(session::describe(&steps, &|_| None)[1], "SSH admin@[fd00::1]:22");
    // Its password manager entry is one of the session's slots.
    let mut s = session(SessionKind::Rdp);
    s.route = Some(steps.clone());
    assert!(session::proxy_slots(&s).is_empty());
    if let Some(RouteStep::Jump(j)) = s.route.as_mut().and_then(|r| r.get_mut(1)) {
        j.auth_method = AuthMethod::Password { password: None, password_ref: Some(crate::pwmanager::SecretRef { provider: "passbolt".into(), entry_id: "e1".into(), ..Default::default() }) };
    }
    assert_eq!(session::proxy_slots(&s), vec!["route:1:password".to_string()]);
    // Not a saved session: no SSH session to pin or name.
    assert!(session::ssh_ids(&steps).is_empty());
    // A window gets it without the password; saving back keeps it.
    let shown = session::without_secrets(&steps);
    assert!(matches!(&shown[1], RouteStep::Jump(j) if matches!(&j.auth_method, AuthMethod::Password { password: None, .. })));
    let mut back = shown.clone();
    session::keep_secrets(&mut back, &steps);
    assert_eq!(back, steps);
}
