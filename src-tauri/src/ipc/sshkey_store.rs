//! Where SSH keys are kept, and which devices can open them.
//!
//! Three places, one per answer to "which devices get this key":
//!
//! - all devices: an `ssh_key` secret in the synced keys vault (as always);
//! - this device only: an `ssh_key` secret in the device-only vault;
//! - selected devices: a `custom:ssh_key_sealed` secret in the synced keys
//!   vault, sealed for those devices (see `ssh::sealed`). Versions before
//!   this ignore the category, so they never mistake one for a usable key.
//!
//! Devices announce themselves with a `custom:reachercm_device` record in the
//! synced keys vault holding their public key; their secret stays in the
//! device-only vault.

use super::{ensure_vault, now_timestamp};
use crate::ssh::keystore::{self, StoredKeyInfo, StoredKeyMaterial};
use crate::ssh::sealed::{self, DeviceRecord, DeviceSecret, SealedKey};
use crate::vault::manager::{DEVICE_VAULT, SSH_KEYS_VAULT};
use crate::vault::types::{SecretCategory, SecretMetadata};
use crate::vault::VaultManager;
use secrecy::{ExposeSecret, SecretBox};
use serde::Serialize;

pub const SCOPE_ALL: &str = "all";
pub const SCOPE_DEVICE: &str = "device";
pub const SCOPE_SELECTED: &str = "selected";

const SEALED: &str = "ssh_key_sealed";
const DEVICE_RECORD: &str = "reachercm_device";
const DEVICE_IDENTITY: &str = "reachercm_device_identity";
const DEVICE_IDENTITY_ID: &str = "device-identity";

fn sealed_category() -> SecretCategory {
    SecretCategory::Custom(SEALED.into())
}

fn record_id(device_id: &str) -> String {
    format!("device-{device_id}")
}

/// One stored key, wherever it is.
pub(super) struct Found {
    pub vault_id: String,
    pub scope: &'static str,
    pub meta: SecretMetadata,
    /// The key itself; `None` for a sealed key not shared with this device.
    pub material: Option<StoredKeyMaterial>,
    pub sealed: Option<SealedKey>,
}

impl Found {
    pub fn info(&self) -> StoredKeyInfo {
        match (&self.material, &self.sealed) {
            (Some(m), sealed) => {
                let mut info = keystore::describe(&self.meta.id, &self.meta.name, self.meta.created_at, m);
                info.scope = self.scope.to_string();
                info.devices = sealed.as_ref().map(device_ids).unwrap_or_default();
                info
            }
            (None, Some(s)) => StoredKeyInfo {
                id: self.meta.id.clone(),
                name: self.meta.name.clone(),
                algo: s.algo.clone(),
                fingerprint: s.fingerprint.clone(),
                encrypted: s.encrypted,
                has_passphrase: s.has_passphrase,
                public_key: s.public_key.clone(),
                created_at: self.meta.created_at,
                origin: s.origin.clone().unwrap_or_else(|| keystore::ORIGIN_IMPORTED.into()),
                scope: SCOPE_SELECTED.into(),
                devices: device_ids(s),
                available: false,
                tags: Vec::new(),
            },
            (None, None) => unreachable!("a found key has material or a seal"),
        }
    }

    /// The material, or the error a connect or an edit shows.
    pub fn material(&self) -> Result<&StoredKeyMaterial, String> {
        self.material.as_ref().ok_or_else(|| NOT_FOR_THIS_DEVICE.to_string())
    }
}

pub const NOT_FOR_THIS_DEVICE: &str =
    "This SSH key is kept on selected devices only, and this device is not one of them. Open the SSH keys list on a device that has it and add this one.";

fn device_ids(s: &SealedKey) -> Vec<String> {
    s.wraps.iter().map(|w| w.device_id.clone()).collect()
}

fn parse_material(bytes: &[u8]) -> Result<StoredKeyMaterial, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("The stored key could not be read: {e}"))
}

/// This device's own key pair, made the first time it is needed.
pub(super) async fn my_device(manager: &mut VaultManager) -> Result<DeviceSecret, String> {
    let device_id = manager.device_id().map(str::to_string).ok_or("Vault is locked.")?;
    let vault_id = manager.device_vault().await.map_err(|e| e.to_string())?;
    if let Ok(bytes) = manager.read_secret(&vault_id, DEVICE_IDENTITY_ID).await {
        if let Ok(me) = serde_json::from_slice::<DeviceSecret>(bytes.expose_secret()) {
            if me.device_id == device_id {
                return Ok(me);
            }
        }
        let _ = manager.delete_secret(&vault_id, DEVICE_IDENTITY_ID).await;
    }
    let me = DeviceSecret::generate(&device_id)?;
    let bytes = serde_json::to_vec(&me).map_err(|e| e.to_string())?;
    manager
        .create_secret_with_id(
            &vault_id,
            DEVICE_IDENTITY_ID,
            "This device",
            SecretCategory::Custom(DEVICE_IDENTITY.into()),
            SecretBox::new(Box::new(bytes)),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(me)
}

/// This device's secret when it already has one, without making anything:
/// for reading keys under a shared borrow of the manager.
async fn my_device_if_any(manager: &VaultManager) -> Option<DeviceSecret> {
    let vault_id = manager.get_vault_id_by_name(DEVICE_VAULT)?;
    let bytes = manager.read_secret(&vault_id, DEVICE_IDENTITY_ID).await.ok()?;
    let me: DeviceSecret = serde_json::from_slice(bytes.expose_secret()).ok()?;
    (Some(&me.device_id) == manager.device_id().map(str::to_string).as_ref()).then_some(me)
}

/// What this device is called in other devices' lists.
pub(super) fn device_label() -> String {
    let host = gethostname::gethostname().to_string_lossy().trim().to_string();
    if !host.is_empty() && host != "localhost" {
        return host.chars().take(64).collect();
    }
    match std::env::consts::OS {
        "android" => "Android device".into(),
        "ios" => "iPhone or iPad".into(),
        os => os.to_string(),
    }
}

/// Publish (or refresh) this device's record in the synced keys vault, so
/// other devices can seal keys for it. Cheap when nothing changed.
pub(super) async fn publish_device(manager: &mut VaultManager) -> Result<DeviceSecret, String> {
    let me = my_device(manager).await?;
    let vault_id = ensure_vault(manager).await?;
    let record = DeviceRecord {
        device_id: me.device_id.clone(),
        label: device_label(),
        platform: std::env::consts::OS.to_string(),
        public_key: me.public()?,
        updated_at: now_timestamp(),
    };
    let id = record_id(&me.device_id);
    let existing = manager
        .read_secret(&vault_id, &id)
        .await
        .ok()
        .and_then(|b| serde_json::from_slice::<DeviceRecord>(b.expose_secret()).ok());
    match existing {
        Some(old) if old.public_key == record.public_key && old.label == record.label => {}
        Some(_) => {
            let bytes = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
            manager.update_secret(&vault_id, &id, SecretBox::new(Box::new(bytes))).await.map_err(|e| e.to_string())?;
            let _ = manager.rename_secret(&vault_id, &id, &record.label).await;
        }
        None => {
            let bytes = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
            manager
                .create_secret_with_id(&vault_id, &id, &record.label, SecretCategory::Custom(DEVICE_RECORD.into()), SecretBox::new(Box::new(bytes)))
                .await
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(me)
}

/// Every device that announced itself, this one included.
pub(super) async fn devices(manager: &VaultManager) -> Vec<DeviceRecord> {
    let Some(vault_id) = manager.get_vault_id_by_name(SSH_KEYS_VAULT) else { return Vec::new() };
    let cat = SecretCategory::Custom(DEVICE_RECORD.into()).to_string();
    let Ok(rows) = manager.read_secrets_in(&vault_id, &[cat.as_str()]).await else { return Vec::new() };
    let mut out: Vec<DeviceRecord> = rows
        .into_iter()
        .filter_map(|(_, b)| serde_json::from_slice(b.ok()?.expose_secret()).ok())
        .collect();
    out.sort_by_key(|d| d.label.to_lowercase());
    out
}

/// Remove a device's record, so keys are no longer offered for it. Keys
/// already sealed for it keep its wrap until they are sealed again.
pub(super) async fn forget_device(manager: &mut VaultManager, device_id: &str) -> Result<(), String> {
    if manager.device_id() == Some(device_id) {
        return Err("This is the device you are using.".into());
    }
    let vault_id = ensure_vault(manager).await?;
    manager.delete_secret(&vault_id, &record_id(device_id)).await.map_err(|e| e.to_string())
}

/// All keys, from every place, opened where this device can open them.
pub(super) async fn find_all(manager: &mut VaultManager) -> Vec<Found> {
    let mut out = Vec::new();
    let key_cat = SecretCategory::SshKey.to_string();
    let sealed_cat = sealed_category().to_string();
    let device_vault = manager.existing_device_vault().await;
    let me = my_device_if_any(manager).await;
    if let Some(vault_id) = manager.get_vault_id_by_name(SSH_KEYS_VAULT) {
        if let Ok(rows) = manager.read_secrets_in(&vault_id, &[key_cat.as_str(), sealed_cat.as_str()]).await {
            for (meta, bytes) in rows {
                let Ok(bytes) = bytes else {
                    tracing::warn!("Skipping unreadable key {}", meta.id);
                    continue;
                };
                if meta.category == sealed_cat {
                    let Ok(seal) = serde_json::from_slice::<SealedKey>(bytes.expose_secret()) else {
                        tracing::warn!("Skipping damaged sealed key {}", meta.id);
                        continue;
                    };
                    let material = match me.as_ref().map(|me| sealed::open(&meta.id, &seal, me)) {
                        Some(Ok(Some(plain))) => parse_material(&plain).ok(),
                        Some(Err(e)) => {
                            tracing::warn!("Could not open sealed key {}: {}", meta.id, e);
                            None
                        }
                        _ => None,
                    };
                    out.push(Found { vault_id: vault_id.clone(), scope: SCOPE_SELECTED, meta, material, sealed: Some(seal) });
                } else {
                    match parse_material(bytes.expose_secret()) {
                        Ok(m) => out.push(Found { vault_id: vault_id.clone(), scope: SCOPE_ALL, meta, material: Some(m), sealed: None }),
                        Err(e) => tracing::warn!("Skipping unreadable key {}: {}", meta.id, e),
                    }
                }
            }
        }
    }
    if let Some(vault_id) = device_vault {
        if let Ok(rows) = manager.read_secrets_in(&vault_id, &[key_cat.as_str()]).await {
            for (meta, bytes) in rows {
                match bytes.map_err(|e| e.to_string()).and_then(|b| parse_material(b.expose_secret())) {
                    Ok(m) => out.push(Found { vault_id: vault_id.clone(), scope: SCOPE_DEVICE, meta, material: Some(m), sealed: None }),
                    Err(e) => tracing::warn!("Skipping unreadable key {}: {}", meta.id, e),
                }
            }
        }
    }
    out
}

pub(super) async fn find(manager: &mut VaultManager, id: &str) -> Option<Found> {
    find_all(manager).await.into_iter().find(|f| f.meta.id == id)
}

/// The devices a key should be sealed for, checked against the records.
fn chosen(all: &[DeviceRecord], ids: &[String]) -> Result<Vec<DeviceRecord>, String> {
    let picked: Vec<DeviceRecord> = all.iter().filter(|d| ids.contains(&d.device_id)).cloned().collect();
    if picked.is_empty() {
        return Err("Choose at least one device.".into());
    }
    if let Some(missing) = ids.iter().find(|id| !all.iter().any(|d| &d.device_id == *id)) {
        return Err(format!("Device {missing} is not known here yet. Open Reacher CM on it once, then try again."));
    }
    Ok(picked)
}

fn sealed_payload(id: &str, material: &StoredKeyMaterial, devices: &[DeviceRecord]) -> Result<Vec<u8>, String> {
    let plain = zeroize::Zeroizing::new(serde_json::to_vec(material).map_err(|e| e.to_string())?);
    let (nonce, ciphertext, wraps) = sealed::seal(id, &plain, devices)?;
    let facts = keystore::describe(id, "", 0, material);
    let seal = SealedKey {
        nonce,
        ciphertext,
        wraps,
        algo: facts.algo,
        fingerprint: facts.fingerprint,
        public_key: facts.public_key,
        encrypted: facts.encrypted,
        has_passphrase: facts.has_passphrase,
        origin: material.origin.clone(),
    };
    serde_json::to_vec(&seal).map_err(|e| e.to_string())
}

/// Store a new key in the place `scope` names.
pub(super) async fn save_new(
    manager: &mut VaultManager,
    id: &str,
    name: &str,
    scope: &str,
    device_list: &[String],
    material: &StoredKeyMaterial,
) -> Result<StoredKeyInfo, String> {
    let (vault_id, category, bytes, scope): (String, SecretCategory, Vec<u8>, &'static str) = match scope {
        SCOPE_ALL => (ensure_vault(manager).await?, SecretCategory::SshKey, serde_json::to_vec(material).map_err(|e| e.to_string())?, SCOPE_ALL),
        SCOPE_DEVICE => (
            manager.device_vault().await.map_err(|e| e.to_string())?,
            SecretCategory::SshKey,
            serde_json::to_vec(material).map_err(|e| e.to_string())?,
            SCOPE_DEVICE,
        ),
        SCOPE_SELECTED => {
            publish_device(manager).await?;
            let picked = chosen(&devices(manager).await, device_list)?;
            (ensure_vault(manager).await?, sealed_category(), sealed_payload(id, material, &picked)?, SCOPE_SELECTED)
        }
        other => return Err(format!("Unknown key scope: {other}")),
    };
    manager
        .create_secret_with_id(&vault_id, id, name, category, SecretBox::new(Box::new(bytes)))
        .await
        .map_err(|e| e.to_string())?;
    let mut info = keystore::describe(id, name, now_timestamp(), material);
    info.scope = scope.to_string();
    if scope == SCOPE_SELECTED {
        info.devices = device_list.to_vec();
        info.available = device_list.iter().any(|d| Some(d) == manager.device_id().map(str::to_string).as_ref());
    }
    Ok(info)
}

/// Write changed material back where the key is; a sealed key is sealed
/// again for the same devices.
pub(super) async fn rewrite(manager: &mut VaultManager, found: &Found, material: &StoredKeyMaterial) -> Result<(), String> {
    let bytes = match &found.sealed {
        Some(seal) => {
            let ids = device_ids(seal);
            let picked: Vec<DeviceRecord> = devices(manager).await.into_iter().filter(|d| ids.contains(&d.device_id)).collect();
            sealed_payload(&found.meta.id, material, &picked)?
        }
        None => serde_json::to_vec(material).map_err(|e| e.to_string())?,
    };
    manager
        .update_secret(&found.vault_id, &found.meta.id, SecretBox::new(Box::new(bytes)))
        .await
        .map_err(|e| e.to_string())
}

/// Move a key to another place (or reseal it for other devices). Written
/// before the old copy goes, so a failure in between leaves two, never none.
pub(super) async fn move_to(
    manager: &mut VaultManager,
    found: &Found,
    scope: &str,
    device_list: &[String],
) -> Result<StoredKeyInfo, String> {
    let material = found.material()?.clone();
    if found.scope == SCOPE_SELECTED && scope == SCOPE_SELECTED {
        publish_device(manager).await?;
        let picked = chosen(&devices(manager).await, device_list)?;
        let bytes = sealed_payload(&found.meta.id, &material, &picked)?;
        manager
            .update_secret(&found.vault_id, &found.meta.id, SecretBox::new(Box::new(bytes)))
            .await
            .map_err(|e| e.to_string())?;
    } else {
        // all <-> selected live in the same vault, and saving under the
        // same id replaces the record in one write. Across vaults, save the
        // new copy before removing the old one.
        let same_vault = found.scope == scope
            || matches!((found.scope, scope), (SCOPE_ALL, SCOPE_SELECTED) | (SCOPE_SELECTED, SCOPE_ALL));
        save_new(manager, &found.meta.id, &found.meta.name, scope, device_list, &material).await?;
        if !same_vault {
            manager.delete_secret(&found.vault_id, &found.meta.id).await.map_err(|e| e.to_string())?;
        }
    }
    let mut info = find(manager, &found.meta.id).await.ok_or("The key went missing while it was moved.")?.info();
    info.created_at = found.meta.created_at;
    Ok(info)
}

/// Every key this device can open, for unlocking passphrases at start.
pub(super) async fn openable(manager: &VaultManager) -> Vec<(String, String, StoredKeyMaterial)> {
    let key_cat = SecretCategory::SshKey.to_string();
    let sealed_cat = sealed_category().to_string();
    let me = my_device_if_any(manager).await;
    let mut out = Vec::new();
    for name in [SSH_KEYS_VAULT, DEVICE_VAULT] {
        let Some(vault_id) = manager.get_vault_id_by_name(name) else { continue };
        let Ok(rows) = manager.read_secrets_in(&vault_id, &[key_cat.as_str(), sealed_cat.as_str()]).await else { continue };
        for (meta, bytes) in rows {
            let Ok(bytes) = bytes else { continue };
            let material = if meta.category == sealed_cat {
                let Some(me) = me.as_ref() else { continue };
                let Ok(seal) = serde_json::from_slice::<SealedKey>(bytes.expose_secret()) else { continue };
                match sealed::open(&meta.id, &seal, me) {
                    Ok(Some(plain)) => parse_material(&plain).ok(),
                    _ => None,
                }
            } else {
                parse_material(bytes.expose_secret()).ok()
            };
            if let Some(m) = material {
                out.push((meta.id, meta.name, m));
            }
        }
    }
    out
}

/// A device as the window shows it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub device_id: String,
    pub label: String,
    pub platform: String,
    pub current: bool,
}

pub(super) fn view(records: Vec<DeviceRecord>, current: Option<&str>) -> Vec<DeviceView> {
    records
        .into_iter()
        .map(|r| DeviceView { current: Some(r.device_id.as_str()) == current, device_id: r.device_id, label: r.label, platform: r.platform })
        .collect()
}

#[cfg(test)]
#[path = "sshkey_store_tests.rs"]
mod tests;
