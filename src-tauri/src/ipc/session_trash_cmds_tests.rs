use super::*;

fn put_session(id: &str, folder: Option<&str>) -> SecretBox<Vec<u8>> {
    let json = serde_json::json!({
        "id": id, "name": id, "host": "host.example.com", "port": 22, "username": "u",
        "auth_method": { "type": "Agent" }, "folder_id": folder, "tags": [], "order": 3,
        "a_field_from_a_newer_build": 7
    });
    SecretBox::new(Box::new(serde_json::to_vec(&json).unwrap()))
}

async fn raw(m: &crate::vault::VaultManager, vault: &str, id: &str) -> serde_json::Value {
    use secrecy::ExposeSecret;
    serde_json::from_slice(m.read_secret(vault, id).await.unwrap().expose_secret()).unwrap()
}

async fn category(m: &crate::vault::VaultManager, vault: &str, id: &str) -> String {
    m.list_secrets(vault).await.unwrap().into_iter().find(|s| s.id == id).unwrap().category
}

async fn setup(name: &str) -> (std::path::PathBuf, crate::vault::VaultManager, String, String) {
    let dir = std::env::temp_dir().join(format!("reach-session-trash-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = crate::vault::VaultManager::new(dir.clone());
    m.init_identity("session-trash").await.unwrap();
    let private = ensure_sessions_vault(&mut m).await.unwrap();
    let team = m.create_vault("Team", crate::vault::types::VaultType::Private, None, None).await.unwrap().id;
    (dir, m, private, team)
}

#[tokio::test]
async fn deleted_sessions_wait_in_their_vaults_trash_and_come_back() {
    let (dir, mut m, private, team) = setup("restore").await;
    let parent = create_folder(&mut m, "Servers".into(), None, Some(team.clone())).await.unwrap();
    let lab = create_folder(&mut m, "Lab".into(), Some(parent.id.clone()), Some(team.clone())).await.unwrap();
    m.create_secret_with_id(&team, "a", "a", SecretCategory::Session, put_session("a", Some(&lab.id))).await.unwrap();
    m.create_secret_with_id(&private, "p", "p", SecretCategory::Session, put_session("p", None)).await.unwrap();

    assert!(trash_session(&m, "a", 1_000).await.unwrap());
    assert!(trash_session(&m, "p", 2_000).await.unwrap());
    assert!(!trash_session(&m, "a", 3_000).await.unwrap(), "already in the Trash");
    assert_eq!(category(&m, &team, "a").await, TRASH_CATEGORY, "stays in its own vault");
    let listed: Vec<String> = read_secrets_ids(&m, &team, &["session", "custom:session"]).await;
    assert!(listed.is_empty(), "no longer a session anywhere a list reads");

    let trash = list_trash(&m).await;
    assert_eq!(trash.iter().map(|t| t.session.id.as_str()).collect::<Vec<_>>(), ["p", "a"], "newest first");
    let a = &trash[1];
    assert_eq!(a.session.vault_id.as_deref(), Some(team.as_str()));
    assert_eq!(a.session.folder_id.as_deref(), Some(lab.id.as_str()));
    assert_eq!(a.folder_path.as_deref(), Some("Servers / Lab"));
    assert_eq!(a.trashed_at, 1_000_000);
    assert_eq!(a.purge_at, (1_000 + TRASH_DAYS * DAY_SECS) * 1000);
    assert_eq!(trash[0].session.vault_id, None, "Private");

    // Back into its own folder: everything as it was.
    restore(&m, "a", Some(lab.id.clone())).await.unwrap();
    assert_eq!(category(&m, &team, "a").await, "session");
    let back = raw(&m, &team, "a").await;
    assert!(back.get(MARK).is_none());
    assert_eq!(back["folder_id"], serde_json::json!(lab.id));
    assert_eq!(back["order"], 3, "same folder keeps its place");
    assert_eq!(back["a_field_from_a_newer_build"], 7);

    // Into another vault's folder: refused. Into no folder: fine, and its
    // place in the old folder goes.
    assert!(restore(&m, "p", Some(lab.id.clone())).await.is_err());
    restore(&m, "p", None).await.unwrap();
    let p = raw(&m, &private, "p").await;
    assert_eq!(p["folder_id"], serde_json::Value::Null);
    assert!(list_trash(&m).await.is_empty());
    assert!(restore(&m, "p", None).await.is_err(), "not in the Trash any more");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_gone_folder_restores_outside_any_folder() {
    let (dir, mut m, _private, team) = setup("gone").await;
    let f = create_folder(&mut m, "Old".into(), None, Some(team.clone())).await.unwrap();
    m.create_secret_with_id(&team, "a", "a", SecretCategory::Session, put_session("a", Some(&f.id))).await.unwrap();
    trash_session(&m, "a", 1_000).await.unwrap();
    delete_folder(&m, &f.id).await.unwrap();
    assert_eq!(list_trash(&m).await[0].folder_path.as_deref(), Some("Old"), "the name outlives the folder");
    restore(&m, "a", Some(f.id.clone())).await.unwrap();
    let back = raw(&m, &team, "a").await;
    assert_eq!(back["folder_id"], serde_json::Value::Null);
    assert!(back.get("order").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn thirty_days_on_and_delete_forever_only_touch_the_trash() {
    let (dir, m, private, team) = setup("purge").await;
    for id in ["old", "new", "forever"] {
        m.create_secret_with_id(&team, id, id, SecretCategory::Session, put_session(id, None)).await.unwrap();
    }
    m.create_secret_with_id(&private, "live", "live", SecretCategory::Session, put_session("live", None)).await.unwrap();
    let day = DAY_SECS;
    trash_session(&m, "old", 0).await.unwrap();
    trash_session(&m, "new", 10 * day).await.unwrap();
    trash_session(&m, "forever", 10 * day).await.unwrap();

    assert_eq!(purge_expired(&m, TRASH_DAYS * day - 1).await, 0, "not yet");
    assert_eq!(purge_expired(&m, TRASH_DAYS * day).await, 1);
    assert!(!m.secret_exists(&team, "old").await);
    assert!(m.secret_exists(&team, "new").await);

    assert_eq!(delete_forever(&m, &["forever".into(), "live".into()]).await.unwrap(), 1);
    assert!(!m.secret_exists(&team, "forever").await);
    assert!(m.secret_exists(&private, "live").await, "a live session is not deleted from here");
    let _ = std::fs::remove_dir_all(&dir);
}

async fn read_secrets_ids(m: &crate::vault::VaultManager, vault: &str, categories: &[&str]) -> Vec<String> {
    m.read_secrets_in(vault, categories).await.unwrap().into_iter().map(|(meta, _)| meta.id).collect()
}
