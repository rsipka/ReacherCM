use super::*;
use crate::vault::types::VaultType;

fn put(json: serde_json::Value) -> SecretBox<Vec<u8>> {
    SecretBox::new(Box::new(serde_json::to_vec(&json).unwrap()))
}

fn session_json(id: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut s = serde_json::json!({
        "id": id, "name": id, "host": "server.example.com", "port": 22, "username": "",
        "auth_method": { "type": "Agent" }, "folder_id": null, "tags": [],
        "host_keys": [{ "host": "server.example.com:22", "key_type": "ssh-ed25519", "fingerprint": "SHA256:x" }], "order": 3
    });
    for (k, v) in extra.as_object().unwrap() {
        s[k] = v.clone();
    }
    s
}

fn cred_json(id: &str, name: &str) -> serde_json::Value {
    serde_json::json!({ "id": id, "name": name, "username": "admin", "auth_method": { "type": "Password", "password": "secret" } })
}

async fn raw(m: &crate::vault::VaultManager, vault: &str, id: &str) -> serde_json::Value {
    use secrecy::ExposeSecret;
    serde_json::from_slice(m.read_secret(vault, id).await.unwrap().expose_secret()).unwrap()
}

async fn setup(name: &str) -> (std::path::PathBuf, crate::vault::VaultManager, String, String) {
    let dir = std::env::temp_dir().join(format!("reach-vault-move-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = crate::vault::VaultManager::new(dir.clone());
    m.init_identity("vault-move").await.unwrap();
    let team = m.create_vault("Team", VaultType::Private, None, None).await.unwrap().id;
    let private = ensure_sessions_vault(&mut m).await.unwrap();
    ensure_folders_vault(&mut m).await.unwrap();
    (dir, m, private, team)
}

#[tokio::test]
async fn a_session_moves_with_its_record_and_a_copy_of_its_credential() {
    let (dir, m, private, team) = setup("copy").await;
    m.create_secret_with_id(&private, "c1", "Admin", SecretCategory::Credential, put(cred_json("c1", "Admin"))).await.unwrap();
    let s = session_json("s1", serde_json::json!({ "credential_id": "c1", "notes": "kept", "future_field": 7 }));
    m.create_secret_with_id(&private, "s1", "s1", SecretCategory::Session, put(s)).await.unwrap();
    let servers = create_folder_in(&m, "Servers", Some(&team)).await;

    let r = move_to_vault(&m, &["s1".into()], Some(&team), &team, Some(&servers), true).await.unwrap();
    assert_eq!((r.moved, r.credentials_copied, r.credentials_unlinked), (1, 1, 0));
    assert!(!m.secret_exists(&private, "s1").await, "gone from the old vault");
    let moved = raw(&m, &team, "s1").await;
    assert_eq!(moved["folder_id"], servers.as_str());
    assert_eq!(moved["vault_id"], team.as_str());
    assert_eq!(moved["notes"], "kept");
    assert_eq!(moved["future_field"], 7, "fields this build does not know stay");
    assert!(moved.get("order").is_none());
    assert_eq!(moved["host_keys"][0]["fingerprint"], "SHA256:x");
    let copy = moved["credential_id"].as_str().unwrap().to_string();
    assert_ne!(copy, "c1");
    let c = raw(&m, &team, &copy).await;
    assert_eq!((c["name"].as_str(), c["username"].as_str()), (Some("Admin"), Some("admin")));
    assert!(m.secret_exists(&private, "c1").await, "the original credential stays");

    // Back again: the original, with the same login, is reused.
    let r = move_to_vault(&m, &["s1".into()], None, &private, None, true).await.unwrap();
    assert_eq!((r.moved, r.credentials_copied), (1, 0));
    let back = raw(&m, &private, "s1").await;
    assert_eq!(back["credential_id"], "c1");
    assert!(back.get("vault_id").is_none());
    assert!(back["folder_id"].is_null());

    // Already there: skipped, nothing written.
    let r = move_to_vault(&m, &["s1".into(), "gone".into()], None, &private, None, true).await.unwrap();
    assert_eq!((r.moved, r.skipped), (0, 2));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn without_copying_the_link_goes_and_the_username_stays() {
    let (dir, m, private, team) = setup("unlink").await;
    m.create_secret_with_id(&private, "c1", "Admin", SecretCategory::Credential, put(cred_json("c1", "Admin"))).await.unwrap();
    let s = session_json("s1", serde_json::json!({
        "credential_id": "c1",
        "jump_chain": [{ "host": "jump.example.com", "port": 22, "username": "hop", "auth_method": { "type": "Agent" }, "credential_id": "c1" }]
    }));
    m.create_secret_with_id(&private, "s1", "s1", SecretCategory::Session, put(s)).await.unwrap();

    let r = move_to_vault(&m, &["s1".into()], Some(&team), &team, None, false).await.unwrap();
    assert_eq!((r.moved, r.credentials_copied, r.credentials_unlinked), (1, 0, 2));
    let moved = raw(&m, &team, "s1").await;
    assert!(moved.get("credential_id").is_none());
    assert_eq!(moved["username"], "admin", "an empty username takes the credential's");
    assert!(moved["jump_chain"][0].get("credential_id").is_none());
    assert_eq!(moved["jump_chain"][0]["username"], "hop", "a username of its own stays");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_folder_credential_is_carried_only_when_the_new_folder_has_none() {
    let (dir, m, private, team) = setup("folder").await;
    m.create_secret_with_id(&private, "c1", "Admin", SecretCategory::Credential, put(cred_json("c1", "Admin"))).await.unwrap();
    m.create_secret_with_id(&team, "c2", "Team login", SecretCategory::Credential, put(cred_json("c2", "Team login"))).await.unwrap();
    let home = create_folder_in(&m, "Home", None).await;
    set_folder_credential(&m, &home, "c1").await;
    let with_login = create_folder_in(&m, "With login", Some(&team)).await;
    set_folder_credential(&m, &with_login, "c2").await;
    for id in ["a", "b"] {
        let s = session_json(id, serde_json::json!({ "folder_id": home }));
        m.create_secret_with_id(&private, id, id, SecretCategory::Session, put(s)).await.unwrap();
    }

    move_to_vault(&m, &["a".into()], Some(&team), &team, None, true).await.unwrap();
    let a = raw(&m, &team, "a").await;
    assert!(a["credential_id"].as_str().is_some_and(|c| c != "c1"), "linked to a copy");
    move_to_vault(&m, &["b".into()], Some(&team), &team, Some(&with_login), true).await.unwrap();
    assert!(raw(&m, &team, "b").await.get("credential_id").is_none(), "the new folder's login applies");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_folder_of_another_vault_is_refused_and_nothing_moves() {
    let (dir, m, private, team) = setup("refuse").await;
    m.create_secret_with_id(&private, "s1", "s1", SecretCategory::Session, put(session_json("s1", serde_json::json!({})))).await.unwrap();
    let home = create_folder_in(&m, "Home", None).await;
    assert!(move_to_vault(&m, &["s1".into()], Some(&team), &team, Some(&home), true).await.is_err());
    assert!(m.secret_exists(&private, "s1").await);
    assert!(!m.secret_exists(&team, "s1").await);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn tag_looks_follow_into_a_vault_without_them() {
    use crate::ipc::tag_style_commands::{carry_styles, TagShape};
    let (dir, m, private, team) = setup("tags").await;
    let looks = serde_json::json!({ "styles": [
        { "name": "prod", "shape": "circle", "color": "red" },
        { "name": "lab", "shape": "square" }
    ] });
    m.create_secret_with_id(&private, "tag-styles", "Tag styles", SecretCategory::Custom("tag_styles".into()), put(looks)).await.unwrap();
    let theirs = serde_json::json!({ "styles": [{ "name": "PROD", "shape": "hexagon" }] });
    m.create_secret_with_id(&team, "tag-styles", "Tag styles", SecretCategory::Custom("tag_styles".into()), put(theirs)).await.unwrap();
    carry_styles(&m, &private, &team, &["prod".into(), "lab".into(), "none".into()]).await.unwrap();
    let styles: Vec<crate::ipc::tag_style_commands::TagStyle> =
        serde_json::from_value(raw(&m, &team, "tag-styles").await["styles"].clone()).unwrap();
    assert_eq!(styles.len(), 2);
    assert_eq!(styles[0].shape, TagShape::Hexagon, "the target's own look wins");
    assert_eq!((styles[1].name.as_str(), &styles[1].shape), ("lab", &TagShape::Square));
    let _ = std::fs::remove_dir_all(&dir);
}

async fn create_folder_in(m: &crate::vault::VaultManager, name: &str, vault: Option<&str>) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let storage = match vault {
        Some(v) => v.to_string(),
        None => m.get_vault_id_by_name(FOLDERS_VAULT_NAME).unwrap_or_default(),
    };
    let json = serde_json::json!({ "id": id, "name": name, "parent_id": null, "vault_id": vault });
    m.create_secret_with_id(&storage, &id, name, SecretCategory::Folder, put(json)).await.unwrap();
    id
}

async fn set_folder_credential(m: &crate::vault::VaultManager, folder: &str, cred: &str) {
    let vault = find_folder_vault(m, folder).await.unwrap();
    let mut f = raw(m, &vault, folder).await;
    f["credential_id"] = cred.into();
    m.update_secret(&vault, folder, put(f)).await.unwrap();
}
