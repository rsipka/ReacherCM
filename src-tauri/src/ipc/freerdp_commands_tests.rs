use super::*;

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
