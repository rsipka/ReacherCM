use super::*;
use crate::vault::manager::{ANSIBLE_PROJECTS_VAULT, TOFU_PROJECTS_VAULT};
use serde_json::{json, Value};

#[tokio::test]
async fn project_access_follows_the_current_unlocked_vault() {
    let dir = std::env::temp_dir().join(format!("reach-projects-{}", uuid::Uuid::new_v4()));
    let vault = Mutex::new(VaultManager::new(dir.join("first")));
    let tools = [
        (ANSIBLE_PROJECTS_VAULT, "ansible_project"),
        (TOFU_PROJECTS_VAULT, "tofu_project"),
    ];
    for (name, category) in tools {
        assert!(ProjectStore::open(&vault, name, category).await.is_err());
    }
    vault
        .lock()
        .await
        .init_identity("first password")
        .await
        .unwrap();
    for (name, category) in tools {
        let store = ProjectStore::open(&vault, name, category).await.unwrap();
        let project = json!({"id":"one","name":"project","path":"/project","description":"",
            "createdAt":"yesterday","lastOpenedAt":"today","vaultPassword":"private",
            "encryption":{"enabled":true,"passphrase":"private"}});
        store.add("one", "project", &project).await.unwrap();
        let summaries = serde_json::to_value(store.list().await.unwrap()).unwrap();
        assert_eq!(
            summaries[0],
            json!({"id":"one","name":"project","path":"/project","description":"",
            "createdAt":"yesterday","lastOpenedAt":"today"})
        );
        assert_eq!(store.get::<Value>("one").await.unwrap(), project);
    }
    vault.lock().await.hold();
    for (name, category) in tools {
        assert!(ProjectStore::open(&vault, name, category).await.is_err());
    }
    assert!(vault.lock().await.unlock("first password").await.unwrap());
    for (name, category) in tools {
        let store = ProjectStore::open(&vault, name, category).await.unwrap();
        assert_eq!(store.list().await.unwrap().len(), 1);
        assert_eq!(store.get::<Value>("one").await.unwrap()["id"], "one");
    }
    *vault.lock().await = VaultManager::new(dir.join("second"));
    vault
        .lock()
        .await
        .init_identity("second password")
        .await
        .unwrap();
    for (name, category) in tools {
        let store = ProjectStore::open(&vault, name, category).await.unwrap();
        assert!(store.list().await.unwrap().is_empty());
        assert!(store.get::<Value>("one").await.is_err());
    }
    drop(vault);
    std::fs::remove_dir_all(dir).unwrap();
}
