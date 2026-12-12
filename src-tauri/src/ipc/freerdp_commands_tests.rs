use super::*;

#[cfg(target_os = "linux")]
#[tokio::test]
async fn cancellation_reaps_a_process_waiting_for_handoff() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("fake-rdp-client");
    std::fs::write(&program, "#!/bin/sh\nexec sleep 60\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let child = spawn_client(program).unwrap();
    let proc_dir = PathBuf::from(format!("/proc/{}", child.id().unwrap()));
    let reservation = uuid::Uuid::new_v4();
    let handoffs = LaunchHandoffs::default();
    let (tx, rx) = tokio::sync::oneshot::channel();
    handoffs.lock().unwrap().insert(reservation, tx);
    handoffs.lock().unwrap().remove(&reservation);

    assert!(wait_for_client(child, handoffs, Some((reservation, rx))).await.is_none());
    tokio::time::timeout(Duration::from_secs(5), async {
        while proc_dir.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
}

fn params() -> FreerdpLaunchParams {
    serde_json::from_value(serde_json::json!({
        "host": "::1",
        "port": 3390,
        "username": "Example User",
        "domain": "EXAMPLE",
        "usePasswordRef": false,
        "clipboard": "text",
        "graphicsPipeline": true
    }))
    .unwrap()
}

#[test]
fn prepares_one_argument_per_line_with_ipv6_and_clipboard_policy() {
    let input = params().input("example secret", None).unwrap();
    assert_eq!(
        input.lines().collect::<Vec<_>>(),
        [
            "/v:[::1]:3390",
            "/u:Example User",
            "/dynamic-resolution",
            "/d:EXAMPLE",
            "/gfx",
            "/clipboard:files-to:off",
            "/p:example secret",
        ],
    );
}

#[test]
fn passes_session_rdp_settings() {
    let mut session = params();
    session.graphics_pipeline = false;
    session.domain = None;
    session.rdp = Some(crate::rdp::options::RdpOptions {
        resolution: Some("1280x720".into()),
        color_depth: Some(16),
        keyboard_layout: Some(0x0405),
        performance: Some("fast".into()),
        admin: Some(true),
        program: Some("notepad.exe".into()),
        ..Default::default()
    });
    let input = session.input("example", None).unwrap();
    let lines: Vec<_> = input.lines().collect();
    assert_eq!(&lines[2..4], ["/size:1280x720", "/smart-sizing"]);
    for arg in ["/bpp:16", "/kbd:layout:0x00000405", "-wallpaper", "/admin", "/shell:notepad.exe"] {
        assert!(lines.contains(&arg), "{arg} missing");
    }
    assert!(!lines.contains(&"/dynamic-resolution"));

    session.rdp.as_mut().unwrap().remote_app = Some(true);
    session.rdp.as_mut().unwrap().app_args = Some("C:\\notes.txt".into());
    let input = session.input("example", None).unwrap();
    assert!(input.lines().any(|l| l == "/app:program:notepad.exe,cmd:C:\\notes.txt"));
    assert!(!input.lines().any(|l| l.starts_with("/shell")));
    session.rdp.as_mut().unwrap().app_args = Some("a,b".into());
    assert!(session.input("example", None).is_err());

    session.rdp.as_mut().unwrap().app_args = None;
    session.rdp.as_mut().unwrap().program = Some("x\n/cert:ignore".into());
    assert!(session.input("example", None).is_err());
}

#[test]
fn gateway_switch() {
    let o = crate::rdp::options::RdpOptions { gateway: Some("gw.example.com".into()), gateway_detect: Some(true), ..Default::default() };
    assert!(freerdp_option_args(&o).unwrap().contains("/gateway:g:gw.example.com:443,usage-method:detect,type:auto\n"));
    let o = crate::rdp::options::RdpOptions { gateway_user: Some("a,b".into()), ..o };
    assert!(freerdp_option_args(&o).is_err());
    let mut session = params();
    session.rdp = Some(crate::rdp::options::RdpOptions { gateway: Some("gw.example.com".into()), gateway_user: Some("u".into()), gateway_password: Some("p\n/cert:ignore".into()), ..Default::default() });
    assert!(session.input("example", None).is_err());
}

#[test]
fn rejects_line_breaks_and_nul_in_connection_fields() {
    assert!(params().input("example\r\n/cert:ignore", None).is_err());
    assert!(params().input("example\0", None).is_err());
    let mut session = params();
    session.username = "user\n+drives".into();
    assert!(session.input("example", None).is_err());
}

#[test]
fn x11_accepts_saved_sha256_certificates_and_disables_console_prompts() {
    assert_eq!(x11_certificate_arg(None), "/cert:deny");
    assert_eq!(x11_certificate_arg(Some("SHA256:YQ")), "/cert:deny");
    let pin = format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode([0xca; 32])
    );
    let policy = x11_certificate_arg(Some(&pin));
    assert_eq!(
        policy,
        format!("/cert:deny,fingerprint:sha256:{}", "ca".repeat(32))
    );
    let input = params().input("dummy", Some(&policy)).unwrap();
    assert!(input.lines().any(|argument| argument == policy));
}

#[test]
fn freerdp_refuses_a_route_only_with_a_gateway() {
    let mut s: crate::state::SessionConfig = serde_json::from_value(serde_json::json!({
        "id": "s1", "name": "n", "host": "server.example", "port": 3389, "username": "u",
        "auth_method": { "type": "Password", "password": null }, "folder_id": null, "tags": [],
        "kind": "rdp",
    }))
    .unwrap();
    assert!(route_refusal(&s).is_none());
    // A WireGuard tunnel saved before Connect through, and a route: followed.
    s.wireguard_id = Some("office".into());
    assert!(route_refusal(&s).is_none());
    s.wireguard_id = None;
    s.route = Some(vec![crate::state::RouteStep::Ssh { session_id: "jump".into() }]);
    assert!(route_refusal(&s).is_none());
    // Through an RD Gateway FreeRDP would not go where the route leads.
    s.rdp = Some(serde_json::from_value(serde_json::json!({ "gateway": "gw.example.com" })).unwrap());
    assert!(route_refusal(&s).is_some());
    s.route = None;
    assert!(route_refusal(&s).is_none());
}

#[test]
fn routed_freerdp_connects_to_the_local_port_and_checks_the_server_name() {
    let mut session = params();
    session.local_port = Some(40123);
    let input = session.input("example", None).unwrap();
    let lines: Vec<&str> = input.lines().collect();
    assert!(lines.contains(&"/v:127.0.0.1:40123"));
    assert!(lines.iter().any(|l| l.starts_with("/server-name:") && !l.contains("127.0.0.1")));
    assert!(!params().input("example", None).unwrap().lines().any(|l| l.starts_with("/server-name:")));
}
