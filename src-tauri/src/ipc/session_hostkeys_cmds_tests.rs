use super::*;

fn put_session(id: &str, keys: Option<serde_json::Value>) -> SecretBox<Vec<u8>> {
    let mut json = serde_json::json!({
        "id": id, "name": id, "host": "h", "port": 22, "username": "u",
        "auth_method": { "type": "Agent" }, "folder_id": null, "tags": [],
        "a_field_from_a_newer_build": 7
    });
    if let Some(k) = keys {
        json["host_keys"] = k;
    }
    SecretBox::new(Box::new(serde_json::to_vec(&json).unwrap()))
}

fn entry(host: &str, fp: &str) -> SavedHostKey {
    SavedHostKey { host: host.into(), key_type: "ssh-ed25519".into(), fingerprint: format!("SHA256:{fp}"), saved_at: Some(1) }
}

async fn raw(m: &crate::vault::VaultManager, vault: &str, id: &str) -> serde_json::Value {
    use secrecy::ExposeSecret;
    serde_json::from_slice(m.read_secret(vault, id).await.unwrap().expose_secret()).unwrap()
}

#[tokio::test]
async fn keys_are_kept_replaced_and_removed_on_the_record() {
    let dir = std::env::temp_dir().join(format!("reach-session-hostkeys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = crate::vault::VaultManager::new(dir.clone());
    m.init_identity("session-hostkeys").await.unwrap();
    let private = ensure_sessions_vault(&mut m).await.unwrap();
    m.create_secret_with_id(&private, "a", "a", SecretCategory::Session, put_session("a", None)).await.unwrap();
    let team = m.create_vault("Team", crate::vault::types::VaultType::Private, None, None).await.unwrap().id;
    let other = serde_json::to_value(vec![entry("other.example.com:22", "x")]).unwrap();
    m.create_secret_with_id(&team, "b", "b", SecretCategory::Session, put_session("b", Some(other))).await.unwrap();

    let add = |e: SavedHostKey| move |keys: &mut Vec<SavedHostKey>| {
        hk::put(keys, e.clone());
        true
    };
    edit_keys(&m, "a", add(entry("example.com:22", "one"))).await.unwrap();
    edit_keys(&m, "a", add(entry("jump.example.com:22", "hop"))).await.unwrap();
    let left = edit_keys(&m, "a", add(entry("example.com:22", "two"))).await.unwrap();
    assert_eq!(left.len(), 2, "one key per server");
    let s = read_session(&m, &private, "a").await.unwrap();
    assert_eq!(s.host_keys.unwrap()[0].fingerprint, "SHA256:two");
    assert_eq!(raw(&m, &private, "a").await["a_field_from_a_newer_build"], 7, "other fields kept");

    let left = edit_keys(&m, "a", |keys| {
        keys.retain(|k| k.host != "example.com:22");
        true
    })
    .await
    .unwrap();
    assert_eq!(left, vec![entry("jump.example.com:22", "hop")]);
    edit_keys(&m, "a", |keys| {
        keys.clear();
        true
    })
    .await
    .unwrap();
    assert!(raw(&m, &private, "a").await.get("host_keys").is_none(), "no keys is no field");

    edit_keys(&m, "a", add(entry("example.com:22", "one"))).await.unwrap();
    let out = clear_all(&m).await;
    assert_eq!(out, HostKeysCleared { sessions: 2, failed: 0, device: 0 }, "the private vault's and the team vault's");
    assert!(read_session(&m, &private, "a").await.unwrap().host_keys.is_none());
    assert!(read_session(&m, &team, "b").await.unwrap().host_keys.is_none());
    assert_eq!(raw(&m, &team, "b").await["a_field_from_a_newer_build"], 7);
    assert_eq!(clear_all(&m).await.sessions, 0, "nothing left writes nothing");
    let _ = std::fs::remove_dir_all(&dir);
}
