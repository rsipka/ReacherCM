use super::*;
use crate::ssh::keygen::{generate, KeyKind};

fn tmp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("reach-keystore-test-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn material() -> StoredKeyMaterial {
    let key = generate(KeyKind::Ed25519, "test", None).unwrap();
    StoredKeyMaterial {
        private_key: key.private_openssh.to_string(),
        passphrase: None,
        public_key: Some(key.public_openssh),
        origin: Some(keystore::ORIGIN_GENERATED.into()),
    }
}

async fn manager(name: &str) -> VaultManager {
    let mut mgr = VaultManager::new(tmp_dir(name));
    mgr.init_identity("store-test-pass").await.unwrap();
    mgr
}

#[tokio::test]
async fn each_scope_keeps_the_key_where_it_says() {
    let mut mgr = manager("scopes").await;
    let me = publish_device(&mut mgr).await.unwrap();
    let m = material();
    save_new(&mut mgr, "k-all", "all", SCOPE_ALL, &[], &m).await.unwrap();
    save_new(&mut mgr, "k-dev", "dev", SCOPE_DEVICE, &[], &m).await.unwrap();
    save_new(&mut mgr, "k-sel", "sel", SCOPE_SELECTED, std::slice::from_ref(&me.device_id), &m).await.unwrap();
    let all = find_all(&mut mgr).await;
    let scope = |id: &str| all.iter().find(|f| f.meta.id == id).map(|f| f.scope);
    assert_eq!(scope("k-all"), Some(SCOPE_ALL));
    assert_eq!(scope("k-dev"), Some(SCOPE_DEVICE));
    assert_eq!(scope("k-sel"), Some(SCOPE_SELECTED));
    for f in &all {
        assert_eq!(f.material().unwrap().private_key, m.private_key, "{}", f.meta.id);
        assert!(f.info().available);
    }
    // The device-only key is not in the synced keys vault.
    let synced = mgr.get_vault_id_by_name(SSH_KEYS_VAULT).unwrap();
    assert!(!mgr.list_secrets(&synced).await.unwrap().iter().any(|s| s.id == "k-dev"));
    // The sealed key's synced copy holds no private key in the clear.
    let raw = mgr.read_secret(&synced, "k-sel").await.unwrap();
    let text = String::from_utf8_lossy(raw.expose_secret()).to_string();
    assert!(!text.contains("PRIVATE KEY"), "sealed payload leaked the key");
    // Unlock-at-start sees all three.
    assert_eq!(openable(&mgr).await.len(), 3);
}

#[tokio::test]
async fn a_key_sealed_for_another_device_is_listed_but_not_usable() {
    let mut mgr = manager("other").await;
    publish_device(&mut mgr).await.unwrap();
    // Another device announced itself.
    let other = DeviceSecret::generate("other-device").unwrap();
    let record = DeviceRecord {
        device_id: other.device_id.clone(),
        label: "Other".into(),
        platform: "linux".into(),
        public_key: other.public().unwrap(),
        updated_at: 0,
    };
    let synced = ensure_vault(&mut mgr).await.unwrap();
    mgr.create_secret_with_id(
        &synced,
        &record_id(&other.device_id),
        "Other",
        SecretCategory::Custom(DEVICE_RECORD.into()),
        SecretBox::new(Box::new(serde_json::to_vec(&record).unwrap())),
    )
    .await
    .unwrap();
    let m = material();
    let info = save_new(&mut mgr, "k", "theirs", SCOPE_SELECTED, std::slice::from_ref(&other.device_id), &m).await.unwrap();
    assert!(!info.available);
    let found = find(&mut mgr, "k").await.unwrap();
    assert!(found.material.is_none());
    assert_eq!(found.material().unwrap_err(), NOT_FOR_THIS_DEVICE);
    let info = found.info();
    assert!(!info.available);
    assert_eq!(info.devices, vec![other.device_id.clone()]);
    assert_eq!(info.fingerprint, keystore::describe("k", "", 0, &m).fingerprint);
    // The other device opens it.
    let seal = found.sealed.unwrap();
    let plain = sealed::open("k", &seal, &other).unwrap().unwrap();
    assert_eq!(parse_material(&plain).unwrap().private_key, m.private_key);
    assert!(openable(&mgr).await.is_empty());
}

#[tokio::test]
async fn moving_between_scopes_keeps_the_key() {
    let mut mgr = manager("move").await;
    let me = publish_device(&mut mgr).await.unwrap();
    let m = material();
    save_new(&mut mgr, "k", "key", SCOPE_ALL, &[], &m).await.unwrap();
    for (scope, devices) in [
        (SCOPE_SELECTED, vec![me.device_id.clone()]),
        (SCOPE_DEVICE, vec![]),
        (SCOPE_SELECTED, vec![me.device_id.clone()]),
        (SCOPE_ALL, vec![]),
    ] {
        let found = find(&mut mgr, "k").await.unwrap();
        let info = move_to(&mut mgr, &found, scope, &devices).await.unwrap();
        assert_eq!(info.scope, scope);
        let all = find_all(&mut mgr).await;
        assert_eq!(all.iter().filter(|f| f.meta.id == "k").count(), 1, "one copy after moving to {scope}");
        assert_eq!(all[0].material().unwrap().private_key, m.private_key);
        assert_eq!(all[0].meta.name, "key");
    }
}

#[tokio::test]
async fn the_device_only_vault_comes_back_after_a_lock() {
    let mut mgr = manager("relock").await;
    let m = material();
    save_new(&mut mgr, "k", "key", SCOPE_DEVICE, &[], &m).await.unwrap();
    let me = my_device(&mut mgr).await.unwrap();
    mgr.lock();
    mgr.unlock("store-test-pass").await.unwrap();
    assert_eq!(openable(&mgr).await.len(), 1, "opened with the internal vaults at unlock");
    assert_eq!(find(&mut mgr, "k").await.unwrap().scope, SCOPE_DEVICE);
    // Same device key as before: keys sealed for it still open.
    assert_eq!(my_device(&mut mgr).await.unwrap().public().unwrap(), me.public().unwrap());
}

#[tokio::test]
async fn selected_needs_a_known_device() {
    let mut mgr = manager("unknown").await;
    publish_device(&mut mgr).await.unwrap();
    let m = material();
    assert!(save_new(&mut mgr, "k", "key", SCOPE_SELECTED, &[], &m).await.is_err());
    assert!(save_new(&mut mgr, "k", "key", SCOPE_SELECTED, &["nobody".into()], &m).await.is_err());
}
