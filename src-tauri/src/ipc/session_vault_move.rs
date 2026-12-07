//! Moving sessions to another vault: from this device's Private sessions
//! into a personal or shared vault, back, or between two vaults.
//!
//! A session is a record of the vault it is stored in, so a move writes it
//! into the target vault under the same id and then deletes it from the old
//! one (an ordinary delete, which syncs as one; it does not go to the
//! Trash, since the session lives on). The record is moved as stored, so
//! its host keys, notes, password history and fields a newer Reach added go
//! with it. What only means something in the old vault is dealt with:
//!
//! - Folder: a folder belongs to one vault, so the session goes into the
//!   chosen folder of the target vault, or into none.
//! - Saved credentials: a session can only use a credential of its own
//!   vault. A linked credential (the session's own or a jump host's), or
//!   the one its old folder gave it, is copied into the target vault and
//!   linked there (a copy already there with the same name and login is
//!   reused). With copying turned off the link goes and the session keeps
//!   its own login, with the credential's username if it had none. A folder
//!   credential is only carried when the target folder names none.
//! - Tags: the target vault gets the marker of each tag it has no look for.
//! - Its place in the old folder (`order`) is dropped.

use super::*;
use crate::ipc::personal_login_commands::PERSONAL_LOGIN;
use crate::state::SavedCredential;

/// What a move did.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize)]
pub struct VaultMoveResult {
    /// Sessions now in the target vault.
    pub moved: u32,
    /// Sessions already there, or no longer found.
    pub skipped: u32,
    /// Credentials copied into the target vault (reused ones not counted).
    pub credentials_copied: u32,
    /// Credential links dropped, because copying was turned off or the
    /// credential is not open here.
    pub credentials_unlinked: u32,
}

/// Move sessions into another vault (`vault_id` None: this device's
/// Private sessions), into `folder_id` there or no folder. With
/// `copy_credentials`, saved credentials they use go with them as copies;
/// without, their links are dropped (see the module docs).
#[tauri::command]
#[tracing::instrument(skip(state, session_ids), fields(count = session_ids.len()))]
pub async fn session_move_to_vault(
    state: State<'_, AppState>,
    session_ids: Vec<String>,
    vault_id: Option<String>,
    folder_id: Option<String>,
    copy_credentials: bool,
) -> Result<VaultMoveResult, String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked".to_string());
    }
    let storage = match vault_id.as_deref() {
        Some(v) if is_user_vault(&manager, v).await? => v.to_string(),
        Some(v) => return Err(format!("Vault not found: {v}")),
        None => ensure_sessions_vault(&mut manager).await?,
    };
    let folder_id = folder_id.filter(|f| !f.is_empty());
    move_to_vault(&manager, &session_ids, vault_id.as_deref(), &storage, folder_id.as_deref(), copy_credentials).await
}

/// The move itself. `vault` is the target as sessions name it (None for
/// Private), `storage` the vault its records go into.
pub(crate) async fn move_to_vault(
    manager: &crate::vault::VaultManager,
    session_ids: &[String],
    vault: Option<&str>,
    storage: &str,
    folder_id: Option<&str>,
    copy_credentials: bool,
) -> Result<VaultMoveResult, String> {
    let folders = read_folders(manager).await?;
    check_folder_vault(&folders, folder_id, vault)?;
    let mut creds = creds::read_credentials(manager).await;
    let mut result = VaultMoveResult::default();
    for id in session_ids {
        let Some(loc) = locate_session(manager, id).await else {
            result.skipped += 1;
            continue;
        };
        if loc.vault_id == storage {
            result.skipped += 1;
            continue;
        }
        let from = creds::vault_of(manager, &loc.vault_id);
        let plaintext = manager.read_secret(&loc.vault_id, &loc.secret_id).await.map_err(|e| e.to_string())?;
        use secrecy::ExposeSecret;
        let mut value: serde_json::Value =
            serde_json::from_slice(plaintext.expose_secret()).map_err(|e| format!("Invalid session data: {e}"))?;
        let session: SessionConfig =
            serde_json::from_value(value.clone()).map_err(|e| format!("Invalid session data: {e}"))?;
        let Some(obj) = value.as_object_mut() else { return Err(format!("Invalid session data: {id}")) };

        let mut ctx = CredMove { manager, creds: &mut creds, storage, vault, copy: copy_credentials, result: &mut result };
        // The session's own credential: linked, or from its old folder.
        let mut there = session.clone();
        there.folder_id = folder_id.map(str::to_string);
        let before = creds::wanted(&session, from.as_deref(), &folders);
        let after = creds::wanted(&there, vault, &folders);
        match before {
            Some((cred, None)) if cred != PERSONAL_LOGIN => {
                ctx.carry(obj, &cred).await?;
            }
            Some((cred, Some(_))) if after.is_none() => {
                if cred == PERSONAL_LOGIN {
                    obj.insert("credential_id".into(), cred.into());
                } else {
                    ctx.carry(obj, &cred).await?;
                }
            }
            _ => {}
        }
        // Each jump host's linked credential.
        if let Some(hops) = obj.get_mut("jump_chain").and_then(|c| c.as_array_mut()) {
            for hop in hops.iter_mut().filter_map(|h| h.as_object_mut()) {
                let Some(cred) = hop.get("credential_id").and_then(|c| c.as_str()).map(str::to_string) else { continue };
                if cred.is_empty() || cred == creds::OWN_LOGIN || cred == PERSONAL_LOGIN {
                    continue;
                }
                ctx.carry(hop, &cred).await?;
            }
        }

        let target = folder_id.map_or(serde_json::Value::Null, |f| serde_json::Value::String(f.to_string()));
        obj.insert("folder_id".into(), target);
        obj.remove("order");
        match vault {
            Some(v) => obj.insert("vault_id".into(), v.into()),
            None => obj.remove("vault_id"),
        };
        let json = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        manager
            .create_secret_with_id(storage, &session.id, &session.name, SecretCategory::Session, SecretBox::new(Box::new(json)))
            .await
            .map_err(|e| format!("Could not write '{}' into that vault: {e}", session.name))?;
        if let Err(e) = manager.delete_secret(&loc.vault_id, &loc.secret_id).await {
            // Not two copies: the old one stays as it was.
            if let Err(undo) = manager.delete_secret(storage, &session.id).await {
                tracing::error!("Session {} is now in two vaults: {undo}", session.id);
            }
            return Err(format!("Could not take '{}' out of its vault: {e}", session.name));
        }
        if let Err(e) = crate::ipc::tag_style_commands::carry_styles(manager, &loc.vault_id, storage, &session.tags).await {
            tracing::warn!("Tag looks not carried for session {}: {e}", session.id);
        }
        tracing::info!("Moved session {} from vault {} to vault {}", session.id, loc.vault_id, storage);
        result.moved += 1;
    }
    tracing::info!(
        "Moved {} sessions to another vault ({} skipped, {} credentials copied, {} unlinked)",
        result.moved, result.skipped, result.credentials_copied, result.credentials_unlinked
    );
    Ok(result)
}

/// Carrying credential links into the target vault.
struct CredMove<'a> {
    manager: &'a crate::vault::VaultManager,
    creds: &'a mut Vec<SavedCredential>,
    storage: &'a str,
    vault: Option<&'a str>,
    copy: bool,
    result: &'a mut VaultMoveResult,
}

impl CredMove<'_> {
    /// Make `record` (a session or a jump host) use credential `id` in the
    /// target vault: as it is when it is there already, else a copy, else
    /// no credential (its own login, with the credential's username if it
    /// has none).
    async fn carry(&mut self, record: &mut serde_json::Map<String, serde_json::Value>, id: &str) -> Result<(), String> {
        if self.creds.iter().any(|c| c.id == id && c.vault_id.as_deref() == self.vault) {
            record.insert("credential_id".into(), id.into());
            return Ok(());
        }
        let found = self.creds.iter().find(|c| c.id == id).cloned();
        match found {
            Some(cred) if self.copy => {
                let (new_id, made) = creds::copy_into_vault(self.manager, &cred, self.storage, self.vault, self.creds).await?;
                record.insert("credential_id".into(), new_id.into());
                if made {
                    self.result.credentials_copied += 1;
                }
            }
            found => {
                record.remove("credential_id");
                let empty = record.get("username").and_then(|u| u.as_str()).is_none_or(|u| u.trim().is_empty());
                if let (Some(cred), true) = (found, empty) {
                    record.insert("username".into(), cred.username.into());
                }
                self.result.credentials_unlinked += 1;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "session_vault_move_tests.rs"]
mod tests;
