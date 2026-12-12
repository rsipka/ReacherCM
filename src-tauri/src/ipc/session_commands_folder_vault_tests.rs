use super::*;
use crate::vault::types::VaultType;

fn folder(id: &str, vault: Option<&str>) -> Folder {
    Folder { id: id.into(), name: id.into(), parent_id: None, vault_id: vault.map(Into::into), credential_id: None, tmux: None, icon: None, color: None, tab_color: None, session_sort: None }
}

#[test]
fn folder_icon_values_are_checked() {
    assert_eq!(folder_icon_value(None, "icon").unwrap(), None);
    assert_eq!(folder_icon_value(Some("  ".into()), "icon").unwrap(), None);
    assert_eq!(folder_icon_value(Some(" fa:server ".into()), "icon").unwrap().as_deref(), Some("fa:server"));
    assert_eq!(folder_icon_value(Some("os:mikrotik".into()), "icon").unwrap().as_deref(), Some("os:mikrotik"));
    assert_eq!(folder_icon_value(Some("red".into()), "colour").unwrap().as_deref(), Some("red"));
    assert!(folder_icon_value(Some("fa:a:b".into()), "icon").is_err());
    assert!(folder_icon_value(Some("<svg onload=x>".into()), "icon").is_err());
    assert!(folder_icon_value(Some("x".repeat(65)), "icon").is_err());
}

#[test]
fn a_folder_without_an_icon_reads_and_writes_as_before() {
    let old: Folder = serde_json::from_str(r#"{"id":"f","name":"F","parent_id":null}"#).unwrap();
    assert_eq!(old.icon, None);
    assert_eq!(old.color, None);
    let json = serde_json::to_string(&old).unwrap();
    assert!(!json.contains("icon") && !json.contains("color"), "{json}");
    let mut with = old.clone();
    with.icon = Some("fa:server".into());
    with.color = Some("blue".into());
    let back: Folder = serde_json::from_str(&serde_json::to_string(&with).unwrap()).unwrap();
    assert_eq!(back.icon.as_deref(), Some("fa:server"));
    assert_eq!(back.color.as_deref(), Some("blue"));
}

#[test]
fn a_session_goes_only_into_its_own_vaults_folders() {
    let folders = [folder("private", None), folder("team", Some("t"))];
    assert!(check_folder_vault(&folders, None, Some("t")).is_ok(), "out of any folder");
    assert!(check_folder_vault(&folders, Some("private"), None).is_ok());
    assert!(check_folder_vault(&folders, Some("team"), Some("t")).is_ok());
    assert!(check_folder_vault(&folders, Some("team"), None).is_err(), "a Private session into a vault's folder");
    assert!(check_folder_vault(&folders, Some("private"), Some("t")).is_err(), "a vault's session into a Private folder");
    assert!(check_folder_vault(&folders, Some("gone"), Some("t")).is_ok(), "a folder not open here");
}

fn put_session(id: &str) -> SecretBox<Vec<u8>> {
    let json = serde_json::json!({
        "id": id, "name": id, "host": "h", "port": 22, "username": "u",
        "auth_method": { "type": "Agent" }, "folder_id": null, "tags": []
    });
    SecretBox::new(Box::new(serde_json::to_vec(&json).unwrap()))
}

#[tokio::test]
async fn moving_sessions_across_vaults_is_refused_and_writes_nothing() {
    let dir = std::env::temp_dir().join(format!("reach-folder-vault-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = crate::vault::VaultManager::new(dir.clone());
    m.init_identity("folder-vault").await.unwrap();
    let team = m.create_vault("Team", VaultType::Private, None, None).await.unwrap().id;
    let private = ensure_sessions_vault(&mut m).await.unwrap();
    m.create_secret_with_id(&private, "mine", "mine", SecretCategory::Session, put_session("mine")).await.unwrap();
    m.create_secret_with_id(&team, "ours", "ours", SecretCategory::Session, put_session("ours")).await.unwrap();
    let home = create_folder(&mut m, "Home".into(), None, None).await.unwrap();
    let servers = create_folder(&mut m, "Servers".into(), None, Some(team.clone())).await.unwrap();

    let both = ["mine".to_string(), "ours".to_string()];
    assert!(move_to_folder(&m, &both, Some(servers.id.clone())).await.is_err());
    assert!(move_to_folder(&m, &both, Some(home.id.clone())).await.is_err());
    let folder_of = |s: SessionConfig| s.folder_id;
    assert_eq!(folder_of(read_session(&m, &private, "mine").await.unwrap()), None, "nothing moved");

    assert_eq!(move_to_folder(&m, &["ours".to_string()], Some(servers.id.clone())).await.unwrap(), 1);
    assert_eq!(move_to_folder(&m, &["mine".to_string()], Some(home.id.clone())).await.unwrap(), 1);
    assert_eq!(folder_of(read_session(&m, &team, "ours").await.unwrap()), Some(servers.id.clone()));
    assert_eq!(move_to_folder(&m, &both, None).await.unwrap(), 2, "out of folders works across vaults");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_order_is_stored_on_each_session_and_a_move_clears_it() {
    let dir = std::env::temp_dir().join(format!("reach-session-order-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = crate::vault::VaultManager::new(dir.clone());
    m.init_identity("session-order").await.unwrap();
    let private = ensure_sessions_vault(&mut m).await.unwrap();
    for id in ["a", "b", "c"] {
        m.create_secret_with_id(&private, id, id, SecretCategory::Session, put_session(id)).await.unwrap();
    }
    let order_of = |s: SessionConfig| s.order;
    assert_eq!(order_of(read_session(&m, &private, "a").await.unwrap()), None, "none before it is set");

    let ids = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(set_order(&m, &ids(&["c", "a", "gone", "b"])).await.unwrap(), 3, "a missing one is skipped");
    assert_eq!(order_of(read_session(&m, &private, "c").await.unwrap()), Some(0));
    assert_eq!(order_of(read_session(&m, &private, "b").await.unwrap()), Some(3));
    assert_eq!(set_order(&m, &ids(&["c", "a", "gone", "b"])).await.unwrap(), 0, "the same order writes nothing");
    assert_eq!(set_order(&m, &ids(&["a", "c"])).await.unwrap(), 2);

    let home = create_folder(&mut m, "Home".into(), None, None).await.unwrap();
    move_to_folder(&m, &ids(&["a"]), Some(home.id.clone())).await.unwrap();
    assert_eq!(order_of(read_session(&m, &private, "a").await.unwrap()), None, "it starts last in the new folder");
    assert_eq!(order_of(read_session(&m, &private, "c").await.unwrap()), Some(1), "the others keep theirs");
    let _ = std::fs::remove_dir_all(&dir);
}
