//! The host keys a session trusts (see `ssh::session_hostkeys`): saved by
//! connecting, and removed or replaced from the session editor, or all at
//! once from Settings. Only the `host_keys` field of a record is changed;
//! every other field is written back as stored, including fields a newer
//! build may have added.

use super::*;
use crate::ssh::session_hostkeys::{self as hk, SavedHostKey};
use serde::Serialize;

const FIELD: &str = hk::KEYS_FIELD;

/// The keys stored on a session record, as JSON.
fn keys_of(obj: &serde_json::Map<String, serde_json::Value>) -> Vec<SavedHostKey> {
    obj.get(FIELD).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

/// Change the host keys of one session; `edit` returns whether it changed
/// anything, and only then is the record written. An empty list is no field;
/// a server whose key is removed gets a removal mark (see `hk::set_keys`).
///
/// The record is written only if nobody wrote it since it was read (a sync
/// runs on its own connection and may merge keys into it meanwhile);
/// otherwise it is read again and `edit` applied to that, so neither change
/// is lost.
async fn edit_keys(
    manager: &crate::vault::VaultManager,
    session_id: &str,
    edit: impl FnMut(&mut Vec<SavedHostKey>) -> bool,
) -> Result<Vec<SavedHostKey>, String> {
    if manager.is_locked() {
        return Err("Vault is locked".to_string());
    }
    let loc = locate_session(manager, session_id).await.ok_or_else(|| format!("Session not found: {session_id}"))?;
    edit_record_keys(manager, &loc.vault_id, &loc.secret_id, edit).await
}

/// [`edit_keys`] for the session stored under `secret_id` in `vault_id`.
async fn edit_record_keys(
    manager: &crate::vault::VaultManager,
    vault_id: &str,
    secret_id: &str,
    mut edit: impl FnMut(&mut Vec<SavedHostKey>) -> bool,
) -> Result<Vec<SavedHostKey>, String> {
    for _ in 0..ATTEMPTS {
        let (plaintext, version) = manager.read_secret_versioned(vault_id, secret_id).await.map_err(|e| e.to_string())?;
        use secrecy::ExposeSecret;
        let mut value: serde_json::Value =
            serde_json::from_slice(plaintext.expose_secret()).map_err(|e| format!("Invalid session data: {e}"))?;
        let Some(obj) = value.as_object_mut() else { return Err(format!("Invalid session data: {secret_id}")) };
        let before = keys_of(obj);
        let mut keys = before.clone();
        if !edit(&mut keys) {
            return Ok(keys);
        }
        hk::set_keys(obj, &before, &keys);
        let json = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        if manager
            .update_secret_if_unchanged(vault_id, secret_id, &version, SecretBox::new(Box::new(json)))
            .await
            .map_err(|e| e.to_string())?
        {
            return Ok(keys);
        }
        tracing::debug!("Session changed while its host keys were edited; applying the edit again");
    }
    Err("The session kept changing while its host keys were saved; try again".to_string())
}

/// How often an edit is applied again to a session written meanwhile.
const ATTEMPTS: usize = 5;

/// Keep a key accepted while connecting (Accept and save).
pub(crate) async fn store_host_key(state: &AppState, session_id: &str, entry: SavedHostKey) -> Result<(), String> {
    let manager = state.vault_manager.lock().await;
    edit_keys(&manager, session_id, |keys| {
        if keys.contains(&entry) {
            return false;
        }
        hk::put(keys, entry.clone());
        true
    })
    .await
    .map(|_| ())
}

/// The trust a connect for `session_id` starts with: the keys stored on the
/// session. `None` without a session, or when it cannot be read (then this
/// device's own list is used, as for Quick Connect).
pub(crate) async fn session_trust(
    state: &AppState,
    session_id: Option<&str>,
) -> Option<std::sync::Arc<hk::SessionTrust>> {
    let id = session_id.filter(|s| !s.is_empty())?;
    let manager = state.vault_manager.lock().await;
    let loc = locate_session(&manager, id).await?;
    let s = read_session(&manager, &loc.vault_id, &loc.secret_id).await.ok()?;
    let addresses = s.address_ids();
    Some(hk::SessionTrust::with_addresses(id, s.host_keys.unwrap_or_default(), addresses))
}

/// Remove a session's key for one server (`host`, as `host:port`), or all
/// of its keys. The server is dropped from this device's own list too, so
/// the key is not copied back onto the session on the next connect: the
/// next connect asks again. Returns the keys left.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn session_host_key_remove(
    state: State<'_, AppState>,
    session_id: String,
    host: Option<String>,
) -> Result<Vec<SavedHostKey>, String> {
    let manager = state.vault_manager.lock().await;
    let mut gone = Vec::new();
    let left = edit_keys(&manager, &session_id, |keys| {
        // Applied again if the session was written meanwhile.
        gone.clear();
        let before = keys.len();
        keys.retain(|k| {
            let drop = host.as_ref().is_none_or(|h| &k.host == h);
            if drop {
                gone.push(k.host.clone());
            }
            !drop
        });
        keys.len() != before
    })
    .await?;
    if let Some(h) = &host {
        if !gone.contains(h) {
            gone.push(h.clone());
        }
    }
    if let Err(e) = crate::ssh::client::forget_hosts(Some(&gone)) {
        tracing::warn!("Could not update this device's list of host keys: {e}");
    }
    tracing::info!("Removed {} host keys from a session", gone.len());
    Ok(left)
}

/// Replace a session's key for one server with a fingerprint typed in (as
/// `ssh-keygen -lf` prints it), for a server whose new key is known before
/// connecting to it. Returns the keys now kept.
#[tauri::command]
#[tracing::instrument(skip(state, fingerprint))]
pub async fn session_host_key_replace(
    state: State<'_, AppState>,
    session_id: String,
    host: String,
    fingerprint: String,
) -> Result<Vec<SavedHostKey>, String> {
    let fingerprint = hk::parse_typed(&fingerprint)
        .ok_or_else(|| "Not a SHA256 fingerprint. Copy it as ssh-keygen -lf prints it: SHA256: and 43 characters.".to_string())?;
    if host.trim().is_empty() {
        return Err("No server given".to_string());
    }
    let manager = state.vault_manager.lock().await;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    edit_keys(&manager, &session_id, |keys| {
        hk::put(keys, SavedHostKey { host: host.trim().to_string(), key_type: String::new(), fingerprint: fingerprint.clone(), saved_at: Some(now) });
        true
    })
    .await
}

/// What Remove all saved host keys did.
#[derive(Debug, Serialize, Default, PartialEq)]
pub struct HostKeysCleared {
    /// Sessions whose keys were removed.
    pub sessions: u32,
    /// Sessions whose keys could not be removed (a vault that refuses the
    /// write).
    pub failed: u32,
    /// Servers dropped from this device's own list.
    pub device: u32,
}

async fn clear_all(manager: &crate::vault::VaultManager) -> HostKeysCleared {
    let mut out = HostKeysCleared::default();
    let mut vaults: Vec<String> = get_sessions_vault_id_if_exists(manager).into_iter().collect();
    for v in manager.list_vaults().await.unwrap_or_default() {
        if !v.name.starts_with("__") {
            vaults.push(v.id);
        }
    }
    use secrecy::ExposeSecret;
    for vault_id in vaults {
        let Ok(secrets) = manager.read_secrets_in(&vault_id, &["session", "custom:session"]).await else { continue };
        for (meta, plaintext) in secrets {
            let Ok(plaintext) = plaintext else { continue };
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(plaintext.expose_secret()) else { continue };
            if value.as_object().is_none_or(|obj| keys_of(obj).is_empty()) {
                continue;
            }
            // Written only over the version read (a sync may merge keys meanwhile).
            let written = edit_record_keys(manager, &vault_id, &meta.id, |keys| {
                let any = !keys.is_empty();
                keys.clear();
                any
            })
            .await
            .map(|_| ());
            match written {
                Ok(()) => out.sessions += 1,
                Err(e) => {
                    tracing::warn!("Could not remove the host keys of session {}: {e}", meta.id);
                    out.failed += 1;
                }
            }
        }
    }
    out
}

/// Settings → Security → Remove all saved host keys: from every session
/// (in shared vaults too, for everyone in them) and from this device's own
/// list. Every server is asked about again on its next connect.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn host_keys_remove_all(state: State<'_, AppState>) -> Result<HostKeysCleared, String> {
    let manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked".to_string());
    }
    let mut out = clear_all(&manager).await;
    out.device = crate::ssh::client::forget_hosts(None).map_err(|e| format!("This device's list of host keys: {e}"))? as u32;
    tracing::info!("Removed saved host keys: {} sessions, {} failed, {} on this device", out.sessions, out.failed, out.device);
    Ok(out)
}

#[cfg(test)]
#[path = "session_hostkeys_cmds_tests.rs"]
mod tests;
