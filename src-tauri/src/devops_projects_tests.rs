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

#[tokio::test]
async fn raw_records_are_put_listed_and_deleted_by_category() {
    let dir = std::env::temp_dir().join(format!("reach-projects-raw-{}", uuid::Uuid::new_v4()));
    let vault = Mutex::new(VaultManager::new(dir.clone()));
    vault.lock().await.init_identity("pw").await.unwrap();
    {
        let files = ProjectStore::open(&vault, ANSIBLE_PROJECTS_VAULT, "ansible_file").await.unwrap();
        files.put("af-1", &json!({"v": 1})).await.unwrap();
        files.put("af-1", &json!({"v": 2})).await.unwrap();
        files.put("af-2", &json!({"v": 3})).await.unwrap();
        let mut got: Vec<(String, Value)> = files
            .records()
            .await
            .unwrap()
            .into_iter()
            .map(|(id, b)| (id, serde_json::from_slice(&b).unwrap()))
            .collect();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got, vec![("af-1".to_string(), json!({"v": 2})), ("af-2".to_string(), json!({"v": 3}))]);
        files.delete("af-1").await.unwrap();
        assert_eq!(files.records().await.unwrap().len(), 1);
    }
    // Project records do not see file records, and the other way round.
    let projects = ProjectStore::open(&vault, ANSIBLE_PROJECTS_VAULT, "ansible_project").await.unwrap();
    assert!(projects.list().await.unwrap().is_empty());
    drop(projects);
    drop(vault);
    std::fs::remove_dir_all(dir).unwrap();
}
