//! Opens a bundle written by the app's own sync code (see
//! `the_web_apps_reader_opens_what_this_app_writes` in the app crate).

use base64::Engine;
use reachercm_vault_reader::{open, read_info, Error, Identity};
use serde_json::Value;

fn fixture() -> (Vec<u8>, Value) {
    let raw: Value = serde_json::from_str(include_str!("fixture.json")).unwrap();
    let bundle = base64::engine::general_purpose::STANDARD
        .decode(raw["bundle"].as_str().unwrap())
        .unwrap();
    (bundle, raw)
}

fn identity(raw: &Value, who: &str) -> Identity {
    let id = &raw[who];
    Identity::from_base64(
        id["user_uuid"].as_str().unwrap(),
        id["salt"].as_str().unwrap(),
        id["secret"].as_str().unwrap(),
    )
    .unwrap()
}

#[test]
fn owner_and_member_read_the_same_session() {
    let (bundle, raw) = fixture();
    let info = read_info(&bundle).unwrap();
    assert_eq!(info.name, "Team");
    assert_eq!(info.vault_type, "Shared");
    for who in ["owner", "member"] {
        let vault = open(&bundle, &identity(&raw, who)).unwrap();
        let session = vault
            .items
            .iter()
            .find(|i| i.category == "session")
            .unwrap();
        let data: Value = serde_json::from_slice(&session.data).unwrap();
        let want: Value = serde_json::from_str(raw["session"].as_str().unwrap()).unwrap();
        assert_eq!(data, want, "{who}");
    }
}

#[test]
fn a_stranger_is_not_a_member() {
    let (bundle, _) = fixture();
    let stranger = Identity::new("someone-else", random(), random());
    assert!(matches!(open(&bundle, &stranger), Err(Error::NotMember)));
}

#[test]
fn a_changed_byte_is_refused() {
    let (bundle, raw) = fixture();
    let mut text = String::from_utf8(bundle).unwrap();
    text = text.replacen("\"Team\"", "\"Tean\"", 1);
    assert!(open(text.as_bytes(), &identity(&raw, "owner")).is_err());
}

/// Random test key material, so no fixed values sit in the source.
fn random() -> [u8; 32] {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).unwrap();
    bytes
}
