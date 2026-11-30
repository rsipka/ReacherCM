use super::*;

#[test]
fn every_preset_names_a_password_field() {
    for p in ["idrac", "ilo", "proxmox", "unifi"] {
        assert!(!preset(p).unwrap().password.is_empty(), "{p}");
    }
    assert!(preset("auto").is_none());
}

#[test]
fn auto_tries_every_preset_once() {
    let all = spec_for("auto", [None, None, None]).unwrap();
    assert!(all.username.contains(&"#user".to_string()));
    assert!(all.username.contains(&"#usernameInput".to_string()));
    let named = all.username.iter().filter(|s| *s == "input[name=\"username\"]").count();
    assert_eq!(named, 1);
}

#[test]
fn custom_uses_only_what_was_given() {
    let s = spec_for("custom", [Some(" #login "), Some(""), None]).unwrap();
    assert_eq!(s.username, vec!["#login".to_string()]);
    assert!(s.password.is_empty() && s.submit.is_empty());
    assert!(spec_for("off", [None, None, None]).is_none());
    assert_eq!(spec_for("generic", [None, None, None]), Some(LoginSpec::default()));
}

#[test]
fn script_quotes_what_it_types() {
    let s = script("https://10.0.0.5", "ro\"ot", "pa'ss\"</script>\u{2028}\\", &LoginSpec::default(), true);
    assert!(s.contains(r#"location.origin !== "https://10.0.0.5""#));
    assert!(s.contains(r#"var u = "ro\"ot";"#));
    assert!(s.contains(r#"type(pw, "pa'ss\"</script>\u2028\\");"#));
    assert!(!s.contains('\u{2028}'));
    assert!(s.contains("SUBMIT = true"));
}

#[test]
fn script_checks_the_origin_before_anything_else() {
    let s = script("https://10.0.0.5", "u", "secret", &LoginSpec::default(), false);
    let check = s.find("location.origin !==").unwrap();
    assert!(check < s.find("secret").unwrap());
    assert!(s.contains("SUBMIT = false"));
}
