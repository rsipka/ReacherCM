//! Import, list and remove private keys held in the vault.
//!
//! Asked for in issue #46: someone with several machines should not have to
//! copy `~/.ssh` onto each of them. A key imported here is a secret in the
//! `__ssh_keys__` vault — encrypted at rest, and carried to every machine by
//! the same personal sync that already carries sessions.
//!
//! Keys generated here are made in Rust from the OS random source
//! (`ssh::keygen`). Where a key is kept, and which devices can open it, is
//! `sshkey_store`.
//!
//! `ssh_key_list` deliberately returns no key material. The only path that
//! hands out a private key is [`resolve`], which is called by `ssh_connect`
//! while building a handshake and never reaches the frontend.

use crate::ipc::personal_login_commands::DEFAULT_KEY;
use crate::ssh::keystore::{self, StoredKeyInfo, StoredKeyMaterial};
use crate::state::AppState;
use crate::ssh::keygen::{self, KeyKind};
use crate::vault::manager::SSH_KEYS_VAULT;
use tauri::State;
use uuid::Uuid;

/// Seconds since the epoch, the same clock the vault stamps rows with.
fn now_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Make sure the keys vault exists and is open. Mirrors the credentials vault:
/// internal vaults are created on first use, not at startup.
async fn ensure_vault(manager: &mut crate::vault::VaultManager) -> Result<String, String> {
    if let Some(vault_id) = manager.get_vault_id_by_name(SSH_KEYS_VAULT) {
        let _ = manager.open_vault(&vault_id, None, None).await;
        manager
            .unlock_vault(&vault_id)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(vault_id);
    }
    let vault = manager
        .create_vault(SSH_KEYS_VAULT, crate::vault::types::VaultType::Private, None, None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(vault.id)
}


#[path = "sshkey_store.rs"]
mod store;
pub use store::{DeviceView, SCOPE_ALL, SCOPE_DEVICE, SCOPE_SELECTED};

/// Make a new key pair and keep it.
///
/// The private key is made in Rust from the operating system's random source
/// (see `ssh::keygen`) and never leaves it: the answer carries the name,
/// type, fingerprint and public key, like an import. `scope` says which
/// devices get the key: `all` (synced), `device` (this one only) or
/// `selected` (sealed for `devices`, see `ssh::sealed`).
#[tauri::command]
#[tracing::instrument(skip(passphrase, state))]
#[allow(clippy::too_many_arguments)]
pub async fn ssh_key_generate(
    state: State<'_, AppState>,
    name: String,
    kind: KeyKind,
    comment: Option<String>,
    passphrase: Option<String>,
    save_passphrase: Option<bool>,
    scope: Option<String>,
    devices: Option<Vec<String>>,
) -> Result<StoredKeyInfo, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Give the key a name so you can recognise it later.".into());
    }
    let scope = scope.unwrap_or_else(|| SCOPE_ALL.to_string());
    if ![SCOPE_ALL, SCOPE_DEVICE, SCOPE_SELECTED].contains(&scope.as_str()) {
        return Err(format!("Unknown key scope: {scope}"));
    }
    if state.vault_manager.lock().await.is_locked() {
        return Err("Vault is locked. Set a master password first.".into());
    }
    let passphrase = passphrase.filter(|p| !p.is_empty());
    let id = Uuid::new_v4().to_string();
    // The comment a server shows next to the key, and how this app knows a
    // line in authorized_keys is one of its own.
    let comment = comment
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| default_comment(&id, &name, chrono::Local::now().date_naive()));

    // RSA prime search takes seconds; keep it off the async runtime.
    let pass_for_gen = passphrase.clone();
    let generated = tokio::task::spawn_blocking(move || keygen::generate(kind, &comment, pass_for_gen.as_deref()))
        .await
        .map_err(|e| format!("Key generation stopped: {e}"))??;

    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked.".into());
    }
    // A repeated key means a broken random source. It cannot happen with a
    // working one, so if it does, nothing is saved.
    if store::find_all(&mut manager)
        .await
        .iter()
        .any(|f| f.info().fingerprint.as_deref() == Some(generated.fingerprint.as_str()))
    {
        return Err("The new key matches a key you already have, which means the random source is not working. Nothing was saved.".into());
    }
    let material = StoredKeyMaterial {
        private_key: generated.private_openssh.to_string(),
        passphrase: passphrase.filter(|_| save_passphrase.unwrap_or(false)),
        public_key: Some(generated.public_openssh.clone()),
        origin: Some(keystore::ORIGIN_GENERATED.to_string()),
    };
    let info = store::save_new(&mut manager, &id, &name, &scope, &devices.unwrap_or_default(), &material).await?;
    tracing::info!("Generated {} key '{}' ({}), scope {}", generated.algo, name, id, scope);
    Ok(info)
}

/// `reachercm:<first 8 of the id> <name> <YYYY-MM-DD>`: short, recognisable
/// on a server, dated so an old key stands out, and enough for this app to
/// tell its own lines from others later.
pub(crate) fn default_comment(id: &str, name: &str, created: chrono::NaiveDate) -> String {
    let short: String = id.chars().filter(|c| c.is_ascii_hexdigit()).take(8).collect();
    let name: String = name.chars().map(|c| if c.is_whitespace() || c.is_control() { '-' } else { c }).collect();
    format!("reachercm:{short} {name} {}", created.format("%Y-%m-%d"))
}

/// Change which devices get a key: all (synced), this device only, or
/// selected devices (`devices`). Moving away from "all" removes the synced
/// copy; a device that synced it before may still hold an old copy in a
/// backup, which is why the window suggests rotating when that matters.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn ssh_key_set_scope(
    state: State<'_, AppState>,
    id: String,
    scope: String,
    devices: Option<Vec<String>>,
) -> Result<StoredKeyInfo, String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked.".into());
    }
    let found = store::find(&mut manager, &id).await.ok_or("That key is not in the vault.")?;
    let devices = devices.unwrap_or_default();
    if found.scope == scope && scope != SCOPE_SELECTED {
        return Ok(found.info());
    }
    let info = store::move_to(&mut manager, &found, &scope, &devices).await?;
    tracing::info!("Key {} now {} ({} devices)", id, scope, devices.len());
    Ok(info)
}

/// The devices keys can be sealed for: every device of this person that
/// opened Reacher CM since this existed. Publishes this device's record too.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn ssh_key_devices(state: State<'_, AppState>) -> Result<Vec<DeviceView>, String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Ok(Vec::new());
    }
    store::publish_device(&mut manager).await?;
    let current = manager.device_id().map(str::to_string);
    Ok(store::view(store::devices(&manager).await, current.as_deref()))
}

/// Stop offering keys to a device (one that was sold, lost or reinstalled).
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn ssh_key_forget_device(state: State<'_, AppState>, device_id: String) -> Result<(), String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked.".into());
    }
    store::forget_device(&mut manager, &device_id).await
}

/// Write a key to a file: the public half, or the private half (OpenSSH
/// format). A private key leaves the vault only here, and only encrypted:
/// `passphrase` is required for it, so a copy on disk is never in the clear.
#[tauri::command]
#[tracing::instrument(skip(passphrase, state))]
pub async fn ssh_key_export(
    state: State<'_, AppState>,
    id: String,
    path: String,
    private: bool,
    passphrase: Option<String>,
) -> Result<(), String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked.".into());
    }
    let found = store::find(&mut manager, &id).await.ok_or("That key is not in the vault.")?;
    drop(manager);
    let path = crate::ssh::client::expand_tilde(path.trim());
    let text = if private {
        let material = found.material()?;
        let pass = passphrase.filter(|p| !p.is_empty()).ok_or("Choose a passphrase for the exported private key.")?;
        let key = crate::ssh::client::decode_key(&material.private_key, material.passphrase.as_deref())
            .map_err(|_| "Unlock the key first: save its passphrase, then export.".to_string())?;
        let mut rng = keygen::os_rng();
        let encrypted = key.encrypt(&mut rng, pass).map_err(|e| format!("Could not encrypt the key: {e}"))?;
        encrypted
            .to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .map_err(|e| e.to_string())?
            .to_string()
    } else {
        let public = found.info().public_key.ok_or("This key has no public half to export.")?;
        format!("{}\n", public.trim())
    };
    write_private_file(&path, &text, private).map_err(|e| format!("Could not write {}: {}", path.display(), e))
}

/// Write `text` to `path`; a private key file gets owner-only permissions,
/// as OpenSSH insists on.
fn write_private_file(path: &std::path::Path, text: &str, private: bool) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())?;
    // Windows has no mode bits; the file inherits its folder's ACL.
    #[cfg(not(unix))]
    let _ = private;
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Import a private key, from pasted text or from a file on this machine.
///
/// A file is read here rather than in the frontend, so key material never
/// travels through the UI layer at all — the only direction it moves is disk
/// to vault. The material is checked before it is saved, so a paste that is
/// actually a public key, or a passphrase that does not open the key, fails
/// here rather than at connect time on a server three hops away.
#[tauri::command]
#[tracing::instrument(skip(private_key, passphrase, state))]
#[allow(clippy::too_many_arguments)]
pub async fn ssh_key_import(
    state: State<'_, AppState>,
    name: String,
    private_key: Option<String>,
    path: Option<String>,
    passphrase: Option<String>,
    public_key: Option<String>,
    scope: Option<String>,
    devices: Option<Vec<String>>,
) -> Result<StoredKeyInfo, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Give the key a name so you can recognise it later.".into());
    }

    let pasted_public = public_key.as_deref().is_some_and(|p| !p.trim().is_empty());
    // A file wins when both are given: the user picked it most recently.
    let (private_key, public_key) = match path
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
    {
        Some(path) => {
            let expanded = crate::ssh::client::expand_tilde(&path);
            let material = std::fs::read_to_string(&expanded)
                .map_err(|e| format!("Could not read {}: {}", expanded.display(), e))?;
            // The matching .pub sitting beside it, if the user kept one.
            let sibling = std::fs::read_to_string(expanded.with_extension("pub"))
                .ok()
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty());
            (material, public_key.or(sibling))
        }
        None => (
            private_key.ok_or("Paste a private key, or choose a key file.")?,
            public_key,
        ),
    };

    // Stored exactly as given: the vault, every synced device and every
    // backup hold the same bytes the user imported. Reading is what is
    // forgiving (see client::normalize_key_text), never storing.
    let facts = keystore::inspect(&private_key)?;
    let passphrase = passphrase.filter(|p| !p.is_empty());

    // An encrypted key with a saved passphrase must actually open with it.
    // An unencrypted key is fine either way — see keystore::verify_passphrase.
    if facts.encrypted {
        if let Some(pass) = passphrase.as_deref() {
            keystore::verify_passphrase(&private_key, Some(pass))?;
        }
    } else {
        keystore::verify_passphrase(&private_key, None)?;
    }

    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked. Set a master password first.".into());
    }

    // A public key given alongside must be this key's. One that is not is
    // what a server would be told to trust while Reach logs in with another,
    // and every device is refused (Windows hid it behind its ssh-agent).
    let public_key = public_key.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    let public_key = match (public_key, facts.public_key.as_deref()) {
        (Some(given), Some(derived)) if !keystore::same_public_key(&given, derived) => {
            if pasted_public {
                return Err("That public key does not belong to this private key. Leave it empty: Reacher CM works out the right one from the private key.".into());
            }
            tracing::warn!("Ignoring the .pub file beside the key: it belongs to a different key");
            None
        }
        (given, _) => given,
    };

    let id = Uuid::new_v4().to_string();
    let material = StoredKeyMaterial {
        private_key,
        passphrase,
        public_key: public_key.or(facts.public_key),
        origin: Some(keystore::ORIGIN_IMPORTED.to_string()),
    };
    let info = store::save_new(&mut manager, &id, &name, scope.as_deref().unwrap_or(SCOPE_ALL), &devices.unwrap_or_default(), &material).await?;
    tracing::info!("Imported SSH key '{}' ({}), scope {}", name, id, info.scope);
    Ok(info)
}

/// Every stored key, with no key material in the answer.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn ssh_key_list(state: State<'_, AppState>) -> Result<Vec<StoredKeyInfo>, String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Ok(Vec::new());
    }
    let mut keys: Vec<StoredKeyInfo> = store::find_all(&mut manager).await.iter().map(|f| f.info()).collect();
    let tags = key_tags(&manager).await;
    for k in &mut keys {
        k.tags = tags.get(&k.id).cloned().unwrap_or_default();
    }
    keys.sort_by_cached_key(|k| k.name.to_lowercase());
    Ok(keys)
}

// ---- Tags --------------------------------------------------------------------
// A key's tags are a record of their own in the synced keys vault, one per
// key (`custom:ssh_key_tags`, id `tags-<key id>`), so a key's material, and a
// key sealed for other devices, are never rewritten for them.

const KEY_TAGS: &str = "ssh_key_tags";

fn key_tags_id(key_id: &str) -> String {
    format!("tags-{key_id}")
}

#[derive(serde::Serialize, serde::Deserialize)]
struct KeyTags {
    key_id: String,
    tags: Vec<String>,
}

async fn key_tags(manager: &crate::vault::VaultManager) -> std::collections::HashMap<String, Vec<String>> {
    let Some(vault_id) = manager.get_vault_id_by_name(SSH_KEYS_VAULT) else { return Default::default() };
    let cat = crate::vault::types::SecretCategory::Custom(KEY_TAGS.into()).to_string();
    let Ok(rows) = manager.read_secrets_in(&vault_id, &[cat.as_str()]).await else { return Default::default() };
    rows.into_iter()
        .filter_map(|(_, b)| serde_json::from_slice::<KeyTags>(secrecy::ExposeSecret::expose_secret(&b.ok()?)).ok())
        .map(|k| (k.key_id, k.tags))
        .collect()
}

/// Set a key's tags (none: the record goes).
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn ssh_key_set_tags(state: State<'_, AppState>, id: String, tags: Vec<String>) -> Result<Vec<String>, String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked.".into());
    }
    store::find(&mut manager, &id).await.ok_or("That key is not in the vault.")?;
    let tags = crate::ipc::tag_style_commands::clean_tags(tags);
    let vault_id = ensure_vault(&mut manager).await?;
    let row = key_tags_id(&id);
    let exists = manager.secret_exists(&vault_id, &row).await;
    if tags.is_empty() {
        if exists {
            manager.delete_secret(&vault_id, &row).await.map_err(|e| e.to_string())?;
        }
        return Ok(tags);
    }
    let bytes = serde_json::to_vec(&KeyTags { key_id: id.clone(), tags: tags.clone() }).map_err(|e| e.to_string())?;
    let plaintext = secrecy::SecretBox::new(Box::new(bytes));
    if exists {
        manager.update_secret(&vault_id, &row, plaintext).await.map_err(|e| e.to_string())?;
    } else {
        manager
            .create_secret_with_id(&vault_id, &row, &row, crate::vault::types::SecretCategory::Custom(KEY_TAGS.into()), plaintext)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(tags)
}

/// Every key this device can open, with its material, by id, for unlocking
/// at start. Never sent to the window.
pub(crate) async fn all_materials(manager: &crate::vault::VaultManager) -> Vec<(String, String, StoredKeyMaterial)> {
    store::openable(manager).await
}

/// Rename a key, or save/replace/clear the passphrase stored with it.
#[tauri::command]
#[tracing::instrument(skip(passphrase, state))]
pub async fn ssh_key_update(
    state: State<'_, AppState>,
    id: String,
    name: Option<String>,
    passphrase: Option<String>,
    clear_passphrase: Option<bool>,
) -> Result<StoredKeyInfo, String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked.".into());
    }
    let found = store::find(&mut manager, &id).await.ok_or("That key is not in the vault.")?;
    let wants_material = clear_passphrase.unwrap_or(false) || passphrase.as_deref().is_some_and(|p| !p.is_empty());
    if wants_material {
        let mut material = found.material()?.clone();
        if clear_passphrase.unwrap_or(false) {
            material.passphrase = None;
        } else if let Some(pass) = passphrase.filter(|p| !p.is_empty()) {
            keystore::verify_passphrase(&material.private_key, Some(&pass))?;
            material.passphrase = Some(pass);
        }
        store::rewrite(&mut manager, &found, &material).await?;
    }
    // The name lives on the secret row, not in the payload.
    if let Some(n) = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
        manager.rename_secret(&found.vault_id, &id, &n).await.map_err(|e| e.to_string())?;
    }
    store::find(&mut manager, &id).await.map(|f| f.info()).ok_or_else(|| "That key is not in the vault.".to_string())
}

/// Forget a key. Sessions that referenced it fall back to asking, rather than
/// silently connecting as someone else.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn ssh_key_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked.".into());
    }
    let Some(found) = store::find(&mut manager, &id).await else {
        return Ok(());
    };
    let _ = manager.delete_secret(&found.vault_id, &id).await;
    if let Some(vault_id) = manager.get_vault_id_by_name(SSH_KEYS_VAULT) {
        let _ = manager.delete_secret(&vault_id, &key_tags_id(&id)).await;
    }
    tracing::info!("Deleted SSH key {}", id);
    Ok(())
}

/// The public half of a stored key, for pasting into `authorized_keys`.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn ssh_key_public(
    state: State<'_, AppState>,
    id: String,
) -> Result<Option<String>, String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked.".into());
    }
    Ok(store::find(&mut manager, &id).await.and_then(|f| f.info().public_key))
}

/// Key material for a handshake. Called by `ssh_connect`, never exposed as a
/// command — the frontend has no way to ask for a private key back.
///
/// A session can name a key this machine does not hold: it was shared by a
/// teammate whose vault you cannot read, or sync has not caught up yet. Say
/// which of those it is, because the fix differs.
pub(crate) async fn resolve(
    state: &AppState,
    id: &str,
) -> Result<keystore::ResolvedKey, String> {
    let mut manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked — unlock it to use an imported key.".into());
    }
    // "My default key": the imported key this person picked as theirs.
    let id = if id == DEFAULT_KEY {
        crate::ipc::settings_commands::read_setting_by_key(&manager, DEFAULT_KEY_SETTING)
            .await
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| NO_DEFAULT_KEY.to_string())?
    } else {
        id.to_string()
    };
    let found = store::find(&mut manager, &id).await.ok_or_else(|| MISSING_KEY.to_string())?;
    Ok(found.material()?.into())
}

/// The setting naming the imported key a session set to "My default key"
/// uses: each person's own (it lives in their settings, not the session).
pub const DEFAULT_KEY_SETTING: &str = "ssh_default_key";

/// What a session set to "My default key" says when none is picked.
pub const NO_DEFAULT_KEY: &str =
    "This session uses your default SSH key, and you have not picked one. Choose it in Settings > Security > Default SSH key.";

/// What a session says when the key it names is not on this machine. The
/// connect dialog matches on it, so keep the two in step.
pub const MISSING_KEY: &str =
    "This session uses an imported key that is not on this machine. Import the key here, or edit the session to use a key file.";

/// Read the `authorized_keys` files of the user an open SSH connection is
/// logged in as. Read-only: nothing on the server changes.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn ssh_authorized_keys_read(
    state: State<'_, AppState>,
    connection_id: String,
) -> Result<crate::ssh::authorized_keys::Report, String> {
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };
    let (out, _err, _code) = crate::ssh::client::exec_on_connection_with_exit_code_timeout(
        &handle,
        &crate::ssh::authorized_keys::probe_command(),
        std::time::Duration::from_secs(15),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(crate::ssh::authorized_keys::parse_report(&out))
}

/// Read the `authorized_keys` files of every user on the server, as root:
/// the login is root, or `sudo -n` lets it in. Read-only. When neither
/// works the answer has no `via` and no users, and the caller reads the
/// login user's own files instead.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn ssh_authorized_keys_read_all(
    state: State<'_, AppState>,
    connection_id: String,
) -> Result<crate::ssh::authorized_keys::AllUsersReport, String> {
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };
    let (out, _err, _code) = crate::ssh::client::exec_on_connection_with_exit_code_timeout(
        &handle,
        &crate::ssh::authorized_keys::all_users_command(),
        std::time::Duration::from_secs(45),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(crate::ssh::authorized_keys::parse_all_users(&out))
}

/// Change a server's authorized keys over an open connection: `add` a key,
/// `remove` it (or `comment` it out), `undo` a change (restoring `backup`
/// if given, else taking the key's line out), or `dropbackup` once a
/// change is known to work. The key is a vault key (`key_id`) or, for one
/// seen on a server but not kept here, its public line (`public_key`).
/// Whether a login still works afterwards is checked by the caller (see
/// the deploy dialog), which undoes the change when it does not.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn ssh_key_deploy(
    state: State<'_, AppState>,
    connection_id: String,
    key_id: Option<String>,
    public_key: Option<String>,
    platform: crate::ssh::key_deploy::Platform,
    target: crate::ssh::key_deploy::Target,
    login_user: String,
    action: String,
    backup: Option<String>,
) -> Result<crate::ssh::key_deploy::Outcome, String> {
    use crate::ssh::key_deploy as kd;
    let public = match (key_id, public_key) {
        (Some(id), _) => {
            let mut manager = state.vault_manager.lock().await;
            if manager.is_locked() {
                return Err("Vault is locked.".into());
            }
            store::find(&mut manager, &id)
                .await
                .and_then(|f| f.info().public_key)
                .ok_or("That key is not in the vault.")?
        }
        (None, Some(line)) => line,
        (None, None) => return Err("No key was given.".into()),
    };
    let command = match action.as_str() {
        "add" => kd::add_command(platform, &target, &public, &login_user)?,
        "remove" => kd::remove_command(platform, &target, &public, &login_user, false)?,
        "comment" => kd::remove_command(platform, &target, &public, &login_user, true)?,
        "undo" => kd::undo_command(platform, &target, &public, &login_user, backup.as_deref())?,
        "restore" => kd::restore_command(platform, &target, &public, &login_user, backup.as_deref())?,
        "dropbackup" => kd::drop_backup_command(platform, &target, backup.as_deref().unwrap_or(""))?,
        other => return Err(format!("Unknown action '{other}'.")),
    };
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };
    let (out, err, _code) = crate::ssh::client::exec_on_connection_with_exit_code_timeout(
        &handle,
        &command,
        std::time::Duration::from_secs(30),
    )
    .await
    .map_err(|e| e.to_string())?;
    let mut o = match platform {
        kd::Platform::Mikrotik => {
            let adds = action == "add" || action == "restore";
            let mut o = kd::parse_mikrotik(&out, &err, !adds);
            if action == "remove" && o.status == kd::Status::Undone {
                o.status = kd::Status::Removed;
            }
            o
        }
        _ => kd::parse(&out, &err),
    };
    // Putting a removed key back counts as undone, whether it was added
    // again or was already there.
    if action == "restore" && matches!(o.status, kd::Status::Added | kd::Status::Present) {
        o.status = kd::Status::Undone;
    }
    Ok(o)
}

#[cfg(test)]
mod comment_tests {
    use super::default_comment;

    #[test]
    fn the_default_comment_has_the_id_name_and_creation_date() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        assert_eq!(default_comment("d53b8fc1-0000-4000-8000-000000000000", "work laptop", day), "reachercm:d53b8fc1 work-laptop 2026-12-04");
    }
}
