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

#[test]
fn a_member_writes_changes_the_owner_reads() {
    use reachercm_vault_reader::edit::{edit, Change};
    let (bundle, raw) = fixture();
    let before = open(&bundle, &identity(&raw, "owner")).unwrap();
    let session = br#"{"id":"s1","name":"web-2","host":"10.0.0.6","port":2222}"#;
    let added = br#"{"id":"f1","name":"Lab","parent_id":null}"#;
    let changes = [
        Change { id: "s1", name: "web-2", category: "session", data: Some(session) },
        Change { id: "f1", name: "Lab", category: "folder", data: Some(added) },
    ];
    let edited = edit(&bundle, &identity(&raw, "member"), &changes, "web-test", 1_900_000_000_000).unwrap();
    let after = open(&edited, &identity(&raw, "owner")).unwrap();
    assert_eq!(after.counter, before.counter + 1);
    assert_eq!(after.items.len(), 2);
    let s1 = after.items.iter().find(|i| i.id == "s1").unwrap();
    assert_eq!((s1.name.as_str(), s1.data.as_slice()), ("web-2", &session[..]));
    assert_eq!(s1.created_at, before.items[0].created_at, "made when it was made");
    assert_eq!(s1.updated_at, 1_900_000_000);
    let f1 = after.items.iter().find(|i| i.id == "f1").unwrap();
    assert_eq!((f1.category.as_str(), f1.data.as_slice()), ("folder", &added[..]));

    // Deleted for good: gone from the list, the header untouched.
    let gone = edit(&edited, &identity(&raw, "owner"), &[Change { id: "f1", name: "", category: "", data: None }], "web-test", 1).unwrap();
    let last = open(&gone, &identity(&raw, "member")).unwrap();
    assert_eq!(last.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["s1"]);
    assert_eq!(read_info(&gone).unwrap(), read_info(&bundle).unwrap());

    let stranger = Identity::new("someone-else", random(), random());
    assert!(matches!(edit(&bundle, &stranger, &changes, "web", 1), Err(Error::NotMember)));
}
