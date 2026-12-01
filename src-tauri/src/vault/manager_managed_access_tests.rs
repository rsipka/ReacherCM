use super::*;
use serde_json::json;
use uuid::Uuid;

fn account(server: &str) -> AccountView {
    serde_json::from_value(json!({
        "server": server, "username": "member", "deviceId": "synthetic-installation"
    }))
    .unwrap()
}

fn policy(state: &str, removals: serde_json::Value) -> DeviceVaultPolicy {
    serde_json::from_value(json!({
        "version": 1, "device_id": "synthetic-installation", "username": "member",
        "state": state, "removals": removals,
    }))
    .unwrap()
}

fn removal(org: Uuid, id: &str, grant: Uuid) -> serde_json::Value {
    json!([{"organization_id": org, "vault_id": id, "grant_id": grant}])
}

#[test]
fn legacy_and_unreadable_policies_preserve_the_previous_removal_behavior() {
    let app = tempfile::tempdir().unwrap();
    let account = account("https://sync.example.com/");
    let other = self::account("https://other.example.com/");
    let file = app.path().join(FILE);
    let legacy = json!({
        "suspended": [AccountScope::from(&other)],
        "allow_removal": [AccountScope::from(&account)],
    });
    std::fs::write(&file, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let manager = VaultManager::new(app.path().into());
    assert!(manager.managed_removal_enabled(&account));
    assert!(!manager.managed_removal_enabled(&other));
    assert!(manager
        .vault_policy
        .suspended
        .contains(&AccountScope::from(&other)));

    std::fs::write(file, b"{").unwrap();
    let manager = VaultManager::new(app.path().into());
    assert!(!manager.managed_removal_enabled(&account));
}

#[tokio::test]
async fn managed_removal_defaults_on_and_requires_an_exact_shared_grant() {
    let app = tempfile::tempdir().unwrap();
    let mut manager = VaultManager::new(app.path().into());
    manager.init_identity("local test password").await.unwrap();
    let account = account("https://sync.example.com/");
    let foreign_account = self::account("https://other.example.com/");
    let org = Uuid::new_v4();
    let grant = Uuid::new_v4();
    let matched = manager
        .create_vault("Managed", VaultType::Private, None, None)
        .await
        .unwrap()
        .id;
    let other = manager
        .create_vault("Local", VaultType::Private, None, None)
        .await
        .unwrap()
        .id;
    let matched_id = Uuid::parse_str(&matched).unwrap();
    let config = AccountTarget::shared(&account, org, matched_id)
        .unwrap()
        .config();
    let entry = manager
        .user_vaults
        .iter_mut()
        .find(|v| v.id == matched)
        .unwrap();
    entry.sync_url = Some(config.clone());
    entry.sync_token = Some(account.username.clone());
    entry.managed_grant = Some(grant);
    let opened = manager.vaults.get_mut(&matched).unwrap();
    opened.sync_url = Some(config);
    opened.auth_token = Some(account.username.clone());
    manager.save_identity_current().await.unwrap();
    let matched_file = app.path().join("vaults").join(format!("{matched}.db"));
    let other_file = app.path().join("vaults").join(format!("{other}.db"));

    assert!(manager.managed_removal_enabled(&account));
    manager.set_managed_removal(&account, false).await.unwrap();
    drop(manager);
    let mut manager = VaultManager::new(app.path().into());
    assert!(manager.unlock("local test password").await.unwrap());
    assert!(!manager.managed_removal_enabled(&account));
    assert!(manager.managed_removal_enabled(&foreign_account));
    assert!(manager
        .user_vaults
        .iter()
        .any(|v| v.id == matched && v.managed_grant == Some(grant)));
    let expected = || policy("active", removal(org, &matched, grant));
    assert!(manager
        .apply_managed_vault_policy(&account, expected())
        .await
        .is_empty());
    assert!(matched_file.exists());
    manager.set_managed_removal(&account, true).await.unwrap();

    for (scope, state, data) in [
        (&account, "active", json!([])),
        (&account, "revoked", removal(org, &matched, grant)),
        (&account, "active", removal(org, &matched, Uuid::new_v4())),
        (&account, "active", removal(Uuid::new_v4(), &matched, grant)),
        (&foreign_account, "active", removal(org, &matched, grant)),
        (&account, "active", removal(org, &other, grant)),
    ] {
        assert!(manager
            .apply_managed_vault_policy(scope, policy(state, data))
            .await
            .is_empty());
        assert!(matched_file.exists() && other_file.exists());
    }

    assert_eq!(
        manager
            .apply_managed_vault_policy(&account, expected())
            .await,
        vec![matched.clone()]
    );
    assert!(!matched_file.exists());
    assert!(other_file.exists());
    assert!(manager.user_vaults.iter().all(|v| v.id != matched));
    assert!(manager
        .apply_managed_vault_policy(&account, expected())
        .await
        .is_empty());
}

#[tokio::test]
async fn managed_suspension_survives_restart_and_does_not_delete_or_unlock_on_revocation() {
    let app = tempfile::tempdir().unwrap();
    let mut manager = VaultManager::new(app.path().into());
    let password = "local test password";
    manager.init_identity(password).await.unwrap();
    let account = account("https://sync.example.com/");
    let local = manager
        .create_vault("Local", VaultType::Private, None, None)
        .await
        .unwrap()
        .id;
    let synced = manager
        .create_vault("Synced", VaultType::Private, None, None)
        .await
        .unwrap()
        .id;
    let config = AccountTarget::from_account(&account, Uuid::parse_str(&synced).unwrap())
        .unwrap()
        .config();
    let local_db = app.path().join("vaults").join(format!("{synced}.db"));
    let entry = manager
        .user_vaults
        .iter_mut()
        .find(|v| v.id == synced)
        .unwrap();
    entry.sync_url = Some(config.clone());
    entry.sync_token = Some(account.username.clone());
    let opened = manager.vaults.get_mut(&synced).unwrap();
    opened.sync_url = Some(config);
    opened.auth_token = Some(account.username.clone());
    manager.unlock_vault_keys(&local).await.unwrap();
    manager.unlock_vault_keys(&synced).await.unwrap();
    manager.save_identity_current().await.unwrap();

    let suspended = manager
        .apply_managed_vault_policy(&account, policy("suspended", json!([])))
        .await;
    assert_eq!(suspended, vec![synced.clone()]);
    assert!(local_db.exists());
    assert!(manager.vaults[&local].master_dek.is_some());
    assert!(matches!(
        manager.unlock_vault_keys(&synced).await,
        Err(VaultError::AccessDenied(_))
    ));

    drop(manager);
    let mut reopened = VaultManager::new(app.path().into());
    assert!(reopened.unlock(password).await.unwrap());
    assert!(matches!(
        reopened.unlock_vault_keys(&synced).await,
        Err(VaultError::AccessDenied(_))
    ));
    assert!(reopened
        .apply_managed_vault_policy(&account, policy("revoked", json!([])))
        .await
        .is_empty());
    assert!(matches!(
        reopened.unlock_vault_keys(&synced).await,
        Err(VaultError::AccessDenied(_))
    ));

    // A generic open can omit sync settings. The persisted reference
    // still binds this local file to the suspended account.
    reopened.vaults.get_mut(&synced).unwrap().sync_url = None;
    assert!(matches!(
        reopened.unlock_vault_keys(&synced).await,
        Err(VaultError::AccessDenied(_))
    ));

    reopened
        .apply_managed_vault_policy(&account, policy("active", json!([])))
        .await;
    assert!(reopened.unlock_vault_keys(&synced).await.is_ok());
    assert!(local_db.exists());
}
#[tokio::test]
async fn managed_missing_header_preserves_existing_database() {
    let app = tempfile::tempdir().unwrap();
    let mut manager = VaultManager::new(app.path().into());
    let account = account("https://sync.example.com/");
    let id = Uuid::new_v4();
    let config = AccountTarget::from_account(&account, id).unwrap().config();
    let vaults = app.path().join("vaults");
    std::fs::create_dir(&vaults).unwrap();
    let local_db = vaults.join(format!("{id}.db"));
    {
        let db = create_replica(&local_db, None).await.unwrap();
        let conn = local_connect(&db).unwrap();
        conn.execute("CREATE TABLE keep_local_data (value TEXT NOT NULL)", ())
            .await
            .unwrap();
        conn.execute(
            "INSERT INTO keep_local_data VALUES ('pending local data')",
            (),
        )
        .await
        .unwrap();
    }
    assert!(manager
        .open_vault(&id.to_string(), Some(&config), Some(&account.username))
        .await
        .is_err());
    let db = create_replica(&local_db, None).await.unwrap();
    let conn = local_connect(&db).unwrap();
    let mut rows = conn
        .query("SELECT value FROM keep_local_data", ())
        .await
        .unwrap();
    assert_eq!(
        rows.next()
            .await
            .unwrap()
            .unwrap()
            .get::<String>(0)
            .unwrap(),
        "pending local data"
    );
}
