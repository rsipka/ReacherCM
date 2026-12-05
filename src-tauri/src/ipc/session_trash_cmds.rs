//! The Trash: a deleted session is kept for [`TRASH_DAYS`] days before it is
//! gone for good, and can be put back until then.
//!
//! A session in the Trash stays where it was stored, in its own vault and
//! encrypted like every other record; only its category changes from
//! `session` to [`TRASH_CATEGORY`], and its payload gets a `trash` mark (when
//! it was deleted, and the folder it was in). The category and payload are
//! sealed inside the sync record, so the Trash syncs with the vault on every
//! backend (the Reach sync server, Turso, Folder/SFTP/Git/SMB) without the
//! backend learning anything, and a shared vault has one Trash for all its
//! members. A session in the device-only Private vault has a device-only
//! Trash too. Every list that reads sessions asks for the `session`
//! categories, so a trashed one drops out of all of them (and out of older
//! builds) with no further change.
//!
//! Deleting for good, by hand or after the 30 days, is an ordinary delete,
//! which the sync engine already sends as a deletion record.

use super::*;
use serde::{Deserialize, Serialize};

/// The category of a session in the Trash.
pub(crate) const TRASH_CATEGORY: &str = "trash";
/// How long a session stays in the Trash.
pub const TRASH_DAYS: i64 = 30;
const MARK: &str = "trash";
const DAY_SECS: i64 = 24 * 60 * 60;

/// What a trashed record keeps about where it came from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct TrashMark {
    /// When it was moved to the Trash, in seconds since the epoch.
    at: i64,
    /// The path of the folder it was in then ("Servers / Lab"), to show it
    /// even once that folder is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder_path: Option<String>,
}

/// A session in the Trash, as the Trash dialog lists it.
#[derive(Debug, Clone, Serialize)]
pub struct TrashedSession {
    /// The session as stored. `folder_id` is the folder it was in, which
    /// may no longer exist; `vault_id` is set for a user vault.
    pub session: SessionConfig,
    /// When it was deleted, in milliseconds since the epoch.
    pub trashed_at: i64,
    /// When it goes for good, in milliseconds since the epoch.
    pub purge_at: i64,
    pub folder_path: Option<String>,
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The vaults that can hold sessions: Private (`None` in the result's
/// second place) and every user vault.
async fn session_vaults(manager: &crate::vault::VaultManager) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> =
        get_sessions_vault_id_if_exists(manager).into_iter().map(|v| (v, None)).collect();
    for v in manager.list_vaults().await.unwrap_or_default() {
        if !v.name.starts_with("__") {
            out.push((v.id.clone(), Some(v.id)));
        }
    }
    out
}

/// "Parent / Child" for a folder, or None when it is not known here.
fn folder_path_of(folders: &[Folder], id: &str) -> Option<String> {
    let mut names = Vec::new();
    let mut current = Some(id.to_string());
    let mut seen = std::collections::HashSet::new();
    while let Some(cur) = current {
        if !seen.insert(cur.clone()) {
            break;
        }
        let folder = folders.iter().find(|f| f.id == cur)?;
        names.push(folder.name.clone());
        current = folder.parent_id.clone();
    }
    names.reverse();
    Some(names.join(" / "))
}

/// Move one session to the Trash. Only a session not already there is
/// moved; one not found anywhere is left alone (already gone).
pub(crate) async fn trash_session(manager: &crate::vault::VaultManager, session_id: &str, now: i64) -> Result<bool, String> {
    let Some(loc) = locate_session(manager, session_id).await else {
        tracing::warn!("trash_session: session {session_id} is not in any open vault");
        return Ok(false);
    };
    let mut plaintext = None;
    for category in ["session", "custom:session"] {
        if let Ok(p) = manager.read_secret_in_category(&loc.vault_id, &loc.secret_id, Some(category)).await {
            plaintext = Some(p);
            break;
        }
    }
    let Some(plaintext) = plaintext else {
        tracing::warn!("trash_session: session {session_id} is not a live session (already in the Trash?)");
        return Ok(false);
    };
    use secrecy::ExposeSecret;
    let mut value: serde_json::Value =
        serde_json::from_slice(plaintext.expose_secret()).map_err(|e| format!("Invalid session data: {e}"))?;
    let Some(obj) = value.as_object_mut() else { return Err(format!("Invalid session data: {session_id}")) };
    let folder_path = match obj.get("folder_id").and_then(|v| v.as_str()) {
        Some(id) => folder_path_of(&read_folders(manager).await.unwrap_or_default(), id),
        None => None,
    };
    let mark = TrashMark { at: now, folder_path };
    obj.insert(MARK.into(), serde_json::to_value(&mark).map_err(|e| e.to_string())?);
    let json = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
    manager
        .update_secret_as(&loc.vault_id, &loc.secret_id, TRASH_CATEGORY, SecretBox::new(Box::new(json)))
        .await
        .map_err(|e| e.to_string())?;
    tracing::info!("Moved session {session_id} to the Trash of vault {}", loc.vault_id);
    Ok(true)
}

/// One trashed record: where it is, its payload and its mark.
struct Found {
    vault_id: String,
    secret_id: String,
    user_vault: Option<String>,
    value: serde_json::Value,
    mark: TrashMark,
}

/// Every session in every open vault's Trash. A record without a readable
/// mark (written over by an older build) counts from its last change.
async fn all_trashed(manager: &crate::vault::VaultManager) -> Vec<Found> {
    use secrecy::ExposeSecret;
    let mut out = Vec::new();
    for (vault_id, user_vault) in session_vaults(manager).await {
        let Ok(rows) = manager.read_secrets_in(&vault_id, &[TRASH_CATEGORY]).await else { continue };
        for (meta, plaintext) in rows {
            let Ok(plaintext) = plaintext else { continue };
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(plaintext.expose_secret()) else { continue };
            let mark = value
                .get(MARK)
                .and_then(|m| serde_json::from_value::<TrashMark>(m.clone()).ok())
                .unwrap_or(TrashMark { at: meta.updated_at, folder_path: None });
            out.push(Found { vault_id: vault_id.clone(), secret_id: meta.id, user_vault: user_vault.clone(), value, mark });
        }
    }
    out
}

fn session_id_of(found: &Found) -> &str {
    found.value.get("id").and_then(|v| v.as_str()).unwrap_or(&found.secret_id)
}

/// Delete for good what has been in the Trash longer than [`TRASH_DAYS`].
/// A vault this device may not write (a read-only organization member) is
/// left for a member who can. Returns how many went.
pub(crate) async fn purge_expired(manager: &crate::vault::VaultManager, now: i64) -> u32 {
    let mut purged = 0;
    for found in all_trashed(manager).await {
        if now - found.mark.at < TRASH_DAYS * DAY_SECS {
            continue;
        }
        match manager.delete_secret(&found.vault_id, &found.secret_id).await {
            Ok(()) => purged += 1,
            Err(e) => tracing::debug!("Trash: could not purge {} from {}: {e}", found.secret_id, found.vault_id),
        }
    }
    if purged > 0 {
        tracing::info!("Trash: deleted {purged} sessions older than {TRASH_DAYS} days");
    }
    purged
}

/// [`purge_expired`] at most every few hours, from the session list: the
/// 30 days pass whether or not anyone opens the Trash.
pub(crate) async fn purge_now_and_then(manager: &crate::vault::VaultManager) {
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = now_secs();
    let last = LAST.load(Ordering::Relaxed);
    if now - last < 6 * 60 * 60 || LAST.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    purge_expired(manager, now).await;
}

async fn list_trash(manager: &crate::vault::VaultManager) -> Vec<TrashedSession> {
    let mut out = Vec::new();
    for found in all_trashed(manager).await {
        let mut value = found.value;
        if let Some(obj) = value.as_object_mut() {
            obj.remove(MARK);
        }
        let Ok(mut session) = serde_json::from_value::<SessionConfig>(value) else { continue };
        session.vault_id = found.user_vault;
        session.password_history = None;
        out.push(TrashedSession {
            session,
            trashed_at: found.mark.at * 1000,
            purge_at: (found.mark.at + TRASH_DAYS * DAY_SECS) * 1000,
            folder_path: found.mark.folder_path,
        });
    }
    out.sort_by_key(|t| std::cmp::Reverse(t.trashed_at));
    out
}

/// Put a session back, into `folder_id` (`None`: no folder). The folder
/// must be in the session's own vault; one that no longer exists puts it
/// outside any folder.
async fn restore(manager: &crate::vault::VaultManager, session_id: &str, folder_id: Option<String>) -> Result<(), String> {
    let found = all_trashed(manager)
        .await
        .into_iter()
        .find(|f| session_id_of(f) == session_id)
        .ok_or_else(|| format!("Not in the Trash: {session_id}"))?;
    let folders = read_folders(manager).await.unwrap_or_default();
    let folder_id = folder_id.filter(|id| folders.iter().any(|f| &f.id == id));
    check_folder_vault(&folders, folder_id.as_deref(), found.user_vault.as_deref())?;

    let mut value = found.value;
    let Some(obj) = value.as_object_mut() else { return Err(format!("Invalid session data: {session_id}")) };
    obj.remove(MARK);
    if obj.get("folder_id").and_then(|v| v.as_str()) != folder_id.as_deref() {
        // Its place in the old folder means nothing in another.
        obj.remove("order");
    }
    obj.insert("folder_id".into(), folder_id.map_or(serde_json::Value::Null, serde_json::Value::String));
    let json = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
    manager
        .update_secret_as(&found.vault_id, &found.secret_id, "session", SecretBox::new(Box::new(json)))
        .await
        .map_err(|e| e.to_string())?;
    tracing::info!("Restored session {session_id} from the Trash of vault {}", found.vault_id);
    Ok(())
}

/// Delete sessions in the Trash for good. Only what is in the Trash.
async fn delete_forever(manager: &crate::vault::VaultManager, session_ids: &[String]) -> Result<u32, String> {
    let mut done = 0;
    for found in all_trashed(manager).await {
        if !session_ids.iter().any(|id| id == session_id_of(&found)) {
            continue;
        }
        manager.delete_secret(&found.vault_id, &found.secret_id).await.map_err(|e| e.to_string())?;
        done += 1;
    }
    tracing::info!("Trash: deleted {done} sessions for good");
    Ok(done)
}

/// The sessions in the Trash of every open vault, newest first. What has
/// been there longer than 30 days is deleted first.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn session_trash_list(state: State<'_, AppState>) -> Result<Vec<TrashedSession>, String> {
    let manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Ok(Vec::new());
    }
    purge_expired(&manager, now_secs()).await;
    let mut list = list_trash(&manager).await;
    // The window gets handles, not the secrets (see `secret_handles`).
    for t in &mut list {
        crate::secret_handles::conceal_session(&mut t.session);
    }
    Ok(list)
}

/// Take a session out of the Trash, into a folder of its vault or none.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn session_trash_restore(
    state: State<'_, AppState>,
    session_id: String,
    folder_id: Option<String>,
) -> Result<(), String> {
    let manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked".to_string());
    }
    restore(&manager, &session_id, folder_id).await
}

/// Delete sessions in the Trash for good (also how the Trash is emptied).
#[tauri::command]
#[tracing::instrument(skip(state, session_ids), fields(count = session_ids.len()))]
pub async fn session_trash_delete(state: State<'_, AppState>, session_ids: Vec<String>) -> Result<u32, String> {
    let manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked".to_string());
    }
    delete_forever(&manager, &session_ids).await
}

#[cfg(test)]
#[path = "session_trash_cmds_tests.rs"]
mod tests;
