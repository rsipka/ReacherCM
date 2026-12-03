//! A vault that stays on this device.
//!
//! Every internal vault is mapped onto the synced personal vault when sync
//! is on, which is the point of them. Some things must not travel: an SSH
//! key someone chose to keep on this machine only, and (later) this device's
//! own key pair. They live here, in a private vault with no sync backend,
//! opened on first use rather than at unlock so a device that never needs
//! it never makes one.
//!
//! A device link copies `internal_vault_ids`, so a freshly linked device can
//! hold the id of another device's local vault; with no such file on disk
//! it simply makes its own.

use super::*;

/// The name of the device-only vault. Starts with `__`, so it is hidden
/// from vault lists like the other internal vaults, and it is deliberately
/// not in `INTERNAL_VAULTS`, so it is never mapped onto the synced vault.
pub const DEVICE_VAULT: &str = "__device_only__";

impl VaultManager {
    /// This install's id, set while the vault is unlocked.
    pub fn device_id(&self) -> Option<&str> {
        self.device_id.as_deref()
    }

    /// Open the device-only vault, making it the first time. Returns its id.
    pub async fn device_vault(&mut self) -> Result<String, VaultError> {
        if let Some(id) = self.vault_names.get(DEVICE_VAULT).cloned() {
            if self.vaults.get(&id).is_some_and(|v| v.master_dek.is_some()) {
                return Ok(id);
            }
            self.unlock_vault(&id).await?;
            return Ok(id);
        }
        if let Some(id) = self.internal_vault_ids.get(DEVICE_VAULT).cloned() {
            let db_path = self.app_dir.join("vaults").join(format!("{id}.db"));
            if db_path.exists() {
                self.open_vault(&id, None, None).await?;
                self.unlock_vault(&id).await?;
                return Ok(id);
            }
        }
        let vault = self.create_vault(DEVICE_VAULT, VaultType::Private, None, None).await?;
        self.unlock_vault(&vault.id).await?;
        self.internal_vault_ids.insert(DEVICE_VAULT.to_string(), vault.id.clone());
        self.save_identity_current().await?;
        Ok(vault.id)
    }

    /// The device-only vault's id when it exists on this device, opened.
    /// Never makes one: listing keys should not create vaults.
    pub async fn existing_device_vault(&mut self) -> Option<String> {
        if self.vault_names.contains_key(DEVICE_VAULT) {
            return self.device_vault().await.ok();
        }
        let id = self.internal_vault_ids.get(DEVICE_VAULT)?;
        let db_path = self.app_dir.join("vaults").join(format!("{id}.db"));
        if !db_path.exists() {
            return None;
        }
        self.device_vault().await.ok()
    }
}
