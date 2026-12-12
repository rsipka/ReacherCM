use super::*;

fn session(id: &str, password: &str) -> SessionConfig {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "name": "a",
        "host": "host.example.com",
        "port": 22,
        "username": "u",
        "auth_method": { "type": "Password", "password": password },
        "jump_chain": [{
            "host": "jump.example.com", "port": 22, "username": "j",
            "auth_method": { "type": "Key", "passphrase": "hop-pass", "key_content": "-----BEGIN KEY-----" }
        }],
        "proxy": { "proxy_type": "socks5", "host": "10.0.0.1", "port": 1080, "password": "proxy-pass" },
        "rdp": { "gateway_password": "gw-pass" },
        "proxmox": { "token_id": "u@pam!t", "token_secret": "token-secret" },
        "folder_id": null,
        "tags": []
    }))
    .unwrap()
}

fn secrets(s: &mut SessionConfig) -> Vec<String> {
    let mut out = Vec::new();
    s.each_secret("", &mut |_, v| out.push(v.clone()));
    out
}

#[test]
fn a_concealed_session_holds_no_secret_and_resolves_back() {
    let mut s = session("s1", "hunter2");
    let before = secrets(&mut s);
    assert_eq!(before.len(), 6);
    conceal_session(&mut s);
    let json = serde_json::to_string(&s).unwrap();
    for secret in &before {
        assert!(!json.contains(secret.as_str()), "{secret} left in {json}");
    }
    assert!(secrets(&mut s).iter().all(|v| is_handle(v)));
    s.resolve_secrets().unwrap();
    assert_eq!(secrets(&mut s), before);
}

#[test]
fn the_same_secret_keeps_its_handle_and_a_new_value_replaces_it() {
    let mut a = session("s2", "first");
    let mut b = session("s2", "first");
    conceal_session(&mut a);
    conceal_session(&mut b);
    assert_eq!(secrets(&mut a), secrets(&mut b));

    // Changed elsewhere (a sync): the handle already out now opens the new one.
    let mut c = session("s2", "second");
    conceal_session(&mut c);
    let AuthMethod::Password { password: Some(handle), .. } = &a.auth_method else { panic!() };
    let mut handle = handle.clone();
    resolve(&mut handle).unwrap();
    assert_eq!(handle, "second");
}

#[test]
fn sessions_do_not_share_handles() {
    let mut a = session("s3", "same");
    let mut b = session("s4", "same");
    conceal_session(&mut a);
    conceal_session(&mut b);
    assert_ne!(secrets(&mut a)[0], secrets(&mut b)[0]);
}

#[test]
fn typed_values_pass_through_and_unknown_handles_are_refused() {
    let mut typed = "typed by hand".to_string();
    resolve(&mut typed).unwrap();
    assert_eq!(typed, "typed by hand");

    let mut unknown = format!("{PREFIX}{}", "0".repeat(32));
    assert!(is_handle(&unknown));
    assert!(resolve(&mut unknown).is_err());
    assert!(!is_handle("rcm-secret:short"));
}

#[test]
fn a_credential_is_concealed_too() {
    let mut c: SavedCredential = serde_json::from_value(serde_json::json!({
        "id": "c1", "name": "n", "username": "u",
        "auth_method": { "type": "Password", "password": "cred-pass" }
    }))
    .unwrap();
    conceal_credential(&mut c);
    assert!(!serde_json::to_string(&c).unwrap().contains("cred-pass"));
    c.resolve_secrets().unwrap();
    let AuthMethod::Password { password, .. } = &c.auth_method else { panic!() };
    assert_eq!(password.as_deref(), Some("cred-pass"));
}

#[test]
fn groups_match_equal_secrets_behind_different_handles() {
    let mut a = session("g1", "same-secret");
    let mut b = session("g2", "same-secret");
    let mut c = session("g3", "other-secret");
    conceal_session(&mut a);
    conceal_session(&mut b);
    conceal_session(&mut c);
    let values = vec![secrets(&mut a)[0].clone(), secrets(&mut b)[0].clone(), secrets(&mut c)[0].clone(), "typed".to_string(), "typed".to_string()];
    assert_ne!(values[0], values[1]);
    assert_eq!(groups(&values), vec![0, 0, 2, 3, 3]);
}

#[test]
fn a_typed_in_jump_on_the_route_is_concealed_and_resolves_back() {
    let mut s = session("s-route", "pw");
    s.route = Some(vec![
        serde_json::from_value(serde_json::json!({ "type": "jump", "host": "j.example.com", "port": 22, "username": "j", "auth_method": { "type": "Password", "password": "route-jump-pass" } })).unwrap(),
        serde_json::from_value(serde_json::json!({ "type": "jump", "host": "k.example.com", "port": 2222, "username": "k", "auth_method": { "type": "Key", "path": "/k", "passphrase": "route-key-pass" } })).unwrap(),
    ]);
    let before = secrets(&mut s);
    assert!(before.contains(&"route-jump-pass".to_string()) && before.contains(&"route-key-pass".to_string()));
    conceal_session(&mut s);
    let json = serde_json::to_string(&s).unwrap();
    assert!(!json.contains("route-jump-pass") && !json.contains("route-key-pass"));
    s.resolve_secrets().unwrap();
    assert_eq!(secrets(&mut s), before);
}
