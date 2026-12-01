use super::*;

fn with_password(id: &str, password: &str) -> SessionConfig {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": id, "host": "h.example.com", "port": 22, "username": "u",
        "auth_method": { "type": "Password", "password": password }, "folder_id": null, "tags": []
    }))
    .unwrap()
}

/// Save `session` as `session_update` does.
async fn save(m: &crate::vault::VaultManager, session: SessionConfig) {
    let (loc, prepared) = prepare_update(m, session).await.unwrap();
    let json = serde_json::to_vec(&prepared.record).unwrap();
    m.update_secret(&loc.vault_id, &loc.secret_id, SecretBox::new(Box::new(json))).await.unwrap();
}

fn passwords(list: &[PastPassword]) -> Vec<&str> {
    list.iter().map(|p| p.password.as_str()).collect()
}

#[tokio::test]
async fn saving_a_new_password_keeps_the_old_one_and_use_restores_it() {
    let dir = std::env::temp_dir().join(format!("reach-pw-history-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = crate::vault::VaultManager::new(dir.clone());
    m.init_identity("pw-history").await.unwrap();
    let private = ensure_sessions_vault(&mut m).await.unwrap();
    let first = serde_json::to_vec(&with_password("s", "one")).unwrap();
    m.create_secret_with_id(&private, "s", "s", SecretCategory::Session, SecretBox::new(Box::new(first))).await.unwrap();

    // A save that changes nothing keeps no history.
    save(&m, with_password("s", "one")).await;
    assert!(read_history(&m, "s", false).await.unwrap().is_empty());

    // What the window sends as history is never stored.
    let mut sent = with_password("s", "two");
    sent.password_history = Some(vec![PastPassword { password: "planted".into(), replaced_at: 1 }]);
    save(&m, sent).await;
    assert_eq!(passwords(&read_history(&m, "s", false).await.unwrap()), ["one"]);

    save(&m, with_password("s", "three")).await;
    assert_eq!(passwords(&read_history(&m, "s", false).await.unwrap()), ["two", "one"]);

    // Putting "one" back: it leaves the list, and "three" goes in front.
    save(&m, with_password("s", "one")).await;
    assert_eq!(passwords(&read_history(&m, "s", false).await.unwrap()), ["three", "two"]);
    assert_eq!(pwh::typed_password(&read_session(&m, &private, "s").await.unwrap().auth_method), Some("one"));

    // The limit setting trims it on the next change; Off keeps none.
    crate::ipc::settings_commands::write_setting_by_key(&mut m, pwh::LIMIT_SETTING, "1").await.unwrap();
    save(&m, with_password("s", "four")).await;
    assert_eq!(passwords(&read_history(&m, "s", false).await.unwrap()), ["one"]);

    clear_history(&m, "s", false).await.unwrap();
    assert!(read_history(&m, "s", false).await.unwrap().is_empty());
    assert_eq!(pwh::typed_password(&read_session(&m, &private, "s").await.unwrap().auth_method), Some("four"), "clearing keeps the password");
    let _ = std::fs::remove_dir_all(&dir);
}
